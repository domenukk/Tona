use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferExt, AudioBufferPool, ProcessContext};

/// Maximum number of channels for pre-allocated per-channel filter state.
const MAX_CHANNELS: usize = 16;
/// Number of formant resonators (F1, F2, F3) per voice.
const NUM_FORMANTS: usize = 3;
/// Number of vowels in the morph table (a, e, i, o, u).
const NUM_VOWELS: usize = 5;

/// Average adult-male formant centre frequencies (Hz) for the five cardinal
/// vowels, `[F1, F2, F3]` per row. Values follow the widely used
/// Peterson & Barney vowel measurements.
const VOWEL_FORMANTS: [[f32; NUM_FORMANTS]; NUM_VOWELS] = [
    [730.0, 1090.0, 2440.0], // a
    [530.0, 1840.0, 2480.0], // e
    [270.0, 2290.0, 3010.0], // i
    [570.0, 840.0, 2410.0],  // o
    [300.0, 870.0, 2240.0],  // u
];

/// Relative gains of the three formants (higher formants are quieter), giving a
/// natural spectral tilt to the summed resonators.
const FORMANT_GAINS: [f32; NUM_FORMANTS] = [1.0, 0.65, 0.4];

/// Quality factor of each formant band-pass; ~10 yields vocal-tract-like
/// bandwidths (tens to ~150 Hz) at these centre frequencies.
const FORMANT_Q: f32 = 10.0;

/// Broadband energy makeup gain compensating for the narrow `Q = 10` passbands
/// of the three parallel formant resonators so wet signals match dry loudness.
const FORMANT_MAKEUP_GAIN: f32 = 3.0;

/// Per-vowel loudness balance trims (`[a, e, i, o, u]`) compensating for low-`F1`
/// harmonic energy concentration (`#i` `F1 = 270 Hz` vs `#a` `F1 = 730 Hz`) on pitched synths.
const VOWEL_GAIN_TRIMS: [f32; NUM_VOWELS] = [1.14, 0.96, 0.68, 1.10, 1.00];

/// Smoothing time constant (seconds) for vowel and resonance transitions so rapid
/// LFO resets (e.g. sawtooth 1.0 -> 0.0) and block-boundary parameter changes
/// glide smoothly without producing high-Q resonator clicks.
const FORMANT_SMOOTH_TAU_SEC: f32 = 0.0018;
/// Subnormal integrator state floor flushed to exact zero.
const DENORMAL_STATE_FLOOR: f32 = 1.0e-20;
/// Default formant emphasis (`resonance` wet/dry blend).
const DEFAULT_RESONANCE: f32 = 0.9;
/// Minimum smoothed vowel delta triggering SVF coefficient recomputation.
const VOWEL_RECALC_EPS: f32 = 1.0e-4;

