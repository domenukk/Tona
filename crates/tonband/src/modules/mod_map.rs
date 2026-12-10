//! Modulation mapper converting bipolar modulation into absolute parameter values.
//!
//! Converts a raw bipolar modulation signal (an LFO at `±depth`, an
//! attenuverted envelope, …) into an absolute parameter value centred on the parameter's
//! user-set base value.
//!
//! Most engine parameter ports treat a connected audio buffer as the *absolute* parameter
//! value. Wiring an LFO (`±1`) straight into such a port (e.g. `Bitcrusher.bits`) would replace
//! the parameter with the raw LFO signal. The script bridge inserts a `ModMap` in front of those
//! ports so that `lfo -> node.param` modulates the parameter *around* its set value.

use audio_engine_macros::audio_node;

use crate::{
    fast_math::ext::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, GraphParameterSmoother, ProcessContext},
};

/// Parameter name of the centre (unmodulated base) value.
pub const PARAM_CENTER: &str = "center";
/// Parameter name of the modulation scale (value units, or octaves for [`ModMapCurve::Octaves`]).
pub const PARAM_SCALE: &str = "scale";
/// Parameter name of the lower output clamp.
pub const PARAM_LOWER: &str = "lower";
/// Parameter name of the upper output clamp.
pub const PARAM_UPPER: &str = "upper";
/// Parameter name of the mapping curve selector (see [`ModMapCurve`]).
pub const PARAM_CURVE: &str = "curve";

/// Mono modulation signal channel count used when no modulation source is connected.
const MOD_SIGNAL_CHANNELS: usize = 1;
/// Minimum sample rate floor in Hz used when retuning parameter smoothers.
const MIN_SMOOTHER_SAMPLE_RATE_HZ: f32 = 1.0;

/// Mapping curve applied by [`ModMapNode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModMapCurve {
    /// `out = center + scale * in`.
    #[default]
    Linear,
    /// `out = center * 2^(scale * in)` — `scale` is octaves per unit of modulation.
    Octaves,
    /// `out = center * max(1 + scale * in, 0)` — multiplicative amplitude modulation around `center`.
    Amplitude,
}

impl ModMapCurve {
    /// Numeric parameter encoding of the curve.
    #[must_use]
    pub const fn to_f32(self) -> f32 {
        match self {
            Self::Linear => 0.0,
            Self::Octaves => 1.0,
            Self::Amplitude => 2.0,
        }
    }

    /// Decodes the numeric parameter encoding (`>= 1.5` selects [`Self::Amplitude`], `>= 0.5` selects [`Self::Octaves`]).
    #[must_use]
    pub fn from_f32(value: f32) -> Self {
        const AMPLITUDE_THRESHOLD: f32 = 1.5;
        const OCTAVES_THRESHOLD: f32 = 0.5;
        if value >= AMPLITUDE_THRESHOLD {
            Self::Amplitude
        } else if value >= OCTAVES_THRESHOLD {
            Self::Octaves
        } else {
            Self::Linear
        }
    }

    /// Maps one modulation sample onto the parameter axis (before clamping).
    #[inline]
    #[must_use]
    pub fn apply(self, center: f32, scale: f32, modulation: f32) -> f32 {
        const UNIT_FACTOR: f32 = 1.0;
        const MIN_AMPLITUDE_FACTOR: f32 = 0.0;
        if !modulation.is_finite() {
            return f32::NAN;
        }
        match self {
            Self::Linear => scale.fast_mul_add(modulation, center),
            Self::Octaves => center * (scale * modulation).fast_exp2(),
            Self::Amplitude => {
                center
                    * scale
                        .fast_mul_add(modulation, UNIT_FACTOR)
                        .max(MIN_AMPLITUDE_FACTOR)
            }
        }
    }
}

