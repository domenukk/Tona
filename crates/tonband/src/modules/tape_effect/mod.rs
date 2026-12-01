use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool, fast_math::FastMathExt, graph::ProcessContext,
    resample::ChannelOversampler,
};

mod saturation;
#[cfg(test)]
mod tests;

pub use saturation::{
    HEAD_BUMP_FREQ_HZ, HEAD_BUMP_MAX_DB, HeadBumpCoeffs, HeadBumpState, MAX_CANONICAL_DRIVE,
    TapeMagneticCoeffs, TapeMagneticState, compute_drive_makeup, map_drive_gain,
};

/// Maximum number of channels for pre-allocated oversample state.
const MAX_CHANNELS: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    2
} else {
    16
};
/// Maximum block size (frames) supported by pre-allocated oversample buffers.
const MAX_OVERSAMPLE_BLOCK: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    256
} else {
    4096
};
/// Parameter threshold above which setting `mix` or `crackle` clears bypass automatically.
const ACTIVE_PARAM_THRESHOLD: f32 = 0.001;
/// Threshold above which unbypassed `crackle` self-generates vinyl noise over silent upstream buses.
const CRACKLE_WAKE_THRESHOLD: f32 = 1.0e-4;

/// Reference sample rate and sample-rate-invariant transport/filter constants.
const REFERENCE_SAMPLE_RATE: f32 = 48_000.0;
const MAX_DESKTOP_SAMPLE_RATE: usize = 192_000;
const EMBEDDED_BUFFER_SAMPLES: usize = 1_024 * 2;
const DESKTOP_BUFFER_SAMPLES: usize = MAX_DESKTOP_SAMPLE_RATE * 2;
const BASE_DELAY_SECS: f32 = 256.0 / REFERENCE_SAMPLE_RATE;
const WOW_EXCURSION_SECS: f32 = 48.0 / REFERENCE_SAMPLE_RATE;
const FLUTTER_EXCURSION_SECS: f32 = 6.0 / REFERENCE_SAMPLE_RATE;
const OVERSAMPLE_LATENCY_SAMPLES: u32 = 2;
const SMOOTH_RATE_PER_SEC: f32 = 725.4;
const CRACKLE_POP_PROB_REF: f32 = 0.0003;
const POP_DECAY_RATE_PER_SEC: f32 = 7_801.0;
const CRACKLE_LP_RATE_PER_SEC: f32 = 20_678.0;
const DC_BLOCKER_CUTOFF_HZ: f32 = 20.0;
const DEFAULT_RNG_SEED: u32 = 0xA5A5_A5A5;
/// Physical capstan flutter default rate in Hz (15 ips transport pinch-roller/capstan band).
pub const DEFAULT_FLUTTER_RATE_HZ: f32 = 8.5;
/// Minimum capstan flutter rate in Hz.
pub const MIN_FLUTTER_RATE_HZ: f32 = 2.0;
/// Maximum flutter rate in Hz (preserves backward compatibility with fast FM tape patches).
pub const MAX_FLUTTER_RATE_HZ: f32 = 100.0;
/// Secondary LFO rate in Hz modulating instantaneous capstan flutter speed.
const FLUTTER_MOD_RATE_HZ: f32 = 2.1;
/// Fractional capstan flutter FM depth (`±18%` of `flutter_rate`, guaranteeing `rate + mod >= 0`).
const FLUTTER_MOD_DEPTH_RATIO: f32 = 0.18;
/// Default playback head-bump amount (`0.0` = bit-transparent bypass).
pub const DEFAULT_HEAD_BUMP: f32 = 0.0;
/// Oversampling factor used by the saturation stage when `oversample > 0.5`.
const SATURATION_OVERSAMPLE_FACTOR: f32 = 2.0;
/// Threshold switching saturation oversampling on/off.
const OVERSAMPLE_ENABLE_THRESHOLD: f32 = 0.5;
/// Minimum tone low-pass cutoff in Hz.
const MIN_TONE_CUTOFF_HZ: f32 = 2_000.0;
/// Maximum tone low-pass cutoff in Hz.
const MAX_TONE_CUTOFF_HZ: f32 = 20_000.0;
/// Default tone low-pass cutoff in Hz.
const DEFAULT_TONE_CUTOFF_HZ: f32 = 14_000.0;
/// Default drive parameter.
const DEFAULT_DRIVE: f32 = 1.0;
/// Default wow LFO rate in Hz.
const DEFAULT_WOW_RATE_HZ: f32 = 1.0;
/// Default wow pitch modulation depth.
const DEFAULT_WOW_DEPTH: f32 = 0.004;
/// Default flutter pitch modulation depth.
const DEFAULT_FLUTTER_DEPTH: f32 = 0.002;
/// Default dry/wet mix.
const DEFAULT_MIX: f32 = 1.0;
/// Default oversample toggle (`1.0` = enabled).
const DEFAULT_OVERSAMPLE: f32 = 1.0;
/// Default vinyl/oxide crackle amount.
const DEFAULT_CRACKLE: f32 = 0.0;
/// Cache invalidation epsilon for `drive` and `head_bump`.
const PARAM_CACHE_EPSILON: f32 = 1.0e-6;
/// Cache invalidation epsilon for `tone` cutoff in Hz.
const TONE_CACHE_EPSILON_HZ: f32 = 1.0e-3;
/// Minimum clamped tone filter coefficient.
const MIN_TONE_ALPHA: f32 = 0.05;
/// Drive-dependent presence lift coefficient opening tone filter slightly under saturation.
const DRIVE_PRESENCE_SCALE: f32 = 0.04;
/// Maximum drive presence lift factor.
const MAX_DRIVE_PRESENCE: f32 = 0.55;
/// Inverse of `u32::MAX` for uniform `[0.0, 1.0]` PRNG normalization.
const INV_U32_MAX: f32 = 1.0 / (u32::MAX as f32);
/// Sample-rate change tolerance in Hz for `set_sample_rate`.
const SAMPLE_RATE_CHANGE_EPSILON: f32 = 1.0e-3;
/// Control-rate sub-block stride (frames) for `drive` makeup / `tone` curve updates during sweeps.
const CONTROL_SUBBLOCK_FRAMES: usize = 16;

