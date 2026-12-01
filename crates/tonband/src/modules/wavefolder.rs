use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
    resample::ChannelOversampler,
};

/// Maximum number of channels for pre-allocated oversample state.
const MAX_CHANNELS: usize = 16;
/// Fixed base-rate chunk size (frames) for zero-allocation stack-safe 2× oversampling (`128` oversampled samples = `512 B` per array).
const OVERSAMPLE_CHUNK_FRAMES: usize = 64;
/// Input-referred fold-point shift per unit of `symmetry` (`±1` → `±0.5`).
const SYMMETRY_BIAS_SCALE: f32 = 0.5;
/// Period of the boundary-reflecting triangle fold waveform (`[-1, 1]` rising + falling).
const FOLD_PERIOD: f32 = 4.0;
/// Reciprocal of [`FOLD_PERIOD`] (`1.0 / 4.0`) for division-free modular folding.
const INV_FOLD_PERIOD: f32 = 0.25;
/// Half-period of the triangle fold waveform (one rising or falling leg).
const FOLD_HALF_PERIOD: f32 = 2.0;
/// Falling-leg reflection offset (`3.0 - u`).
const FOLD_REFLECT_OFFSET: f32 = 3.0;
/// Minimum `|x_n - x_{n-1}|` step before first-order `f32` ADAA falls back to midpoint evaluation.
const ADAA_ILL_CONDITION_EPS: f32 = 1e-4;
/// Default oversampling setting (`1.0` = 2× oversampling) to suppress fold-corner aliasing.
const DEFAULT_OVERSAMPLE: f32 = 1.0;
/// One-pole DC-blocker feedback pole (`~35 Hz` at `44.1 kHz`).
const DC_BLOCK_POLE: f32 = 0.995;
/// Sample-rate-invariant smoothing time constant (`5 ms`) for `folds`, `symmetry`, and `mix`.
const PARAM_SMOOTH_TIME_SECS: f32 = 0.005;
const MIN_FOLDS: f32 = 1.0;
const MAX_FOLDS: f32 = 8.0;
const DEFAULT_FOLDS: f32 = 2.0;
const MIN_SYMMETRY: f32 = -1.0;
const MAX_SYMMETRY: f32 = 1.0;
const DEFAULT_MIX: f32 = 1.0;

#[inline(always)]
const fn sanitize_fold_param(raw: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if raw.is_finite() {
        raw.clamp(min, max)
    } else {
        fallback
    }
}

/// An audio node that applies wavefolding distortion.
///
/// Folds the waveform back on itself when it exceeds boundaries,
/// creating rich harmonic content. Uses the same fold algorithm as the
/// distortion module's wavefolder mode.
///
/// Applies first-order periodic antiderivative anti-aliasing (ADAA) across fold
/// corners and enables 2× oversampling by default (`oversample = 1.0`) to
/// suppress aliasing clicks at high fold depths. When oversampling is enabled,
/// the input is upsampled, folded with ADAA at the higher rate, then downsampled.
#[audio_node]
#[node(name = "Wavefolder", doc = "docs/modules/wavefolder.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    folds(
        Control,
        Audio,
        min = 1.0,
        max = 8.0,
        default = 2.0,
        doc = "Number of folds"
    ),
    symmetry(
        Control,
        Audio,
        min = -1.0,
        max = 1.0,
        default = 0.0,
        doc = "Symmetry offset"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Dry/Wet mix"
    ),
    oversample(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        integer,
        doc = "2x oversampling (0=Off, 1=On, default 1)"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug, Clone)]
pub struct WavefolderNode {
    pub oversampler: ChannelOversampler,
    pub dry_oversampler: ChannelOversampler,
    pub dc_state: Vec<f32>,
    pub dc_prev_in: Vec<f32>,
    pub adaa_prev_x: Vec<f32>,
    pub adaa_prev_f: Vec<f32>,
    pub adaa_initialized: Vec<bool>,
    pub smoothed_folds: f32,
    pub smoothed_symmetry: f32,
    pub smoothed_mix: f32,
    pub folds_smoother: crate::dsp::ParameterSmoother,
    pub symmetry_smoother: crate::dsp::ParameterSmoother,
    pub mix_smoother: crate::dsp::ParameterSmoother,
    pub sample_rate: f32,
    pub smoother_initialized: bool,
}