/// Maps a raw modulation signal onto a parameter range around a centre value.
#[audio_node]
#[node(name = "Mod Map", doc = "docs/modules/mod_map.md")]
#[inputs(
    input(Audio, required, doc = "Raw bipolar modulation signal"),
    center(
        Control,
        min = -1000000.0,
        max = 1000000.0,
        default = 0.0,
        doc = "Unmodulated base value"
    ),
    scale(
        Control,
        min = -1000000.0,
        max = 1000000.0,
        default = 1.0,
        doc = "Modulation scale (value units, or octaves for the octave curve)"
    ),
    lower(
        Control,
        min = -1000000.0,
        max = 1000000.0,
        default = 0.0,
        doc = "Lower output clamp"
    ),
    upper(
        Control,
        min = -1000000.0,
        max = 1000000.0,
        default = 1.0,
        doc = "Upper output clamp"
    ),
    curve(
        Control,
        min = 0.0,
        max = 2.0,
        default = 0.0,
        doc = "Mapping curve (0 = linear, 1 = octaves, 2 = amplitude)"
    )
)]
#[outputs(out(Audio, required, doc = "Mapped absolute parameter value"))]
#[derive(Debug, Clone)]
pub struct ModMapNode {
    center_smoother: GraphParameterSmoother,
    scale_smoother: GraphParameterSmoother,
    smoothers_initialized: bool,
}

impl Default for ModMapNode {
    fn default() -> Self {
        Self {
            center: 0.0,
            scale: 1.0,
            lower: 0.0,
            upper: 1.0,
            curve: ModMapCurve::Linear.to_f32(),
            center_smoother: GraphParameterSmoother::new(0.0),
            scale_smoother: GraphParameterSmoother::new(1.0),
            smoothers_initialized: false,
        }
    }
}

impl ModMapNode {
    /// Resets smoother initialization so the next processed block snaps cleanly to initial values.
    pub const fn reset_impl(&mut self) {
        self.smoothers_initialized = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: ModMapNodeInputs,
        outputs: &mut ModMapNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const DEFAULT_CENTER: f32 = 0.0;
        const DEFAULT_SCALE: f32 = 1.0;
        const DEFAULT_LOWER: f32 = 0.0;
        const DEFAULT_UPPER: f32 = 1.0;
        const MIN_CURVE_INDEX: f32 = 0.0;
        const MAX_CURVE_INDEX: f32 = 2.0;
        const MAX_ABS_BOUND: f32 = 1_000_000.0;

        let raw_center = inputs.center.base();
        let raw_scale = inputs.scale.base();
        let raw_lower = inputs.lower.base();
        let raw_upper = inputs.upper.base();
        let raw_curve = inputs.curve.base();

        self.center = if raw_center.is_finite() {
            raw_center.clamp(-MAX_ABS_BOUND, MAX_ABS_BOUND)
        } else {
            DEFAULT_CENTER
        };
        self.scale = if raw_scale.is_finite() {
            raw_scale.clamp(-MAX_ABS_BOUND, MAX_ABS_BOUND)
        } else {
            DEFAULT_SCALE
        };
        self.lower = if raw_lower.is_finite() {
            raw_lower.clamp(-MAX_ABS_BOUND, MAX_ABS_BOUND)
        } else {
            DEFAULT_LOWER
        };
        self.upper = if raw_upper.is_finite() {
            raw_upper.clamp(-MAX_ABS_BOUND, MAX_ABS_BOUND)
        } else {
            DEFAULT_UPPER
        };
        self.curve = if raw_curve.is_finite() {
            raw_curve.clamp(MIN_CURVE_INDEX, MAX_CURVE_INDEX)
        } else {
            ModMapCurve::Linear.to_f32()
        };

        let sr =
            crate::fast_math::sample_rate_f32(context.sample_rate).max(MIN_SMOOTHER_SAMPLE_RATE_HZ);
        self.center_smoother.set_sample_rate(sr);
        self.scale_smoother.set_sample_rate(sr);
        if self.smoothers_initialized {
            self.center_smoother.set_target(self.center);
            self.scale_smoother.set_target(self.scale);
        } else {
            self.center_smoother.reset(self.center);
            self.scale_smoother.reset(self.scale);
            self.smoothers_initialized = true;
        }

        let mut signal = inputs
            .input
            .unwrap_or_zeroed(frames, MOD_SIGNAL_CHANNELS, pool);
        let curve = ModMapCurve::from_f32(self.curve);
        let (lower, upper) = if self.lower <= self.upper {
            (self.lower, self.upper)
        } else {
            (self.upper, self.lower)
        };
        if self.center_smoother.is_settled() && self.scale_smoother.is_settled() {
            for sample in signal.as_raw_mut() {
                let mapped = curve.apply(self.center, self.scale, *sample);
                *sample = if mapped.is_finite() {
                    mapped.clamp(lower, upper)
                } else {
                    self.center.clamp(lower, upper)
                };
            }
        } else {
            let channels = signal.channels.max(1);
            let raw = signal.as_raw_mut();
            let frame_count = raw.len() / channels;
            for f in 0..frame_count {
                let cur_center = self.center_smoother.next_value();
                let cur_scale = self.scale_smoother.next_value();
                let base = f * channels;
                for ch in 0..channels {
                    let s = &mut raw[base + ch];
                    let mapped = curve.apply(cur_center, cur_scale, *s);
                    *s = if mapped.is_finite() {
                        mapped.clamp(lower, upper)
                    } else {
                        cur_center.clamp(lower, upper)
                    };
                }
            }
        }
        outputs.set_out(signal, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    const FRAMES: usize = 4;
    const TOLERANCE: f32 = 1e-3;

    fn run(
        signal: [f32; FRAMES],
        center: f32,
        scale: f32,
        bounds: (f32, f32),
        curve: ModMapCurve,
    ) -> Vec<f32> {
        let mut node = ModMapNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48_000.0,
            ..ProcessContext::default()
        };
        let mut in_buf = pool.get_audio_buffer(FRAMES, 1);
        in_buf.as_raw_mut().copy_from_slice(&signal);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(center),
            DataValue::Control(scale),
            DataValue::Control(bounds.0),
            DataValue::Control(bounds.1),
            DataValue::Control(curve.to_f32()),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("ModMap must output an audio buffer");
        };
        out_buf.as_raw().to_vec()
    }

