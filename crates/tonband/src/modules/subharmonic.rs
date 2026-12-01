use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    fast_math::{FastMathExt, fast_sin_norm},
    graph::{GraphParameterSmoother, ProcessContext},
};

/// Subharmonic Waveform Types.
pub const SUB_WAVE_SAW: usize = 0;
pub const SUB_WAVE_SQUARE: usize = 1;
pub const SUB_WAVE_SINE: usize = 2;
pub const SUB_WAVE_TRIANGLE: usize = 3;

/// Evaluates a band-limited subharmonic waveform from normalized phase `phase` in `[0.0, 1.0)`
/// and normalized phase increment `dt` (`freq / sample_rate`) using `PolyBLEP` and `PolyBLAMP`.
#[inline]
#[must_use]
pub fn evaluate_sub_waveform_blep(phase: f32, dt: f32, wave_type: usize, pulse_width: f32) -> f32 {
    use crate::dsp::{
        blep::{
            BLEP_HALF_SUPPORT, BLEP_MAX_PHASE_INC, BLEP_NYQUIST_PHASE_INC, bipolar_blep,
            two_point_bipolar_blep,
        },
        oscillator::LiteOscillator,
    };
    const MIN_DT: f32 = 1e-6;
    const MIN_PW: f32 = 0.01;
    const MAX_PW: f32 = 0.99;
    const TRIANGLE_SLOPE_JUMP: f32 = 8.0;

    if !phase.is_finite() || !dt.is_finite() || dt >= BLEP_NYQUIST_PHASE_INC {
        return 0.0;
    }
    let p = phase - phase.fast_floor();
    let dt_safe = dt.max(MIN_DT);
    match wave_type {
        SUB_WAVE_SQUARE => {
            let pw = if pulse_width.is_finite() {
                pulse_width.clamp(MIN_PW, MAX_PW)
            } else {
                0.5
            };
            let mut v = if p < pw { 2.0 * (1.0 - pw) } else { -2.0 * pw };
            let min_edge_dist = pw.min(1.0 - pw);
            let shifted = p + 1.0 - pw;
            let shifted_norm = if shifted >= 1.0 {
                shifted - 1.0
            } else {
                shifted
            };
            if dt_safe <= BLEP_MAX_PHASE_INC && dt_safe * BLEP_HALF_SUPPORT <= min_edge_dist * 0.5 {
                v += LiteOscillator::poly_blep(p, dt_safe);
                v -= LiteOscillator::poly_blep(shifted_norm, dt_safe);
            } else {
                let dt_2pt = dt_safe.min(min_edge_dist).max(MIN_DT);
                v += two_point_bipolar_blep(p, dt_2pt);
                v -= two_point_bipolar_blep(shifted_norm, dt_2pt);
            }
            v
        }
        SUB_WAVE_SINE => fast_sin_norm(p),
        SUB_WAVE_TRIANGLE => {
            let tri = (p * 2.0 - 1.0).abs();
            let mut v = 2.0 * tri - 1.0;
            let dt_tri = dt_safe.min(0.49);
            let t_05 = p - 0.5;
            v += TRIANGLE_SLOPE_JUMP * dt_tri * LiteOscillator::poly_blamp(t_05, dt_tri);
            let t_00 = if p > 0.5 { p - 1.0 } else { p };
            v -= TRIANGLE_SLOPE_JUMP * dt_tri * LiteOscillator::poly_blamp(t_00, dt_tri);
            v
        }
        _ => {
            // Band-limited Sawtooth via septic PolyBLEP (with 2-point fallback for 0.125 < dt < 0.5)
            let mut v = 2.0 * p - 1.0;
            v -= bipolar_blep(p, dt_safe);
            v
        }
    }
}

/// Evaluates a waveform from normalized phase `p` in `[0.0, 1.0)`.
#[inline]
#[must_use]
pub fn evaluate_sub_waveform(phase: f32, wave_type: usize, pulse_width: f32) -> f32 {
    const DEFAULT_REF_DT: f32 = 0.005;
    evaluate_sub_waveform_blep(phase, DEFAULT_REF_DT, wave_type, pulse_width)
}