#[inline(always)]
fn advance_smoothed_snap(cur: &mut f32, target: f32, alpha: f32) {
    let diff = target - *cur;
    if diff.abs() <= PARAM_CACHE_EPSILON {
        *cur = target;
    } else {
        *cur += alpha * diff;
    }
}

#[inline(always)]
fn step_smoothed_snap(cur: &mut f32, target: f32, alpha: f32) -> f32 {
    advance_smoothed_snap(cur, target, alpha);
    *cur
}

#[derive(Debug, Clone, Copy)]
struct CrackleCoeffs {
    pop_prob: f32,
    pop_decay: f32,
    lp_alpha: f32,
    hiss_sr_scale: f32,
}

impl CrackleCoeffs {
    #[inline]
    fn for_sample_rate(sr: f32, inv_sr: f32) -> Self {
        Self {
            pop_prob: (CRACKLE_POP_PROB_REF * (REFERENCE_SAMPLE_RATE * inv_sr)).min(1.0),
            pop_decay: libm::expf(-POP_DECAY_RATE_PER_SEC * inv_sr),
            lp_alpha: 1.0 - libm::expf(-CRACKLE_LP_RATE_PER_SEC * inv_sr),
            hiss_sr_scale: libm::sqrtf(sr / REFERENCE_SAMPLE_RATE),
        }
    }
}

#[inline]
fn tape_prng(state: &mut u32) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as f32) * INV_U32_MAX
}

#[inline(always)]
const fn eval_param_slice(slice: Option<&[f32]>, frame: usize, default: f32) -> f32 {
    let raw = match slice {
        Some(buf) => {
            if buf.is_empty() {
                default
            } else if buf.len() == 1 {
                buf[0]
            } else if frame < buf.len() {
                buf[frame]
            } else {
                buf[frame % buf.len()]
            }
        }
        None => default,
    };
    if raw.is_finite() {
        raw
    } else if default.is_finite() {
        default
    } else {
        0.0
    }
}

#[derive(Debug, Clone)]
/// Simple Sine LFO to generate wow and flutter oscillators.
pub struct SineOscillator {
    /// The `phase`.
    pub phase: f32,
    /// The `sample_rate`.
    pub sample_rate: f32,
    /// Precomputed `1/sample_rate` to avoid per-sample division.
    pub inv_sample_rate: f32,
}

impl Default for SineOscillator {
    fn default() -> Self {
        Self::new()
    }
}

impl SineOscillator {
    /// Creates a new LFO at the default reference sample rate.
    #[must_use]
    pub fn new() -> Self {
        Self {
            phase: 0.0,
            sample_rate: REFERENCE_SAMPLE_RATE,
            inv_sample_rate: 1.0 / REFERENCE_SAMPLE_RATE,
        }
    }

    /// Advances the LFO by one sample at `freq` Hz.
    pub fn tick(&mut self, freq: f32) -> f32 {
        if !self.phase.is_finite() {
            self.phase = 0.0;
        }
        let out = crate::fast_math::fast_sin_norm(self.phase);
        let safe_freq = if freq.is_finite() { freq } else { 0.0 };
        self.phase += safe_freq * self.inv_sample_rate;
        if !self.phase.is_finite() || !(0.0..1.0).contains(&self.phase) {
            self.phase = crate::dsp::rem_euclid_f32(self.phase, 1.0);
        }
        out
    }

    /// Rewinds the oscillator to phase zero, keeping its sample rate.
    pub const fn reset(&mut self) {
        self.phase = 0.0;
    }
}

#[audio_node]
#[node(name = "Tape Vibe", doc = "docs/modules/tape_effect.md")]
#[inputs(r#in(Audio, required, doc = "Audio input."))]
#[outputs(out(Audio, required, doc = "Stereo Out with tape effect."))]
#[derive(Debug)]
pub struct TapeEffectNode {
    pub buffer: Vec<f32>,
    pub write_cursor: usize,
    pub sample_rate: f32,

    #[parameter(default = 1.0, min = 0.0, max = 10.0, label = "Drive")]
    pub drive: f32,
    #[parameter(default = 1.0, min = 0.1, max = 10.0, label = "Wow Rate", unit = "Hz")]
    pub wow_rate: f32,
    #[parameter(default = 0.004, min = 0.0, max = 0.2, label = "Wow Depth")]
    pub wow_depth: f32,
    #[parameter(
        default = 8.5,
        min = 2.0,
        max = 100.0,
        label = "Flutter Rate",
        unit = "Hz"
    )]
    pub flutter_rate: f32,
    #[parameter(default = 0.002, min = 0.0, max = 0.1, label = "Flutter Depth")]
    pub flutter_depth: f32,
    #[parameter(
        default = 14000.0,
        min = 2000.0,
        max = 20000.0,
        label = "Tone",
        unit = "Hz"
    )]
    pub tone: f32,
    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Mix")]
    pub mix: f32,
    #[parameter(default = 1.0, min = 0.0, max = 1.0, integer, label = "Oversample")]
    pub oversample: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Crackle")]
    pub crackle: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Head Bump")]
    pub head_bump: f32,

    pub crackle_filter: f32,
    pub pop_env: f32,
    pub rng_state: u32,

    pub wow_osc: SineOscillator,
    pub flutter_osc: SineOscillator,
    pub flutter_mod_osc: SineOscillator,
    /// Per-channel magnetic hysteresis + dynamic HF self-erasure state.
    pub magnetic_state: Vec<TapeMagneticState>,
    /// Per-channel `72 Hz` playback head-bump trapezoidal TPT SVF state.
    pub head_bump_state: Vec<HeadBumpState>,
    pub tone_state: Vec<f32>,
    pub dc_state: Vec<f32>,
    pub dc_prev_in: Vec<f32>,
    /// 2× oversampler for the tape saturation non-linearity (anti-aliasing).
    pub oversampler: ChannelOversampler,
    /// Matching 2× oversampler for the dry path so dry/wet mixing has zero phase dispersion mismatch.
    pub dry_oversampler: ChannelOversampler,
    /// Per-channel deinterleaved scratch holding the pre-saturation drive-scaled
    /// signal; reused across blocks to avoid real-time allocations.
    pub sat_scratch: Vec<Vec<f32>>,
    /// Per-channel delayed dry scratch matching the tape head transport and oversampler phase.
    pub dry_scratch: Vec<Vec<f32>>,
    pub smoothed_drive: f32,
    pub smoothed_mix: f32,
    pub smoothed_head_bump: f32,
    pub smoother_initialized: bool,
    pub is_bypassed: bool,
    pub tone_cache: TonePassCache,
}

