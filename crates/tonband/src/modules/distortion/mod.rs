use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::ext::FastMathExt,
    graph::{AudioBufferPool, GraphParameterSmoother, ProcessContext},
    resample::ChannelOversampler,
};

const EMBEDDED_BUILD: bool = cfg!(any(target_os = "none", feature = "embedded-dsp"));
/// Maximum number of channels supported by the pre-allocated oversample buffers.
const MAX_OVERSAMPLE_CHANNELS: usize = if EMBEDDED_BUILD { 2 } else { 16 };
/// Maximum number of channels supported by per-channel scalar state vectors.
const MAX_STATE_CHANNELS: usize = 8;
/// Stack-safe frame chunk size used during 2× oversampled processing (1 KiB on stack).
const OVERSAMPLE_CHUNK_FRAMES: usize = 64;
/// Maximum block size (frames) supported by pre-allocated oversample buffers.
const MAX_OVERSAMPLE_BLOCK: usize = if EMBEDDED_BUILD {
    OVERSAMPLE_CHUNK_FRAMES
} else {
    4096
};
/// Minimum clamped sample rate (Hz) for DC blocker coefficient calculation.
const MIN_DISTORTION_SAMPLE_RATE_HZ: f32 = 8_000.0;
/// Unit full-scale bound for post-DC-blocker wet waveshaper modes (matching `WavefolderNode`).
const WET_UNIT_LIMIT: f32 = 1.0;
/// Bitcrusher mode bit-depth clamp bounds and default fallback.
const MIN_BITCRUSH_BITS: f32 = 1.0;
const MAX_BITCRUSH_BITS: f32 = 24.0;
const DEFAULT_BITCRUSH_BITS: f32 = 8.0;
/// Bitcrusher mode minimum downsample factor.
const MIN_BITCRUSH_DOWNSAMPLE: f32 = 1.0;
/// Threshold above which `oversample` enables 2× polyphase IIR oversampling.
const OVERSAMPLE_ON_THRESHOLD: f32 = 0.5;
/// Group delay (in base-rate samples) of the 2× `ChannelOversampler` cascade.
const OVERSAMPLER_LATENCY_SAMPLES: u32 = 2;
/// `mix` ceiling below which dry passthrough bypasses oversampler group-delay coloration.
const DRY_MIX_PASSTROUGH_EPS: f32 = 1.0e-7;
/// Reciprocal of the `mix` ramp knee (`0.05`) over which dry transitions smoothly to phase-aligned delay.
const INV_DRY_ALIGN_MIX_KNEE: f32 = 20.0;
const SMOOTHSTEP_THREE: f32 = 3.0;
const SMOOTHSTEP_TWO: f32 = 2.0;

/// An audio node that applies waveshaping distortion to an audio signal.
///
/// Supports optional 2× oversampling to reduce aliasing artifacts introduced
/// by the non-linear `tanh` waveshaping. When oversampling is enabled, the
/// input is upsampled, distorted at the higher rate, then downsampled.
/// All oversample buffers are pre-allocated to avoid real-time allocations.
#[audio_node]
#[node(name = "Distortion", doc = "docs/modules/distortion.md")]
#[inputs(
    r#in(Audio, required, doc = "Mono/Stereo Input"),
    mode(
        Control,
        default = 0.0,
        min = 0.0,
        max = 9.0,
        labels = [
            "tanh",
            "overdrive",
            "foldback",
            "bitcrush",
            "soft",
            "hard",
            "asymmetric",
            "rectify",
            "tube",
            "fuzz"
        ],
        doc = "Mode: 0=Tanh, 1=Overdrive, 2=Wavefolder, 3=Bitcrusher"
    ),
    drive(
        Control,
        Audio,
        default = 0.5,
        min = 0.0,
        max = 20.0,
        doc = "Drive amount (Tanh: 0-1, Overdrive: 1-20, Wavefolder: 1-8)"
    ),
    mix(Control, Audio, default = 1.0, min = 0.0, max = 1.0, doc = "Mix (0-1)"),
    gain(
        Control,
        Audio,
        default = 1.0,
        min = 0.0,
        max = 2.0,
        doc = "Output Gain"
    ),
    oversample(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        boolean,
        doc = "Oversampling (0=Off, 1=On)"
    ),
    tone(
        Control,
        Audio,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Tone low-pass filter (Overdrive mode)"
    ),
    symmetry(
        Control,
        Audio,
        default = 0.0,
        min = -1.0,
        max = 1.0,
        doc = "Symmetry offset (Wavefolder mode)"
    ),
    bits(
        Control,
        Audio,
        default = 8.0,
        min = 1.0,
        max = 24.0,
        doc = "Bit depth (Bitcrusher mode)"
    ),
    downsample(
        Control,
        Audio,
        default = 1.0,
        min = 1.0,
        max = 32.0,
        doc = "Downsample factor (Bitcrusher mode)"
    )
)]
#[outputs(out(Audio, required, doc = "Mono/Stereo Output"))]
#[derive(Debug, Clone)]
pub struct DistortionNode {
    pub mode: f32,
    pub drive: f32,
    pub mix: f32,
    pub gain: f32,
    pub oversample: f32,
    pub tone: f32,
    pub symmetry: f32,
    pub bits: f32,
    pub downsample: f32,
    pub oversampler: ChannelOversampler,
    pub dry_oversampler: ChannelOversampler,
    pub lp_states: Vec<f32>,
    pub bc_counter: f32,
    pub bc_held_samples: Vec<f32>,
    pub drive_smoother: GraphParameterSmoother,
    pub mix_smoother: GraphParameterSmoother,
    pub gain_smoother: GraphParameterSmoother,
    pub smoother_initialized: bool,
    pub dc_state: Vec<f32>,
    pub dc_prev_in: Vec<f32>,
}