#[inline]
#[must_use]
const fn sanitize_unit(val: f32, fallback: f32) -> f32 {
    if val.is_finite() {
        val.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

#[inline]
#[must_use]
fn eval_unit_param(
    param: &crate::graph::param::Param<'_>,
    base_val: f32,
    is_const: bool,
    is_mod: bool,
    idx: usize,
) -> f32 {
    if is_const {
        base_val
    } else if is_mod {
        sanitize_unit(param.at(idx), base_val)
    } else {
        let delta = param.at(idx);
        if delta.is_finite() {
            (base_val + delta).clamp(0.0, 1.0)
        } else {
            base_val
        }
    }
}

/// Cytomic TPT state-variable bandpass coefficients (0 dB normalized peak at resonance).
#[derive(Debug, Clone, Copy, Default)]
pub struct FormantSvfCoeffs {
    pub a1: f32,
    pub a2: f32,
    pub a3: f32,
    pub k: f32,
}

impl FormantSvfCoeffs {
    #[inline]
    #[must_use]
    pub fn bandpass(sample_rate: f32, freq_hz: f32, q: f32) -> Self {
        let sr = sample_rate.max(1.0);
        let fc = freq_hz.clamp(20.0, sr * 0.49);
        let g = crate::fast_math::trig::fast_tan_for_filter(fc, 1.0 / sr);
        let k = 1.0 / q.max(0.1);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        Self { a1, a2, a3, k }
    }
}

/// Zero-delay feedback TPT SVF state for a single formant resonator.
///
/// Unlike Direct Form II Transposed (`Df2tBiquadState`), the trapezoidal integrator
/// states (`ic1eq`, `ic2eq`) represent physical energy states and remain completely
/// stable and click-free under rapid formant frequency modulation.
#[derive(Debug, Clone, Copy, Default)]
pub struct FormantSvfState {
    pub ic1eq: f32,
    pub ic2eq: f32,
}

impl FormantSvfState {
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ic1eq: 0.0,
            ic2eq: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, raw_x: f32, c: &FormantSvfCoeffs) -> f32 {
        let x = if raw_x.is_finite() { raw_x } else { 0.0 };
        let v3 = x - self.ic2eq;
        let v1 = c.a1 * self.ic1eq + c.a2 * v3;
        let v2 = self.ic2eq + c.a2 * self.ic1eq + c.a3 * v3;
        self.ic1eq = 2.0 * v1 - self.ic1eq;
        self.ic2eq = 2.0 * v2 - self.ic2eq;
        if !self.ic1eq.is_finite() || !self.ic2eq.is_finite() {
            self.ic1eq = 0.0;
            self.ic2eq = 0.0;
            return 0.0;
        }
        if self.ic1eq.abs() < DENORMAL_STATE_FLOOR {
            self.ic1eq = 0.0;
        }
        if self.ic2eq.abs() < DENORMAL_STATE_FLOOR {
            self.ic2eq = 0.0;
        }
        // Multiply by `k = 1 / Q` so peak gain at center frequency is 1.0 (0 dB),
        // matching RBJ constant-0dB-peak bandpass.
        let y = c.k * v1;
        if y.is_finite() { y } else { 0.0 }
    }
}

/// A vowel formant filter.
///
/// Shapes the input through three parallel band-pass resonators tuned to the
/// F1/F2/F3 formant frequencies of a chosen vowel, imposing a vocal-tract
/// resonance envelope. The `vowel` parameter morphs continuously across the
/// cardinal vowels a→e→i→o→u.
#[audio_node]
#[node(name = "Formant", doc = "docs/modules/formant.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    vowel(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Vowel morph position across a(0), e, i, o, u(1)"
    ),
    resonance(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.9,
        doc = "Formant emphasis (wet/dry blend toward the resonators)"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug)]
pub struct FormantNode {
    /// Per-channel TPT SVF band-pass state, one resonator per formant.
    pub states: Vec<[FormantSvfState; NUM_FORMANTS]>,
    /// Resonator quality factor (`Q`), defaulting to `FORMANT_Q` (`10.0`).
    pub q_factor: f32,
    pub smoothed_vowel: f32,
    pub smoothed_resonance: f32,
    pub smoother_initialized: bool,
}

impl Default for FormantNode {
    fn default() -> Self {
        Self {
            states: vec![[FormantSvfState::new(); NUM_FORMANTS]; MAX_CHANNELS],
            q_factor: FORMANT_Q,
            vowel: 0.0,
            resonance: 0.9,
            smoothed_vowel: 0.0,
            smoothed_resonance: 0.9,
            smoother_initialized: false,
        }
    }
}

