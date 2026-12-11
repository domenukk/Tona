use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

/// A node that encodes a mono audio signal into 1st order Ambisonics (WXYZ).
#[derive(Debug)]
#[audio_node]
#[node(
    name = "AmbisonicsEncode",
    doc = "docs/modules/ambisonics_encode.md",
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Mono audio input."),
    azimuth(
        Control,
        min = 0.0,
        max = 6.2831855,
        default = 0.0,
        doc = "Azimuth angle (0-2PI)."
    ),
    elevation(
        Control,
        min = -1.5707964,
        max = 1.5707964,
        default = 0.0,
        doc = "Elevation angle (-PI/2 to PI/2)."
    )
)]
#[outputs(out(Audio, required, doc = "4-channel Ambisonics B-format (WXYZ) output."))]
pub struct AmbisonicsEncodeNode {
    /// Horizontal angle (0-2PI).
    #[parameter(label = "Azimuth", min = 0.0, max = 6.2831855, default = 0.0)]
    pub azimuth: f32,
    /// Vertical angle (-PI/2 to PI/2).
    #[parameter(label = "Elevation", min = -1.5707964, max = 1.5707964, default = 0.0)]
    pub elevation: f32,
    pub smoothed_az: f32,
    pub smoothed_el: f32,
    pub smoother_initialized: bool,
}

impl Default for AmbisonicsEncodeNode {
    fn default() -> Self {
        Self {
            azimuth: 0.0,
            elevation: 0.0,
            smoothed_az: 0.0,
            smoothed_el: 0.0,
            smoother_initialized: false,
        }
    }
}

impl AmbisonicsEncodeNode {
    pub const fn reset_impl(&mut self) {
        self.smoother_initialized = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: AmbisonicsEncodeNodeInputs,
        outputs: &mut AmbisonicsEncodeNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let sr = (context.sample_rate as f32).max(1000.0);
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.0025 * sr))).clamp(0.0, 1.0);

        let mut out_buf = pool.get_audio_buffer(frames, 4); // WXYZ
        out_buf.make_silent();

        if frames > 0 && !self.smoother_initialized {
            self.smoothed_az = inputs.azimuth.at(0);
            self.smoothed_el = inputs.elevation.at(0);
            self.smoother_initialized = true;
        }

        if let Some(mono_buf) = inputs.r#in {
            let mono_ch = mono_buf.channels().max(1);
            let mono_raw = mono_buf.as_raw();
            let out_raw = out_buf.as_raw_mut();

            for i in 0..frames {
                let target_az = inputs.azimuth.at(i);
                let target_el = inputs.elevation.at(i);
                self.smoothed_az += smooth_alpha * (target_az - self.smoothed_az);
                self.smoothed_el += smooth_alpha * (target_el - self.smoothed_el);
                let az = self.smoothed_az;
                let el = self.smoothed_el;

                let ce = libm::cosf(el);
                let cos_az = libm::cosf(az);
                let sin_az = libm::sinf(az);
                let sin_el = libm::sinf(el);

                let s = mono_raw.get(i * mono_ch).copied().unwrap_or(0.0);
                out_raw[i * 4] = s * core::f32::consts::FRAC_1_SQRT_2; // W
                out_raw[i * 4 + 1] = s * ce * cos_az; // X
                out_raw[i * 4 + 2] = s * ce * sin_az; // Y
                out_raw[i * 4 + 3] = s * sin_el; // Z
            }
            pool.return_audio_buffer(mono_buf);
        }

        // Store final sample for UI readback.
        self.azimuth = inputs.azimuth.at(frames.saturating_sub(1));
        self.elevation = inputs.elevation.at(frames.saturating_sub(1));

        outputs.set_out(out_buf, pool);
    }
}

/// Serialized state for `AmbisonicsEncodeNode`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[serde(default)]
pub struct AmbisonicsEncodeState {
    /// The `azimuth`.
    pub azimuth: f32,
    /// The `elevation`.
    pub elevation: f32,
}

impl Default for AmbisonicsEncodeState {
    fn default() -> Self {
        Self {
            azimuth: 0.0,
            elevation: 0.0,
        }
    }
}

crate::impl_node_state!(AmbisonicsEncodeState, "AmbisonicsEncode", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            if name == "azimuth" {
                self.azimuth = v;
            } else if name == "elevation" {
                self.elevation = v;
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        if name == "azimuth" {
            Some(DataValue::Control(self.azimuth))
        } else if name == "elevation" {
            Some(DataValue::Control(self.elevation))
        } else {
            None
        }
    }
});