impl Default for DistortionNode {
    fn default() -> Self {
        Self {
            mode: 0.0,
            drive: 0.5,
            mix: 1.0,
            gain: 1.0,
            oversample: if cfg!(not(feature = "embedded-dsp")) {
                1.0
            } else {
                0.0
            },
            tone: 0.5,
            symmetry: 0.0,
            bits: 8.0,
            downsample: 1.0,
            oversampler: ChannelOversampler::new(MAX_OVERSAMPLE_CHANNELS, MAX_OVERSAMPLE_BLOCK),
            dry_oversampler: ChannelOversampler::new(MAX_OVERSAMPLE_CHANNELS, MAX_OVERSAMPLE_BLOCK),
            lp_states: vec![0.0; MAX_STATE_CHANNELS],
            bc_counter: 0.0,
            bc_held_samples: vec![0.0; MAX_STATE_CHANNELS],
            drive_smoother: GraphParameterSmoother::new(0.5),
            mix_smoother: GraphParameterSmoother::new(1.0),
            gain_smoother: GraphParameterSmoother::new(1.0),
            smoother_initialized: false,
            dc_state: vec![0.0; MAX_STATE_CHANNELS],
            dc_prev_in: vec![0.0; MAX_STATE_CHANNELS],
        }
    }
}

/// Immutable DSP parameters for a single distortion block.
struct DistortionParams {
    mode: usize,
    tone: f32,
    symmetry: f32,
    dc_r: f32,
}

