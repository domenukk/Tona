use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    fast_math::{fast_cos_norm, fast_exp, fast_sin_norm},
    graph::{GraphParameterSmoother, ProcessContext},
};

/// Casio CZ Waveform Modes.
pub const CZ_WAVE_SAW: usize = 0;
pub const CZ_WAVE_SQUARE: usize = 1;
pub const CZ_WAVE_PULSE: usize = 2;
pub const CZ_WAVE_DOUBLE_SINE: usize = 3;
pub const CZ_WAVE_RESO_SAW: usize = 4;
pub const CZ_WAVE_RESO_TRIANGLE: usize = 5;
pub const CZ_WAVE_RESO_TRAPEZOID: usize = 6;
pub const CZ_WAVE_SAW_PULSE: usize = 7;

/// Minimum clamped phase-distortion inflection point avoiding division by zero at `dcw == 0.0`.
const MIN_DCW: f32 = 0.001;
/// Maximum clamped phase-distortion inflection point avoiding division by zero at `dcw == 1.0`.
const MAX_DCW: f32 = 0.999;
/// Default neutral inflection point (`0.5` = pure cosine).
const NEUTRAL_DCW: f32 = 0.5;
/// Nyquist guard ratio (`f >= 0.49 * sample_rate` is muted).
const PD_NYQUIST_GUARD_RATIO: f32 = 0.49;

/// Fast phase distortion calculation kernel.
#[derive(Debug, Clone, Default)]
pub struct PhaseDistortionKernel {
    pub phase: f32,
}

impl PhaseDistortionKernel {
    #[inline]
    #[must_use]
    fn eval_resonant_carrier(p: f32, d: f32, res_clean: f32, window: f32) -> f32 {
        const RES_SCALE: f32 = 15.0;
        const DCW_RES_SCALE: f32 = 10.0;
        let res_factor = 1.0 + (res_clean * RES_SCALE) + (d * DCW_RES_SCALE);
        let cp = f64::from(p) * f64::from(res_factor);
        let carrier_phase = (cp - libm::floor(cp)) as f32;
        window * fast_sin_norm(carrier_phase)
    }

    /// Computes the distorted phase and evaluates the cosine waveform for a given phase `p` in `[0.0, 1.0)`.
    #[inline]
    #[must_use]
    pub fn evaluate_sample(phase: f32, dcw: f32, waveform: usize, resonance: f32) -> f32 {
        if !phase.is_finite() {
            return 0.0;
        }
        let p64 = f64::from(phase) - libm::floor(f64::from(phase));
        let p = if p64.is_finite() && (0.0..1.0).contains(&p64) {
            p64 as f32
        } else {
            0.0
        };
        let d = if dcw.is_finite() {
            dcw.clamp(MIN_DCW, MAX_DCW)
        } else {
            NEUTRAL_DCW
        };
        let res_clean = if resonance.is_finite() {
            resonance.clamp(0.0, 1.0)
        } else {
            0.0
        };

        match waveform {
            CZ_WAVE_SQUARE => {
                let p_dist = if p < 0.5 {
                    let half_d = d * 0.5;
                    if p < half_d {
                        (p / (2.0 * half_d)) * 0.5
                    } else {
                        f32::midpoint((p - half_d) / (2.0 * (0.5 - half_d)), 0.5)
                    }
                } else {
                    let p2 = p - 0.5;
                    let half_d = d * 0.5;
                    let warped = if p2 < half_d {
                        (p2 / (2.0 * half_d)) * 0.5
                    } else {
                        f32::midpoint((p2 - half_d) / (2.0 * (0.5 - half_d)), 0.5)
                    };
                    warped + 0.5
                };
                -fast_cos_norm(p_dist)
            }
            CZ_WAVE_PULSE => {
                let p_dist = if p < d { p / d } else { 1.0 };
                -fast_cos_norm(p_dist)
            }
            CZ_WAVE_DOUBLE_SINE => {
                let p_dist = if p < d { p / d } else { (p - d) / (1.0 - d) };
                -fast_cos_norm(p_dist)
            }
            CZ_WAVE_RESO_SAW => Self::eval_resonant_carrier(p, d, res_clean, 1.0 - p),
            CZ_WAVE_RESO_TRIANGLE => {
                Self::eval_resonant_carrier(p, d, res_clean, 1.0 - (2.0 * p - 1.0).abs())
            }
            CZ_WAVE_RESO_TRAPEZOID => {
                let window = if p < 0.25 {
                    p * 4.0
                } else if p < 0.75 {
                    1.0
                } else {
                    (1.0 - p) * 4.0
                };
                Self::eval_resonant_carrier(p, d, res_clean, window)
            }
            CZ_WAVE_SAW_PULSE => {
                let p_dist = if p < d * 0.5 {
                    p / d
                } else if p < 0.5 + d * 0.5 {
                    0.5
                } else {
                    0.5 + (p - (0.5 + d * 0.5)) / (1.0 - (0.5 + d * 0.5)) * 0.5
                };
                -fast_cos_norm(p_dist)
            }
            _ => {
                let p_dist = if p < d {
                    p / (2.0 * d)
                } else {
                    (p - d) / (2.0 * (1.0 - d)) + 0.5
                };
                -fast_cos_norm(p_dist)
            }
        }
    }
}