/// A node that encodes a mono audio signal into an object-based Atmos representation
/// by mapping X, Y, Z positions into a 4-channel B-format spatial buffer.
#[derive(Debug)]
#[audio_node]
#[node(name = "Atmos", doc = "docs/modules/atmos.md", manual_state)]
#[inputs(
    r#in(Audio, required, doc = "Mono audio input."),
    x(Control, min = -10.0, max = 10.0, default = 0.0, doc = "X position (Front/Back)."),
    y(Control, min = -10.0, max = 10.0, default = 0.0, doc = "Y position (Left/Right)."),
    z(Control, min = -10.0, max = 10.0, default = 0.0, doc = "Z position (Up/Down).")
)]
#[outputs(out(Audio, required, doc = "4-channel object-based output (WXYZ)."))]
pub struct AtmosNode {
    /// The `x`.
    #[parameter(label = "X Position", min = -10.0, max = 10.0, default = 0.0)]
    pub x: f32,
    /// The `y`.
    #[parameter(label = "Y Position", min = -10.0, max = 10.0, default = 0.0)]
    pub y: f32,
    /// The `z`.
    #[parameter(label = "Z Position", min = -10.0, max = 10.0, default = 0.0)]
    pub z: f32,
    pub smoothed_dir_x: f32,
    pub smoothed_dir_y: f32,
    pub smoothed_dir_z: f32,
    pub smoother_initialized: bool,
}

impl Default for AtmosNode {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            smoothed_dir_x: 1.0,
            smoothed_dir_y: 0.0,
            smoothed_dir_z: 0.0,
            smoother_initialized: false,
        }
    }
}

impl AtmosNode {
    pub const fn reset_impl(&mut self) {
        self.smoother_initialized = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: AtmosNodeInputs,
        outputs: &mut AtmosNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let sr = (context.sample_rate as f32).max(1000.0);
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.0025 * sr))).clamp(0.0, 1.0);

        let mut out_buf = pool.get_audio_buffer(frames, 4); // WXYZ
        out_buf.make_silent();

        if frames > 0 && !self.smoother_initialized {
            let px = inputs.x.at(0);
            let py = inputs.y.at(0);
            let pz = inputs.z.at(0);
            let r = (px * px + py * py + pz * pz).fast_sqrt();
            let (dx, dy, dz) = if r > 1e-5 {
                (px / r, py / r, pz / r)
            } else {
                (1.0, 0.0, 0.0)
            };
            self.smoothed_dir_x = dx;
            self.smoothed_dir_y = dy;
            self.smoothed_dir_z = dz;
            self.smoother_initialized = true;
        }

        if let Some(mono_buf) = inputs.r#in {
            let mono_ch = mono_buf.channels().max(1);
            let mono_raw = mono_buf.as_raw();
            let out_raw = out_buf.as_raw_mut();

            for i in 0..frames {
                let px = inputs.x.at(i);
                let py = inputs.y.at(i);
                let pz = inputs.z.at(i);

                // Distance from origin
                let r = (px * px + py * py + pz * pz).fast_sqrt();
                let (target_dx, target_dy, target_dz) = if r > 1e-5 {
                    (px / r, py / r, pz / r)
                } else {
                    (1.0, 0.0, 0.0) // default to front
                };
                self.smoothed_dir_x += smooth_alpha * (target_dx - self.smoothed_dir_x);
                self.smoothed_dir_y += smooth_alpha * (target_dy - self.smoothed_dir_y);
                self.smoothed_dir_z += smooth_alpha * (target_dz - self.smoothed_dir_z);
                let dir_x = self.smoothed_dir_x;
                let dir_y = self.smoothed_dir_y;
                let dir_z = self.smoothed_dir_z;

                let s = mono_raw.get(i * mono_ch).copied().unwrap_or(0.0);
                out_raw[i * 4] = s * core::f32::consts::FRAC_1_SQRT_2; // W
                out_raw[i * 4 + 1] = s * dir_x; // X
                out_raw[i * 4 + 2] = s * dir_y; // Y
                out_raw[i * 4 + 3] = s * dir_z; // Z
            }
            pool.return_audio_buffer(mono_buf);
        }

        // Store final sample for UI readback.
        self.x = inputs.x.at(frames.saturating_sub(1));
        self.y = inputs.y.at(frames.saturating_sub(1));
        self.z = inputs.z.at(frames.saturating_sub(1));

        outputs.set_out(out_buf, pool);
    }
}