impl DistortionNode {
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.mode as usize != 3 && self.oversample > OVERSAMPLE_ON_THRESHOLD {
            OVERSAMPLER_LATENCY_SAMPLES
        } else {
            0
        }
    }

    pub fn activate_impl(&mut self, _sr: f64, frames: usize) {
        let max_channels = MAX_STATE_CHANNELS;
        if self.lp_states.len() < max_channels {
            self.lp_states.resize(max_channels, 0.0);
            self.bc_held_samples.resize(max_channels, 0.0);
            self.dc_state.resize(max_channels, 0.0);
            self.dc_prev_in.resize(max_channels, 0.0);
        }
        let os_channels = if EMBEDDED_BUILD {
            MAX_OVERSAMPLE_CHANNELS
        } else {
            MAX_STATE_CHANNELS
        };
        let os_frames = if EMBEDDED_BUILD {
            frames.min(OVERSAMPLE_CHUNK_FRAMES)
        } else {
            frames
        };
        self.oversampler.ensure(os_channels, os_frames);
        self.dry_oversampler.ensure(os_channels, os_frames);
        self.reset_impl();
    }
    pub fn reset_impl(&mut self) {
        self.bc_counter = 0.0;
        self.lp_states.fill(0.0);
        self.bc_held_samples.fill(0.0);
        self.dc_state.fill(0.0);
        self.dc_prev_in.fill(0.0);
        self.oversampler.reset();
        self.dry_oversampler.reset();
        self.smoother_initialized = false;
    }

    #[inline]
    #[must_use]
    fn tanh_drive_factor(drive: f32) -> f32 {
        const TANH_LINEAR_SLOPE: f32 = 0.35;
        const TANH_CUBIC_SLOPE: f32 = 2.85;
        const TANH_UNIT_GAIN: f32 = 1.0 + TANH_LINEAR_SLOPE + TANH_CUBIC_SLOPE;
        const TANH_HIGH_LOG_GAIN: f32 = 4.45;
        const TANH_HIGH_LOG_SLOPE: f32 = 2.0;
        let d = drive.max(0.0);
        if d <= 1.0 {
            1.0 + TANH_LINEAR_SLOPE * d + TANH_CUBIC_SLOPE * d * d * d
        } else {
            TANH_UNIT_GAIN + TANH_HIGH_LOG_GAIN * libm::logf(1.0 + TANH_HIGH_LOG_SLOPE * (d - 1.0))
        }
    }

    #[inline]
    fn wet_sample_tanh(s: f32, drive: f32) -> f32 {
        crate::fast_math::fast_tanh(s * Self::tanh_drive_factor(drive))
    }

    /// Tanh distortion
    #[inline]
    fn process_sample_tanh(s: f32, drive: f32, mix: f32, gain: f32) -> f32 {
        let distorted = Self::wet_sample_tanh(s, drive);
        (s * (1.0 - mix) + distorted * mix) * gain
    }

    /// Soft-clip using `tanh` approximation: `x / (1 + |x|)`
    #[inline]
    fn soft_clip(x: f32) -> f32 {
        x / (1.0 + x.abs())
    }

    #[inline]
    fn wet_sample_od(s: f32, drive: f32, tone: f32, lp_state: &mut f32) -> f32 {
        let driven = Self::soft_clip(s * drive);
        *lp_state += tone * (driven - *lp_state);
        *lp_state
    }

    /// Overdrive
    #[inline]
    fn process_sample_od(
        s: f32,
        drive: f32,
        tone: f32,
        mix: f32,
        gain: f32,
        lp_state: &mut f32,
    ) -> f32 {
        let filtered = Self::wet_sample_od(s, drive, tone, lp_state);
        (s * (1.0 - mix) + filtered * mix) * gain
    }

    /// Wavefolder fold boundary reflection
    #[inline]
    fn fold(x: f32) -> f32 {
        let x = x + 1.0;
        let x = x % 4.0;
        let x = if x < 0.0 { x + 4.0 } else { x };
        let folded = if x < 2.0 { x - 1.0 } else { 3.0 - x };
        folded.clamp(-1.0, 1.0)
    }

    /// Wavefolder (wet-only with static symmetry DC offset compensation)
    #[inline]
    fn wet_sample_wf(s: f32, folds: f32, symmetry: f32) -> f32 {
        let bias = symmetry * 0.5 * folds;
        Self::fold(s * folds + bias) - Self::fold(bias)
    }

    /// Mode 4 (`soft`): cubic soft-knee saturation `1.5 * (x - x^3 / 3)` (wet-only)
    #[inline]
    fn wet_sample_soft(s: f32, drive: f32) -> f32 {
        let x = (s * (1.0 + drive * 4.0)).clamp(-1.0, 1.0);
        1.5 * (x - (x * x * x) * (1.0 / 3.0))
    }

    /// Mode 5 (`hard`): smooth-edged hard clipper (`tanh`-knees into `[-1, 1]`) (wet-only)
    #[inline]
    fn wet_sample_hard(s: f32, drive: f32) -> f32 {
        (s * (1.0 + drive * 8.0)).clamp(-1.0, 1.0)
    }

    /// Mode 6 (`asymmetric`): asymmetric class-A diode/triode transfer curve (wet-only)
    #[inline]
    fn wet_sample_asymmetric(s: f32, drive: f32, symmetry: f32) -> f32 {
        let bias = 0.18 + 0.25 * symmetry;
        let x = s * (1.0 + drive * 6.0) + bias;
        let shaped = if x >= 0.0 {
            crate::fast_math::fast_tanh(x * 1.4)
        } else {
            crate::fast_math::fast_tanh(x * 0.75)
        } - crate::fast_math::fast_tanh(bias * 1.4);
        shaped.clamp(-1.0, 1.0)
    }

    /// Mode 7 (`rectify`): soft-knee full/half-wave rectifier (wet-only)
    #[inline]
    fn wet_sample_rectify(s: f32, drive: f32, symmetry: f32) -> f32 {
        let x = s * (1.0 + drive * 4.0);
        let neg_scale = (1.0 - symmetry.clamp(-1.0, 1.0)).clamp(0.0, 1.0);
        let rect = if x >= 0.0 { x } else { -x * neg_scale };
        crate::fast_math::fast_tanh(rect * 1.4)
    }

    /// Mode 8 (`tube`): warm triode valve saturation with even/odd harmonic blend (wet-only)
    #[inline]
    fn wet_sample_tube(s: f32, drive: f32) -> f32 {
        let g = 1.0 + drive * 5.0;
        let x = s * g;
        let even = 0.15 * (x * x) / (1.0 + x * x);
        crate::fast_math::fast_tanh(x + even) - even * 0.5
    }

    /// Mode 9 (`fuzz`): high-gain silicon transistor fuzz with octave bite (wet-only)
    #[inline]
    fn wet_sample_fuzz(s: f32, drive: f32) -> f32 {
        let g = 2.0 + drive * 14.0;
        let x = s * g;
        let octave = 0.22 * x.abs() / (1.0 + x.abs());
        crate::fast_math::fast_tanh((x + octave) * 1.5)
    }

    #[inline]
    const fn mode_needs_dc_block(mode: usize) -> bool {
        matches!(mode, 2 | 6 | 7 | 8 | 9)
    }

    pub(crate) fn process(
        &mut self,
        inputs: DistortionNodeInputs,
        outputs: &mut DistortionNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        self.mode = inputs.mode.base();
        self.drive = inputs.drive.base();
        self.mix = inputs.mix.base();
        self.gain = inputs.gain.base();
        let raw_os = inputs.oversample.base();
        self.oversample = if raw_os.is_finite() {
            raw_os.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let do_oversample = self.oversample > OVERSAMPLE_ON_THRESHOLD;
        self.tone = inputs.tone.base();
        self.symmetry = inputs.symmetry.base();
        let raw_bits = inputs.bits.base();
        self.bits = if raw_bits.is_finite() {
            raw_bits.clamp(MIN_BITCRUSH_BITS, MAX_BITCRUSH_BITS)
        } else {
            DEFAULT_BITCRUSH_BITS
        };
        let raw_downsample = inputs.downsample.base();
        self.downsample = if raw_downsample.is_finite() {
            raw_downsample.max(MIN_BITCRUSH_DOWNSAMPLE)
        } else {
            MIN_BITCRUSH_DOWNSAMPLE
        };

        let channels = context.channels;
        let mut audio_in = if let Some(mut b) = inputs.r#in {
            b.bake_gain();
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, channels)
        };

        if audio_in.frames() != frames || audio_in.channels() != channels {
            audio_in.resize(frames, channels, 0.0);
        }

        if frames == 0 {
            outputs.set_out(audio_in, pool);
            return;
        }

        let mode_idx = self.mode as usize;
        let buffer_channels = audio_in.channels();
        let raw = audio_in.as_raw_mut();

        let Some(valid_frames) = raw.len().checked_div(buffer_channels) else {
            outputs.set_out(audio_in, pool);
            return;
        };
        let frames_to_process = frames.min(valid_frames);

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate)
            .max(MIN_DISTORTION_SAMPLE_RATE_HZ);
        let dc_r = (1.0 - core::f32::consts::TAU * 20.0 / sr).clamp(0.90, 0.9995);
        self.drive_smoother.set_sample_rate(sr);
        self.mix_smoother.set_sample_rate(sr);
        self.gain_smoother.set_sample_rate(sr);
        if !self.smoother_initialized {
            self.drive_smoother.reset(self.drive);
            self.mix_smoother.reset(self.mix);
            self.gain_smoother.reset(self.gain);
            self.smoother_initialized = true;
        }
        self.drive_smoother.set_target(self.drive);
        self.mix_smoother.set_target(self.mix);
        self.gain_smoother.set_target(self.gain);

        if mode_idx == 3 {
            self.drive_smoother.advance_n(frames_to_process);
            self.process_bitcrusher(&mut audio_in);
        } else if do_oversample && frames_to_process > 0 {
            self.process_with_oversampling(raw, buffer_channels, frames_to_process, mode_idx, dc_r);
        } else {
            let params = DistortionParams {
                mode: mode_idx,
                tone: self.tone,
                symmetry: self.symmetry,
                dc_r,
            };
            self.process_non_oversampled(raw, buffer_channels, frames_to_process, &params);
        }

        outputs.set_out(audio_in, pool);
    }

    /// Bitcrusher mode: quantize and downsample with per-sample mix/gain smoothing.
    fn process_bitcrusher(&mut self, audio_in: &mut crate::AudioBuffer) {
        let buffer_channels = audio_in.channels();
        if self.bc_held_samples.len() < buffer_channels {
            return;
        }
        let bits = if self.bits.is_finite() {
            self.bits.clamp(MIN_BITCRUSH_BITS, MAX_BITCRUSH_BITS)
        } else {
            DEFAULT_BITCRUSH_BITS
        };
        let downsample = if self.downsample.is_finite() {
            self.downsample.max(MIN_BITCRUSH_DOWNSAMPLE)
        } else {
            MIN_BITCRUSH_DOWNSAMPLE
        };
        let steps = bits.fast_exp2();
        if !self.bc_counter.is_finite() {
            self.bc_counter = 0.0;
        }

        for frame in audio_in.frames_iter_mut() {
            let raw_mix = self.mix_smoother.next_value();
            let cur_mix = if raw_mix.is_finite() {
                raw_mix.clamp(0.0, 1.0)
            } else {
                1.0
            };
            let raw_gain = self.gain_smoother.next_value();
            let cur_gain = if raw_gain.is_finite() { raw_gain } else { 1.0 };
            self.bc_counter += 1.0;
            let do_sample = self.bc_counter >= downsample;
            if do_sample {
                self.bc_counter -= downsample;
            }

            for (ch, sample) in frame.iter_mut().enumerate() {
                let input_sample = if sample.is_finite() { *sample } else { 0.0 };
                if ch < self.bc_held_samples.len() {
                    if do_sample {
                        let quantized = (input_sample * steps).fast_round() / steps;
                        self.bc_held_samples[ch] = if quantized.is_finite() {
                            quantized
                        } else {
                            0.0
                        };
                    }
                    let held = self.bc_held_samples[ch];
                    let crushed = if held.is_finite() {
                        held
                    } else {
                        self.bc_held_samples[ch] = 0.0;
                        0.0
                    };
                    let out_sample =
                        (input_sample * (1.0 - cur_mix) + crushed * cur_mix) * cur_gain;
                    *sample = if out_sample.is_finite() {
                        out_sample
                    } else {
                        0.0
                    };
                }
            }
        }
    }

    #[inline]
    #[must_use]
    fn blend_phase_aligned_dry(raw_dry: f32, delayed_dry: f32, mix: f32) -> f32 {
        let w = (mix * INV_DRY_ALIGN_MIX_KNEE).clamp(0.0, 1.0);
        let s = w * w * (SMOOTHSTEP_THREE - SMOOTHSTEP_TWO * w);
        raw_dry + s * (delayed_dry - raw_dry)
    }

    fn mix_oversampled_channel_chunk(
        &mut self,
        raw: &mut [f32],
        (ch, buffer_channels, chunk_start, chunk_len): (usize, usize, usize, usize),
        (mode, dc_r): (usize, f32),
        (ch_data, raw_dry_buf, dry_buf): (&[f32], &[f32], &[f32]),
        (mix_ramp, gain_ramp): (&[f32], &[f32]),
    ) {
        if Self::mode_needs_dc_block(mode) {
            let dc_y = &mut self.dc_state[ch];
            let dc_prev = &mut self.dc_prev_in[ch];
            for i in 0..chunk_len {
                let wet = ch_data[i];
                let y = wet - *dc_prev + dc_r * *dc_y;
                *dc_prev = wet;
                *dc_y = y;
                let wet_bounded = y.clamp(-WET_UNIT_LIMIT, WET_UNIT_LIMIT);
                let m = mix_ramp[i];
                let g = gain_ramp[i];
                let dry = Self::blend_phase_aligned_dry(raw_dry_buf[i], dry_buf[i], m);
                let idx = (chunk_start + i) * buffer_channels + ch;
                raw[idx] = (dry * (1.0 - m) + wet_bounded * m) * g;
            }
        } else {
            for i in 0..chunk_len {
                let wet = ch_data[i];
                let m = mix_ramp[i];
                let g = gain_ramp[i];
                let dry = Self::blend_phase_aligned_dry(raw_dry_buf[i], dry_buf[i], m);
                let idx = (chunk_start + i) * buffer_channels + ch;
                raw[idx] = (dry * (1.0 - m) + wet * m) * g;
            }
        }
    }

    /// Process with 2× oversampling per channel in bounded stack chunks, stepping
    /// `drive`, `mix`, and `gain` smoothers per base-rate sample so parameter steps are click-free.
    fn process_with_oversampling(
        &mut self,
        raw: &mut [f32],
        buffer_channels: usize,
        frames_to_process: usize,
        mode: usize,
        dc_r: f32,
    ) {
        if self.lp_states.len() < buffer_channels || self.dc_state.len() < buffer_channels {
            return;
        }
        let max_chunk = frames_to_process.min(OVERSAMPLE_CHUNK_FRAMES);
        self.oversampler.ensure(buffer_channels, max_chunk);
        self.dry_oversampler.ensure(buffer_channels, max_chunk);

        let tone = self.tone;
        let symmetry = self.symmetry;
        let mut ch_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
        let mut raw_dry_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
        let mut dry_buf = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
        let mut drive_ramp = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
        let mut mix_ramp = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
        let mut gain_ramp = [0.0f32; OVERSAMPLE_CHUNK_FRAMES];
        let mut chunk_start = 0;

        while chunk_start < frames_to_process {
            let chunk_len = (frames_to_process - chunk_start).min(OVERSAMPLE_CHUNK_FRAMES);
            let settled = self.drive_smoother.is_settled()
                && self.mix_smoother.is_settled()
                && self.gain_smoother.is_settled();

            let mut max_mix = 0.0_f32;
            if settled {
                let d = self.drive_smoother.target_value;
                let m = self.mix_smoother.target_value;
                let g = self.gain_smoother.target_value;
                drive_ramp[..chunk_len].fill(d);
                mix_ramp[..chunk_len].fill(m);
                gain_ramp[..chunk_len].fill(g);
                max_mix = m;
                self.drive_smoother.advance_n(chunk_len);
                self.mix_smoother.advance_n(chunk_len);
                self.gain_smoother.advance_n(chunk_len);
            } else {
                for i in 0..chunk_len {
                    drive_ramp[i] = self.drive_smoother.next_value();
                    let m = self.mix_smoother.next_value();
                    mix_ramp[i] = m;
                    max_mix = max_mix.max(m);
                    gain_ramp[i] = self.gain_smoother.next_value();
                }
            }

            if max_mix <= DRY_MIX_PASSTROUGH_EPS {
                for ch in 0..buffer_channels {
                    for i in 0..chunk_len {
                        let s = raw[(chunk_start + i) * buffer_channels + ch];
                        let clean = if s.is_finite() { s } else { 0.0 };
                        raw_dry_buf[i] = clean;
                        dry_buf[i] = clean;
                    }
                    self.dry_oversampler
                        .process_channel(ch, &mut dry_buf[..chunk_len], |s| s);
                    for (i, &g) in gain_ramp.iter().enumerate().take(chunk_len) {
                        raw[(chunk_start + i) * buffer_channels + ch] = raw_dry_buf[i] * g;
                    }
                }
                chunk_start += chunk_len;
                continue;
            }

            let tone_2x = if mode == 1 {
                1.0 - (1.0 - tone.clamp(0.0, 0.99)).fast_sqrt()
            } else {
                0.0
            };

            for ch in 0..buffer_channels {
                for i in 0..chunk_len {
                    let s = raw[(chunk_start + i) * buffer_channels + ch];
                    let clean = if s.is_finite() { s } else { 0.0 };
                    ch_buf[i] = clean;
                    raw_dry_buf[i] = clean;
                    dry_buf[i] = clean;
                }
                self.dry_oversampler
                    .process_channel(ch, &mut dry_buf[..chunk_len], |s| s);
                let ch_data = &mut ch_buf[..chunk_len];
                let mut os_idx = 0usize;

                match mode {
                    0 => self.oversampler.process_channel(ch, ch_data, |s| {
                        let d = drive_ramp[(os_idx >> 1).min(chunk_len - 1)];
                        os_idx += 1;
                        Self::wet_sample_tanh(s, d)
                    }),
                    1 => {
                        let lp_state = &mut self.lp_states[ch];
                        self.oversampler.process_channel(ch, ch_data, |s| {
                            let d = drive_ramp[(os_idx >> 1).min(chunk_len - 1)];
                            os_idx += 1;
                            Self::wet_sample_od(s, d, tone_2x, lp_state)
                        });
                    }
                    2 | 4..=9 => self.oversampler.process_channel(ch, ch_data, |s| {
                        let d = drive_ramp[(os_idx >> 1).min(chunk_len - 1)];
                        os_idx += 1;
                        Self::apply_pointwise_wet_mode(mode, s, d, symmetry)
                    }),
                    _ => {
                        self.oversampler.process_channel(ch, ch_data, |s| {
                            let d = drive_ramp[(os_idx >> 1).min(chunk_len - 1)];
                            os_idx += 1;
                            Self::wet_sample_tanh(s, d)
                        });
                    }
                }

                self.mix_oversampled_channel_chunk(
                    raw,
                    (ch, buffer_channels, chunk_start, chunk_len),
                    (mode, dc_r),
                    (ch_data, &raw_dry_buf[..chunk_len], &dry_buf[..chunk_len]),
                    (&mix_ramp[..chunk_len], &gain_ramp[..chunk_len]),
                );
            }
            chunk_start += chunk_len;
        }
    }

    #[inline]
    fn apply_pointwise_wet_mode(mode: usize, s: f32, drive: f32, symmetry: f32) -> f32 {
        match mode {
            2 => Self::wet_sample_wf(s, drive, symmetry),
            4 => Self::wet_sample_soft(s, drive),
            5 => Self::wet_sample_hard(s, drive),
            6 => Self::wet_sample_asymmetric(s, drive, symmetry),
            7 => Self::wet_sample_rectify(s, drive, symmetry),
            8 => Self::wet_sample_tube(s, drive),
            9 => Self::wet_sample_fuzz(s, drive),
            _ => Self::wet_sample_tanh(s, drive),
        }
    }

    /// Process without oversampling — in-place per channel.
    ///
    /// Drive and mix are smoothed per-sample to avoid zipper noise on
    /// parameter changes.
    fn process_non_oversampled(
        &mut self,
        raw: &mut [f32],
        buffer_channels: usize,
        frames_to_process: usize,
        params: &DistortionParams,
    ) {
        if self.lp_states.len() < buffer_channels || self.dc_state.len() < buffer_channels {
            return;
        }
        if self.dc_state.len() < buffer_channels {
            self.dc_state.resize(buffer_channels, 0.0);
            self.dc_prev_in.resize(buffer_channels, 0.0);
        }

        // Per-sample smoothed drive/mix/gain ramps from the current smoother state.
        let mode = params.mode;
        let tone = params.tone;
        let symmetry = params.symmetry;
        let dc_r = params.dc_r;

        let smoothers_settled = self.drive_smoother.is_settled()
            && self.mix_smoother.is_settled()
            && self.gain_smoother.is_settled();
        if smoothers_settled {
            let drive = self.drive_smoother.target_value;
            let mix = self.mix_smoother.target_value;
            let gain = self.gain_smoother.target_value;
            self.drive_smoother.advance_n(frames_to_process);
            self.mix_smoother.advance_n(frames_to_process);
            self.gain_smoother.advance_n(frames_to_process);

            match mode {
                0 => {
                    let pushed_factor = Self::tanh_drive_factor(drive);
                    let dry_mix = 1.0 - mix;
                    let total_samples = frames_to_process * buffer_channels;
                    for s in &mut raw[..total_samples] {
                        let pushed = *s * pushed_factor;
                        let distorted = crate::fast_math::fast_tanh(pushed);
                        *s = (*s * dry_mix + distorted * mix) * gain;
                    }
                }
                1 => {
                    let dry_mix = 1.0 - mix;
                    for i in 0..frames_to_process {
                        for (ch, lp_state) in
                            self.lp_states.iter_mut().enumerate().take(buffer_channels)
                        {
                            let idx = i * buffer_channels + ch;
                            let s = raw[idx];
                            let driven = Self::soft_clip(s * drive);
                            *lp_state += tone * (driven - *lp_state);
                            let filtered = *lp_state;
                            raw[idx] = (s * dry_mix + filtered * mix) * gain;
                        }
                    }
                }
                2 | 4..=9 => {
                    let needs_dc = Self::mode_needs_dc_block(mode);
                    let dry_mix = 1.0 - mix;
                    for i in 0..frames_to_process {
                        for ch in 0..buffer_channels {
                            let idx = i * buffer_channels + ch;
                            let dry = raw[idx];
                            let mut wet =
                                Self::apply_pointwise_wet_mode(mode, dry, drive, symmetry);
                            if needs_dc {
                                let dc_y = &mut self.dc_state[ch];
                                let dc_prev = &mut self.dc_prev_in[ch];
                                let y = wet - *dc_prev + dc_r * *dc_y;
                                *dc_prev = wet;
                                *dc_y = y;
                                wet = y.clamp(-WET_UNIT_LIMIT, WET_UNIT_LIMIT);
                            }
                            raw[idx] = (dry * dry_mix + wet * mix) * gain;
                        }
                    }
                }
                _ => {
                    crate::logging::warn!(
                        "Distortion: unknown mode {mode} in non-oversampled path, passing through"
                    );
                }
            }
        } else {
            match mode {
                0 => {
                    for i in 0..frames_to_process {
                        let drive = self.drive_smoother.next_value();
                        let mix = self.mix_smoother.next_value();
                        let gain = self.gain_smoother.next_value();
                        for ch in 0..buffer_channels {
                            let idx = i * buffer_channels + ch;
                            raw[idx] = Self::process_sample_tanh(raw[idx], drive, mix, gain);
                        }
                    }
                }
                1 => {
                    for i in 0..frames_to_process {
                        let drive = self.drive_smoother.next_value();
                        let mix = self.mix_smoother.next_value();
                        let gain = self.gain_smoother.next_value();
                        for (ch, lp_state) in
                            self.lp_states.iter_mut().enumerate().take(buffer_channels)
                        {
                            let idx = i * buffer_channels + ch;
                            raw[idx] =
                                Self::process_sample_od(raw[idx], drive, tone, mix, gain, lp_state);
                        }
                    }
                }
                2 | 4..=9 => {
                    let needs_dc = Self::mode_needs_dc_block(mode);
                    for i in 0..frames_to_process {
                        let drive = self.drive_smoother.next_value();
                        let mix = self.mix_smoother.next_value();
                        let gain = self.gain_smoother.next_value();
                        let dry_mix = 1.0 - mix;
                        for ch in 0..buffer_channels {
                            let idx = i * buffer_channels + ch;
                            let dry = raw[idx];
                            let mut wet =
                                Self::apply_pointwise_wet_mode(mode, dry, drive, symmetry);
                            if needs_dc {
                                let dc_y = &mut self.dc_state[ch];
                                let dc_prev = &mut self.dc_prev_in[ch];
                                let y = wet - *dc_prev + dc_r * *dc_y;
                                *dc_prev = wet;
                                *dc_y = y;
                                wet = y.clamp(-WET_UNIT_LIMIT, WET_UNIT_LIMIT);
                            }
                            raw[idx] = (dry * dry_mix + wet * mix) * gain;
                        }
                    }
                }
                _ => {
                    crate::logging::warn!(
                        "Distortion: unknown mode {mode} in non-oversampled path, passing through"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod nan_resilience_tests {
    use alloc::vec;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_distortion_bitcrusher_mode_sanitizes_nan_inf_without_latching() {
        const FRAMES: usize = 32;
        const CHANNELS: usize = 2;

        let mut node = DistortionNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            sample_rate: 44_100.0,
            ..ProcessContext::default()
        };

        let mut bad_in = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        for (i, s) in bad_in.as_raw_mut().iter_mut().enumerate() {
            *s = match i % 3 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                _ => f32::NEG_INFINITY,
            };
        }
        let bad_batch = DataBatch::new(vec![
            DataValue::Audio(bad_in),
            DataValue::Control(3.0), // mode: Bitcrusher
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(f32::NAN),
            DataValue::Control(8.0),
        ]);
        let bad_out = node.process_buffer(bad_batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = bad_out.get(0) else {
            panic!("Expected audio buffer");
        };
        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "Distortion bitcrusher mode must emit finite samples on NaN/Inf input"
        );
        assert!(
            node.bc_held_samples.iter().all(|s| s.is_finite()),
            "NaN/Inf must never latch into bc_held_samples"
        );
        bad_out.return_to_pool(&mut pool);
    }
}
