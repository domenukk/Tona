use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::{ParameterSmoother, lookahead_envelope::LookaheadGainEnvelope},
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{AudioBufferPool, ProcessContext},
    resample::{Downsampler, OversampleMode, Upsampler},
};

/// A look-ahead limiter node that prevents audio signals from exceeding a specified ceiling.
///
/// `makeup` drives the input into the limiter and the output never exceeds `ceiling`. The
/// gain follows a look-ahead envelope (sliding-minimum hold + linear attack ramp + release)
/// that reaches the required reduction exactly when a peak leaves the delay line, so the
/// output clamp is only a safety guard. Optional 2x oversampling limits inter-sample
/// peaks. Bypass crossfades to the delayed dry signal, so latency never changes.
#[derive(Debug)]
#[audio_node]
#[node(name = "Limiter", doc = "docs/modules/limiter.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    ceiling(
        Control,
        min = -24.0,
        max = 0.0,
        default = -0.1,
        unit = "dB",
        doc = "Ceiling (dB)"
    ),
    release(
        Control,
        min = 1.0,
        max = 1000.0,
        default = 100.0,
        unit = "ms",
        doc = "Release (ms)"
    ),
    makeup(
        Control,
        min = 0.0,
        max = 24.0,
        default = 0.0,
        unit = "dB",
        doc = "Makeup Gain (dB)"
    ),
    oversample(
        Control,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Oversampling (0=Off, 1=On)"
    ),
    bypass(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Bypass Limiter (0=Active, 1=Bypassed)"
    ),
    lookahead_ms(
        Control,
        min = 0.0,
        max = 50.0,
        default = 5.0,
        unit = "ms",
        doc = "Lookahead (ms)"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
pub struct LimiterNode {
    /// The maximum output level in decibels.
    #[parameter(default = -0.1, min = -24.0, max = 0.0, label = "Ceiling", unit = "dB")]
    pub ceiling: f32,
    /// The release time in milliseconds.
    #[parameter(
        default = 100.0,
        min = 1.0,
        max = 1000.0,
        label = "Release",
        unit = "ms"
    )]
    pub release: f32,
    /// Makeup gain in decibels applied to the input before limiting.
    #[parameter(default = 0.0, min = 0.0, max = 24.0, label = "Makeup", unit = "dB")]
    pub makeup: f32,
    /// Whether oversampling is enabled.
    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Oversample")]
    pub oversample: f32,
    /// Bypass parameter.
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Bypass")]
    pub bypass: f32,

    /// The look-ahead time in milliseconds.
    #[parameter(default = 5.0, min = 0.0, max = 50.0, label = "Lookahead", unit = "ms")]
    pub lookahead_ms: f32,
    /// The current sample rate.
    pub sample_rate: f32,
    /// Upsamplers for oversampling.
    pub input_upsamplers: Vec<Upsampler>,
    /// Downsamplers for oversampling.
    pub output_downsamplers: Vec<Downsampler>,
    /// Current gain reduction value (linear), used for UI metering.
    pub current_gr: f32,
    /// Delay lines, gain envelope and smoothers run at the processing rate.
    pub core: LimiterCore,
    /// Whether `input_upsamplers` have been checked for initial DC priming.
    pub upsampler_primed: bool,
}

/// Maximum supported channel count (`2` on embedded bare-metal targets, `8` on host).
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
const MAX_CHANNELS: usize = 2;
/// Maximum supported channel count (`2` on embedded bare-metal targets, `8` on host).
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const MAX_CHANNELS: usize = 8;
/// Delay buffer length (per channel) before [`LimiterNode::activate_impl`] sizes it.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
const DEFAULT_LOOKAHEAD_BUF_SIZE: usize = 1024;
/// Delay buffer length (per channel) before [`LimiterNode::activate_impl`] sizes it.
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const DEFAULT_LOOKAHEAD_BUF_SIZE: usize = 8192;
/// Largest look-ahead the `lookahead_ms` port accepts.
const MAX_LOOKAHEAD_MS: f32 = 50.0;
/// Default look-ahead time (ms) on host DAW platforms (`5.0 ms`, `221` samples @ 44.1 kHz).
pub const DEFAULT_HOST_LOOKAHEAD_MS: f32 = 5.0;
/// Low-latency look-ahead time (ms) on embedded hardware (`1.5 ms`, `66` samples @ 44.1 kHz /
/// `72` samples @ 48 kHz with `oversample = 0.0`, keeping pad-to-DAC latency `<= 10.0 ms`).
pub const EMBEDDED_LOW_LATENCY_LOOKAHEAD_MS: f32 = 1.5;
/// Oversampling factor used when `oversample` is on.
const OVERSAMPLE_FACTOR: usize = 2;
/// Resampler phase mode of the oversampling path.
const OVERSAMPLE_MODE: OversampleMode = OversampleMode::MinimumPhaseIir;
/// Measured base-rate impulse-peak delay of the 2x `MinimumPhaseIir` upsampler + downsampler cascade.
const OVERSAMPLE_PEAK_DELAY_SAMPLES: u32 = 4;
/// Control values above this switch `oversample` / `bypass` on.
const SWITCH_THRESHOLD: f32 = 0.5;
const MS_TO_SECONDS: f32 = 0.001;
/// Shortest release accepted when deriving the release coefficient.
const MIN_RELEASE_MS: f32 = 0.1;
/// Lowest linear ceiling (guards the gain computation against a zero ceiling).
const MIN_LIMIT_LINEAR: f32 = 1e-6;
/// Highest linear ceiling (0 dBFS).
const MAX_LIMIT_LINEAR: f32 = 1.0;
const UNITY_GAIN: f32 = 1.0;
/// Time constant of the makeup-gain smoother (2.2 ms, invariant across base & oversampled rates).
const MAKEUP_SMOOTHING_SECONDS: f32 = 0.0022;
/// Time constant of the active ↔ bypass crossfade.
const BYPASS_CROSSFADE_SECONDS: f32 = 0.005;
/// Minimum sample rate floor in Hz avoiding division by zero.
const MIN_SAMPLE_RATE_HZ: f32 = 1.0;
const ACTIVE_MIX: f32 = 0.0;
const BYPASSED_MIX: f32 = 1.0;
/// Fixed base-rate chunk size (frames) for stack-bounded mono/multichannel resampling (`< 1 KiB` stack).
const RESAMPLE_CHUNK_FRAMES: usize = 64;