/// Serialized state for `AtmosNode`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[serde(default)]
pub struct AtmosState {
    /// The `x`.
    pub x: f32,
    /// The `y`.
    pub y: f32,
    /// The `z`.
    pub z: f32,
}

impl Default for AtmosState {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }
    }
}

crate::impl_node_state!(AtmosState, "Atmos", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            if name == "x" {
                self.x = v;
            } else if name == "y" {
                self.y = v;
            } else if name == "z" {
                self.z = v;
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        if name == "x" {
            Some(DataValue::Control(self.x))
        } else if name == "y" {
            Some(DataValue::Control(self.y))
        } else if name == "z" {
            Some(DataValue::Control(self.z))
        } else {
            None
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{data_model::NodeState, graph::GraphNode};

    #[test]
    fn test_ambisonics_encode_default() {
        let node = AmbisonicsEncodeNode::default();
        assert_eq!(node.azimuth, 0.0);
        assert_eq!(node.elevation, 0.0);
    }

    #[test]
    fn test_ambisonics_encode_state_roundtrip() {
        let mut state = AmbisonicsEncodeState::default();
        state.set_parameter("azimuth", DataValue::Control(1.57));
        state.set_parameter("elevation", DataValue::Control(0.5));
        assert_eq!(state.azimuth, 1.57);
        assert_eq!(state.elevation, 0.5);

        assert_eq!(
            state.get_parameter("azimuth").and_then(|v| v.as_control()),
            Some(1.57)
        );
        assert_eq!(
            state
                .get_parameter("elevation")
                .and_then(|v| v.as_control()),
            Some(0.5)
        );
        assert!(state.get_parameter("nonexistent").is_none());
    }

    #[test]
    fn test_atmos_default() {
        let node = AtmosNode::default();
        assert_eq!(node.x, 0.0);
        assert_eq!(node.y, 0.0);
        assert_eq!(node.z, 0.0);
    }

    #[test]
    fn test_atmos_state_roundtrip() {
        let mut state = AtmosState::default();
        state.set_parameter("x", DataValue::Control(3.0));
        state.set_parameter("y", DataValue::Control(-2.0));
        state.set_parameter("z", DataValue::Control(1.0));

        assert_eq!(state.x, 3.0);
        assert_eq!(state.y, -2.0);
        assert_eq!(state.z, 1.0);

        assert_eq!(
            state.get_parameter("x").and_then(|v| v.as_control()),
            Some(3.0)
        );
        assert_eq!(
            state.get_parameter("y").and_then(|v| v.as_control()),
            Some(-2.0)
        );
        assert_eq!(
            state.get_parameter("z").and_then(|v| v.as_control()),
            Some(1.0)
        );
        assert!(state.get_parameter("w").is_none());
    }

    #[test]
    fn test_ambisonics_encode_wxyz_coefficients() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = AmbisonicsEncodeNode {
            azimuth: core::f32::consts::FRAC_PI_2, // 90° (pointing along Y axis)
            elevation: 0.0,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 4, // WXYZ
            sample_rate: 44100.0,
            ..Default::default()
        };

        let frames = 32;
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        in_buf.as_raw_mut().fill(1.0); // constant signal

        let mut batch = crate::graph::DataBatch::default();
        batch.push(DataValue::Audio(in_buf));
        batch.push(DataValue::Control(core::f32::consts::FRAC_PI_2)); // azimuth
        batch.push(DataValue::Control(0.0)); // elevation

        let output = node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = output[0].as_audio().unwrap();
        let out_raw = out_buf.as_raw();

        // B-format at azimuth=PI/2, elev=0: W≈0.707, X≈0, Y≈1, Z=0.
        let w = out_raw[0]; // frame 0, channel 0
        let x = out_raw[1]; // frame 0, channel 1
        let y = out_raw[2]; // frame 0, channel 2
        let z = out_raw[3]; // frame 0, channel 3

        assert!(
            (w - core::f32::consts::FRAC_1_SQRT_2).abs() < 0.01,
            "W should be ~0.7071, got {w}"
        );
        assert!(x.abs() < 0.01, "X should be ~0 at azimuth=PI/2, got {x}");
        assert!(
            (y - 1.0).abs() < 0.01,
            "Y should be ~1 at azimuth=PI/2, got {y}"
        );
        assert!(z.abs() < 0.01, "Z should be ~0 at elevation=0, got {z}");

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