impl Default for TapeEffectNode {
    fn default() -> Self {
        Self::new()
    }
}

impl TapeEffectNode {
    /// Creates a new `TapeEffectNode` with pre-allocated delay and oversampler buffers.
    #[must_use]
    pub fn new() -> Self {
        let buf_len = if cfg!(any(
            target_os = "none",
            feature = "embedded-dsp",
            not(feature = "std")
        )) {
            EMBEDDED_BUFFER_SAMPLES
        } else {
            DESKTOP_BUFFER_SAMPLES
        };
        Self {
            buffer: vec![0.0; buf_len],
            write_cursor: 0,
            sample_rate: REFERENCE_SAMPLE_RATE,
            drive: DEFAULT_DRIVE,
            wow_rate: DEFAULT_WOW_RATE_HZ,
            wow_depth: DEFAULT_WOW_DEPTH,
            flutter_rate: DEFAULT_FLUTTER_RATE_HZ,
            flutter_depth: DEFAULT_FLUTTER_DEPTH,
            tone: DEFAULT_TONE_CUTOFF_HZ,
            mix: DEFAULT_MIX,
            oversample: DEFAULT_OVERSAMPLE,
            crackle: DEFAULT_CRACKLE,
            head_bump: DEFAULT_HEAD_BUMP,
            crackle_filter: 0.0,
            pop_env: 0.0,
            rng_state: DEFAULT_RNG_SEED,
            wow_osc: SineOscillator::new(),
            flutter_osc: SineOscillator::new(),
            flutter_mod_osc: SineOscillator::new(),
            magnetic_state: vec![TapeMagneticState::default(); MAX_CHANNELS],
            head_bump_state: vec![HeadBumpState::default(); MAX_CHANNELS],
            tone_state: vec![0.0; MAX_CHANNELS],
            dc_state: vec![0.0; MAX_CHANNELS],
            dc_prev_in: vec![0.0; MAX_CHANNELS],
            oversampler: ChannelOversampler::new(MAX_CHANNELS, MAX_OVERSAMPLE_BLOCK),
            dry_oversampler: ChannelOversampler::new(MAX_CHANNELS, MAX_OVERSAMPLE_BLOCK),
            sat_scratch: vec![vec![0.0; MAX_OVERSAMPLE_BLOCK]; MAX_CHANNELS],
            dry_scratch: vec![vec![0.0; MAX_OVERSAMPLE_BLOCK]; MAX_CHANNELS],
            smoothed_drive: DEFAULT_DRIVE,
            smoothed_mix: DEFAULT_MIX,
            smoothed_head_bump: DEFAULT_HEAD_BUMP,
            smoother_initialized: false,
            is_bypassed: false,
            tone_cache: TonePassCache::default(),
        }
    }

