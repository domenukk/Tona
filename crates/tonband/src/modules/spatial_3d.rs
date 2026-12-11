//! Graph node exposing [`crate::dsp::spatial_acoustics::Spatial3dProcessor`] (`Spatial3d`) to `.tona` scripts.
//!
//! Enabled under `feature = "spatial-3d"` (included in `game-audio` and `all_modules`).

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    dsp::spatial_acoustics::{
        AtmosphereConditions, ISO9613_REF_PRESSURE_KPA, Spatial3dProcessor, SpatialVoicePose,
    },
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

const DEFAULT_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Zero-allocation 3D binaural emitter graph node.
///
/// Combines speed-of-sound propagation delay, ISO 9613-1 distance/humidity/temperature air
/// absorption, dynamic occlusion and vehicle cabin-seal filtering, and HRTF binaural decoding.
#[derive(Debug)]
#[audio_node]
#[node(name = "Spatial3d", doc = "docs/modules/spatial_3d.md", manual_state)]
#[inputs(
    r#in(Audio, required, doc = "Mono or stereo input (summed to mono before binaural decode)."),
    distance(Control, default = 1.5, min = 0.0, max = 500.0, doc = "Distance from listener in meters."),
    azimuth(Control, default = 0.0, doc = "Head-relative azimuth in radians (-PI..PI, +PI/2 = left)."),
    elevation(Control, default = 0.0, doc = "Head-relative elevation in radians (-PI/2..PI/2, +PI/2 = up)."),
    occlusion(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Wall/obstacle occlusion amount (0..1)."),
    cabin_seal(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Vehicle cabin interior seal (0..1)."),
    temperature_c(Control, default = 20.0, min = -40.0, max = 60.0, doc = "Ambient temperature in Celsius."),
    humidity_pct(Control, default = 50.0, min = 1.0, max = 100.0, doc = "Ambient relative humidity percentage.")
)]
#[outputs(out(Audio, required, doc = "Binaural stereo output."))]
pub struct Spatial3dNode {
    pub distance: f32,
    pub azimuth: f32,
    pub elevation: f32,
    pub occlusion: f32,
    pub cabin_seal: f32,
    pub temperature_c: f32,
    pub humidity_pct: f32,
    processor: alloc::boxed::Box<Spatial3dProcessor>,
    configured_sr: f32,
}

impl Default for Spatial3dNode {
    fn default() -> Self {
        Self {
            distance: 1.5,
            azimuth: 0.0,
            elevation: 0.0,
            occlusion: 0.0,
            cabin_seal: 0.0,
            temperature_c: 20.0,
            humidity_pct: 50.0,
            processor: alloc::boxed::Box::new(Spatial3dProcessor::new(DEFAULT_SAMPLE_RATE_HZ)),
            configured_sr: DEFAULT_SAMPLE_RATE_HZ,
        }
    }
}