    fn assert_close(actual: &[f32], expected: &[f32]) {
        for (a, e) in actual.iter().zip(expected) {
            assert!(
                (a - e).abs() <= TOLERANCE * e.abs().max(1.0),
                "got {actual:?}, expected {expected:?}"
            );
        }
    }

    #[test]
    fn linear_curve_modulates_around_center() {
        let out = run(
            [0.0, 1.0, -1.0, 0.5],
            8.0,
            4.0,
            (1.0, 24.0),
            ModMapCurve::Linear,
        );
        assert_close(&out, &[8.0, 12.0, 4.0, 10.0]);
    }

    #[test]
    fn output_is_clamped_to_bounds() {
        let out = run(
            [1.0, -1.0, 0.0, 0.0],
            8.0,
            20.0,
            (1.0, 24.0),
            ModMapCurve::Linear,
        );
        assert_close(&out, &[24.0, 1.0, 8.0, 8.0]);
    }

    #[test]
    fn octave_curve_scales_exponentially() {
        let out = run(
            [0.0, 1.0, -1.0, 0.5],
            440.0,
            1.0,
            (20.0, 2000.0),
            ModMapCurve::Octaves,
        );
        let half_octave_up = 440.0 * core::f32::consts::SQRT_2;
        assert_close(&out, &[440.0, 880.0, 220.0, half_octave_up]);
    }