    /// Updates `sample_rate` across transport LFOs and resets filter states on rate change.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate.max(1.0)
        } else {
            REFERENCE_SAMPLE_RATE
        };
        let rate_changed = (sr - self.sample_rate).abs() > SAMPLE_RATE_CHANGE_EPSILON;
        let inv_sr = 1.0 / sr;
        self.sample_rate = sr;
        self.wow_osc.sample_rate = sr;
        self.wow_osc.inv_sample_rate = inv_sr;
        self.flutter_osc.sample_rate = sr;
        self.flutter_osc.inv_sample_rate = inv_sr;
        self.flutter_mod_osc.sample_rate = sr;
        self.flutter_mod_osc.inv_sample_rate = inv_sr;
        if rate_changed {
            self.tone_cache.initialized = false;
            for state in &mut self.magnetic_state {
                state.reset();
            }
            for state in &mut self.head_bump_state {
                state.reset();
            }
        }
    }

    /// Allocates delay and oversampler buffers for `sample_rate` and `max_frames` and resets state.
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).max(1.0);
        self.set_sample_rate(sr);

        if cfg!(all(
            not(any(target_os = "none", feature = "embedded-dsp")),
            feature = "std"
        )) {
            let min_samples = ((sr as usize).max(MAX_DESKTOP_SAMPLE_RATE)) * 2;
            if self.buffer.len() < min_samples {
                self.buffer.resize(min_samples, 0.0);
            }
        }
        let block_cap = max_frames.max(MAX_OVERSAMPLE_BLOCK);
        self.oversampler.ensure(MAX_CHANNELS, block_cap);
        self.dry_oversampler.ensure(MAX_CHANNELS, block_cap);
        for ch_buf in &mut self.sat_scratch {
            if ch_buf.len() < block_cap {
                ch_buf.resize(block_cap, 0.0);
            }
        }
        for ch_buf in &mut self.dry_scratch {
            if ch_buf.len() < block_cap {
                ch_buf.resize(block_cap, 0.0);
            }
        }
        self.reset_impl();
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control().filter(|v| v.is_finite()) else {
            return;
        };
        if matches!(name, Self::PARAM_MIX | Self::PARAM_CRACKLE) && v > ACTIVE_PARAM_THRESHOLD {
            self.is_bypassed = false;
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::SetBypass(b) = message {
            self.is_bypassed = b;
        }
    }

    /// Clears delay line, LFO phases, hysteresis/self-erasure, head bump, filters, and PRNG.
    pub fn reset_impl(&mut self) {
        self.buffer.fill(0.0);
        self.write_cursor = 0;
        self.wow_osc.reset();
        self.flutter_osc.reset();
        self.flutter_mod_osc.reset();
        for state in &mut self.magnetic_state {
            state.reset();
        }
        for state in &mut self.head_bump_state {
            state.reset();
        }
        self.tone_state.fill(0.0);
        self.dc_state.fill(0.0);
        self.dc_prev_in.fill(0.0);
        self.oversampler.reset();
        self.dry_oversampler.reset();
        for ch_buf in &mut self.sat_scratch {
            ch_buf.fill(0.0);
        }
        for ch_buf in &mut self.dry_scratch {
            ch_buf.fill(0.0);
        }
        self.crackle_filter = 0.0;
        self.pop_env = 0.0;
        self.rng_state = DEFAULT_RNG_SEED;
        self.smoothed_drive = self.drive;
        self.smoothed_mix = self.mix;
        self.smoothed_head_bump = self.head_bump;
        self.smoother_initialized = false;
        self.tone_cache = TonePassCache::default();
    }

    /// Reports `1` active voice while unbypassed vinyl crackle/hiss self-generation is enabled
    /// so `AudioThreadState` does not auto-suspend `TapeEffectNode` over silent upstream buses.
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        if !self.is_bypassed
            && (self.crackle > CRACKLE_WAKE_THRESHOLD || self.pop_env > CRACKLE_WAKE_THRESHOLD)
        {
            1
        } else {
            0
        }
    }

    /// Returns the total transport + optional oversampler latency in samples.
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        if self.is_bypassed {
            return 0;
        }
        let base = crate::fast_math::round_f32(BASE_DELAY_SECS * self.sample_rate.max(1.0)) as u32;
        if self.oversample > OVERSAMPLE_ENABLE_THRESHOLD {
            base + OVERSAMPLE_LATENCY_SAMPLES
        } else {
            base
        }
    }

    #[inline]
    fn hermite_read_interleaved(
        buf: &[f32],
        frame_pos: f32,
        buf_frames: usize,
        channels: usize,
        ch: usize,
    ) -> f32 {
        let pos_floor = frame_pos.fast_floor();
        let frac = frame_pos - pos_floor;
        let mut f1 = pos_floor as usize;
        if f1 >= buf_frames {
            f1 %= buf_frames;
        }
        let f0 = if f1 == 0 { buf_frames - 1 } else { f1 - 1 };
        let f2 = if f1 + 1 >= buf_frames {
            f1 + 1 - buf_frames
        } else {
            f1 + 1
        };
        let f3 = if f1 + 2 >= buf_frames {
            f1 + 2 - buf_frames
        } else {
            f1 + 2
        };

        let y0 = buf[f0 * channels + ch];
        let y1 = buf[f1 * channels + ch];
        let y2 = buf[f2 * channels + ch];
        let y3 = buf[f3 * channels + ch];

        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 1.5 * (y1 - y2) + 0.5 * (y3 - y0);
        c0 + frac * (c1 + frac * (c2 + frac * c3))
    }

    #[inline(always)]
    fn hermite_read_stereo_interleaved(
        buf: &[f32],
        frame_pos: f32,
        buf_frames: usize,
    ) -> (f32, f32) {
        let pos_floor = frame_pos.fast_floor();
        let frac = frame_pos - pos_floor;
        let mut f1 = pos_floor as usize;
        if f1 >= buf_frames {
            f1 %= buf_frames;
        }
        let (y0_l, y0_r, y1_l, y1_r, y2_l, y2_r, y3_l, y3_r) =
            if f1 > 0 && f1 + 2 < buf_frames && buf.len() >= (f1 + 3) * 2 {
                let w = &buf[(f1 - 1) * 2..(f1 + 3) * 2];
                (w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7])
            } else {
                let f0 = if f1 == 0 { buf_frames - 1 } else { f1 - 1 };
                let f2 = if f1 + 1 >= buf_frames {
                    f1 + 1 - buf_frames
                } else {
                    f1 + 1
                };
                let f3 = if f1 + 2 >= buf_frames {
                    f1 + 2 - buf_frames
                } else {
                    f1 + 2
                };
                (
                    buf[f0 * 2],
                    buf[f0 * 2 + 1],
                    buf[f1 * 2],
                    buf[f1 * 2 + 1],
                    buf[f2 * 2],
                    buf[f2 * 2 + 1],
                    buf[f3 * 2],
                    buf[f3 * 2 + 1],
                )
            };
        let out_l = crate::dsp::hermite_interp(y0_l, y1_l, y2_l, y3_l, frac);
        let out_r = crate::dsp::hermite_interp(y0_r, y1_r, y2_r, y3_r, frac);
        (out_l, out_r)
    }

    /// Maps user `drive` to a continuous, strictly monotonically increasing $C^1$ pre-gain.
    #[inline]
    #[must_use]
    pub fn map_drive_gain(raw_drive: f32) -> f32 {
        saturation::map_drive_gain(raw_drive)
    }

    /// Computes calibrated `-18 dBFS` program auto-gain compensation for a mapped `drive_gain`.
    #[inline]
    #[must_use]
    pub fn compute_drive_makeup(drive_gain: f32) -> f32 {
        saturation::compute_drive_makeup(drive_gain)
    }

    fn run_transport_pass(
        &mut self,
        in_raw: &[f32],
        scratch: &mut [Vec<f32>],
        dry_scratch: &mut [Vec<f32>],
        frames: usize,
        ctx: &ProcessContext<'_>,
    ) {
        let sr = self.sample_rate;
        let inv_sr = 1.0 / sr;
        let channels = ctx.channels;
        let buffer_length_frames = (self.buffer.len() / channels.max(1)).max(1);
        let smooth_alpha = 1.0 - libm::expf(-SMOOTH_RATE_PER_SEC * inv_sr);
        let base_delay = BASE_DELAY_SECS * sr;
        let wow_excursion = WOW_EXCURSION_SECS * sr;
        let flutter_excursion = FLUTTER_EXCURSION_SECS * sr;

        let drive_mod = ctx.param_slice(Self::PARAM_IDX_DRIVE);
        let wow_rate_mod = ctx.param_slice(Self::PARAM_IDX_WOW_RATE);
        let wow_depth_mod = ctx.param_slice(Self::PARAM_IDX_WOW_DEPTH);
        let flutter_rate_mod = ctx.param_slice(Self::PARAM_IDX_FLUTTER_RATE);
        let flutter_depth_mod = ctx.param_slice(Self::PARAM_IDX_FLUTTER_DEPTH);

        if !self.smoothed_drive.is_finite() {
            self.smoothed_drive = DEFAULT_DRIVE;
        }
        let drive_is_const = drive_mod.is_none_or(|s| s.len() <= 1);
        let const_target_drive = eval_param_slice(drive_mod, 0, self.drive);
        let settled_drive_gain = if drive_is_const
            && (const_target_drive - self.smoothed_drive).abs() <= PARAM_CACHE_EPSILON
        {
            self.smoothed_drive = const_target_drive;
            Some(Self::map_drive_gain(const_target_drive))
        } else {
            None
        };
        for i in 0..frames {
            let drive = if let Some(g) = settled_drive_gain {
                g
            } else {
                let target_raw_drive = eval_param_slice(drive_mod, i, self.drive);
                Self::map_drive_gain(step_smoothed_snap(
                    &mut self.smoothed_drive,
                    target_raw_drive,
                    smooth_alpha,
                ))
            };
            let wow_rate = eval_param_slice(wow_rate_mod, i, self.wow_rate).max(0.0);
            let wow_depth = eval_param_slice(wow_depth_mod, i, self.wow_depth);
            let flutter_rate = eval_param_slice(flutter_rate_mod, i, self.flutter_rate).max(0.0);
            let flutter_depth = eval_param_slice(flutter_depth_mod, i, self.flutter_depth);

            let wow = self.wow_osc.tick(wow_rate) * wow_depth;
            let flutter_mod_span = flutter_rate * FLUTTER_MOD_DEPTH_RATIO;
            let flutter_speed_mod =
                self.flutter_mod_osc.tick(FLUTTER_MOD_RATE_HZ) * flutter_mod_span;
            let inst_flutter_rate = (flutter_rate + flutter_speed_mod).max(0.0);
            let flutter = self.flutter_osc.tick(inst_flutter_rate) * flutter_depth;
            let delay_samples = base_delay + wow * wow_excursion + flutter * flutter_excursion;

            let buf_len = buffer_length_frames as f32;
            let mut raw_read = (self.write_cursor as f32) - delay_samples;
            if raw_read < 0.0 {
                raw_read += buf_len;
                if raw_read < 0.0 {
                    raw_read = crate::dsp::rem_euclid_f32(raw_read, buf_len);
                }
            } else if raw_read >= buf_len {
                raw_read -= buf_len;
                if raw_read >= buf_len {
                    raw_read = crate::dsp::rem_euclid_f32(raw_read, buf_len);
                }
            }

            if channels == 2
                && i * 2 + 1 < in_raw.len()
                && self.write_cursor * 2 + 1 < self.buffer.len()
                && let ([ch_l, ch_r, ..], [dry_l, dry_r, ..]) =
                    (&mut scratch[..], &mut dry_scratch[..])
            {
                let w_idx = self.write_cursor * 2;
                let s_l = in_raw[i * 2];
                let s_r = in_raw[i * 2 + 1];
                self.buffer[w_idx] = if s_l.is_finite() { s_l } else { 0.0 };
                self.buffer[w_idx + 1] = if s_r.is_finite() { s_r } else { 0.0 };
                let (dl, dr) = Self::hermite_read_stereo_interleaved(
                    &self.buffer,
                    raw_read,
                    buffer_length_frames,
                );
                dry_l[i] = dl;
                dry_r[i] = dr;
                ch_l[i] = dl * drive;
                ch_r[i] = dr * drive;
            } else {
                for (ch, (ch_scratch, ch_dry)) in scratch
                    .iter_mut()
                    .zip(dry_scratch.iter_mut())
                    .take(channels)
                    .enumerate()
                {
                    let idx = i * channels + ch;
                    if idx >= in_raw.len() {
                        break;
                    }
                    let write_idx = self.write_cursor * channels + ch;
                    if write_idx < self.buffer.len() {
                        let s = in_raw[idx];
                        self.buffer[write_idx] = if s.is_finite() { s } else { 0.0 };
                    }
                    let delayed = Self::hermite_read_interleaved(
                        &self.buffer,
                        raw_read,
                        buffer_length_frames,
                        channels,
                        ch,
                    );
                    ch_dry[i] = delayed;
                    ch_scratch[i] = delayed * drive;
                }
            }

            self.write_cursor += 1;
            if self.write_cursor >= buffer_length_frames {
                self.write_cursor = 0;
            }
        }
    }

    fn run_saturation_pass(
        &mut self,
        scratch: &mut [Vec<f32>],
        dry_scratch: &mut [Vec<f32>],
        channels: usize,
        frames: usize,
        do_oversample: bool,
    ) {
        let sat_sr = if do_oversample {
            self.sample_rate * SATURATION_OVERSAMPLE_FACTOR
        } else {
            self.sample_rate
        };
        let mag_coeffs = TapeMagneticCoeffs::for_sample_rate(sat_sr);
        if do_oversample {
            self.oversampler.ensure(channels, frames);
            self.dry_oversampler.ensure(channels, frames);
            for (ch, ((ch_buf, ch_dry), mag_state)) in scratch
                .iter_mut()
                .zip(dry_scratch.iter_mut())
                .zip(self.magnetic_state.iter_mut())
                .enumerate()
                .take(channels)
            {
                mag_state.sanitize();
                self.oversampler
                    .process_channel(ch, &mut ch_buf[..frames], |s| {
                        mag_state.process_sample(s, mag_coeffs)
                    });
                self.dry_oversampler
                    .process_channel(ch, &mut ch_dry[..frames], |s| s);
            }
        } else {
            for (ch_buf, mag_state) in scratch
                .iter_mut()
                .zip(self.magnetic_state.iter_mut())
                .take(channels)
            {
                mag_state.sanitize();
                for s in &mut ch_buf[..frames] {
                    *s = mag_state.process_sample(*s, mag_coeffs);
                }
            }
        }
    }

    #[inline]
    fn next_crackle_sample(&mut self, crackle_amount: f32, coeffs: CrackleCoeffs) -> f32 {
        if crackle_amount <= 0.0 {
            self.pop_env = 0.0;
            return 0.0;
        }
        let pop_rand = tape_prng(&mut self.rng_state);
        if pop_rand < crackle_amount * coeffs.pop_prob && self.pop_env < 0.05 {
            self.pop_env = 0.2 + tape_prng(&mut self.rng_state) * 0.6;
        }
        self.pop_env *= coeffs.pop_decay;
        let noise = (tape_prng(&mut self.rng_state) * 2.0 - 1.0) * coeffs.hiss_sr_scale;
        self.crackle_filter += coeffs.lp_alpha * (noise - self.crackle_filter);
        self.crackle_filter * crackle_amount * 0.08 + self.pop_env * crackle_amount
    }

    fn sanitize_post_filter_state(&mut self) {
        if !self.smoothed_mix.is_finite() {
            self.smoothed_mix = DEFAULT_MIX;
        }
        if !self.smoothed_head_bump.is_finite() {
            self.smoothed_head_bump = DEFAULT_HEAD_BUMP;
        }
        for s in self
            .tone_state
            .iter_mut()
            .chain(self.dc_state.iter_mut())
            .chain(self.dc_prev_in.iter_mut())
        {
            if !s.is_finite() {
                *s = 0.0;
            }
        }
        for state in &mut self.head_bump_state {
            state.sanitize();
        }
    }

    fn snap_zero_head_bump_if_idle(&mut self, target_bump: f32) {
        if target_bump <= saturation::HEAD_BUMP_BYPASS_EPSILON
            && self.smoothed_head_bump <= saturation::HEAD_BUMP_BYPASS_EPSILON
        {
            if self.smoothed_head_bump != 0.0 {
                for st in &mut self.head_bump_state {
                    st.reset();
                }
            }
            self.smoothed_head_bump = 0.0;
        }
    }

    #[inline(always)]
    fn render_tone_mix_frame(
        &mut self,
        scratch: &[Vec<f32>],
        dry_scratch: &[Vec<f32>],
        pass: &mut ToneMixPass<'_>,
        (i, channels): (usize, usize),
        (mix, crackle_sample, dc_pole): (f32, f32, f32),
        (makeup, tone_alpha, bump_coeffs): (f32, f32, HeadBumpCoeffs),
    ) {
        if channels == 2
            && i * 2 + 1 < pass.out_raw.len()
            && let ([ch_l, ch_r, ..], [dry_l, dry_r, ..]) = (scratch, dry_scratch)
        {
            let dry_gain = 1.0 - mix;
            let t_l = self.tone_state[0] + tone_alpha * (ch_l[i] * makeup - self.tone_state[0]);
            let t_r = self.tone_state[1] + tone_alpha * (ch_r[i] * makeup - self.tone_state[1]);
            self.tone_state[0] = t_l;
            self.tone_state[1] = t_r;
            let b_l = self.head_bump_state[0].process_sample(t_l, bump_coeffs);
            let b_r = self.head_bump_state[1].process_sample(t_r, bump_coeffs);
            let dc_l = b_l - self.dc_prev_in[0] + dc_pole * self.dc_state[0];
            let dc_r = b_r - self.dc_prev_in[1] + dc_pole * self.dc_state[1];
            self.dc_prev_in[0] = b_l;
            self.dc_prev_in[1] = b_r;
            self.dc_state[0] = dc_l;
            self.dc_state[1] = dc_r;
            pass.out_raw[i * 2] = dry_l[i] * dry_gain + dc_l * mix + crackle_sample;
            pass.out_raw[i * 2 + 1] = dry_r[i] * dry_gain + dc_r * mix + crackle_sample;
        } else {
            for (ch, (ch_scratch, ch_dry)) in scratch
                .iter()
                .zip(dry_scratch.iter())
                .take(channels)
                .enumerate()
            {
                let idx = i * channels + ch;
                if idx >= pass.out_raw.len() || idx >= pass.in_raw_len {
                    break;
                }
                let saturated = ch_scratch[i] * makeup;
                let tone = &mut self.tone_state[ch];
                *tone += tone_alpha * (saturated - *tone);
                let bumped = self.head_bump_state[ch].process_sample(*tone, bump_coeffs);
                let dc_out = bumped - self.dc_prev_in[ch] + dc_pole * self.dc_state[ch];
                self.dc_prev_in[ch] = bumped;
                self.dc_state[ch] = dc_out;
                pass.out_raw[idx] = ch_dry[i] * (1.0 - mix) + dc_out * mix + crackle_sample;
            }
        }
    }

    fn run_tone_and_mix_pass(
        &mut self,
        scratch: &[Vec<f32>],
        dry_scratch: &[Vec<f32>],
        pass: &mut ToneMixPass<'_>,
        ctx: &ProcessContext<'_>,
    ) {
        if pass.frames == 0 {
            return;
        }
        let sr = self.sample_rate;
        let inv_sr = 1.0 / sr;
        let channels = ctx.channels;
        let smooth_alpha = 1.0 - libm::expf(-SMOOTH_RATE_PER_SEC * inv_sr);
        let dc_pole = libm::expf(-core::f32::consts::TAU * DC_BLOCKER_CUTOFF_HZ * inv_sr);
        self.sanitize_post_filter_state();
        let mut pass3_drive = if pass.pass1_initial_drive.is_finite() {
            pass.pass1_initial_drive
        } else {
            DEFAULT_DRIVE
        };
        let mix_mod = ctx.param_slice(Self::PARAM_IDX_MIX);
        let crackle_mod = ctx.param_slice(Self::PARAM_IDX_CRACKLE);
        let tone_mod = ctx.param_slice(Self::PARAM_IDX_TONE);
        let drive_mod = ctx.param_slice(Self::PARAM_IDX_DRIVE);
        let bump_mod = ctx.param_slice(Self::PARAM_IDX_HEAD_BUMP);

        let crackle_coeffs = if self.crackle > 0.0 || crackle_mod.is_some() {
            CrackleCoeffs::for_sample_rate(sr, inv_sr)
        } else {
            CrackleCoeffs {
                pop_prob: 0.0,
                pop_decay: 0.0,
                lp_alpha: 0.0,
                hiss_sr_scale: 0.0,
            }
        };

        let drive_const = drive_mod.is_none_or(|s| s.len() <= 1);
        let tone_const = tone_mod.is_none_or(|s| s.len() <= 1);
        let bump_const = bump_mod.is_none_or(|s| s.len() <= 1);
        let const_drive = eval_param_slice(drive_mod, 0, self.drive);
        let const_tone =
            eval_param_slice(tone_mod, 0, self.tone).clamp(MIN_TONE_CUTOFF_HZ, MAX_TONE_CUTOFF_HZ);
        let const_bump = eval_param_slice(bump_mod, 0, self.head_bump).clamp(0.0, 1.0);

        // Settled-smoother fast path: zero per-sample or per-subblock `powf` / `expf` / `tan` calls!
        if drive_const
            && tone_const
            && bump_const
            && (const_drive - pass3_drive).abs() <= PARAM_CACHE_EPSILON
            && (const_bump - self.smoothed_head_bump).abs() <= PARAM_CACHE_EPSILON
        {
            pass3_drive = const_drive;
            self.smoothed_head_bump = const_bump;
            self.snap_zero_head_bump_if_idle(const_bump);
            self.tone_cache
                .refresh(pass3_drive, const_tone, self.smoothed_head_bump, sr, inv_sr);
            let params = (
                self.tone_cache.makeup,
                self.tone_cache.tone_alpha,
                self.tone_cache.bump_coeffs,
            );
            for i in 0..pass.frames {
                let target_mix = eval_param_slice(mix_mod, i, self.mix);
                let mix = step_smoothed_snap(&mut self.smoothed_mix, target_mix, smooth_alpha);
                let crackle_amt = eval_param_slice(crackle_mod, i, self.crackle).clamp(0.0, 1.0);
                let crackle_sample = self.next_crackle_sample(crackle_amt, crackle_coeffs);
                self.render_tone_mix_frame(
                    scratch,
                    dry_scratch,
                    pass,
                    (i, channels),
                    (mix, crackle_sample, dc_pole),
                    params,
                );
            }
            return;
        }

        // Control-rate sub-block sweep path (`CONTROL_SUBBLOCK_FRAMES = 16`): evaluates
        // `compute_drive_makeup` (`powf`) and `tone_alpha` at 16-frame control anchors and
        // linearly interpolates across each sub-block (`<= 9` calls per 128-frame sweep vs `128`).
        let init_drive_t = eval_param_slice(drive_mod, 0, self.drive);
        advance_smoothed_snap(&mut pass3_drive, init_drive_t, smooth_alpha);
        let init_tone =
            eval_param_slice(tone_mod, 0, self.tone).clamp(MIN_TONE_CUTOFF_HZ, MAX_TONE_CUTOFF_HZ);
        let init_bump_t = eval_param_slice(bump_mod, 0, self.head_bump).clamp(0.0, 1.0);
        advance_smoothed_snap(&mut self.smoothed_head_bump, init_bump_t, smooth_alpha);
        self.snap_zero_head_bump_if_idle(init_bump_t);
        self.tone_cache
            .refresh(pass3_drive, init_tone, self.smoothed_head_bump, sr, inv_sr);
        let mut prev_makeup = self.tone_cache.makeup;
        let mut prev_alpha = self.tone_cache.tone_alpha;

        let mut chunk_start = 0usize;
        while chunk_start < pass.frames {
            let chunk_end = (chunk_start + CONTROL_SUBBLOCK_FRAMES).min(pass.frames);
            let chunk_len = chunk_end - chunk_start;
            let first_skip = usize::from(chunk_start == 0);
            for k in (chunk_start + first_skip)..chunk_end {
                let td = eval_param_slice(drive_mod, k, self.drive);
                advance_smoothed_snap(&mut pass3_drive, td, smooth_alpha);
                let tb = eval_param_slice(bump_mod, k, self.head_bump).clamp(0.0, 1.0);
                advance_smoothed_snap(&mut self.smoothed_head_bump, tb, smooth_alpha);
                self.snap_zero_head_bump_if_idle(tb);
            }
            if chunk_end - 1 > 0 {
                let end_tone = eval_param_slice(tone_mod, chunk_end - 1, self.tone)
                    .clamp(MIN_TONE_CUTOFF_HZ, MAX_TONE_CUTOFF_HZ);
                self.tone_cache
                    .refresh(pass3_drive, end_tone, self.smoothed_head_bump, sr, inv_sr);
            }
            let end_makeup = self.tone_cache.makeup;
            let end_alpha = self.tone_cache.tone_alpha;
            let bump_coeffs = self.tone_cache.bump_coeffs;
            let inv_span = if chunk_start == 0 {
                if chunk_len > 1 {
                    1.0 / ((chunk_len - 1) as f32)
                } else {
                    0.0
                }
            } else {
                1.0 / (chunk_len as f32)
            };
            let makeup_step = (end_makeup - prev_makeup) * inv_span;
            let alpha_step = (end_alpha - prev_alpha) * inv_span;
            let mut cur_makeup = if chunk_start == 0 {
                prev_makeup
            } else {
                prev_makeup + makeup_step
            };
            let mut cur_alpha = if chunk_start == 0 {
                prev_alpha
            } else {
                prev_alpha + alpha_step
            };

            for i in chunk_start..chunk_end {
                let target_mix = eval_param_slice(mix_mod, i, self.mix);
                let mix = step_smoothed_snap(&mut self.smoothed_mix, target_mix, smooth_alpha);
                let crackle_amt = eval_param_slice(crackle_mod, i, self.crackle).clamp(0.0, 1.0);
                let crackle_sample = self.next_crackle_sample(crackle_amt, crackle_coeffs);
                self.render_tone_mix_frame(
                    scratch,
                    dry_scratch,
                    pass,
                    (i, channels),
                    (mix, crackle_sample, dc_pole),
                    (cur_makeup, cur_alpha, bump_coeffs),
                );
                cur_makeup += makeup_step;
                cur_alpha += alpha_step;
            }
            prev_makeup = end_makeup;
            prev_alpha = end_alpha;
            chunk_start = chunk_end;
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: TapeEffectNodeInputs,
        outputs: &mut TapeEffectNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let sr = crate::fast_math::sample_rate_f32(ctx.sample_rate).max(1.0);
        self.set_sample_rate(sr);

        let audio_buf = if let Some(mut b) = inputs.r#in {
            b.bake_gain();
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, ctx.channels)
        };

        let channels = ctx.channels;
        if self.magnetic_state.len() < channels {
            self.magnetic_state
                .resize(channels, TapeMagneticState::default());
        }
        if self.head_bump_state.len() < channels {
            self.head_bump_state
                .resize(channels, HeadBumpState::default());
        }
        if self.tone_state.len() < channels {
            self.tone_state.resize(channels, 0.0);
        }
        if self.dc_state.len() < channels {
            self.dc_state.resize(channels, 0.0);
            self.dc_prev_in.resize(channels, 0.0);
        }

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let do_oversample =
            ctx.param(Self::PARAM_IDX_OVERSAMPLE, 0, self.oversample) > OVERSAMPLE_ENABLE_THRESHOLD;

        let mut scratch = core::mem::take(&mut self.sat_scratch);
        let mut dry_scratch = core::mem::take(&mut self.dry_scratch);
        if scratch.len() < channels {
            scratch.resize_with(channels, || vec![0.0; MAX_OVERSAMPLE_BLOCK]);
        }
        if dry_scratch.len() < channels {
            dry_scratch.resize_with(channels, || vec![0.0; MAX_OVERSAMPLE_BLOCK]);
        }
        for ch_buf in &mut scratch {
            if ch_buf.len() < frames {
                ch_buf.resize(frames, 0.0);
            }
        }
        for ch_buf in &mut dry_scratch {
            if ch_buf.len() < frames {
                ch_buf.resize(frames, 0.0);
            }
        }

        if !self.smoother_initialized {
            self.smoothed_drive = ctx.param(Self::PARAM_IDX_DRIVE, 0, self.drive);
            self.smoothed_mix = ctx.param(Self::PARAM_IDX_MIX, 0, self.mix);
            self.smoothed_head_bump = ctx
                .param(Self::PARAM_IDX_HEAD_BUMP, 0, self.head_bump)
                .clamp(0.0, 1.0);
            self.smoother_initialized = true;
        }
        let pass1_initial_drive = self.smoothed_drive;
        let in_raw = audio_buf.as_raw();
        let in_raw_len = in_raw.len();

        self.run_transport_pass(in_raw, &mut scratch, &mut dry_scratch, frames, ctx);
        self.run_saturation_pass(
            &mut scratch,
            &mut dry_scratch,
            channels,
            frames,
            do_oversample,
        );
        let mut tone_pass = ToneMixPass {
            out_raw: out_buf.as_raw_mut(),
            in_raw_len,
            frames,
            pass1_initial_drive,
        };
        self.run_tone_and_mix_pass(&scratch, &dry_scratch, &mut tone_pass, ctx);

        self.sat_scratch = scratch;
        self.dry_scratch = dry_scratch;

        pool.return_audio_buffer(audio_buf);
        outputs.set_out(out_buf, pool);
    }
}