impl FormantNode {
    pub fn reset_impl(&mut self) {
        for ch_states in &mut self.states {
            *ch_states = [FormantSvfState::new(); NUM_FORMANTS];
        }
        self.smoother_initialized = false;
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if matches!(name, "q" | "q_factor")
            && let Some(v) = value.as_control().filter(|v| v.is_finite())
        {
            self.q_factor = v.clamp(2.0, 25.0);
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        if matches!(name, "q" | "q_factor") {
            Some(crate::graph::DataValue::Control(self.q_factor))
        } else {
            None
        }
    }

    /// Interpolate the three formant centre frequencies for a morph position in
    /// `[0, 1]` across the cardinal vowel table.
    fn formant_freqs(vowel: f32) -> [f32; NUM_FORMANTS] {
        let pos = vowel.clamp(0.0, 1.0) * (NUM_VOWELS - 1) as f32;
        let lo = (pos as usize).min(NUM_VOWELS - 1);
        let hi = (lo + 1).min(NUM_VOWELS - 1);
        let frac = pos - lo as f32;

        let mut out = [0.0f32; NUM_FORMANTS];
        for (k, slot) in out.iter_mut().enumerate() {
            *slot = VOWEL_FORMANTS[lo][k] + frac * (VOWEL_FORMANTS[hi][k] - VOWEL_FORMANTS[lo][k]);
        }
        out
    }

    /// Interpolates the per-vowel loudness trim across `[0, 1]` so vowel sweeps stay level-matched.
    #[inline]
    fn vowel_gain_trim(vowel: f32) -> f32 {
        let pos = vowel.clamp(0.0, 1.0) * (NUM_VOWELS - 1) as f32;
        let lo = (pos as usize).min(NUM_VOWELS - 1);
        let hi = (lo + 1).min(NUM_VOWELS - 1);
        let frac = pos - lo as f32;
        VOWEL_GAIN_TRIMS[lo] + frac * (VOWEL_GAIN_TRIMS[hi] - VOWEL_GAIN_TRIMS[lo])
    }

    pub(crate) fn process(
        &mut self,
        inputs: FormantNodeInputs,
        outputs: &mut FormantNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();

        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        let channels = context.channels;
        if self.states.len() < channels {
            self.states
                .resize(channels, [FormantSvfState::new(); NUM_FORMANTS]);
        }

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(1000.0);
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (FORMANT_SMOOTH_TAU_SEC * sr)))
            .clamp(0.0, 1.0);
        self.vowel = sanitize_unit(self.vowel, 0.0);
        self.resonance = sanitize_unit(self.resonance, DEFAULT_RESONANCE);
        let vowel_const = inputs.vowel.is_constant();
        let vowel_mod = inputs.vowel.is_modulated();
        if vowel_const {
            self.vowel = sanitize_unit(inputs.vowel.base(), self.vowel);
        }
        let res_const = inputs.resonance.is_constant();
        let res_mod = inputs.resonance.is_modulated();
        if res_const {
            self.resonance = sanitize_unit(inputs.resonance.base(), self.resonance);
        }

        let first_vowel = eval_unit_param(&inputs.vowel, self.vowel, vowel_const, vowel_mod, 0);
        let first_res = eval_unit_param(&inputs.resonance, self.resonance, res_const, res_mod, 0);
        if !self.smoother_initialized
            || !self.smoothed_vowel.is_finite()
            || !self.smoothed_resonance.is_finite()
        {
            self.smoothed_vowel = first_vowel;
            self.smoothed_resonance = first_res;
            self.smoother_initialized = true;
        }

        let q_factor = if self.q_factor.is_finite() {
            self.q_factor.clamp(2.0, 25.0)
        } else {
            FORMANT_Q
        };
        let mut last_vowel = self.smoothed_vowel;
        let freqs = Self::formant_freqs(last_vowel);
        let mut coeffs = [FormantSvfCoeffs::default(); NUM_FORMANTS];
        for (k, c) in coeffs.iter_mut().enumerate() {
            *c = FormantSvfCoeffs::bandpass(sr, freqs[k], q_factor);
        }