/// Subharmonic Integer Frequency Divider Oscillator Node.
#[derive(Debug)]
#[audio_node]
#[node(name = "Subharmonic", doc = "docs/modules/subharmonic.md", source)]
#[inputs(
    freq1(
        Audio,
        Control,
        default = 220.0,
        min = 10.0,
        max = 20000.0,
        unit = "Hz",
        doc = "Master Oscillator 1 Frequency (Hz)"
    ),
    freq2(
        Audio,
        Control,
        default = 220.0,
        min = 10.0,
        max = 20000.0,
        unit = "Hz",
        doc = "Master Oscillator 2 Frequency (Hz)"
    ),
    wave1(
        Control,
        default = 0.0,
        min = 0.0,
        max = 3.0,
        doc = "Osc 1 Waveform (0=Saw, 1=Square, 2=Sine, 3=Triangle)"
    ),
    wave2(
        Control,
        default = 0.0,
        min = 0.0,
        max = 3.0,
        doc = "Osc 2 Waveform (0=Saw, 1=Square, 2=Sine, 3=Triangle)"
    ),
    div1_1(
        Audio,
        Control,
        default = 2.0,
        min = 1.0,
        max = 16.0,
        doc = "Sub 1.1 Integer Division Ratio (1..16)"
    ),
    div1_2(
        Audio,
        Control,
        default = 3.0,
        min = 1.0,
        max = 16.0,
        doc = "Sub 1.2 Integer Division Ratio (1..16)"
    ),
    div2_1(
        Audio,
        Control,
        default = 4.0,
        min = 1.0,
        max = 16.0,
        doc = "Sub 2.1 Integer Division Ratio (1..16)"
    ),
    div2_2(
        Audio,
        Control,
        default = 5.0,
        min = 1.0,
        max = 16.0,
        doc = "Sub 2.2 Integer Division Ratio (1..16)"
    ),
    mix_osc1(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Osc 1 Mix Level"
    ),
    mix_osc2(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Osc 2 Mix Level"
    ),
    mix_sub1_1(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Sub 1.1 Mix Level"
    ),
    mix_sub1_2(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Sub 1.2 Mix Level"
    ),
    mix_sub2_1(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Sub 2.1 Mix Level"
    ),
    mix_sub2_2(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Sub 2.2 Mix Level"
    ),
    pulse_width(
        Audio,
        Control,
        default = 0.5,
        min = 0.01,
        max = 0.99,
        doc = "Pulse Width for Square Mode (0.01..0.99)"
    )
)]
#[outputs(out(Audio, required, doc = "Subharmonic Master Output"))]
pub struct SubharmonicNode {
    pub freq1_smoother: GraphParameterSmoother,
    pub freq2_smoother: GraphParameterSmoother,
    pub pw_smoother: GraphParameterSmoother,
    pub phase1: f32,
    pub phase2: f32,
    pub count1_1: u32,
    pub count1_2: u32,
    pub count2_1: u32,
    pub count2_2: u32,
    pub sample_rate: f32,
    pub smoother_initialized: bool,
}

impl Default for SubharmonicNode {
    fn default() -> Self {
        Self {
            freq1: 220.0,
            freq2: 220.0,
            wave1: 0.0,
            wave2: 0.0,
            div1_1: 2.0,
            div1_2: 3.0,
            div2_1: 4.0,
            div2_2: 5.0,
            mix_osc1: 0.5,
            mix_osc2: 0.5,
            mix_sub1_1: 0.5,
            mix_sub1_2: 0.5,
            mix_sub2_1: 0.5,
            mix_sub2_2: 0.5,
            pulse_width: 0.5,
            freq1_smoother: GraphParameterSmoother::new(220.0),
            freq2_smoother: GraphParameterSmoother::new(220.0),
            pw_smoother: GraphParameterSmoother::new(0.5),
            phase1: 0.0,
            phase2: 0.0,
            count1_1: 0,
            count1_2: 0,
            count2_1: 0,
            count2_2: 0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            smoother_initialized: false,
        }
    }
}