    #[test]
    fn amplitude_curve_scales_multiplicatively_and_mutes_at_zero_center() {
        let active = run(
            [0.0, 1.0, -1.0, -2.0],
            0.5,
            0.5,
            (0.0, 4.0),
            ModMapCurve::Amplitude,
        );
        assert_close(&active, &[0.5, 0.75, 0.25, 0.0]);

        let muted = run(
            [0.0, 1.0, -1.0, 0.5],
            0.0,
            0.5,
            (0.0, 4.0),
            ModMapCurve::Amplitude,
        );
        assert_close(&muted, &[0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn non_finite_modulation_falls_back_to_center() {
        for curve in [
            ModMapCurve::Linear,
            ModMapCurve::Octaves,
            ModMapCurve::Amplitude,
        ] {
            let out = run(
                [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0],
                0.5,
                0.5,
                (0.0, 1.0),
                curve,
            );
            assert_close(&out, &[0.5, 0.5, 0.5, 0.5]);
        }
    }

    #[test]
    fn non_finite_bounds_and_set_parameter_never_panic() {
        let mut node = ModMapNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48_000.0, 1, 0);
        for param in [
            PARAM_LOWER,
            PARAM_UPPER,
            PARAM_CENTER,
            PARAM_SCALE,
            PARAM_CURVE,
        ] {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                node.set_parameter(param, DataValue::Control(bad));
                let mut out = node.process_buffer(DataBatch::default(), FRAMES, &mut pool, &ctx);
                if let Some(buf) = out.take_audio(0, &mut pool) {
                    assert!(buf.as_raw().iter().all(|x| x.is_finite()));
                    pool.return_audio_buffer(buf);
                }
                pool.return_data_batch(out);
            }
        }
    }

    #[test]
    fn curve_encoding_round_trips() {
        for curve in [
            ModMapCurve::Linear,
            ModMapCurve::Octaves,
            ModMapCurve::Amplitude,
        ] {
            assert_eq!(ModMapCurve::from_f32(curve.to_f32()), curve);
        }
    }

    #[test]
    fn center_step_smooths_across_subsequent_blocks_without_jump() {
        const BLOCK_FRAMES: usize = 256;
        let mut node = ModMapNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48_000.0, 1, 0);

        let render_block = |n: &mut ModMapNode, p: &mut AudioBufferPool, center: f32| -> Vec<f32> {
            let mut in_buf = p.get_audio_buffer(BLOCK_FRAMES, 1);
            in_buf.as_raw_mut().fill(0.0);
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(center),
                DataValue::Control(10.0),
                DataValue::Control(20.0),
                DataValue::Control(2000.0),
                DataValue::Control(ModMapCurve::Linear.to_f32()),
            ]);
            let mut out = n.process_buffer(batch, BLOCK_FRAMES, p, &ctx);
            let samples = out
                .take_audio(0, p)
                .map(|b| {
                    let v = b.as_raw().to_vec();
                    p.return_audio_buffer(b);
                    v
                })
                .expect("ModMap audio output");
            p.return_data_batch(out);
            samples
        };

        // Block 0 snaps cleanly to initial center = 100 Hz.
        let b0 = render_block(&mut node, &mut pool, 100.0);
        assert!((b0[0] - 100.0).abs() < 1e-4);
        assert!((b0[BLOCK_FRAMES - 1] - 100.0).abs() < 1e-4);

        // Step center to 400 Hz on block 1: must ramp smoothly without a 300 Hz boundary jump.
        let b1 = render_block(&mut node, &mut pool, 400.0);
        let boundary_jump = (b1[0] - b0[BLOCK_FRAMES - 1]).abs();
        assert!(
            boundary_jump < 4.0,
            "Expected smooth center ramp at block boundary, got jump={boundary_jump}"
        );
        assert!(b1[BLOCK_FRAMES - 1] > 250.0 && b1[BLOCK_FRAMES - 1] < 400.0);

        // After ~35 ms total (7 blocks), converges to within 1 Hz of 400 Hz.
        let mut tail = b1;
        for _ in 0..6 {
            tail = render_block(&mut node, &mut pool, 400.0);
        }
        assert!(
            (tail[BLOCK_FRAMES - 1] - 400.0).abs() < 1.0,
            "Expected convergence to 400 Hz, got {}",
            tail[BLOCK_FRAMES - 1]
        );
    }
}