/// Casio CZ Phase Distortion Synthesizer Node.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "PhaseDistortion",
    doc = "docs/modules/phase_distortion.md",
    source
)]
#[inputs(
    freq(
        Audio,
        Control,
        default = 220.0,
        min = 0.0,
        max = 20000.0,
        unit = "Hz",
        doc = "Base frequency (Hz)"
    ),
    dcw(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "DCW Wave Distortion Index (0-1)"
    ),
    waveform(
        Control,
        default = 0.0,
        min = 0.0,
        max = 7.0,
        doc = "CZ Waveform (0=Saw, 1=Square, 2=Pulse, 3=DoubleSine, 4=ResoSaw, 5=ResoTri, 6=ResoTrap, 7=SawPulse)"
    ),
    resonance(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Resonance multiplier for resonant waveforms (0-1)"
    ),
    env_depth(
        Control,
        default = 0.0,
        min = -1.0,
        max = 1.0,
        doc = "Internal decay envelope depth to DCW"
    ),
    env_rate(
        Control,
        default = 1.0,
        min = 0.01,
        max = 50.0,
        doc = "Internal decay envelope rate (Hz)"
    )
)]
#[outputs(out(Audio, required, doc = "Phase Distortion Output"))]
pub struct PhaseDistortionNode {
    pub kernel: PhaseDistortionKernel,
    /// High-precision wrap-safe phase accumulator in `[0.0, 1.0)`.
    pub phase_f64: f64,
    pub freq_smoother: GraphParameterSmoother,
    pub dcw_smoother: GraphParameterSmoother,
    pub res_smoother: GraphParameterSmoother,
    pub env_depth_smoother: GraphParameterSmoother,
    pub env_phase: f32,
    pub sample_rate: f32,
}

