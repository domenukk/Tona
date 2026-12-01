#[cfg(test)]
mod tests;

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext, parameter::GraphParameterSmoother},
    resample::ChannelOversampler,
};

/// Maximum number of channels for pre-allocated filter state and oversample buffers.
const MAX_CHANNELS: usize = 16;
/// Maximum block size (frames) supported by pre-allocated heap oversample buffers.
const MAX_OVERSAMPLE_BLOCK: usize = 4096;
/// Stack-safe frame chunk size for 2× oversampled processing (3 KiB parameter ramps, Cortex-M33 safe).
const OVERSAMPLE_CHUNK_FRAMES: usize = 256;
/// One-pole DC-blocking high-pass feedback coefficient (`y[n] = x[n] - x[n-1] +
/// R*y[n-1]`, ~35 Hz corner at 44.1 kHz), matching `distortion.rs`/`tape_effect.rs`.
const DC_BLOCK_COEFF: f32 = 0.995;

/// Saturation model selector (`#tape | #tube`).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, audio_engine_macros::ParamEnum)]
pub enum SaturationMode {
    #[default]
    #[param_enum(tag = "tape", aliases = ["warm", "analog", "magnetic", "soft"])]
    Tape = 0,
    #[param_enum(tag = "tube", aliases = ["triode", "valve"])]
    Tube = 1,
}

/// One-pole tilt EQ coefficient (~800 Hz pivot at 44.1 kHz base rate).
const TILT_COEFF_1X: f32 = 0.12;
/// One-pole tilt EQ coefficient (~800 Hz pivot at 88.2 kHz 2× oversampled rate).
const TILT_COEFF_2X: f32 = 0.062;

/// Drive gain multiplier for tape saturation (`1.0 + drive * 8.0`).
const TAPE_DRIVE_GAIN_SCALE: f32 = 8.0;
/// Asymmetric positive bias factor for tape hysteresis even-harmonic generation (`drive * 0.15`).
const TAPE_ASYMMETRIC_BIAS_SCALE: f32 = 0.15;
/// Automatic drive makeup attenuation factor for tape saturation (`1.0 / (1.0 + drive * 0.95)`).
const TAPE_MAKEUP_ATTEN_COEFF: f32 = 0.95;

/// Drive gain multiplier for push-pull tube saturation (`1.0 + drive * 6.0`).
const TUBE_DRIVE_GAIN_SCALE: f32 = 6.0;
/// Asymmetric positive bias factor for tube even-harmonic generation (`drive * 0.10`).
const TUBE_ASYMMETRIC_BIAS_SCALE: f32 = 0.10;
/// Automatic drive makeup attenuation factor for tube saturation (`1.0 / (1.0 + drive * 0.85)`).
const TUBE_MAKEUP_ATTEN_COEFF: f32 = 0.85;

/// Center dry blend factor in the tilt EQ (`lp * (1 - tone) + hp * tone + sample * 0.5`).
const TILT_EQ_DRY_BLEND: f32 = 0.5;

/// Bundled saturation parameters with precomputed block-invariant waveshaper constants.
#[derive(Clone, Copy)]
struct SaturationParams {
    mix: f32,
    tone: f32,
    model: SaturationMode,
    tilt_coeff: f32,
    gain: f32,
    bias: f32,
    dc_comp: f32,
    makeup: f32,
}

impl SaturationParams {
    #[inline(always)]
    fn new(drive: f32, mix: f32, tone: f32, model: SaturationMode, tilt_coeff: f32) -> Self {
        let (gain, bias, dc_comp, makeup) = if model == SaturationMode::Tube {
            let bias = drive * TUBE_ASYMMETRIC_BIAS_SCALE;
            (
                1.0 + drive * TUBE_DRIVE_GAIN_SCALE,
                bias,
                crate::fast_math::fast_tanh(bias),
                1.0 / (1.0 + drive * TUBE_MAKEUP_ATTEN_COEFF),
            )
        } else {
            let bias = drive * TAPE_ASYMMETRIC_BIAS_SCALE;
            (
                1.0 + drive * TAPE_DRIVE_GAIN_SCALE,
                bias,
                bias / (1.0 + bias.abs()),
                1.0 / (1.0 + drive * TAPE_MAKEUP_ATTEN_COEFF),
            )
        };
        Self {
            mix,
            tone,
            model,
            tilt_coeff,
            gain,
            bias,
            dc_comp,
            makeup,
        }
    }
}