#[derive(Clone, Copy)]
struct SubBranchSpec {
    dt: f32,
    divs: (u32, u32),
    mixes: (f32, f32, f32),
    offsets: (f32, f32, f32),
    wave_sel: usize,
    pw: f32,
}

impl SubharmonicNode {
    pub const fn reset_impl(&mut self) {
        self.phase1 = 0.0;
        self.phase2 = 0.0;
        self.count1_1 = 0;
        self.count1_2 = 0;
        self.count2_1 = 0;
        self.count2_2 = 0;
        self.freq1_smoother.reset(self.freq1);
        self.freq2_smoother.reset(self.freq2);
        self.pw_smoother.reset(self.pulse_width);
        self.smoother_initialized = false;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.freq1_smoother.set_sample_rate(self.sample_rate);
        self.freq2_smoother.set_sample_rate(self.sample_rate);
        self.pw_smoother.set_sample_rate(self.sample_rate);
    }

    #[inline]
    fn eval_and_advance_branch(
        phase: &mut f32,
        count_a: &mut u32,
        count_b: &mut u32,
        spec: SubBranchSpec,
    ) -> f32 {
        const MAX_PHASE_DT: f32 = 0.49;
        const MAX_MIX_MAG: f32 = 4.0;

        if !phase.is_finite() {
            *phase = 0.0;
        } else if !(0.0..1.0).contains(phase) {
            *phase -= libm::floorf(*phase);
            if !(0.0..1.0).contains(phase) {
                *phase = 0.0;
            }
        }
        let dt = if spec.dt.is_finite() {
            spec.dt.clamp(0.0, MAX_PHASE_DT)
        } else {
            0.0
        };
        let (div_a, div_b) = spec.divs;
        let (raw_m_osc, raw_m_sub_a, raw_m_sub_b) = spec.mixes;
        let m_osc = if raw_m_osc.is_finite() {
            raw_m_osc.clamp(-MAX_MIX_MAG, MAX_MIX_MAG)
        } else {
            0.0
        };
        let m_sub_a = if raw_m_sub_a.is_finite() {
            raw_m_sub_a.clamp(-MAX_MIX_MAG, MAX_MIX_MAG)
        } else {
            0.0
        };
        let m_sub_b = if raw_m_sub_b.is_finite() {
            raw_m_sub_b.clamp(-MAX_MIX_MAG, MAX_MIX_MAG)
        } else {
            0.0
        };
        let (off_osc, off_a, off_b) = spec.offsets;
        let inv_div_a = 1.0 / (div_a as f32);
        let inv_div_b = 1.0 / (div_b as f32);

        let sub_a_phase = ((*count_a % div_a) as f32 + *phase) * inv_div_a;
        let sub_b_phase = ((*count_b % div_b) as f32 + *phase) * inv_div_b;

        let s_osc = evaluate_sub_waveform_blep(*phase + off_osc, dt, spec.wave_sel, spec.pw);
        let s_sub_a =
            evaluate_sub_waveform_blep(sub_a_phase + off_a, dt * inv_div_a, spec.wave_sel, spec.pw);
        let s_sub_b =
            evaluate_sub_waveform_blep(sub_b_phase + off_b, dt * inv_div_b, spec.wave_sel, spec.pw);

        *phase += dt;
        if *phase >= 1.0 {
            let wraps = phase.fast_floor() as u32;
            *phase -= wraps as f32;
            *count_a = count_a.wrapping_add(wraps) % div_a;
            *count_b = count_b.wrapping_add(wraps) % div_b;
        }
        let out = s_osc * m_osc + s_sub_a * m_sub_a + s_sub_b * m_sub_b;
        if out.is_finite() { out } else { 0.0 }
    }