impl Spatial3dNode {
    /// Pre-configures internal delay/filter sample rate without reallocating the delay ring.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = (sample_rate as f32).max(8_000.0);
        if (sr - self.configured_sr).abs() > 1.0 {
            self.processor.set_sample_rate(sr);
            self.configured_sr = sr;
        }
    }

    /// Resets internal propagation delay and filter histories with zero allocations.
    pub fn reset_impl(&mut self) {
        self.processor.reset();
    }

    pub(crate) fn process(
        &mut self,
        inputs: Spatial3dNodeInputs,
        outputs: &mut Spatial3dNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let sr = (context.sample_rate as f32).max(8_000.0);
        if (sr - self.configured_sr).abs() > 1.0 {
            self.processor.set_sample_rate(sr);
            self.configured_sr = sr;
        }
        let temp = inputs.temperature_c.base().clamp(-40.0, 60.0);
        let hum = inputs.humidity_pct.base().clamp(1.0, 100.0);
        self.temperature_c = temp;
        self.humidity_pct = hum;
        self.processor.set_atmosphere(AtmosphereConditions {
            temperature_c: temp,
            relative_humidity_pct: hum,
            pressure_kpa: ISO9613_REF_PRESSURE_KPA,
        });

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let out_raw = out_buf.as_raw_mut();

        if let Some(mut in_buf) = inputs.r#in {
            in_buf.bake_gain();
            let in_ch = in_buf.channels().max(1);
            let inv_ch = 1.0_f32 / (in_ch as f32);
            let in_raw = in_buf.as_raw();
            for i in 0..frames {
                let mut mono = 0.0_f32;
                let base = i * in_ch;
                for c in 0..in_ch {
                    if let Some(&s) = in_raw.get(base + c) {
                        mono += s;
                    }
                }
                mono *= inv_ch;
                let pose = SpatialVoicePose {
                    distance_m: inputs.distance.at(i),
                    azimuth_rad: inputs.azimuth.at(i),
                    elevation_rad: inputs.elevation.at(i),
                    occlusion: inputs.occlusion.at(i),
                    cabin_seal: inputs.cabin_seal.at(i),
                };
                let (l, r) = self.processor.process_sample(mono, pose);
                out_raw[i * 2] = l;
                out_raw[i * 2 + 1] = r;
            }
            pool.return_audio_buffer(in_buf);
        }

        let last = frames.saturating_sub(1);
        self.distance = inputs.distance.at(last);
        self.azimuth = inputs.azimuth.at(last);
        self.elevation = inputs.elevation.at(last);
        self.occlusion = inputs.occlusion.at(last);
        self.cabin_seal = inputs.cabin_seal.at(last);
        outputs.set_out(out_buf, pool);
    }
}

/// Serializable snapshot for [`Spatial3dNode`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[serde(default)]
pub struct Spatial3dState {
    pub distance: f32,
    pub azimuth: f32,
    pub elevation: f32,
    pub occlusion: f32,
    pub cabin_seal: f32,
    pub temperature_c: f32,
    pub humidity_pct: f32,
}

impl Default for Spatial3dState {
    fn default() -> Self {
        Self {
            distance: 1.5,
            azimuth: 0.0,
            elevation: 0.0,
            occlusion: 0.0,
            cabin_seal: 0.0,
            temperature_c: 20.0,
            humidity_pct: 50.0,
        }
    }
}

crate::impl_node_state!(Spatial3dState, "Spatial3d", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "distance" => Some(0),
            "azimuth" => Some(1),
            "elevation" => Some(2),
            "occlusion" => Some(3),
            "cabin_seal" => Some(4),
            "temperature_c" => Some(5),
            "humidity_pct" => Some(6),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.distance = value,
            1 => self.azimuth = value,
            2 => self.elevation = value,
            3 => self.occlusion = value,
            4 => self.cabin_seal = value,
            5 => self.temperature_c = value,
            6 => self.humidity_pct = value,
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.distance),
            1 => Some(self.azimuth),
            2 => Some(self.elevation),
            3 => Some(self.occlusion),
            4 => Some(self.cabin_seal),
            5 => Some(self.temperature_c),
            6 => Some(self.humidity_pct),
            _ => None,
        }
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "distance" => self.distance = v,
                "azimuth" => self.azimuth = v,
                "elevation" => self.elevation = v,
                "occlusion" => self.occlusion = v,
                "cabin_seal" => self.cabin_seal = v,
                "temperature_c" => self.temperature_c = v,
                "humidity_pct" => self.humidity_pct = v,
                _ => {}
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "distance" => Some(DataValue::Control(self.distance)),
            "azimuth" => Some(DataValue::Control(self.azimuth)),
            "elevation" => Some(DataValue::Control(self.elevation)),
            "occlusion" => Some(DataValue::Control(self.occlusion)),
            "cabin_seal" => Some(DataValue::Control(self.cabin_seal)),
            "temperature_c" => Some(DataValue::Control(self.temperature_c)),
            "humidity_pct" => Some(DataValue::Control(self.humidity_pct)),
            _ => None,
        }
    }
});