impl Default for PhaseDistortionNode {
    fn default() -> Self {
        Self {
            freq: 220.0,
            dcw: 0.5,
            waveform: 0.0,
            resonance: 0.0,
            env_depth: 0.0,
            env_rate: 1.0,
            kernel: PhaseDistortionKernel::default(),
            phase_f64: 0.0,
            freq_smoother: GraphParameterSmoother::new(220.0),
            dcw_smoother: GraphParameterSmoother::new(0.5),
            res_smoother: GraphParameterSmoother::new(0.0),
            env_depth_smoother: GraphParameterSmoother::new(0.0),
            env_phase: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

#[derive(Clone, Copy)]
struct PdStepArgs {
    freq: f32,
    raw_dcw: f32,
    res: f32,
    env_depth: f32,
    env_rate: f32,
    wf_sel: usize,
    inv_sr: f32,
    inv_sr_f64: f64,
}

impl PhaseDistortionNode {
    pub const fn reset_impl(&mut self) {
        self.kernel.phase = 0.0;
        self.phase_f64 = 0.0;
        self.env_phase = 0.0;
        self.freq_smoother.reset(self.freq);
        self.dcw_smoother.reset(self.dcw);
        self.res_smoother.reset(self.resonance);
        self.env_depth_smoother.reset(self.env_depth);
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.freq_smoother.set_sample_rate(self.sample_rate);
        self.dcw_smoother.set_sample_rate(self.sample_rate);
        self.res_smoother.set_sample_rate(self.sample_rate);
        self.env_depth_smoother.set_sample_rate(self.sample_rate);
    }

    #[inline]
    fn step_sample(&mut self, args: PdStepArgs) -> f32 {
        const MAX_ENV_PHASE_SEC: f32 = 10.0;
        const MAX_PHASE_INC: f64 = 0.5;
        let env_decay = if args.env_depth.abs() > 0.0 {
            fast_exp(-self.env_phase * args.env_rate)
        } else {
            0.0
        };
        self.env_phase = (self.env_phase + args.inv_sr).min(MAX_ENV_PHASE_SEC);

        let dcw_sum = if args.raw_dcw.is_finite() {
            args.raw_dcw + env_decay * args.env_depth
        } else {
            NEUTRAL_DCW
        };
        let effective_dcw = dcw_sum.clamp(MIN_DCW, MAX_DCW);

        let phase_inc_f64 = f64::from(args.freq) * args.inv_sr_f64;
        let sample = if phase_inc_f64 >= f64::from(PD_NYQUIST_GUARD_RATIO) {
            0.0
        } else {
            PhaseDistortionKernel::evaluate_sample(
                self.phase_f64 as f32,
                effective_dcw,
                args.wf_sel,
                args.res,
            )
        };

        let next_p = self.phase_f64 + phase_inc_f64.clamp(0.0, MAX_PHASE_INC);
        let wrapped = if next_p >= 1.0 { next_p - 1.0 } else { next_p };
        self.phase_f64 = if wrapped.is_finite() && (0.0..1.0).contains(&wrapped) {
            wrapped
        } else {
            0.0
        };
        self.kernel.phase = self.phase_f64 as f32;
        sample
    }

    pub(crate) fn process(
        &mut self,
        inputs: PhaseDistortionNodeInputs,
        outputs: &mut PhaseDistortionNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const MIN_SAMPLE_RATE_HZ: f32 = 1_000.0;
        const MIN_ENV_RATE: f32 = 0.01;
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels.max(1);
        if context.sample_rate > 0.0 && (self.sample_rate - context.sample_rate as f32).abs() > 0.1
        {
            self.sample_rate = context.sample_rate as f32;
            self.freq_smoother.set_sample_rate(self.sample_rate);
            self.dcw_smoother.set_sample_rate(self.sample_rate);
            self.res_smoother.set_sample_rate(self.sample_rate);
            self.env_depth_smoother.set_sample_rate(self.sample_rate);
        }
        let sr = self.sample_rate.max(MIN_SAMPLE_RATE_HZ);
        let inv_sr = 1.0 / sr;
        let inv_sr_f64 = 1.0 / f64::from(sr);

        let wf_sel = libm::roundf(inputs.waveform.base()) as usize;
        let env_rate = inputs.env_rate.base().max(MIN_ENV_RATE);

        self.freq_smoother.set_target(inputs.freq.base());
        self.dcw_smoother.set_target(inputs.dcw.base());
        self.res_smoother.set_target(inputs.resonance.base());
        self.env_depth_smoother.set_target(inputs.env_depth.base());

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let raw = out_buffer.as_raw_mut();

        let freq_has_mod = !inputs.freq.is_constant();
        let dcw_has_mod = !inputs.dcw.is_constant();
        let res_has_mod = !inputs.resonance.is_constant();

        for i in 0..frames {
            let base_freq = self.freq_smoother.next_value();
            let raw_freq = if freq_has_mod {
                inputs.freq.at(i)
            } else {
                base_freq
            };
            let freq = if raw_freq.is_finite() {
                raw_freq.max(0.0)
            } else {
                0.0
            };

            let base_dcw = self.dcw_smoother.next_value();
            let raw_dcw = if dcw_has_mod {
                inputs.dcw.at(i)
            } else {
                base_dcw
            };

            let base_res = self.res_smoother.next_value();
            let res = if res_has_mod {
                inputs.resonance.at(i)
            } else {
                base_res
            };
            let env_depth = self.env_depth_smoother.next_value();

            let sample = self.step_sample(PdStepArgs {
                freq,
                raw_dcw,
                res,
                env_depth,
                env_rate,
                wf_sel,
                inv_sr,
                inv_sr_f64,
            });
            for ch in 0..channels {
                raw[i * channels + ch] = sample;
            }
        }

        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_phase_distortion_saw_cosine_harmonic_series() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = PhaseDistortionNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        // 220 Hz tone with CZ Saw, dcw = 0.5
        let frames = 1024;
        let inputs = DataBatch::new(vec![
            DataValue::Control(220.0),
            DataValue::Control(0.5),
            DataValue::Control(0.0), // CZ Saw
        ]);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let DataValue::Audio(buf) = &outputs[0] else {
            panic!("Expected audio output");
        };

        let raw = buf.as_raw();
        assert_eq!(raw.len(), frames);

        // Check continuity (max delta between adjacent samples)
        let mut max_delta = 0.0f32;
        for w in raw.windows(2) {
            let delta = (w[1] - w[0]).abs();
            if delta > max_delta {
                max_delta = delta;
            }
        }
        assert!(
            max_delta < 0.15,
            "CZ saw-cosine should be smooth and continuous, max delta = {max_delta}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_phase_distortion_resonant_dcw_sweep_without_filter_lag() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = PhaseDistortionNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        // Sweep DCW index from 0.05 to 0.95 across 5ms (~220 frames)
        let frames = 256;
        let mut dcw_mod = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            let frac = i as f32 / frames as f32;
            dcw_mod.as_raw_mut()[i] = 0.05 + frac * 0.90;
        }

        let inputs = DataBatch::new(vec![
            DataValue::Control(440.0),
            DataValue::Audio(dcw_mod),
            DataValue::Control(CZ_WAVE_RESO_SAW as f32),
            DataValue::Control(0.8), // Resonance
        ]);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let DataValue::Audio(buf) = &outputs[0] else {
            panic!("Expected audio output");
        };

        let raw = buf.as_raw();
        for (i, &s) in raw.iter().enumerate() {
            assert!(
                s.is_finite(),
                "Resonant DCW sweep sample {i} must be finite: {s}"
            );
            assert!(s.abs() <= 1.5, "Resonant output should be bounded, got {s}");
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