/// Retunes `smoother` from a physical `time_constant_s` and `sample_rate_hz` while preserving
/// its current and target values.
#[inline]
fn retune_smoother_time_constant(
    smoother: &mut ParameterSmoother,
    time_constant_s: f32,
    sample_rate_hz: f32,
) {
    let sr = if sample_rate_hz.is_finite() {
        sample_rate_hz.max(MIN_SAMPLE_RATE_HZ)
    } else {
        crate::constants::DEFAULT_SAMPLE_RATE
    };
    smoother.set_alpha_from_time_constant_f32(time_constant_s, sr);
}

/// Replaces non-finite samples with silence.
const fn finite_or_zero(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// Per-frame limiting parameters at the processing rate.
#[derive(Clone, Copy)]
struct FrameParams {
    /// Look-ahead delay in processing-rate frames.
    lookahead_frames: usize,
    /// Linear ceiling.
    limit_linear: f32,
}

/// Per-block settings applied before the first frame of a block.
#[derive(Clone, Copy)]
struct BlockSettings {
    lookahead_frames: usize,
    release_coeff: f32,
    makeup_linear: f32,
    bypass_mix: f32,
    processing_rate: f32,
}

/// Look-ahead limiter state at the processing rate (base or oversampled), stereo-linked.
///
/// Public only so `LimiterNode { .., ..LimiterNode::default() }` works outside the crate;
/// its fields stay private.
#[derive(Debug)]
pub struct LimiterCore {
    /// Channel-major delay lines holding the input before makeup.
    delay_lines: Vec<f32>,
    /// Makeup gain applied to each written frame, read back with the delayed frame.
    makeup_delay: Vec<f32>,
    /// Length of each delay line (power of two).
    delay_buffer_size: usize,
    /// Shared write position of all delay lines.
    cursor: usize,
    /// Gain envelope sized to `delay_buffer_size`, so reconfiguring never allocates.
    gain_envelope: LookaheadGainEnvelope,
    makeup_smoother: ParameterSmoother,
    /// 0 = limited output, 1 = delayed dry output.
    bypass_smoother: ParameterSmoother,
    /// Lowest gain applied in the current block (metering).
    min_gain: f32,
    /// Set after construction/reset so the first block starts the smoothers on target.
    fresh: bool,
}

impl LimiterCore {
    fn with_buffer_size(delay_buffer_size: usize) -> Self {
        Self {
            delay_lines: vec![0.0; MAX_CHANNELS * delay_buffer_size],
            makeup_delay: vec![UNITY_GAIN; delay_buffer_size],
            delay_buffer_size,
            cursor: 0,
            gain_envelope: LookaheadGainEnvelope::with_capacity(delay_buffer_size),
            makeup_smoother: ParameterSmoother::new_with_time_constant_f32(
                UNITY_GAIN,
                MAKEUP_SMOOTHING_SECONDS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            bypass_smoother: ParameterSmoother::new_with_time_constant_f32(
                ACTIVE_MIX,
                BYPASS_CROSSFADE_SECONDS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            min_gain: UNITY_GAIN,
            fresh: true,
        }
    }

    /// Longest look-ahead (in processing-rate frames) the delay lines hold.
    const fn max_lookahead_frames(&self) -> usize {
        self.delay_buffer_size - 1
    }

    fn reset(&mut self) {
        self.delay_lines.fill(0.0);
        self.makeup_delay.fill(UNITY_GAIN);
        self.cursor = 0;
        self.gain_envelope.reset();
        self.min_gain = UNITY_GAIN;
        self.fresh = true;
    }

    /// True while the output is (partly) the bypassed dry signal.
    fn bypass_engaged(&self) -> bool {
        self.bypass_smoother.current > ACTIVE_MIX || self.bypass_smoother.target > ACTIVE_MIX
    }

    fn begin_block(&mut self, settings: BlockSettings) {
        let ramp_and_hold = settings.lookahead_frames + 1;
        self.gain_envelope
            .reconfigure(ramp_and_hold, ramp_and_hold, settings.release_coeff);
        retune_smoother_time_constant(
            &mut self.makeup_smoother,
            MAKEUP_SMOOTHING_SECONDS,
            settings.processing_rate,
        );
        retune_smoother_time_constant(
            &mut self.bypass_smoother,
            BYPASS_CROSSFADE_SECONDS,
            settings.processing_rate,
        );
        if self.fresh {
            self.makeup_smoother.set_immediate(settings.makeup_linear);
            self.bypass_smoother.set_immediate(settings.bypass_mix);
            self.fresh = false;
        } else {
            self.makeup_smoother.set_target(settings.makeup_linear);
            self.bypass_smoother.set_target(settings.bypass_mix);
        }
        self.min_gain = UNITY_GAIN;
    }

    /// Limits one frame in place (one sample per channel, at most [`MAX_CHANNELS`]).
    fn process_frame(&mut self, frame: &mut [f32], params: FrameParams) {
        let makeup = self.makeup_smoother.process();
        let mut peak = 0.0_f32;
        for sample in frame.iter_mut() {
            *sample = finite_or_zero(*sample);
            peak = peak.max(sample.abs());
        }
        let driven_peak = peak * makeup;
        let required_gain = if driven_peak > params.limit_linear {
            params.limit_linear / driven_peak
        } else {
            UNITY_GAIN
        };
        let gain = self.gain_envelope.process(required_gain);
        self.min_gain = self.min_gain.min(gain);
        let bypass_mix = self.bypass_smoother.process();

        let size = self.delay_buffer_size;
        let read = (self.cursor + size - params.lookahead_frames) & (size - 1);
        self.makeup_delay[self.cursor] = makeup;
        let wet_gain = self.makeup_delay[read] * gain;
        for (channel, sample) in frame.iter_mut().enumerate() {
            let line = channel * size;
            self.delay_lines[line + self.cursor] = *sample;
            let dry = self.delay_lines[line + read];
            // Safety guard only: the envelope already keeps `dry * wet_gain` under the ceiling.
            let wet = (dry * wet_gain).clamp(-params.limit_linear, params.limit_linear);
            *sample = wet + (dry - wet) * bypass_mix;
        }
        self.cursor = (self.cursor + 1) & (size - 1);
    }

    /// Limits `proc_frames` interleaved frames of `channels` channels in place.
    fn process_interleaved(
        &mut self,
        raw: &mut [f32],
        channels: usize,
        proc_frames: usize,
        params: FrameParams,
    ) {
        for frame in raw[..proc_frames * channels].chunks_exact_mut(channels) {
            self.process_frame(frame, params);
        }
    }
}

/// Removes non-finite samples and, when given, clamps to the safety ceiling.
fn finish_base_rate(samples: &mut [f32], safety_ceiling: Option<f32>) {
    for sample in samples {
        let finite = finite_or_zero(*sample);
        *sample = safety_ceiling.map_or(finite, |ceiling| finite.clamp(-ceiling, ceiling));
    }
}

impl Default for LimiterNode {
    fn default() -> Self {
        Self::with_latency_mode(cfg!(any(target_os = "none", feature = "embedded-dsp")))
    }
}

impl LimiterNode {
    /// Constructs a low-latency (`1.5 ms` look-ahead, `1×` base-rate, `0` FIR group delay)
    /// master limiter tailored for `<= 10 ms` pad-to-DAC embedded groovebox instruments.
    #[must_use]
    pub fn new_low_latency() -> Self {
        Self::with_latency_mode(true)
    }

    fn with_latency_mode(low_latency: bool) -> Self {
        Self {
            ceiling: -0.1,
            release: 100.0,
            makeup: 0.0,
            oversample: if low_latency { 0.0 } else { 1.0 },
            bypass: 0.0,
            lookahead_ms: if low_latency {
                EMBEDDED_LOW_LATENCY_LOOKAHEAD_MS
            } else {
                DEFAULT_HOST_LOOKAHEAD_MS
            },
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            input_upsamplers: (0..MAX_CHANNELS)
                .map(|_| Upsampler::new_with_mode(OVERSAMPLE_MODE))
                .collect(),
            output_downsamplers: (0..MAX_CHANNELS)
                .map(|_| Downsampler::new_with_mode(OVERSAMPLE_MODE))
                .collect(),
            current_gr: UNITY_GAIN,
            core: LimiterCore::with_buffer_size(DEFAULT_LOOKAHEAD_BUF_SIZE),
            upsampler_primed: false,
        }
    }

    fn upsample_inputs(
        &mut self,
        audio_in: &crate::graph::AudioBuffer,
        proc_frames: usize,
        frames: usize,
        channels: usize,
        pool: &mut AudioBufferPool,
    ) -> crate::graph::AudioBuffer {
        const DC_PRIME_MIN_FRAMES: usize = 4;
        const DC_PRIME_REL_TOL: f32 = 0.05;
        let mut up = pool.get_audio_buffer(proc_frames, channels);
        let in_raw = audio_in.as_raw();
        if !self.upsampler_primed && in_raw.len() >= channels {
            for (ch, upsampler) in self.input_upsamplers.iter_mut().enumerate().take(channels) {
                let x0 = in_raw[ch];
                let near_dc = frames >= DC_PRIME_MIN_FRAMES
                    && x0.is_finite()
                    && x0 != 0.0
                    && (1..DC_PRIME_MIN_FRAMES).all(|f| {
                        let xf = in_raw.get(f * channels + ch).copied().unwrap_or(0.0);
                        xf.is_finite() && (xf - x0).abs() <= DC_PRIME_REL_TOL * x0.abs().max(1e-4)
                    });
                if near_dc {
                    upsampler.prime_dc(x0);
                }
            }
            self.upsampler_primed = true;
        } else if !in_raw.is_empty() {
            self.upsampler_primed = true;
        }
        let up_raw = up.as_raw_mut();
        if channels == 2
            && proc_frames == frames * 2
            && let [up_l, up_r, ..] = self.input_upsamplers.as_mut_slice()
            && Upsampler::try_process_stereo_interleaved(up_l, up_r, in_raw, up_raw, frames)
        {
            return up;
        }

        Self::upsample_channels_chunked(
            &mut self.input_upsamplers,
            in_raw,
            up_raw,
            frames,
            channels,
        );
        up
    }

    #[inline(never)]
    fn upsample_channels_chunked(
        upsamplers: &mut [Upsampler],
        in_raw: &[f32],
        up_raw: &mut [f32],
        frames: usize,
        channels: usize,
    ) {
        let mut mono_in = [0.0f32; RESAMPLE_CHUNK_FRAMES];
        let mut mono_out = [0.0f32; RESAMPLE_CHUNK_FRAMES * OVERSAMPLE_FACTOR];
        let mut frame_offset = 0usize;
        while frame_offset < frames {
            let chunk_frames = (frames - frame_offset).min(RESAMPLE_CHUNK_FRAMES);
            let chunk_proc = chunk_frames * OVERSAMPLE_FACTOR;
            let out_offset = frame_offset * OVERSAMPLE_FACTOR;
            for ch in 0..channels {
                for (i, sample) in mono_in.iter_mut().enumerate().take(chunk_frames) {
                    *sample = in_raw
                        .get((frame_offset + i) * channels + ch)
                        .copied()
                        .unwrap_or(0.0);
                }
                if let Some(up) = upsamplers.get_mut(ch) {
                    up.process_block(&mono_in[..chunk_frames], &mut mono_out[..chunk_proc]);
                } else {
                    mono_out[..chunk_proc].fill(0.0);
                }
                for (i, &sample) in mono_out.iter().enumerate().take(chunk_proc) {
                    let idx = (out_offset + i) * channels + ch;
                    if idx < up_raw.len() {
                        up_raw[idx] = sample;
                    }
                }
            }
            frame_offset += chunk_frames;
        }
    }

    fn downsample_outputs(
        &mut self,
        work_buffer: &crate::graph::AudioBuffer,
        frames: usize,
        proc_frames: usize,
        channels: usize,
        pool: &mut AudioBufferPool,
    ) -> crate::graph::AudioBuffer {
        let mut down = pool.get_audio_buffer(frames, channels);
        let work_raw = work_buffer.as_raw();
        let down_raw = down.as_raw_mut();
        if channels == 2
            && proc_frames == frames * 2
            && let [down_l, down_r, ..] = self.output_downsamplers.as_mut_slice()
            && Downsampler::try_process_stereo_interleaved(
                down_l, down_r, work_raw, down_raw, frames,
            )
        {
            return down;
        }

        Self::downsample_channels_chunked(
            &mut self.output_downsamplers,
            work_raw,
            down_raw,
            frames,
            channels,
        );
        down
    }

    #[inline(never)]
    fn downsample_channels_chunked(
        downsamplers: &mut [Downsampler],
        work_raw: &[f32],
        down_raw: &mut [f32],
        frames: usize,
        channels: usize,
    ) {
        let mut mono_in = [0.0f32; RESAMPLE_CHUNK_FRAMES * OVERSAMPLE_FACTOR];
        let mut mono_out = [0.0f32; RESAMPLE_CHUNK_FRAMES];
        let mut frame_offset = 0usize;
        while frame_offset < frames {
            let chunk_frames = (frames - frame_offset).min(RESAMPLE_CHUNK_FRAMES);
            let chunk_proc = chunk_frames * OVERSAMPLE_FACTOR;
            let in_offset = frame_offset * OVERSAMPLE_FACTOR;
            for ch in 0..channels {
                for (i, sample) in mono_in.iter_mut().enumerate().take(chunk_proc) {
                    *sample = work_raw
                        .get((in_offset + i) * channels + ch)
                        .copied()
                        .unwrap_or(0.0);
                }
                if let Some(down) = downsamplers.get_mut(ch) {
                    down.process_block(&mono_in[..chunk_proc], &mut mono_out[..chunk_frames]);
                } else {
                    mono_out[..chunk_frames].fill(0.0);
                }
                for (i, &sample) in mono_out.iter().enumerate().take(chunk_frames) {
                    let idx = (frame_offset + i) * channels + ch;
                    if idx < down_raw.len() {
                        down_raw[idx] = sample;
                    }
                }
            }
            frame_offset += chunk_frames;
        }
    }

    /// Pre-allocates all internal buffers, the gain envelope and resamplers.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sample_rate = crate::fast_math::sample_rate_f32(sample_rate);
        let required_buffer_size = if cfg!(any(
            target_os = "none",
            all(feature = "embedded-dsp", not(test))
        )) {
            DEFAULT_LOOKAHEAD_BUF_SIZE
        } else {
            let max_lookahead_frames = MissingFloatExt::ceil(
                MAX_LOOKAHEAD_MS * MS_TO_SECONDS * self.sample_rate * OVERSAMPLE_FACTOR as f32,
            ) as usize;
            (max_lookahead_frames + 1)
                .next_power_of_two()
                .max(DEFAULT_LOOKAHEAD_BUF_SIZE)
        };
        if self.input_upsamplers.len() < MAX_CHANNELS {
            self.input_upsamplers
                .resize_with(MAX_CHANNELS, || Upsampler::new_with_mode(OVERSAMPLE_MODE));
        }
        if self.output_downsamplers.len() < MAX_CHANNELS {
            self.output_downsamplers
                .resize_with(MAX_CHANNELS, || Downsampler::new_with_mode(OVERSAMPLE_MODE));
        }
        if self.core.delay_buffer_size != required_buffer_size {
            self.core = LimiterCore::with_buffer_size(required_buffer_size);
        }
        self.reset_impl();
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::SetBypass(b) = message {
            self.bypass = if b { BYPASSED_MIX } else { ACTIVE_MIX };
        }
    }

    /// Oversampling factor selected by the `oversample` control.
    fn oversample_factor(&self) -> usize {
        if self.oversample > SWITCH_THRESHOLD {
            OVERSAMPLE_FACTOR
        } else {
            1
        }
    }

    /// Look-ahead in base-rate frames, limited to what the delay lines hold at the
    /// current oversampling factor (the same value drives processing and latency).
    fn lookahead_base_frames(&self) -> usize {
        let requested =
            (self.lookahead_ms.clamp(0.0, MAX_LOOKAHEAD_MS) * MS_TO_SECONDS * self.sample_rate)
                .fast_round()
                .max(0.0) as usize;
        requested.min(self.core.max_lookahead_frames() / self.oversample_factor())
    }

    /// Linear ceiling within `[MIN_LIMIT_LINEAR, MAX_LIMIT_LINEAR]`.
    fn limit_linear(&self) -> f32 {
        let linear = crate::fast_math::db_to_linear(self.ceiling);
        if linear.is_nan() {
            MAX_LIMIT_LINEAR
        } else {
            linear.clamp(MIN_LIMIT_LINEAR, MAX_LIMIT_LINEAR)
        }
    }

    /// Linear makeup gain (unity for non-finite or non-positive values).
    fn makeup_linear(&self) -> f32 {
        let linear = crate::fast_math::db_to_linear(self.makeup);
        if linear.is_finite() && linear > 0.0 {
            linear
        } else {
            UNITY_GAIN
        }
    }

    const fn read_inputs(&mut self, inputs: &LimiterNodeInputs, context: &ProcessContext<'_>) {
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        self.ceiling = inputs.ceiling.base();
        self.release = inputs.release.base();
        self.makeup = inputs.makeup.base();
        self.oversample = inputs.oversample.base();
        self.bypass = inputs.bypass.base();
        self.lookahead_ms = inputs.lookahead_ms.base().clamp(0.0, MAX_LOOKAHEAD_MS);
    }

    pub(crate) fn process(
        &mut self,
        inputs: LimiterNodeInputs,
        outputs: &mut LimiterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.read_inputs(&inputs, context);

        let mut audio_in = if let Some(mut b) = inputs.r#in {
            b.bake_gain();
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, context.channels)
        };
        let channels = audio_in.channels();
        audio_in.ensure_size(frames, channels);
        if channels == 0 || channels > MAX_CHANNELS {
            crate::logging::warn!(
                "LimiterNode supports 1..={MAX_CHANNELS} channels, got {channels}; passing through"
            );
            outputs.set_out(audio_in, pool);
            return;
        }

        let factor = self.oversample_factor();
        let processing_rate = self.sample_rate * factor as f32;
        let params = FrameParams {
            lookahead_frames: self.lookahead_base_frames() * factor,
            limit_linear: self.limit_linear(),
        };
        self.core.begin_block(BlockSettings {
            lookahead_frames: params.lookahead_frames,
            release_coeff: crate::fast_math::fast_exp(
                -1.0 / (processing_rate * self.release.max(MIN_RELEASE_MS) * MS_TO_SECONDS),
            ),
            makeup_linear: self.makeup_linear(),
            bypass_mix: if self.bypass > SWITCH_THRESHOLD {
                BYPASSED_MIX
            } else {
                ACTIVE_MIX
            },
            processing_rate,
        });

        let output = if factor == 1 {
            self.core
                .process_interleaved(audio_in.as_raw_mut(), channels, frames, params);
            audio_in
        } else {
            self.process_oversampled(audio_in, frames, channels, params, pool)
        };
        self.current_gr = self.core.min_gain;
        outputs.set_out(output, pool);
    }

    /// Runs the limiter at 2x and returns the base-rate output, clamped to the ceiling as a
    /// last inter-sample safety guard unless the dry (bypassed) signal is mixed in.
    fn process_oversampled(
        &mut self,
        mut audio_in: crate::graph::AudioBuffer,
        frames: usize,
        channels: usize,
        params: FrameParams,
        pool: &mut AudioBufferPool,
    ) -> crate::graph::AudioBuffer {
        let core = &mut self.core;
        if channels == 2
            && audio_in.as_raw().len() >= frames * 2
            && let ([up_l, up_r, ..], [down_l, down_r, ..]) = (
                self.input_upsamplers.as_mut_slice(),
                self.output_downsamplers.as_mut_slice(),
            )
            && Downsampler::try_process_stereo_interleaved_fused_in_place(
                (up_l, up_r),
                (down_l, down_r),
                audio_in.as_raw_mut(),
                frames,
                |left, right| {
                    let mut frame = [left, right];
                    core.process_frame(&mut frame, params);
                    frame.into()
                },
            )
        {
            let safety_ceiling = (!core.bypass_engaged()).then_some(params.limit_linear);
            finish_base_rate(&mut audio_in.as_raw_mut()[..frames * 2], safety_ceiling);
            return audio_in;
        }

        let proc_frames = frames * OVERSAMPLE_FACTOR;
        let mut work_buffer = self.upsample_inputs(&audio_in, proc_frames, frames, channels, pool);
        pool.return_audio_buffer(audio_in);
        self.core
            .process_interleaved(work_buffer.as_raw_mut(), channels, proc_frames, params);
        let mut down = self.downsample_outputs(&work_buffer, frames, proc_frames, channels, pool);
        pool.return_audio_buffer(work_buffer);
        let safety_ceiling = (!self.core.bypass_engaged()).then_some(params.limit_linear);
        finish_base_rate(&mut down.as_raw_mut()[..frames * channels], safety_ceiling);
        down
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        Some(crate::status::StatusUpdate::CompressorMeters([
            1.0,
            1.0,
            1.0,
            self.current_gr,
        ]))
    }

    /// Look-ahead delay plus the oversampling group delay, in base-rate samples. Bypass
    /// runs through the same delay, so the value holds in every state.
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        let resampler_delay = if self.oversample_factor() == OVERSAMPLE_FACTOR {
            OVERSAMPLE_PEAK_DELAY_SAMPLES
        } else {
            0
        };
        self.lookahead_base_frames() as u32 + resampler_delay
    }
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Returns the tail length in samples (latency + release time).
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        let release_samples = (self.release * MS_TO_SECONDS * self.sample_rate).fast_round() as u32;
        self.latency_samples_impl().saturating_add(release_samples)
    }

    /// Resets all internal DSP state (delay lines, gain envelope, smoothers, resamplers)
    /// without changing parameter values.
    pub fn reset_impl(&mut self) {
        self.core.reset();
        self.current_gr = UNITY_GAIN;
        self.upsampler_primed = false;
        for up in &mut self.input_upsamplers {
            *up = Upsampler::new_with_mode(OVERSAMPLE_MODE);
        }
        for down in &mut self.output_downsamplers {
            *down = Downsampler::new_with_mode(OVERSAMPLE_MODE);
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;

    const TEST_SAMPLE_RATE: f32 = 44_100.0;
    const TEST_RELEASE_MS: f32 = 100.0;
    const TEST_LOOKAHEAD_MS: f32 = 5.0;

    /// Default `LimiterNode` at `sample_rate` without oversampling.
    fn make_limiter(sample_rate: f32) -> LimiterNode {
        LimiterNode {
            ceiling: -0.1,
            release: TEST_RELEASE_MS,
            makeup: 0.0,
            oversample: 0.0,
            lookahead_ms: TEST_LOOKAHEAD_MS,
            sample_rate,
            ..Default::default()
        }
    }

    /// Runs one block straight through the limiter core.
    fn limit_block(
        limiter: &mut LimiterNode,
        buf: &mut [f32],
        lookahead_frames: usize,
        ceiling_db: f32,
    ) {
        let rate = limiter.sample_rate;
        limiter.core.begin_block(BlockSettings {
            lookahead_frames,
            release_coeff: crate::fast_math::fast_exp(
                -1.0 / (rate * TEST_RELEASE_MS * MS_TO_SECONDS),
            ),
            makeup_linear: UNITY_GAIN,
            bypass_mix: ACTIVE_MIX,
            processing_rate: rate,
        });
        let params = FrameParams {
            lookahead_frames,
            limit_linear: crate::fast_math::db_to_linear(ceiling_db),
        };
        limiter.core.process_interleaved(buf, 1, buf.len(), params);
    }

    #[test]
    fn test_limiter_hard_ceiling_enforced() {
        let mut limiter = make_limiter(TEST_SAMPLE_RATE);
        let ceiling_db = -1.0_f32;
        let limit_linear = crate::fast_math::db_to_linear(ceiling_db);
        let mut buf = vec![2.0_f32; 512];
        limit_block(&mut limiter, &mut buf, 0, ceiling_db);
        for (i, &sample) in buf.iter().enumerate() {
            assert!(
                sample.abs() <= limit_linear * (1.0 + 1e-6),
                "Sample {i} = {sample} exceeds ceiling {limit_linear}"
            );
        }
    }

    #[test]
    fn test_limiter_attack_reduces_gain() {
        let mut limiter = make_limiter(TEST_SAMPLE_RATE);
        let mut buf = vec![1.0_f32; 256];
        limit_block(&mut limiter, &mut buf, 0, -6.0);
        assert!(
            limiter.core.min_gain < 0.6,
            "Gain reduction should be active: min_gain = {}",
            limiter.core.min_gain
        );
    }

    #[test]
    fn test_limiter_lookahead_gain_reaches_target_when_peak_is_emitted() {
        const LOOKAHEAD_FRAMES: usize = 64;
        const STEP_AT: usize = 100;
        let mut limiter = make_limiter(TEST_SAMPLE_RATE);
        let ceiling_db = -6.0_f32;
        let limit_linear = crate::fast_math::db_to_linear(ceiling_db);
        let mut buf: Vec<f32> = (0..512)
            .map(|i| if i < STEP_AT { 0.1 } else { 1.0 })
            .collect();
        limit_block(&mut limiter, &mut buf, LOOKAHEAD_FRAMES, ceiling_db);
        let emitted = STEP_AT + LOOKAHEAD_FRAMES;
        for (i, &sample) in buf.iter().enumerate().skip(emitted) {
            assert!(
                sample <= limit_linear * (1.0 + 1e-5),
                "sample {i} = {sample} exceeds {limit_linear}"
            );
        }
        let pre_peak_step = buf[STEP_AT..emitted]
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(pre_peak_step < 0.01, "attack ramp steps by {pre_peak_step}");
    }

    #[test]
    fn test_limiter_release_restores_gain() {
        const QUIET: f32 = 0.1;
        let mut limiter = make_limiter(TEST_SAMPLE_RATE);
        let mut loud = vec![1.0_f32; 256];
        limit_block(&mut limiter, &mut loud, 0, -6.0);
        let mut quiet = vec![QUIET; 22_050];
        limit_block(&mut limiter, &mut quiet, 0, -6.0);
        let first = quiet[0];
        let last = quiet[quiet.len() - 1];
        assert!(
            first < QUIET * 0.9,
            "gain must still be reduced right after the burst: {first}"
        );
        assert!(
            (last - QUIET).abs() < QUIET * 0.01,
            "gain must recover to unity: {last}"
        );
    }

    #[test]
    fn test_limiter_lookahead_introduces_latency() {
        let limiter = make_limiter(TEST_SAMPLE_RATE);
        let latency = limiter.latency_samples_impl();
        // 5ms at 44100Hz = ~221 samples
        assert!(
            latency > 200 && latency < 250,
            "Expected ~221 samples latency for 5ms lookahead, got {latency}"
        );
    }

    #[test]
    fn test_limiter_reset_clears_state() {
        let mut limiter = make_limiter(TEST_SAMPLE_RATE);
        let mut loud = vec![1.0_f32; 1024];
        limit_block(&mut limiter, &mut loud, 32, -6.0);
        limiter.current_gr = 0.2;

        limiter.reset_impl();

        assert_eq!(limiter.current_gr, 1.0);
        assert!(limiter.core.delay_lines.iter().all(|&s| s == 0.0));
        assert_eq!(limiter.core.cursor, 0);
        assert!(limiter.core.fresh);
        let mut quiet = vec![0.1_f32; 64];
        limit_block(&mut limiter, &mut quiet, 0, -6.0);
        assert!(
            (quiet[63] - 0.1).abs() < 1e-6,
            "envelope must restart at unity"
        );
    }

    #[test]
    fn test_limiter_tail_includes_release() {
        let mut limiter = make_limiter(TEST_SAMPLE_RATE);
        limiter.release = 200.0; // 200ms release
        let tail = limiter.tail_samples_impl();
        // ~221 lookahead + ~8820 release = ~9041
        assert!(tail > 8000, "Tail should include release time, got {tail}");
    }

    #[test]
    fn test_limiter_50ms_lookahead_at_96khz_and_makeup_smoother_steps() {
        use crate::graph::{DataBatch, DataValue, GraphNode};
        let mut pool = AudioBufferPool::new();
        let mut limiter = LimiterNode::default();
        limiter.activate_impl(96_000.0, 128);
        assert!(
            limiter.core.delay_buffer_size >= 16_384,
            "activate_impl at 96kHz must pre-allocate for 50ms 2x oversampled lookahead"
        );
        assert!(limiter.core.gain_envelope.capacity_samples() >= 9_601);

        let ctx = ProcessContext::new(96_000.0, 2, 0);
        let make_batch = |pool: &mut AudioBufferPool, makeup_db: f32| {
            let mut in_buf = pool.get_audio_buffer(128, 2);
            in_buf.as_raw_mut().fill(0.1);
            DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(-0.1),      // ceiling
                DataValue::Control(100.0),     // release
                DataValue::Control(makeup_db), // makeup
                DataValue::Control(1.0),       // oversample
                DataValue::Control(0.0),       // bypass
                DataValue::Control(50.0),      // lookahead_ms = 50.0
            ])
        };
        let first = make_batch(&mut pool, 0.0);
        let out = limiter.process_buffer(first, 128, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
        let second = make_batch(&mut pool, 12.0);
        let out = limiter.process_buffer(second, 128, &mut pool, &ctx);
        assert_eq!(
            out.len(),
            1,
            "50ms lookahead at 96kHz must produce output batch"
        );
        assert!(
            limiter.core.makeup_smoother.current > 1.05,
            "makeup_smoother must advance per frame, got {}",
            limiter.core.makeup_smoother.current
        );
        assert_eq!(
            limiter.latency_samples_impl(),
            4_800 + OVERSAMPLE_PEAK_DELAY_SAMPLES
        );
        out.return_to_pool(&mut pool);
    }

    #[test]
    fn test_limiter_lookahead_holds_peak_without_premature_release() {
        use crate::graph::{DataBatch, DataValue, GraphNode};
        let sr = 44_100.0;
        let frames = 800;
        let ceiling_db = -6.0_f32;
        let limit_linear = crate::fast_math::db_to_linear(ceiling_db);

        let mut pool = AudioBufferPool::new();
        let mut limiter = LimiterNode::default();
        limiter.activate_impl(f64::from(sr), frames);

        let mut in_buf = pool.get_audio_buffer(frames, 2);
        let raw_in = in_buf.as_raw_mut();
        for i in 0..frames {
            let val = if (100..116).contains(&i) {
                let k = (i - 100) as f32;
                2.0 * crate::fast_math::fast_sin(core::f32::consts::PI * k / 16.0)
            } else {
                0.40
            };
            raw_in[i * 2] = val;
            raw_in[i * 2 + 1] = val;
        }

        let ctx = ProcessContext::new(sr, 2, 0);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(ceiling_db), // ceiling (-6 dB)
            DataValue::Control(5.0),        // fast 5 ms release
            DataValue::Control(0.0),        // 0 dB makeup
            DataValue::Control(0.0),        // 1x to isolate lookahead detector
            DataValue::Control(0.0),        // active
            DataValue::Control(5.0),        // 5 ms lookahead (~221 samples)
        ]);
        let out = limiter.process_buffer(batch, frames, &mut pool, &ctx);
        let out_raw = out[0].as_audio().expect("audio output").as_raw();

        let lookahead = limiter.latency_samples_impl() as usize;
        let burst_start = 100 + lookahead;
        let burst_end = 116 + lookahead;
        let mut pinned_at_ceiling = 0usize;
        for i in burst_start..burst_end {
            let l = out_raw[i * 2].abs();
            assert!(
                l <= limit_linear + 1e-4,
                "Frame {i} exceeded ceiling: {l} > {limit_linear}"
            );
            if (limit_linear - l).abs() < 1e-4 {
                pinned_at_ceiling += 1;
            }
        }
        assert!(
            pinned_at_ceiling <= 3,
            "Premature release during lookahead flat-topped {pinned_at_ceiling}/16 samples of smooth half-sine transient at hard clamp"
        );
        out.return_to_pool(&mut pool);
    }

    #[test]
    fn test_limiter_new_low_latency_reports_sub_2ms_latency_and_clamps_peaks() {
        use crate::graph::{DataBatch, DataValue, GraphNode};

        let mut pool = AudioBufferPool::new();
        let mut limiter = LimiterNode::new_low_latency();
        assert!((limiter.lookahead_ms - EMBEDDED_LOW_LATENCY_LOOKAHEAD_MS).abs() < 1e-6);
        assert_eq!(limiter.oversample, 0.0);

        limiter.activate_impl(44_100.0, 128);
        assert_eq!(limiter.latency_samples_impl(), 66);
        limiter.activate_impl(48_000.0, 128);
        assert_eq!(limiter.latency_samples_impl(), 72);

        let frames = 256;
        let ceiling_db = -3.0_f32;
        let limit_linear = crate::fast_math::db_to_linear(ceiling_db);
        let mut in_buf = pool.get_audio_buffer(frames, 2);
        in_buf.as_raw_mut().fill(1.8);
        let ctx = ProcessContext::new(48_000.0, 2, 0);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(ceiling_db),
            DataValue::Control(50.0),
            DataValue::Control(0.0),
            DataValue::Control(limiter.oversample),
            DataValue::Control(0.0),
            DataValue::Control(limiter.lookahead_ms),
        ]);
        let out = limiter.process_buffer(batch, frames, &mut pool, &ctx);
        let out_raw = out[0].as_audio().expect("audio output").as_raw();
        for (idx, &s) in out_raw.iter().enumerate() {
            assert!(
                s.abs() <= limit_linear + 1e-4,
                "low-latency limiter sample {idx} exceeded ceiling: {s} > {limit_linear}"
            );
        }
        out.return_to_pool(&mut pool);
    }
}