/// An audio node providing dedicated tape and tube saturation for mastering
/// and mixing.
///
/// **Tape model**: soft asymmetric saturation with a DC bias that introduces
/// even-order harmonic content reminiscent of magnetic-tape hysteresis.
///
/// **Tube model**: push-pull tube stage modelled via `tanh` waveshaping with a
/// symmetric transfer curve that emphasises even harmonics through a subtle
/// positive-side bias before the waveshaper.
///
/// Both models are followed by a tilt EQ controlled by the `tone` parameter
/// (0.5 = flat, < 0.5 = darker, > 0.5 = brighter). Optional 2× oversampling
/// reduces aliasing introduced by the non-linear waveshaping.
///
/// All buffers are pre-allocated to avoid real-time allocations.
#[audio_node]
#[node(name = "Saturation", doc = "docs/modules/saturation.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    drive(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Drive amount (0-1)"
    ),
    mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Dry/Wet mix (0-1)"
    ),
    model(
        Control,
        enum_type = SaturationMode,
        default = 0.0,
        doc = "Saturation model (0=Tape, 1=Tube)"
    ),
    tone(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Post-saturation tilt EQ (0=dark, 0.5=flat, 1=bright)"
    ),
    oversample(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Oversampling (0=Off, 1=On)"
    )
)]
#[outputs(out(Audio, required, doc = "Audio output"))]
#[derive(Debug, Clone)]
pub struct SaturationNode {
    /// One-pole low-pass state per channel for the tilt EQ.
    pub tilt_lp_states: Vec<f32>,
    pub drive_smoother: GraphParameterSmoother,
    pub mix_smoother: GraphParameterSmoother,
    pub tone_smoother: GraphParameterSmoother,
    pub oversampler: ChannelOversampler,
    pub dry_oversampler: ChannelOversampler,
    /// Pre-allocated per-channel deinterleave scratch buffers for oversampling.
    pub oversample_channel_bufs: Vec<Vec<f32>>,
    /// Per-channel DC-blocker feedback state (`y[n-1]`).
    pub dc_state: Vec<f32>,
    /// Per-channel DC-blocker input history (`x[n-1]`).
    pub dc_prev_in: Vec<f32>,
    pub smoother_initialized: bool,
}

impl Default for SaturationNode {
    fn default() -> Self {
        let mut oversample_channel_bufs = vec![vec![0.0; MAX_OVERSAMPLE_BLOCK]; MAX_CHANNELS];
        oversample_channel_bufs[0].resize(MAX_OVERSAMPLE_BLOCK * 2, 0.0);
        oversample_channel_bufs[1].resize(MAX_OVERSAMPLE_BLOCK * 2, 0.0);
        Self {
            tilt_lp_states: vec![0.0; MAX_CHANNELS],
            drive: 0.5,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 1.0,
            drive_smoother: GraphParameterSmoother::new(0.5),
            mix_smoother: GraphParameterSmoother::new(1.0),
            tone_smoother: GraphParameterSmoother::new(0.5),
            oversampler: ChannelOversampler::new(MAX_CHANNELS, MAX_OVERSAMPLE_BLOCK),
            dry_oversampler: ChannelOversampler::new(MAX_CHANNELS, MAX_OVERSAMPLE_BLOCK),
            oversample_channel_bufs,
            dc_state: vec![0.0; MAX_CHANNELS],
            dc_prev_in: vec![0.0; MAX_CHANNELS],
            smoother_initialized: false,
        }
    }
}