/// Cached control-rate saturation makeup, tone filter, and head-bump coefficients on [`TapeEffectNode`].
#[derive(Debug, Clone, Copy)]
pub struct TonePassCache {
    initialized: bool,
    raw_drive: f32,
    tone_hz: f32,
    head_bump: f32,
    makeup: f32,
    tone_alpha: f32,
    bump_coeffs: HeadBumpCoeffs,
}

impl Default for TonePassCache {
    fn default() -> Self {
        Self {
            initialized: false,
            raw_drive: 0.0,
            tone_hz: 0.0,
            head_bump: 0.0,
            makeup: 1.0,
            tone_alpha: 1.0,
            bump_coeffs: HeadBumpCoeffs::from_amount(0.0, REFERENCE_SAMPLE_RATE),
        }
    }
}

impl TonePassCache {
    #[inline]
    fn refresh(&mut self, raw_drive: f32, tone_hz: f32, head_bump: f32, sr: f32, inv_sr: f32) {
        let drive_dirty =
            !self.initialized || (raw_drive - self.raw_drive).abs() > PARAM_CACHE_EPSILON;
        let tone_dirty =
            !self.initialized || (tone_hz - self.tone_hz).abs() > TONE_CACHE_EPSILON_HZ;
        let bump_dirty =
            !self.initialized || (head_bump - self.head_bump).abs() > PARAM_CACHE_EPSILON;
        if drive_dirty || tone_dirty {
            self.raw_drive = raw_drive;
            self.tone_hz = tone_hz;
            let drive = saturation::map_drive_gain(raw_drive);
            self.makeup = saturation::compute_drive_makeup(drive);
            let base_tone_alpha = (1.0
                - crate::fast_math::fast_exp(-core::f32::consts::TAU * tone_hz * inv_sr))
            .clamp(MIN_TONE_ALPHA, 1.0);
            let drive_presence =
                ((drive - 1.0) * DRIVE_PRESENCE_SCALE).clamp(0.0, MAX_DRIVE_PRESENCE);
            self.tone_alpha = (base_tone_alpha + drive_presence * (1.0 - base_tone_alpha))
                .clamp(MIN_TONE_ALPHA, 1.0);
        }
        if bump_dirty {
            self.head_bump = head_bump;
            self.bump_coeffs = HeadBumpCoeffs::from_amount(head_bump, sr);
        }
        self.initialized = true;
    }
}

struct ToneMixPass<'a> {
    out_raw: &'a mut [f32],
    in_raw_len: usize,
    frames: usize,
    pass1_initial_drive: f32,
}