impl Default for WavefolderNode {
    fn default() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        Self {
            folds: DEFAULT_FOLDS,
            symmetry: 0.0,
            mix: DEFAULT_MIX,
            oversample: DEFAULT_OVERSAMPLE,
            oversampler: ChannelOversampler::new(MAX_CHANNELS, OVERSAMPLE_CHUNK_FRAMES),
            dry_oversampler: ChannelOversampler::new(MAX_CHANNELS, OVERSAMPLE_CHUNK_FRAMES),
            dc_state: vec![0.0; MAX_CHANNELS],
            dc_prev_in: vec![0.0; MAX_CHANNELS],
            adaa_prev_x: vec![0.0; MAX_CHANNELS],
            adaa_prev_f: vec![0.0; MAX_CHANNELS],
            adaa_initialized: vec![false; MAX_CHANNELS],
            smoothed_folds: DEFAULT_FOLDS,
            smoothed_symmetry: 0.0,
            smoothed_mix: DEFAULT_MIX,
            folds_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_FOLDS,
                PARAM_SMOOTH_TIME_SECS,
                default_sr,
            ),
            symmetry_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                0.0,
                PARAM_SMOOTH_TIME_SECS,
                default_sr,
            ),
            mix_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_MIX,
                PARAM_SMOOTH_TIME_SECS,
                default_sr,
            ),
            sample_rate: default_sr,
            smoother_initialized: false,
        }
    }
}