impl SaturationNode {
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.oversample > 0.5 { 2 } else { 0 }
    }

    pub fn activate_impl(&mut self, _sr: f64, frames: usize) {
        if self.tilt_lp_states.len() < MAX_CHANNELS {
            self.tilt_lp_states.resize(MAX_CHANNELS, 0.0);
            self.dc_state.resize(MAX_CHANNELS, 0.0);
            self.dc_prev_in.resize(MAX_CHANNELS, 0.0);
        }
        let stereo_cap = frames.max(MAX_OVERSAMPLE_BLOCK) * 2;
        if self.oversample_channel_bufs.len() < MAX_CHANNELS {
            self.oversample_channel_bufs
                .resize_with(MAX_CHANNELS, || vec![0.0; MAX_OVERSAMPLE_BLOCK]);
        }
        if self.oversample_channel_bufs[0].len() < stereo_cap {
            self.oversample_channel_bufs[0].resize(stereo_cap, 0.0);
        }
        if self.oversample_channel_bufs[1].len() < stereo_cap {
            self.oversample_channel_bufs[1].resize(stereo_cap, 0.0);
        }
        self.oversampler
            .ensure(MAX_CHANNELS, frames.max(MAX_OVERSAMPLE_BLOCK));
        self.dry_oversampler
            .ensure(MAX_CHANNELS, frames.max(MAX_OVERSAMPLE_BLOCK));
        self.reset_impl();
    }

    pub fn reset_impl(&mut self) {
        self.tilt_lp_states.fill(0.0);
        self.dc_state.fill(0.0);
        self.dc_prev_in.fill(0.0);
        self.oversampler.reset();
        self.dry_oversampler.reset();
        self.smoother_initialized = false;
    }

    /// Tape-style asymmetric soft-clip saturation.
    #[cfg(test)]
    #[inline]
    fn tape_saturate(sample: f32, drive: f32) -> f32 {
        let gain = 1.0 + drive * TAPE_DRIVE_GAIN_SCALE;
        let driven = sample * gain;
        let bias = drive * TAPE_ASYMMETRIC_BIAS_SCALE;
        let biased = driven + bias;
        let saturated = biased / (1.0 + biased.abs());
        let dc_comp = bias / (1.0 + bias.abs());
        let makeup = 1.0 / (1.0 + drive * TAPE_MAKEUP_ATTEN_COEFF);
        (saturated - dc_comp) * makeup
    }

    /// Tube-style push-pull tanh waveshaping with even-harmonic emphasis.
    #[cfg(test)]
    #[inline]
    fn tube_saturate(sample: f32, drive: f32) -> f32 {
        let gain = 1.0 + drive * TUBE_DRIVE_GAIN_SCALE;
        let driven = sample * gain;
        let bias = drive * TUBE_ASYMMETRIC_BIAS_SCALE;
        let biased = driven + bias;
        let saturated = crate::fast_math::fast_tanh(biased);
        let dc_comp = crate::fast_math::fast_tanh(bias);
        let makeup = 1.0 / (1.0 + drive * TUBE_MAKEUP_ATTEN_COEFF);
        (saturated - dc_comp) * makeup
    }

    /// Apply a tilt EQ to a single sample using a sample-rate-matched coefficient.
    #[inline]
    fn tilt_eq(sample: f32, tone: f32, tilt_coeff: f32, lp_state: &mut f32) -> f32 {
        if !lp_state.is_finite() {
            *lp_state = 0.0;
        }
        let s = if sample.is_finite() { sample } else { 0.0 };
        *lp_state += tilt_coeff * (s - *lp_state);
        let lp = *lp_state;
        let hp = s - lp;
        lp * (1.0 - tone) + hp * tone + s * TILT_EQ_DRY_BLEND
    }

    /// Waveshape a single sample through the selected saturation model and tilt
    /// EQ using precomputed `SaturationParams`.
    #[inline(always)]
    fn shape_sample(sample: f32, params: &SaturationParams, lp_state: &mut f32) -> f32 {
        let clean = if sample.is_finite() { sample } else { 0.0 };
        let biased = clean * params.gain + params.bias;
        let raw_sat = if params.model == SaturationMode::Tube {
            crate::fast_math::fast_tanh(biased)
        } else {
            biased / (1.0 + biased.abs())
        };
        let saturated = (raw_sat - params.dc_comp) * params.makeup;
        Self::tilt_eq(saturated, params.tone, params.tilt_coeff, lp_state)
    }

    /// One-pole DC-blocking high-pass.
    #[inline]
    fn dc_block(sample: f32, dc_state: &mut f32, dc_prev: &mut f32) -> f32 {
        if !dc_state.is_finite() || !dc_prev.is_finite() {
            *dc_state = 0.0;
            *dc_prev = 0.0;
        }
        let s = if sample.is_finite() { sample } else { 0.0 };
        let y = s - *dc_prev + DC_BLOCK_COEFF * *dc_state;
        *dc_prev = s;
        *dc_state = if y.is_finite() { y } else { 0.0 };
        *dc_state
    }

    pub(crate) fn process(
        &mut self,
        inputs: SaturationNodeInputs,
        outputs: &mut SaturationNodeOutputsWriter,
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

        let channels = audio_buf.channels().max(context.channels);
        let os_val = inputs.oversample.base();
        self.oversample = os_val;
        let do_oversample = os_val > 0.5;
        self.model = inputs.model.base();
        let model_idx = self.model_enum();

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(8000.0);
        self.drive_smoother.set_sample_rate(sr);
        self.mix_smoother.set_sample_rate(sr);
        self.tone_smoother.set_sample_rate(sr);
        if !self.smoother_initialized {
            self.drive_smoother.reset(inputs.drive.base());
            self.mix_smoother.reset(inputs.mix.base());
            self.tone_smoother.reset(inputs.tone.base());
            self.smoother_initialized = true;
        }
        self.drive_smoother.set_target(inputs.drive.base());
        self.mix_smoother.set_target(inputs.mix.base());
        self.tone_smoother.set_target(inputs.tone.base());

        let required_channels = channels.max(MAX_CHANNELS);
        if self.tilt_lp_states.len() < required_channels {
            self.tilt_lp_states.resize(required_channels, 0.0);
        }
        if self.dc_state.len() < required_channels {
            self.dc_state.resize(required_channels, 0.0);
        }
        if self.dc_prev_in.len() < required_channels {
            self.dc_prev_in.resize(required_channels, 0.0);
        }

        if do_oversample {
            self.process_with_oversampling(
                &mut audio_buf,
                (channels, frames, model_idx),
                (&inputs.drive, &inputs.mix, &inputs.tone),
            );
        } else {
            self.process_non_oversampled(
                &mut audio_buf,
                model_idx,
                (&inputs.drive, &inputs.mix, &inputs.tone),
            );
        }

        outputs.set_out(audio_buf, pool);
    }

    /// Process with 2× oversampling per channel in stack-safe chunks and per-sample parameter smoothing.
    fn process_with_oversampling(
        &mut self,
        audio_buf: &mut crate::AudioBuffer,
        (channels, frames, model_idx): (usize, usize, SaturationMode),
        (drive_in, mix_in, tone_in): (
            &crate::graph::Param<'_>,
            &crate::graph::Param<'_>,
            &crate::graph::Param<'_>,
        ),
    ) {
        let buffer_channels = audio_buf.channels();
        let valid_frames = audio_buf.frames();
        let frames_to_process = frames.min(valid_frames);
        if frames_to_process == 0 || buffer_channels == 0 {
            return;
        }

        let ensure_frames = frames_to_process.min(OVERSAMPLE_CHUNK_FRAMES);
        self.oversampler.ensure(channels, ensure_frames);
        self.dry_oversampler.ensure(channels, ensure_frames);

        let raw = audio_buf.as_raw_mut();
        let mut drive_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
        let mut mix_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
        let mut tone_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];

        let mut offset = 0usize;
        while offset < frames_to_process {
            let chunk_len = (frames_to_process - offset).min(OVERSAMPLE_CHUNK_FRAMES);
            for i in 0..chunk_len {
                let global_i = offset + i;
                self.drive_smoother.set_target(drive_in.at(global_i));
                self.mix_smoother.set_target(mix_in.at(global_i));
                self.tone_smoother.set_target(tone_in.at(global_i));
                drive_buf[i] = self.drive_smoother.next_value();
                mix_buf[i] = self.mix_smoother.next_value();
                tone_buf[i] = self.tone_smoother.next_value();
            }
            let params_at = |idx: usize| {
                SaturationParams::new(
                    drive_buf[idx],
                    mix_buf[idx],
                    tone_buf[idx],
                    model_idx,
                    TILT_COEFF_2X,
                )
            };

            let raw_start = offset * buffer_channels;
            let raw_end = raw_start + chunk_len * buffer_channels;
            let raw_chunk = &mut raw[raw_start..raw_end];

            if buffer_channels == 2
                && self.tilt_lp_states.len() >= 2
                && self.dc_state.len() >= 2
                && self.dc_prev_in.len() >= 2
                && let [wet_buf, dry_buf, ..] = self.oversample_channel_bufs.as_mut_slice()
            {
                let stereo_len = chunk_len * 2;
                if wet_buf.len() < stereo_len {
                    wet_buf.resize(stereo_len, 0.0);
                }
                if dry_buf.len() < stereo_len {
                    dry_buf.resize(stereo_len, 0.0);
                }
                let mut lp_l = self.tilt_lp_states[0];
                let mut lp_r = self.tilt_lp_states[1];
                let mut os_idx = 0usize;
                let mut last_frame = usize::MAX;
                let mut cur_params = params_at(0);
                let wet_ok = self.oversampler.try_process_stereo_interleaved(
                    raw_chunk,
                    &mut wet_buf[..stereo_len],
                    chunk_len,
                    |l, r| {
                        let frame_idx = (os_idx >> 1).min(chunk_len - 1);
                        os_idx += 1;
                        if frame_idx != last_frame {
                            last_frame = frame_idx;
                            cur_params = params_at(frame_idx);
                        }
                        (
                            Self::shape_sample(l, &cur_params, &mut lp_l),
                            Self::shape_sample(r, &cur_params, &mut lp_r),
                        )
                    },
                );
                let dry_ok = wet_ok
                    && self.dry_oversampler.try_process_stereo_interleaved(
                        raw_chunk,
                        &mut dry_buf[..stereo_len],
                        chunk_len,
                        |l, r| (l, r),
                    );
                if dry_ok {
                    self.tilt_lp_states[0] = lp_l;
                    self.tilt_lp_states[1] = lp_r;
                    let mut dc_s_l = self.dc_state[0];
                    let mut dc_s_r = self.dc_state[1];
                    let mut dc_p_l = self.dc_prev_in[0];
                    let mut dc_p_r = self.dc_prev_in[1];
                    for (i, ((out_pair, dry_pair), wet_pair)) in raw_chunk
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(dry_buf[..stereo_len].as_chunks::<2>().0.iter())
                        .zip(wet_buf[..stereo_len].as_chunks::<2>().0.iter())
                        .enumerate()
                    {
                        let mix = mix_buf[i];
                        let dry_mix = 1.0 - mix;
                        let wet_l = Self::dc_block(wet_pair[0], &mut dc_s_l, &mut dc_p_l);
                        let wet_r = Self::dc_block(wet_pair[1], &mut dc_s_r, &mut dc_p_r);
                        let dry_l = if dry_pair[0].is_finite() {
                            dry_pair[0]
                        } else {
                            0.0
                        };
                        let dry_r = if dry_pair[1].is_finite() {
                            dry_pair[1]
                        } else {
                            0.0
                        };
                        out_pair[0] = dry_l * dry_mix + wet_l * mix;
                        out_pair[1] = dry_r * dry_mix + wet_r * mix;
                    }
                    self.dc_state[0] = dc_s_l;
                    self.dc_state[1] = dc_s_r;
                    self.dc_prev_in[0] = dc_p_l;
                    self.dc_prev_in[1] = dc_p_r;
                    offset += chunk_len;
                    continue;
                }
            }

            let mut ch_bufs = core::mem::take(&mut self.oversample_channel_bufs);
            if ch_bufs.len() < buffer_channels {
                ch_bufs.resize_with(buffer_channels, || vec![0.0; OVERSAMPLE_CHUNK_FRAMES]);
            }
            for ch_buf in &mut ch_bufs {
                if ch_buf.len() < chunk_len {
                    ch_buf.resize(chunk_len, 0.0);
                }
            }
            for (i, frame) in raw_chunk
                .chunks(buffer_channels)
                .enumerate()
                .take(chunk_len)
            {
                for (ch, &sample) in frame.iter().enumerate() {
                    ch_bufs[ch][i] = if sample.is_finite() { sample } else { 0.0 };
                }
            }

            for (ch, ch_buf) in ch_bufs.iter_mut().enumerate().take(buffer_channels) {
                let mut dry_ch_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
                dry_ch_buf[..chunk_len].copy_from_slice(&ch_buf[..chunk_len]);

                let lp_state = &mut self.tilt_lp_states[ch];
                let mut os_idx = 0usize;
                let mut last_frame = usize::MAX;
                let mut cur_params = params_at(0);
                self.oversampler
                    .process_channel(ch, &mut ch_buf[..chunk_len], |s| {
                        let frame_idx = (os_idx >> 1).min(chunk_len - 1);
                        os_idx += 1;
                        if frame_idx != last_frame {
                            last_frame = frame_idx;
                            cur_params = params_at(frame_idx);
                        }
                        Self::shape_sample(s, &cur_params, lp_state)
                    });
                self.dry_oversampler
                    .process_channel(ch, &mut dry_ch_buf[..chunk_len], |s| s);

                let dc_state = &mut self.dc_state[ch];
                let dc_prev = &mut self.dc_prev_in[ch];
                for (i, s) in ch_buf[..chunk_len].iter_mut().enumerate() {
                    let wet_blocked = Self::dc_block(*s, dc_state, dc_prev);
                    let mix = mix_buf[i];
                    let dry_s = if dry_ch_buf[i].is_finite() {
                        dry_ch_buf[i]
                    } else {
                        0.0
                    };
                    *s = dry_s * (1.0 - mix) + wet_blocked * mix;
                }
            }

            for (i, frame) in raw_chunk
                .chunks_mut(buffer_channels)
                .enumerate()
                .take(chunk_len)
            {
                for (ch, sample) in frame.iter_mut().enumerate() {
                    *sample = ch_bufs[ch][i];
                }
            }

            self.oversample_channel_bufs = ch_bufs;
            offset += chunk_len;
        }
    }

    /// Process without oversampling — in-place per frame.
    fn process_non_oversampled(
        &mut self,
        audio_buf: &mut crate::AudioBuffer,
        model: SaturationMode,
        (drive_in, mix_in, tone_in): (
            &crate::graph::Param<'_>,
            &crate::graph::Param<'_>,
            &crate::graph::Param<'_>,
        ),
    ) {
        for (i, frame) in audio_buf.frames_iter_mut().enumerate() {
            self.drive_smoother.set_target(drive_in.at(i));
            self.mix_smoother.set_target(mix_in.at(i));
            self.tone_smoother.set_target(tone_in.at(i));
            let drive = self.drive_smoother.next_value();
            let mix = self.mix_smoother.next_value();
            let tone = self.tone_smoother.next_value();
            let params = SaturationParams::new(drive, mix, tone, model, TILT_COEFF_1X);

            for (ch, sample) in frame.iter_mut().enumerate() {
                let dry = if sample.is_finite() { *sample } else { 0.0 };
                let wet = Self::shape_sample(dry, &params, &mut self.tilt_lp_states[ch]);
                let wet_blocked =
                    Self::dc_block(wet, &mut self.dc_state[ch], &mut self.dc_prev_in[ch]);
                let out_s = dry * (1.0 - params.mix) + wet_blocked * params.mix;
                *sample = if out_s.is_finite() { out_s } else { 0.0 };
            }
        }
    }
}