    #[inline]
    #[must_use]
    const fn clamp_finite(val: f32, min: f32, max: f32, fallback: f32) -> f32 {
        if val.is_finite() {
            val.clamp(min, max)
        } else {
            fallback
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: SubharmonicNodeInputs,
        outputs: &mut SubharmonicNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const MIN_SAMPLE_RATE_HZ: f32 = 1_000.0;
        const NYQUIST_FREQ_RATIO: f32 = 0.49;
        const MIN_PW: f32 = 0.01;
        const MAX_PW: f32 = 0.99;
        const DEFAULT_PW: f32 = 0.5;
        const MIN_DIV: u32 = 1;
        const MAX_DIV: u32 = 16;
        const BRANCH_HEADROOM: f32 = 0.75;
        const BRANCH1_OFFSETS: (f32, f32, f32) = (0.0, 0.17, 0.37);
        const BRANCH2_OFFSETS: (f32, f32, f32) = (0.25, 0.53, 0.71);

        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels.max(1);
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        if ctx_sr > 0.0 && (self.sample_rate - ctx_sr).abs() > 0.1 {
            self.sample_rate = ctx_sr;
            self.freq1_smoother.set_sample_rate(self.sample_rate);
            self.freq2_smoother.set_sample_rate(self.sample_rate);
            self.pw_smoother.set_sample_rate(self.sample_rate);
        }
        let eff_sr = self.sample_rate.max(MIN_SAMPLE_RATE_HZ);
        let max_freq = eff_sr * NYQUIST_FREQ_RATIO;
        let inv_sr = 1.0 / eff_sr;

        let target_f1 = Self::clamp_finite(inputs.freq1.base(), 0.0, max_freq, 0.0);
        let target_f2 = Self::clamp_finite(inputs.freq2.base(), 0.0, max_freq, 0.0);
        let target_pw = Self::clamp_finite(inputs.pulse_width.base(), MIN_PW, MAX_PW, DEFAULT_PW);

        if !self.smoother_initialized {
            self.freq1_smoother.reset(target_f1);
            self.freq2_smoother.reset(target_f2);
            self.pw_smoother.reset(target_pw);
            self.smoother_initialized = true;
        }
        self.freq1_smoother.set_target(target_f1);
        self.freq2_smoother.set_target(target_f2);
        self.pw_smoother.set_target(target_pw);

        let wave1_sel = inputs.wave1.base().fast_round() as usize;
        let wave2_sel = inputs.wave2.base().fast_round() as usize;
        let freq1_has_mod = !inputs.freq1.is_constant();
        let freq2_has_mod = !inputs.freq2.is_constant();
        let pw_has_mod = !inputs.pulse_width.is_constant();

        let mut out_buffer = pool.get_audio_buffer(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        for i in 0..frames {
            let base_f1 = self.freq1_smoother.next_value();
            let raw_f1 = if freq1_has_mod {
                inputs.freq1.at(i)
            } else {
                base_f1
            };
            let f1 = Self::clamp_finite(raw_f1, 0.0, max_freq, 0.0);
            let base_f2 = self.freq2_smoother.next_value();
            let raw_f2 = if freq2_has_mod {
                inputs.freq2.at(i)
            } else {
                base_f2
            };
            let f2 = Self::clamp_finite(raw_f2, 0.0, max_freq, 0.0);
            let base_pw = self.pw_smoother.next_value();
            let raw_pw = if pw_has_mod {
                inputs.pulse_width.at(i)
            } else {
                base_pw
            };
            let pw = Self::clamp_finite(raw_pw, MIN_PW, MAX_PW, DEFAULT_PW);

            let d1 = (
                (inputs.div1_1.at(i).fast_round() as u32).clamp(MIN_DIV, MAX_DIV),
                (inputs.div1_2.at(i).fast_round() as u32).clamp(MIN_DIV, MAX_DIV),
            );
            let d2 = (
                (inputs.div2_1.at(i).fast_round() as u32).clamp(MIN_DIV, MAX_DIV),
                (inputs.div2_2.at(i).fast_round() as u32).clamp(MIN_DIV, MAX_DIV),
            );
            let m1 = (
                inputs.mix_osc1.at(i),
                inputs.mix_sub1_1.at(i),
                inputs.mix_sub1_2.at(i),
            );
            let m2 = (
                inputs.mix_osc2.at(i),
                inputs.mix_sub2_1.at(i),
                inputs.mix_sub2_2.at(i),
            );

            let branch1 = Self::eval_and_advance_branch(
                &mut self.phase1,
                &mut self.count1_1,
                &mut self.count1_2,
                SubBranchSpec {
                    dt: f1 * inv_sr,
                    divs: d1,
                    mixes: m1,
                    offsets: BRANCH1_OFFSETS,
                    wave_sel: wave1_sel,
                    pw,
                },
            );
            let branch2 = Self::eval_and_advance_branch(
                &mut self.phase2,
                &mut self.count2_1,
                &mut self.count2_2,
                SubBranchSpec {
                    dt: f2 * inv_sr,
                    divs: d2,
                    mixes: m2,
                    offsets: BRANCH2_OFFSETS,
                    wave_sel: wave2_sel,
                    pw,
                },
            );
            let raw_sum =
                crate::fast_math::fast_tanh(f32::midpoint(branch1, branch2) * BRANCH_HEADROOM);
            let sum = if raw_sum.is_finite() { raw_sum } else { 0.0 };
            for ch in 0..channels {
                raw_out[i * channels + ch] = sum;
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
    fn test_subharmonic_exact_undertone_frequencies() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = SubharmonicNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0;
        let context = ProcessContext {
            sample_rate: sr,
            channels: 1,
            ..Default::default()
        };

        // Master 1 at 440 Hz, Sine wave (SUB_WAVE_SINE = 2)
        // Sub 1.1 with ratio 2 (220 Hz), Sub 1.2 with ratio 4 (110 Hz)
        // Only listen to Sub 1.1 and Sub 1.2
        let inputs = DataBatch::new(vec![
            DataValue::Control(440.0),                // freq1
            DataValue::Control(440.0),                // freq2
            DataValue::Control(SUB_WAVE_SINE as f32), // wave1
            DataValue::Control(SUB_WAVE_SINE as f32), // wave2
            DataValue::Control(2.0),                  // div1_1 -> 220 Hz
            DataValue::Control(4.0),                  // div1_2 -> 110 Hz
            DataValue::Control(1.0),                  // div2_1
            DataValue::Control(1.0),                  // div2_2
            DataValue::Control(0.0),                  // mix_osc1
            DataValue::Control(0.0),                  // mix_osc2
            DataValue::Control(1.0),                  // mix_sub1_1
            DataValue::Control(1.0),                  // mix_sub1_2
            DataValue::Control(0.0),                  // mix_sub2_1
            DataValue::Control(0.0),                  // mix_sub2_2
        ]);

        let frames = 1024;
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let DataValue::Audio(buf) = &outputs[0] else {
            panic!("Expected audio output");
        };

        let raw = buf.as_raw();
        assert_eq!(raw.len(), frames);

        // Verify continuity and bounded audio signal
        let mut max_delta = 0.0f32;
        for w in raw.windows(2) {
            let delta = (w[1] - w[0]).abs();
            if delta > max_delta {
                max_delta = delta;
            }
        }
        assert!(
            max_delta < 0.20,
            "Sine subharmonic should be smooth, max delta = {max_delta}"
        );

        let rms: f32 = (raw.iter().map(|s| s * s).sum::<f32>() / raw.len() as f32).sqrt();
        assert!(
            rms > 0.1,
            "Subharmonics should generate audible signal, rms = {rms}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_subharmonic_survives_nan_and_inf_frequencies() {
        let mut node = SubharmonicNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(48_000.0, 2, 0);
        let warm = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
        pool.return_data_batch(warm);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0e16] {
            node.set_parameter("freq1", DataValue::Control(bad));
            node.set_parameter("freq2", DataValue::Control(bad));
            let mut out = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
            if let Some(buf) = out.take_audio(0, &mut pool) {
                assert!(buf.as_raw().iter().all(|s| s.is_finite()));
                pool.return_audio_buffer(buf);
            }
            pool.return_data_batch(out);
        }
    }
}