impl WavefolderNode {
    fn retune_smoothers_if_needed(&mut self, sr: f32) {
        if (sr - self.sample_rate).abs() > 0.5 {
            self.sample_rate = sr;
            self.folds_smoother
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_TIME_SECS, sr);
            self.symmetry_smoother
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_TIME_SECS, sr);
            self.mix_smoother
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_TIME_SECS, sr);
        }
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.oversample < 0.5 {
            0
        } else if self.oversample < 1.5 {
            2
        } else {
            3
        }
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        let sr_f32 = crate::fast_math::sample_rate_f32(sr).max(1.0);
        self.retune_smoothers_if_needed(sr_f32);
        if self.dc_state.len() < MAX_CHANNELS {
            self.dc_state.resize(MAX_CHANNELS, 0.0);
            self.dc_prev_in.resize(MAX_CHANNELS, 0.0);
            self.adaa_prev_x.resize(MAX_CHANNELS, 0.0);
            self.adaa_prev_f.resize(MAX_CHANNELS, 0.0);
            self.adaa_initialized.resize(MAX_CHANNELS, false);
        }
        self.oversampler
            .ensure(MAX_CHANNELS, OVERSAMPLE_CHUNK_FRAMES);
        self.dry_oversampler
            .ensure(MAX_CHANNELS, OVERSAMPLE_CHUNK_FRAMES);
        self.reset_impl();
    }

    #[inline]
    #[must_use]
    fn wrap_fold_phase(x: f32) -> f32 {
        let shifted = x + 1.0;
        let mut u = shifted - FOLD_PERIOD * (shifted * INV_FOLD_PERIOD).fast_floor();
        if u >= FOLD_PERIOD {
            u -= FOLD_PERIOD;
        } else if u < 0.0 {
            u += FOLD_PERIOD;
        }
        u
    }

    /// Boundary-reflecting fold function (`f32` precision for ADAA midpoint fallback).
    ///
    /// Maps any input into the `[-1, 1]` range by reflecting at boundaries,
    /// producing the characteristic wavefolding harmonic content.
    #[inline]
    #[must_use]
    fn fold_f32(x: f32) -> f32 {
        let u = Self::wrap_fold_phase(x);
        let folded = if u < FOLD_HALF_PERIOD {
            u - 1.0
        } else {
            FOLD_REFLECT_OFFSET - u
        };
        folded.clamp(-1.0, 1.0)
    }

    /// Exact 4-periodic antiderivative `F(x) = ∫ fold(t) dt` for 1st-order `f32` ADAA.
    ///
    /// Because `∫_0^4 fold(t) dt = 0`, `F(x)` is globally continuous, strictly 4-periodic,
    /// and bounded in `[-0.5, 0.5]` with zero DC accumulation across arbitrary fold counts.
    #[inline]
    #[must_use]
    fn fold_antiderivative(x: f32) -> f32 {
        let u = Self::wrap_fold_phase(x);
        if u < FOLD_HALF_PERIOD {
            let d = u - 1.0;
            0.5 * d * d - 0.5
        } else {
            let d = u - FOLD_REFLECT_OFFSET;
            0.5 - 0.5 * d * d
        }
    }

    /// Process a single sample through 1st-order `f32` ADAA wavefolding using hoisted bias constants.
    ///
    /// `bias_scaled = symmetry * SYMMETRY_BIAS_SCALE * folds` and `static_bias_fold = fold_f32(bias_scaled)`
    /// are hoisted outside the inner sample loop so silence maps to silence with zero redundant fold calls.
    #[inline]
    fn fold_biased_adaa_hoisted(
        sample: f32,
        folds: f32,
        bias_scaled: f32,
        static_bias_fold: f32,
        prev_x: &mut f32,
        prev_f: &mut f32,
        initialized: &mut bool,
    ) -> f32 {
        if !sample.is_finite() {
            return 0.0;
        }
        let x = sample.fast_mul_add(folds, bias_scaled);
        let f_curr = Self::fold_antiderivative(x);
        let folded = if *initialized {
            let dx = x - *prev_x;
            if dx.abs() < ADAA_ILL_CONDITION_EPS {
                Self::fold_f32(f32::midpoint(x, *prev_x))
            } else {
                ((f_curr - *prev_f) / dx).clamp(-1.0, 1.0)
            }
        } else {
            *initialized = true;
            Self::fold_f32(x)
        };
        *prev_x = x;
        *prev_f = f_curr;
        let out = folded - static_bias_fold;
        if out.is_finite() { out } else { 0.0 }
    }

    pub(crate) fn process(
        &mut self,
        inputs: WavefolderNodeInputs,
        outputs: &mut WavefolderNodeOutputsWriter,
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

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        self.retune_smoothers_if_needed(sr);

        let target_folds =
            sanitize_fold_param(inputs.folds.base(), DEFAULT_FOLDS, MIN_FOLDS, MAX_FOLDS);
        let target_symmetry =
            sanitize_fold_param(inputs.symmetry.base(), 0.0, MIN_SYMMETRY, MAX_SYMMETRY);
        let target_mix = sanitize_fold_param(inputs.mix.base(), DEFAULT_MIX, 0.0, 1.0);
        self.folds = target_folds;
        self.symmetry = target_symmetry;
        self.mix = target_mix;
        let os_val = inputs.oversample.base();
        self.oversample = os_val;
        let do_oversample = os_val > 0.5;
        if !self.smoother_initialized {
            let f0 = sanitize_fold_param(inputs.folds.at(0), target_folds, MIN_FOLDS, MAX_FOLDS);
            let s0 = sanitize_fold_param(
                inputs.symmetry.at(0),
                target_symmetry,
                MIN_SYMMETRY,
                MAX_SYMMETRY,
            );
            let m0 = sanitize_fold_param(inputs.mix.at(0), target_mix, 0.0, 1.0);
            self.folds_smoother.set_immediate(f0);
            self.symmetry_smoother.set_immediate(s0);
            self.mix_smoother.set_immediate(m0);
            self.smoothed_folds = f0;
            self.smoothed_symmetry = s0;
            self.smoothed_mix = m0;
            self.smoother_initialized = true;
        }
        let folds_const = inputs.folds.is_constant();
        let sym_const = inputs.symmetry.is_constant();
        let mix_const = inputs.mix.is_constant();
        if folds_const {
            self.folds_smoother.set_target(target_folds);
        }
        if sym_const {
            self.symmetry_smoother.set_target(target_symmetry);
        }
        if mix_const {
            self.mix_smoother.set_target(target_mix);
        }

        let buffer_channels = audio_buf.channels();
        if self.dc_state.len() < buffer_channels {
            self.dc_state.resize(buffer_channels, 0.0);
            self.dc_prev_in.resize(buffer_channels, 0.0);
            self.adaa_prev_x.resize(buffer_channels, 0.0);
            self.adaa_prev_f.resize(buffer_channels, 0.0);
            self.adaa_initialized.resize(buffer_channels, false);
        }

        if do_oversample {
            let channels = context.channels.max(buffer_channels);
            self.oversampler.ensure(channels, OVERSAMPLE_CHUNK_FRAMES);
            self.dry_oversampler
                .ensure(channels, OVERSAMPLE_CHUNK_FRAMES);

            let valid_frames = audio_buf.frames();
            let raw = audio_buf.as_raw_mut();
            let frames_to_process = frames.min(valid_frames);

            let mut folds_seq = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut bias_seq = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut static_fold_seq = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut mix_seq = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut ch_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
            let mut dry_ch_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];

            let mut frame_offset = 0;
            while frame_offset < frames_to_process {
                let chunk_len = (frames_to_process - frame_offset).min(OVERSAMPLE_CHUNK_FRAMES);
                let chunk_settled = folds_const
                    && sym_const
                    && self.folds_smoother.is_settled()
                    && self.symmetry_smoother.is_settled();
                let mut const_bias = self.symmetry_smoother.current
                    * SYMMETRY_BIAS_SCALE
                    * self.folds_smoother.current;
                let mut const_static_fold = Self::fold_f32(const_bias);
                for k in 0..chunk_len {
                    let gi = frame_offset + k;
                    if !folds_const {
                        self.folds_smoother.set_target(sanitize_fold_param(
                            inputs.folds.at(gi),
                            target_folds,
                            MIN_FOLDS,
                            MAX_FOLDS,
                        ));
                    }
                    if !sym_const {
                        self.symmetry_smoother.set_target(sanitize_fold_param(
                            inputs.symmetry.at(gi),
                            target_symmetry,
                            MIN_SYMMETRY,
                            MAX_SYMMETRY,
                        ));
                    }
                    if !mix_const {
                        self.mix_smoother.set_target(sanitize_fold_param(
                            inputs.mix.at(gi),
                            target_mix,
                            0.0,
                            1.0,
                        ));
                    }
                    let f_val = self.folds_smoother.process();
                    let s_val = self.symmetry_smoother.process();
                    folds_seq[k] = f_val;
                    if !chunk_settled {
                        const_bias = s_val * SYMMETRY_BIAS_SCALE * f_val;
                        const_static_fold = Self::fold_f32(const_bias);
                    }
                    bias_seq[k] = const_bias;
                    static_fold_seq[k] = const_static_fold;
                    mix_seq[k] = self.mix_smoother.process();
                }
                self.smoothed_folds = self.folds_smoother.current;
                self.smoothed_symmetry = self.symmetry_smoother.current;
                self.smoothed_mix = self.mix_smoother.current;

                for ch in 0..buffer_channels {
                    for i in 0..chunk_len {
                        let raw_s = raw[(frame_offset + i) * buffer_channels + ch];
                        let s = if raw_s.is_finite() { raw_s } else { 0.0 };
                        ch_buf[i] = s;
                        dry_ch_buf[i] = s;
                    }

                    let adaa_prev_x = &mut self.adaa_prev_x[ch];
                    let adaa_prev_f = &mut self.adaa_prev_f[ch];
                    let adaa_init = &mut self.adaa_initialized[ch];
                    let mut os_idx = 0usize;
                    self.oversampler
                        .process_channel(ch, &mut ch_buf[..chunk_len], |s| {
                            let fi = os_idx >> 1;
                            os_idx += 1;
                            Self::fold_biased_adaa_hoisted(
                                s,
                                folds_seq[fi],
                                bias_seq[fi],
                                static_fold_seq[fi],
                                adaa_prev_x,
                                adaa_prev_f,
                                adaa_init,
                            )
                        });
                    self.dry_oversampler
                        .process_channel(ch, &mut dry_ch_buf[..chunk_len], |s| s);

                    let dc_y = &mut self.dc_state[ch];
                    let dc_prev = &mut self.dc_prev_in[ch];
                    for (i, &s) in ch_buf.iter().enumerate().take(chunk_len) {
                        let idx = (frame_offset + i) * buffer_channels + ch;
                        let dry = if dry_ch_buf[i].is_finite() {
                            dry_ch_buf[i]
                        } else {
                            0.0
                        };
                        let clean_s = if s.is_finite() { s } else { 0.0 };
                        let mix = mix_seq[i];
                        let wet_raw = clean_s - *dc_prev + DC_BLOCK_POLE * *dc_y;
                        let wet = if wet_raw.is_finite() {
                            *dc_prev = clean_s;
                            let clamped = wet_raw.clamp(-1.0, 1.0);
                            *dc_y = clamped;
                            clamped
                        } else {
                            *dc_prev = 0.0;
                            *dc_y = 0.0;
                            0.0
                        };
                        raw[idx] = dry * (1.0 - mix) + wet * mix;
                    }
                }
                frame_offset += chunk_len;
            }
        } else {
            let valid_frames = audio_buf.frames();
            let raw = audio_buf.as_raw_mut();
            let frames_to_process = frames.min(valid_frames);

            let settled = folds_const
                && sym_const
                && self.folds_smoother.is_settled()
                && self.symmetry_smoother.is_settled();
            let mut hoisted_bias_scaled =
                self.symmetry_smoother.current * SYMMETRY_BIAS_SCALE * self.folds_smoother.current;
            let mut hoisted_static_bias_fold = Self::fold_f32(hoisted_bias_scaled);

            for i in 0..frames_to_process {
                if !folds_const {
                    self.folds_smoother.set_target(sanitize_fold_param(
                        inputs.folds.at(i),
                        target_folds,
                        MIN_FOLDS,
                        MAX_FOLDS,
                    ));
                }
                if !sym_const {
                    self.symmetry_smoother.set_target(sanitize_fold_param(
                        inputs.symmetry.at(i),
                        target_symmetry,
                        MIN_SYMMETRY,
                        MAX_SYMMETRY,
                    ));
                }
                if !mix_const {
                    self.mix_smoother.set_target(sanitize_fold_param(
                        inputs.mix.at(i),
                        target_mix,
                        0.0,
                        1.0,
                    ));
                }
                let folds = self.folds_smoother.process();
                let sym = self.symmetry_smoother.process();
                let mix = self.mix_smoother.process();
                if !settled {
                    hoisted_bias_scaled = sym * SYMMETRY_BIAS_SCALE * folds;
                    hoisted_static_bias_fold = Self::fold_f32(hoisted_bias_scaled);
                }
                self.smoothed_folds = folds;
                self.smoothed_symmetry = sym;
                self.smoothed_mix = mix;
                for ch in 0..buffer_channels {
                    let idx = i * buffer_channels + ch;
                    let dry = if raw[idx].is_finite() { raw[idx] } else { 0.0 };
                    let folded = Self::fold_biased_adaa_hoisted(
                        dry,
                        folds,
                        hoisted_bias_scaled,
                        hoisted_static_bias_fold,
                        &mut self.adaa_prev_x[ch],
                        &mut self.adaa_prev_f[ch],
                        &mut self.adaa_initialized[ch],
                    );
                    let dc_y = &mut self.dc_state[ch];
                    let dc_prev = &mut self.dc_prev_in[ch];
                    let wet_raw = folded - *dc_prev + DC_BLOCK_POLE * *dc_y;
                    let wet = if wet_raw.is_finite() {
                        *dc_prev = folded;
                        let clamped = wet_raw.clamp(-1.0, 1.0);
                        *dc_y = clamped;
                        clamped
                    } else {
                        *dc_prev = 0.0;
                        *dc_y = 0.0;
                        0.0
                    };
                    raw[idx] = dry * (1.0 - mix) + wet * mix;
                }
            }
        }

        outputs.set_out(audio_buf, pool);
    }

    /// Resets the internal oversampler, ADAA, and DC-blocker histories while preserving parameters.
    pub fn reset_impl(&mut self) {
        self.oversampler.reset();
        self.dry_oversampler.reset();
        self.dc_state.fill(0.0);
        self.dc_prev_in.fill(0.0);
        self.adaa_prev_x.fill(0.0);
        self.adaa_prev_f.fill(0.0);
        self.adaa_initialized.fill(false);
        self.smoother_initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_wavefolder_transforms_audio() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = WavefolderNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let num_frames = 512;
        let mut in_buf = pool.get_audio_buffer(num_frames, 1);
        for i in 0..num_frames {
            let t = i as f32 / 44100.0;
            in_buf.as_raw_mut()[i] = (core::f32::consts::TAU * 200.0 * t).sin();
        }

        let input_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(4.0), // folds
            DataValue::Control(0.0), // symmetry
            DataValue::Control(1.0), // full wet
            DataValue::Control(0.0), // oversample off
        ]);

        let out = node.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        let raw = out_buf.as_raw();
        let differs = raw
            .iter()
            .zip(input_copy.iter())
            .any(|(a, b)| (a - b).abs() > 1e-6);
        assert!(differs, "Wavefolder should modify the signal");

        let max_val = raw.iter().copied().fold(0.0_f32, |a, b| a.max(b.abs()));
        assert!(
            max_val <= 1.01,
            "Wavefolder output should stay bounded, got max {max_val}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_wavefolder_silence_passthrough() {
        let mut node = WavefolderNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(64, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(2.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0), // oversample off
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        // fold(0 + 0) = fold(0) = fold maps 0 -> fold(0*2)=fold(0)
        // fold(0): x=0+1=1, 1%4=1, 1<2 -> 1-1=0. So silence -> silence.
        for &s in out_buf.as_raw() {
            assert!(
                s.abs() < f32::EPSILON,
                "Silence in should produce silence out, got {s}"
            );
        }
    }

    /// A non-zero symmetry bias must not turn silence into a DC step: the DC blocker would
    /// render that step as an audible click at the start of every song using the folder.
    #[test]
    fn test_wavefolder_biased_silence_stays_silent() {
        const FRAMES: usize = 256;
        const FOLDS: f32 = 2.2;
        const SYMMETRY: f32 = 0.1;
        let mut node = WavefolderNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(FOLDS),
            DataValue::Control(SYMMETRY),
            DataValue::Control(1.0),
            DataValue::Control(0.0), // oversample off
        ]);

        let out = node.process_buffer(input_batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        let peak = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(
            peak < f32::EPSILON,
            "Biased folder must keep silence silent, got peak {peak}"
        );
    }

    #[test]
    fn test_wavefolder_zero_frames() {
        let mut node = WavefolderNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(0, 1);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(2.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0), // oversample off
        ]);

        node.process_buffer(input_batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_wavefolder_dry_mix_passthrough() {
        let mut node = WavefolderNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let mut in_buf = pool.get_audio_buffer(64, 1);
        in_buf.as_raw_mut()[0] = 0.7;

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(4.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0), // mix = 0 (dry)
            DataValue::Control(0.0), // oversample off
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        assert!(
            (out_buf.as_raw()[0] - 0.7).abs() < 0.001,
            "Mix=0 should pass signal through, got {}",
            out_buf.as_raw()[0]
        );
    }

    /// Verify that 2× oversampling reduces aliasing energy from wavefolding.
    #[test]
    fn test_wavefolder_oversampling_reduces_aliasing() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate = 44100.0;
        let freq = 5000.0;
        let num_frames = 512;

        // Generate a sine wave input
        let mut sine_input = alloc::vec::Vec::with_capacity(num_frames);
        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            sine_input.push((2.0 * core::f32::consts::PI * freq * t).sin() * 0.8);
        }

        let ctx = ProcessContext {
            channels: 1,
            sample_rate,
            ..ProcessContext::default()
        };

        // Process WITHOUT oversampling
        let mut node_no_os = WavefolderNode::default();
        let mut pool = AudioBufferPool::new();
        let mut in_buf = pool.get_audio_buffer(num_frames, 1);
        in_buf.as_raw_mut()[..num_frames].copy_from_slice(&sine_input);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(6.0), // high folds
            DataValue::Control(0.0), // symmetry
            DataValue::Control(1.0), // full wet
            DataValue::Control(0.0), // oversample OFF
        ]);
        let out_no_os = node_no_os.process_buffer(input_batch, num_frames, &mut pool, &ctx);
        let raw_no_os: alloc::vec::Vec<f32> = match out_no_os.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };

        // Process WITH oversampling
        let mut node_os = WavefolderNode::default();
        let mut in_buf2 = pool.get_audio_buffer(num_frames, 1);
        in_buf2.as_raw_mut()[..num_frames].copy_from_slice(&sine_input);
        let input_batch2 = DataBatch::new(vec![
            DataValue::Audio(in_buf2),
            DataValue::Control(6.0), // high folds
            DataValue::Control(0.0), // symmetry
            DataValue::Control(1.0), // full wet
            DataValue::Control(1.0), // oversample ON
        ]);
        let out_os = node_os.process_buffer(input_batch2, num_frames, &mut pool, &ctx);
        let raw_os: alloc::vec::Vec<f32> = match out_os.get(0) {
            Some(DataValue::Audio(b)) => b.as_raw().to_vec(),
            _ => panic!("Expected audio buffer"),
        };

        // Measure energy above Nyquist/2 using DFT
        let n = num_frames;
        let upper_start = n / 4;

        let energy_upper = |signal: &[f32]| -> f64 {
            let mut total = 0.0f64;
            for k in upper_start..n / 2 {
                let mut re = 0.0f64;
                let mut im = 0.0f64;
                for (i, &s) in signal.iter().enumerate() {
                    let angle = -2.0 * core::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
                    re += s as f64 * angle.cos();
                    im += s as f64 * angle.sin();
                }
                total += re * re + im * im;
            }
            total
        };

        let energy_no_os = energy_upper(&raw_no_os);
        let energy_os = energy_upper(&raw_os);

        assert!(
            energy_os < energy_no_os,
            "Oversampled aliasing energy ({energy_os:.2}) should be less than non-oversampled ({energy_no_os:.2})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_wavefolder_dc_blocker_attenuates_dc() {
        let mut node = WavefolderNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        // Send a constant DC value of 0.5 with symmetry=0.5
        let frames = 512;
        for _ in 0..10 {
            let mut in_buf = pool.get_audio_buffer_zeroed(frames, 1);
            for s in in_buf.as_raw_mut() {
                *s = 0.5;
            }
            let input_batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(2.0),
                DataValue::Control(0.5),
                DataValue::Control(1.0),
                DataValue::Control(0.0),
            ]);
            let out = node.process_buffer(input_batch, frames, &mut pool, &ctx);
            assert_ne!(out.len(), 0);
        }

        // After settling, DC component should be close to zero
        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 1);
        for s in in_buf.as_raw_mut() {
            *s = 0.5;
        }
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(2.0),
            DataValue::Control(0.5),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
        ]);
        let out = node.process_buffer(input_batch, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        let last_sample = *out_buf.as_raw().last().unwrap();
        assert!(
            last_sample.abs() < 0.05,
            "DC blocker should attenuate constant DC offset, got {last_sample}"
        );
    }

    #[test]
    fn test_wavefolder_reset_clears_oversampler_and_dc_blocker() {
        const FRAMES: usize = 64;
        const CHANNELS: usize = 1;
        const SAMPLE_RATE: f64 = 44100.0;
        const FOLDS_VAL: f32 = 4.0;
        const SYMMETRY_VAL: f32 = 0.4;
        const MIX_VAL: f32 = 1.0;
        const OVERSAMPLE_ON: f32 = 1.0;
        const INPUT_VAL: f32 = 0.6;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            sample_rate: SAMPLE_RATE,
            ..ProcessContext::default()
        };

        let build_batch = |pool: &mut AudioBufferPool| {
            let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
            in_buf.as_raw_mut().fill(INPUT_VAL);
            DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(FOLDS_VAL),
                DataValue::Control(SYMMETRY_VAL),
                DataValue::Control(MIX_VAL),
                DataValue::Control(OVERSAMPLE_ON),
            ])
        };

        let mut node = WavefolderNode::default();
        node.set_parameter("folds", DataValue::Control(FOLDS_VAL));
        node.set_parameter("symmetry", DataValue::Control(SYMMETRY_VAL));
        node.set_parameter("mix", DataValue::Control(MIX_VAL));
        node.set_parameter("oversample", DataValue::Control(OVERSAMPLE_ON));

        let dirty_out = node.process_buffer(build_batch(&mut pool), FRAMES, &mut pool, &ctx);
        assert_ne!(dirty_out.len(), 0);
        assert!(node.dc_state[0].abs() > 0.01);

        node.reset();

        assert!(node.dc_state.iter().all(|&s| s.abs() < f32::EPSILON));
        assert!(node.dc_prev_in.iter().all(|&s| s.abs() < f32::EPSILON));
        assert!((node.folds - FOLDS_VAL).abs() < f32::EPSILON);
        assert!((node.symmetry - SYMMETRY_VAL).abs() < f32::EPSILON);
        assert!((node.mix - MIX_VAL).abs() < f32::EPSILON);
        assert!((node.oversample - OVERSAMPLE_ON).abs() < f32::EPSILON);

        let mut fresh = WavefolderNode::default();
        let out_reset = node.process_buffer(build_batch(&mut pool), FRAMES, &mut pool, &ctx);
        let out_fresh = fresh.process_buffer(build_batch(&mut pool), FRAMES, &mut pool, &ctx);

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "Wavefolder mismatch after reset: {a} vs {b}"
            );
        }
    }
}