        for (i, frame) in audio_buf.frames_iter_mut().enumerate() {
            let target_vowel =
                eval_unit_param(&inputs.vowel, self.vowel, vowel_const, vowel_mod, i);
            self.smoothed_vowel += smooth_alpha * (target_vowel - self.smoothed_vowel);
            let vowel = self.smoothed_vowel;
            if (vowel - last_vowel).abs() > VOWEL_RECALC_EPS {
                last_vowel = vowel;
                let f = Self::formant_freqs(vowel);
                for (k, c) in coeffs.iter_mut().enumerate() {
                    *c = FormantSvfCoeffs::bandpass(sr, f[k], q_factor);
                }
            }
            let target_wet =
                eval_unit_param(&inputs.resonance, self.resonance, res_const, res_mod, i);
            self.smoothed_resonance += smooth_alpha * (target_wet - self.smoothed_resonance);
            let wet = self.smoothed_resonance;
            let wet_gain = FORMANT_MAKEUP_GAIN * Self::vowel_gain_trim(vowel);

            for (ch, sample) in frame.iter_mut().enumerate() {
                if ch >= channels {
                    break;
                }
                let raw_x = *sample;
                let x = if raw_x.is_finite() { raw_x } else { 0.0 };
                let st = &mut self.states[ch];

                let mut shaped = 0.0f32;
                for k in 0..NUM_FORMANTS {
                    shaped += FORMANT_GAINS[k] * st[k].process(x, &coeffs[k]);
                }

                let out_s = x * (1.0 - wet) + (shaped * wet_gain) * wet;
                *sample = if out_s.is_finite() { out_s } else { 0.0 };
            }
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    /// Goertzel single-bin magnitude of `signal` at `freq`.
    fn bin_magnitude(signal: &[f32], freq: f32, sample_rate: f32) -> f64 {
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        for (i, &s) in signal.iter().enumerate() {
            let angle = -2.0 * core::f64::consts::PI * f64::from(freq) * (i as f64)
                / f64::from(sample_rate);
            re += f64::from(s) * angle.cos();
            im += f64::from(s) * angle.sin();
        }
        re.hypot(im)
    }

    /// Capture the impulse response of the formant filter for a given vowel.
    fn formant_impulse_response(vowel: f32, sample_rate: f32, len: usize) -> alloc::vec::Vec<f32> {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = FormantNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: f64::from(sample_rate),
            ..ProcessContext::default()
        };

        let mut in_buf = pool.get_audio_buffer_zeroed(len, 1);
        in_buf.as_raw_mut()[0] = 1.0; // unit impulse
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(vowel),
            DataValue::Control(1.0), // fully wet: pure resonator response
        ]);
        let out = node.process_buffer(batch, len, &mut pool, &ctx);
        let resp = match out.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };

        crate::buffer_pool::set_allow_pool_expansion(false);
        resp
    }

    /// The impulse response spectrum must peak near the vowel's formant
    /// frequencies and be far weaker in the spectral valleys between/above them.
    #[test]
    fn test_formant_peaks_at_vowel_a_formants() {
        let sample_rate = 48000.0;
        let ir = formant_impulse_response(0.0, sample_rate, 4096); // vowel 'a'

        // 'a' formants: F1 = 730, F2 = 1090, F3 = 2440.
        let f1 = bin_magnitude(&ir, 730.0, sample_rate);
        let f2 = bin_magnitude(&ir, 1090.0, sample_rate);
        // Valley references: below F1 and well above F3.
        let below = bin_magnitude(&ir, 150.0, sample_rate);
        let above = bin_magnitude(&ir, 6000.0, sample_rate);

        assert!(
            f1 > 3.0 * below && f1 > 3.0 * above,
            "F1 (730Hz) should be a clear peak: f1={f1}, below={below}, above={above}"
        );
        assert!(
            f2 > 2.0 * above,
            "F2 (1090Hz) should be a clear peak vs the high valley: f2={f2}, above={above}"
        );
    }

    /// Morphing the vowel must move the first formant: vowel 'i' (F1 = 270 Hz)
    /// should place its low-frequency peak well below vowel 'a' (F1 = 730 Hz).
    #[test]
    fn test_formant_vowel_morph_shifts_f1() {
        let sample_rate = 48000.0;
        let ir_a = formant_impulse_response(0.0, sample_rate, 4096); // 'a', F1=730
        let ir_i = formant_impulse_response(0.5, sample_rate, 4096); // 'i', F1=270

        // 'i' should have far more energy at 270 Hz than 'a' does there.
        let i_at_270 = bin_magnitude(&ir_i, 270.0, sample_rate);
        let a_at_270 = bin_magnitude(&ir_a, 270.0, sample_rate);
        // Conversely 'a' should dominate at 730 Hz.
        let a_at_730 = bin_magnitude(&ir_a, 730.0, sample_rate);
        let i_at_730 = bin_magnitude(&ir_i, 730.0, sample_rate);

        assert!(
            i_at_270 > a_at_270,
            "Vowel 'i' should have stronger 270Hz response than 'a': {i_at_270} vs {a_at_270}"
        );
        assert!(
            a_at_730 > i_at_730,
            "Vowel 'a' should have stronger 730Hz response than 'i': {a_at_730} vs {i_at_730}"
        );
    }

    #[test]
    fn test_formant_silence_passthrough() {
        let mut node = FormantNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48000.0,
            ..ProcessContext::default()
        };
        let in_buf = pool.get_audio_buffer_zeroed(64, 1);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
            DataValue::Control(0.9),
        ]);
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(b)) = out.get(0) else {
            panic!("Expected audio buffer")
        };
        for &s in b.as_raw() {
            assert!(s.abs() < f32::EPSILON, "Silence in -> silence out, got {s}");
        }
    }

    #[test]
    fn test_formant_zero_frames() {
        let mut node = FormantNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48000.0,
            ..ProcessContext::default()
        };
        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
            DataValue::Control(0.9),
        ]);
        node.process_buffer(batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_formant_audio_rate_vowel_modulates_around_base_vowel() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate = 48000.0f32;
        let len = 4096usize;
        let mut node = FormantNode::default();
        node.set_parameter("vowel", DataValue::Control(0.5)); // base vowel 'i' (F1 = 270 Hz)
        node.set_parameter("resonance", DataValue::Control(1.0));

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: f64::from(sample_rate),
            ..ProcessContext::default()
        };

        let mut in_buf = pool.get_audio_buffer_zeroed(len, 1);
        in_buf.as_raw_mut()[0] = 1.0;
        let mod_buf = pool.get_audio_buffer_zeroed(len, 1); // 0.0 LFO offset
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Audio(mod_buf),
            DataValue::None,
        ]);
        let out = node.process_buffer(batch, len, &mut pool, &ctx);
        let resp = match out.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };

        crate::buffer_pool::set_allow_pool_expansion(false);

        let i_at_270 = bin_magnitude(&resp, 270.0, sample_rate);
        let i_at_730 = bin_magnitude(&resp, 730.0, sample_rate);
        assert!(
            i_at_270 > i_at_730,
            "Zero audio-rate modulation around base vowel=0.5 ('i') must peak at 270Hz, not clobber to 'a' (730Hz): 270={i_at_270}, 730={i_at_730}"
        );
    }

    #[test]
    fn test_formant_low_mix_blend_and_custom_q_factor() {
        let mut node = FormantNode::default();
        node.set_parameter("vowel", DataValue::Control(0.22));
        node.set_parameter("resonance", DataValue::Control(0.24));
        node.set_parameter("q_factor", DataValue::Control(14.36));
        assert_eq!(
            node.get_parameter("q_factor"),
            Some(DataValue::Control(14.36))
        );

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48000.0,
            ..ProcessContext::default()
        };
        let mut in_buf = pool.get_audio_buffer_zeroed(64, 1);
        for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
            *s = if i % 2 == 0 { 0.5 } else { -0.5 };
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::None,
            DataValue::None,
        ]);
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);
        assert!(
            (node.smoothed_resonance - 0.24).abs() < 1e-4,
            "FormantNode must preserve sub-0.5 wet/dry blend (0.24), got {}",
            node.smoothed_resonance
        );
        out.return_to_pool(&mut pool);

        node.reset();
        node.set_parameter("resonance", DataValue::Control(0.80));
        let mod_slice = [-0.65f32; 64];
        let mut param_slices = [None; crate::graph::context::MAX_NODE_PARAMS];
        param_slices[FormantNode::PARAM_IDX_RESONANCE as usize] = Some(&mod_slice[..]);
        let ctx_mod = ProcessContext {
            channels: 1,
            sample_rate: 48000.0,
            param_slices: &param_slices,
            ..ProcessContext::default()
        };
        let mut in_buf_mod = pool.get_audio_buffer_zeroed(64, 1);
        for (i, s) in in_buf_mod.as_raw_mut().iter_mut().enumerate() {
            *s = if i % 2 == 0 { 0.5 } else { -0.5 };
        }
        let batch_mod = DataBatch::new(vec![
            DataValue::Audio(in_buf_mod),
            DataValue::None,
            DataValue::None,
        ]);
        let out_mod = node.process_buffer(batch_mod, 64, &mut pool, &ctx_mod);
        assert!(
            (node.smoothed_resonance - 0.15).abs() < 0.01,
            "Param::modulated on FormantNode.resonance must reach sub-0.5 values (0.80 - 0.65 = 0.15), got {}",
            node.smoothed_resonance
        );
        out_mod.return_to_pool(&mut pool);
    }

    #[test]
    fn test_sq_fx_formant_cardinal_vowels_balanced_loudness_on_sawtooth() {
        const SR_HZ: f32 = 48_000.0;
        const F2_HZ: f32 = 87.31;
        const HARMONICS: usize = 32;
        const BLOCK: usize = 512;
        const BLOCKS: usize = 12;
        const MAX_VOWEL_SPREAD_DB: f32 = 3.2;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: f64::from(SR_HZ),
            ..ProcessContext::default()
        };

        let mut vowel_dbs = [0.0_f32; NUM_VOWELS];
        for (vi, slot_db) in vowel_dbs.iter_mut().enumerate() {
            let v_pos = (vi as f32) / ((NUM_VOWELS - 1) as f32);
            let mut node = FormantNode::default();
            let mut energy = 0.0_f32;
            let mut cnt = 0usize;
            for blk in 0..BLOCKS {
                let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK, 1);
                for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
                    let t = ((blk * BLOCK + i) as f32) / SR_HZ;
                    let mut acc = 0.0_f32;
                    for h in 1..=HARMONICS {
                        acc += libm::sinf(core::f32::consts::TAU * F2_HZ * (h as f32) * t)
                            / (h as f32);
                    }
                    *s = acc * 0.25;
                }
                let batch = DataBatch::new(vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(v_pos),
                    DataValue::Control(1.0),
                ]);
                let out = node.process_buffer(batch, BLOCK, &mut pool, &ctx);
                if blk >= 4
                    && let Some(DataValue::Audio(ob)) = out.get(0)
                {
                    for &y in ob.as_raw() {
                        energy += y * y;
                        cnt += 1;
                    }
                }
                out.return_to_pool(&mut pool);
            }
            let rms = libm::sqrtf(energy / (cnt.max(1) as f32));
            *slot_db = 20.0 * libm::log10f(rms.max(1.0e-9));
        }
        crate::buffer_pool::set_allow_pool_expansion(false);

        let min_db = vowel_dbs.iter().copied().fold(f32::INFINITY, f32::min);
        let max_db = vowel_dbs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let spread_db = max_db - min_db;
        assert!(
            spread_db <= MAX_VOWEL_SPREAD_DB,
            "Vowel RMS spread on F2 sawtooth exceeded {MAX_VOWEL_SPREAD_DB} dB: spread={spread_db:.2} dB ({vowel_dbs:?})"
        );
    }
}