#[cfg(test)]
mod oversample_chunk_regression_tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    const LARGE_BLOCK_FRAMES: usize = MAX_OVERSAMPLE_BLOCK + 904;
    const TAIL_CHECK_START_FRAME: usize = MAX_OVERSAMPLE_BLOCK + 128;
    const TEST_SR_HZ: f64 = 44_100.0;
    const TEST_TONE_HZ: f32 = 440.0;
    const TEST_AMP: f32 = 0.85;
    const MIN_SATURATION_TAIL_DIFF: f32 = 0.05;

    #[test]
    fn test_oversampled_block_exceeding_4096_frames_processes_tail_without_truncation() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        for channels in [1usize, 2usize] {
            let mut node = SaturationNode::default();
            let mut pool = AudioBufferPool::new();
            let ctx = ProcessContext {
                channels,
                sample_rate: TEST_SR_HZ,
                ..ProcessContext::default()
            };

            let mut in_buf = pool.get_audio_buffer(LARGE_BLOCK_FRAMES, channels);
            let raw_in = in_buf.as_raw_mut();
            for f in 0..LARGE_BLOCK_FRAMES {
                let phase =
                    core::f32::consts::TAU * TEST_TONE_HZ * (f as f32) / (TEST_SR_HZ as f32);
                let val = libm::sinf(phase) * TEST_AMP;
                for ch in 0..channels {
                    raw_in[f * channels + ch] = val;
                }
            }
            let dry_tail: alloc::vec::Vec<f32> =
                raw_in[TAIL_CHECK_START_FRAME * channels..].to_vec();

            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(1.0), // drive
                DataValue::Control(1.0), // mix
                DataValue::Control(0.0), // Tape
                DataValue::Control(0.5), // tone
                DataValue::Control(1.0), // oversample ON
            ]);
            let out = node.process_buffer(batch, LARGE_BLOCK_FRAMES, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output for {channels}ch large oversampled block");
            };
            let out_raw = out_buf.as_raw();
            assert_eq!(out_raw.len(), LARGE_BLOCK_FRAMES * channels);
            assert!(
                out_raw.iter().all(|s| s.is_finite()),
                "Large oversampled block ({channels}ch) emitted non-finite sample"
            );
            let max_tail_diff = out_raw[TAIL_CHECK_START_FRAME * channels..]
                .iter()
                .zip(dry_tail.iter())
                .fold(0.0_f32, |acc, (&wet, &dry)| acc.max((wet - dry).abs()));
            assert!(
                max_tail_diff > MIN_SATURATION_TAIL_DIFF,
                "Frames past 4096 were silently left dry ({channels}ch): max_tail_diff={max_tail_diff}"
            );
            out.return_to_pool(&mut pool);
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
