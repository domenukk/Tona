//! Per-slot sample buffer, parameter metadata, and playback state for [`super::DjRemixDeckNode`].

use alloc::{format, string::String, sync::Arc, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    dsp::{ParameterSmoother, velocity_matrix::VelocityMatrix},
    fast_math::FastMathExt,
};

/// Minimum slot amplitude multiplier at lowest non-zero MIDI velocity (`0.15 + 0.85 * vel`).
const MIDI_VEL_FLOOR: f32 = 0.15;
const MIDI_VEL_SPAN: f32 = 0.85;

/// Number of sample slots in the 4x4 remix deck grid.
pub const REMIX_DECK_SLOTS: usize = 16;
/// Default slot sample channel count when `LoadSample` omits `channels` (stereo interleaved).
pub(super) const SLOT_CHANNELS: usize = 2;
/// Single-channel mono PCM stride.
const MONO_CHANNELS: usize = 1;
/// Minimum clamped sample-rate compensation ratio (`slot_sr / engine_sr`).
const MIN_SAMPLE_RATE_RATIO: f32 = 0.0625;
/// Maximum clamped sample-rate compensation ratio (`slot_sr / engine_sr`).
const MAX_SAMPLE_RATE_RATIO: f32 = 16.0;
/// Name prefix of the per-slot parameters: `slot{index}_{param}` (e.g. `slot3_decay`).
pub const SLOT_PARAM_PREFIX: &str = "slot";
/// Separator between the slot index and the parameter suffix.
const SLOT_PARAM_SEPARATOR: char = '_';
/// Pitch travel either side of the centre position, in semitones.
pub const SLOT_PITCH_RANGE_SEMITONES: f32 = 24.0;
const SEMITONES_PER_OCTAVE: f32 = 12.0;
/// Normalized pitch value that plays the slot at its recorded rate.
const PITCH_CENTRE: f32 = 0.5;
/// Decay values at or above this hold the slot at full level (no decay).
pub const SLOT_DECAY_HOLD: f32 = 0.99;
/// Decay time constant at decay = 0.
const MIN_DECAY_SECONDS: f32 = 0.01;
/// Base-2 logarithm of `MAX_DECAY_SECONDS / MIN_DECAY_SECONDS` (`log2(10.0 / 0.01) = log2(1000.0)`).
const LOG2_DECAY_SPAN_RATIO: f32 = 9.965_784;
/// Envelope level (-80 dB) below which a decaying slot counts as finished.
const ENVELOPE_SILENCE_FLOOR: f32 = 1e-4;
/// Unity gain / unity playback ratio.
pub(super) const UNITY: f32 = 1.0;
/// Pitch glide time constant, so pitch moves never zipper.
const RATE_SMOOTHING_SECONDS: f32 = 0.005;
pub(super) const DEFAULT_SAMPLE_RATE_F32: f32 = crate::constants::DEFAULT_SAMPLE_RATE;
/// Shortest play region, so a zero length still makes a (tiny) sound.
pub(super) const MIN_REGION_FRAMES: f32 = 1.0;

#[inline]
#[must_use]
pub(super) fn rate_smoother_alpha(sample_rate: f32) -> f32 {
    let sr = sample_rate.max(UNITY);
    UNITY - libm::expf(-UNITY / (RATE_SMOOTHING_SECONDS * sr))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SlotTriggerMode {
    OneShot,
    Loop,
    Gate,
}

/// Per-slot sound parameters, addressed as `slot{index}_{suffix}`. All values are normalized `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemixSlotParam {
    /// Playback pitch; 0.5 = original, 0/1 = -/+ [`SLOT_PITCH_RANGE_SEMITONES`].
    Pitch,
    /// Amplitude decay after the trigger; at or above [`SLOT_DECAY_HOLD`] the slot holds full level.
    Decay,
    /// Start of the play region within the sample.
    Start,
    /// Length of the play region, as a fraction of the sample left after the start.
    Length,
}

impl RemixSlotParam {
    pub const ALL: [Self; 4] = [Self::Pitch, Self::Decay, Self::Start, Self::Length];

    pub const PITCH_NAMES: [&'static str; REMIX_DECK_SLOTS] = [
        "slot0_pitch",
        "slot1_pitch",
        "slot2_pitch",
        "slot3_pitch",
        "slot4_pitch",
        "slot5_pitch",
        "slot6_pitch",
        "slot7_pitch",
        "slot8_pitch",
        "slot9_pitch",
        "slot10_pitch",
        "slot11_pitch",
        "slot12_pitch",
        "slot13_pitch",
        "slot14_pitch",
        "slot15_pitch",
    ];

    pub const DECAY_NAMES: [&'static str; REMIX_DECK_SLOTS] = [
        "slot0_decay",
        "slot1_decay",
        "slot2_decay",
        "slot3_decay",
        "slot4_decay",
        "slot5_decay",
        "slot6_decay",
        "slot7_decay",
        "slot8_decay",
        "slot9_decay",
        "slot10_decay",
        "slot11_decay",
        "slot12_decay",
        "slot13_decay",
        "slot14_decay",
        "slot15_decay",
    ];

    pub const START_NAMES: [&'static str; REMIX_DECK_SLOTS] = [
        "slot0_start",
        "slot1_start",
        "slot2_start",
        "slot3_start",
        "slot4_start",
        "slot5_start",
        "slot6_start",
        "slot7_start",
        "slot8_start",
        "slot9_start",
        "slot10_start",
        "slot11_start",
        "slot12_start",
        "slot13_start",
        "slot14_start",
        "slot15_start",
    ];

    pub const LENGTH_NAMES: [&'static str; REMIX_DECK_SLOTS] = [
        "slot0_length",
        "slot1_length",
        "slot2_length",
        "slot3_length",
        "slot4_length",
        "slot5_length",
        "slot6_length",
        "slot7_length",
        "slot8_length",
        "slot9_length",
        "slot10_length",
        "slot11_length",
        "slot12_length",
        "slot13_length",
        "slot14_length",
        "slot15_length",
    ];

    /// Parameter name suffix after `slot{index}_`.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Pitch => "pitch",
            Self::Decay => "decay",
            Self::Start => "start",
            Self::Length => "length",
        }
    }

    /// Value a freshly created slot uses.
    #[must_use]
    pub const fn default_value(self) -> f32 {
        match self {
            Self::Pitch => PITCH_CENTRE,
            Self::Decay | Self::Length => UNITY,
            Self::Start => 0.0,
        }
    }

    /// Zero-allocation static parameter name for `slot < REMIX_DECK_SLOTS`.
    #[must_use]
    pub const fn static_name(self, slot: usize) -> Option<&'static str> {
        if slot < REMIX_DECK_SLOTS {
            let table = match self {
                Self::Pitch => &Self::PITCH_NAMES,
                Self::Decay => &Self::DECAY_NAMES,
                Self::Start => &Self::START_NAMES,
                Self::Length => &Self::LENGTH_NAMES,
            };
            Some(table[slot])
        } else {
            None
        }
    }

    /// Full parameter name for `slot` (e.g. `slot3_decay`).
    #[must_use]
    pub fn name(self, slot: usize) -> String {
        if let Some(s) = self.static_name(slot) {
            String::from(s)
        } else {
            format!(
                "{SLOT_PARAM_PREFIX}{slot}{SLOT_PARAM_SEPARATOR}{}",
                self.suffix()
            )
        }
    }

    fn from_suffix(suffix: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|param| param.suffix() == suffix)
    }

    /// Splits `slot{index}_{suffix}` into a valid slot index and parameter.
    #[must_use]
    pub fn parse(name: &str) -> Option<(usize, Self)> {
        let (index, suffix) = name
            .strip_prefix(SLOT_PARAM_PREFIX)?
            .split_once(SLOT_PARAM_SEPARATOR)?;
        let param = Self::from_suffix(suffix)?;
        match index.parse::<usize>() {
            Ok(slot) if slot < REMIX_DECK_SLOTS => Some((slot, param)),
            Ok(slot) => {
                crate::logging::warn!("[DjRemixDeckNode] slot {slot} out of range in '{name}'");
                None
            }
            Err(err) => {
                crate::logging::warn!("[DjRemixDeckNode] bad slot index in '{name}': {err}");
                None
            }
        }
    }
}

/// Interleaved channel layout for a [`RemixSlotState`] PCM sample buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlotChannelLayout {
    /// Single-channel mono PCM (`L = R = sample[frame]`).
    Mono,
    /// Two-channel interleaved stereo PCM (`L = sample[frame * 2]`, `R = sample[frame * 2 + 1]`).
    #[default]
    Stereo,
    /// Interleaved multi-channel PCM (`stride >= 3`; renders channels `0` and `1` per frame).
    Multi(core::num::NonZeroUsize),
}

impl SlotChannelLayout {
    /// Builds a validated channel layout from a raw channel count, returning `None` for `0`.
    #[inline]
    #[must_use]
    pub const fn from_count(channels: usize) -> Option<Self> {
        match channels {
            0 => None,
            MONO_CHANNELS => Some(Self::Mono),
            SLOT_CHANNELS => Some(Self::Stereo),
            other => match core::num::NonZeroUsize::new(other) {
                Some(stride) => Some(Self::Multi(stride)),
                None => None,
            },
        }
    }

    /// Returns the number of interleaved samples per frame (`>= 1`).
    #[inline]
    #[must_use]
    pub const fn count(self) -> usize {
        match self {
            Self::Mono => MONO_CHANNELS,
            Self::Stereo => SLOT_CHANNELS,
            Self::Multi(stride) => stride.get(),
        }
    }

    /// Returns the number of complete frames contained in `sample_len` interleaved samples.
    #[inline]
    #[must_use]
    pub const fn total_frames(self, sample_len: usize) -> usize {
        match self {
            Self::Mono => sample_len,
            Self::Stereo => sample_len >> 1,
            Self::Multi(stride) => match sample_len.checked_div(stride.get()) {
                Some(frames) => frames,
                None => 0,
            },
        }
    }
}

/// Interpolates the first two interleaved channels (`L`, `R`) at `(frame, frac)` for `stride >= 2`.
#[inline]
#[must_use]
fn interpolate_interleaved_pair(
    data: &[f32],
    frame: usize,
    stride: usize,
    frac: f32,
) -> Option<(f32, f32)> {
    let s0_idx = frame.checked_mul(stride)?;
    let s0_r_idx = s0_idx.checked_add(1)?;
    let s0_l = *data.get(s0_idx)?;
    let s0_r = match data.get(s0_r_idx) {
        Some(&r) => r,
        None => s0_l,
    };
    let mut left = s0_l;
    let mut right = s0_r;
    if let Some(s1_idx) = s0_idx.checked_add(stride)
        && let Some(s1_r_idx) = s1_idx.checked_add(1)
        && let (Some(&s1_l), Some(&s1_r)) = (data.get(s1_idx), data.get(s1_r_idx))
    {
        left += frac * (s1_l - left);
        right += frac * (s1_r - right);
    }
    Some((left, right))
}

/// The part of a slot's sample that plays, in frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotRegion {
    pub start_frame: f32,
    pub length_frames: f32,
}

/// Cached per-slot block-rate rendering parameters held on stack during `process`.
#[derive(Debug, Clone, Copy)]
pub(super) struct SlotBlockParams {
    pub(super) region: SlotRegion,
    pub(super) decay_coeff: f32,
    pub(super) sr_ratio: f32,
}

impl SlotBlockParams {
    pub(super) const DEFAULT: Self = Self {
        region: SlotRegion {
            start_frame: 0.0,
            length_frames: MIN_REGION_FRAMES,
        },
        decay_coeff: UNITY,
        sr_ratio: UNITY,
    };
}

/// State and zero-copy shared PCM sample for a single slot in [`super::DjRemixDeckNode`].
#[derive(Debug, Clone)]
pub struct RemixSlotState {
    pub active: bool,
    /// Playback position in frames, relative to the start of the play region.
    pub playhead_frames: f32,
    pub volume: f32,
    /// Per-trigger MIDI velocity amplitude scale (`1.0` for non-velocity triggers).
    pub velocity_gain: f32,
    pub mode: SlotTriggerMode,
    pub muted: bool,
    pub group_id: usize, // For grouped muting (choke groups)
    /// Zero-copy shared sample PCM buffer (`Mono`, `Stereo`, or `Multi` interleaved).
    pub audio_data: Arc<Vec<f32>>,
    /// Channel layout of [`Self::audio_data`] (defaults to [`SlotChannelLayout::Stereo`]).
    pub channels: SlotChannelLayout,
    /// Native sample rate of [`Self::audio_data`] in Hz (`None` = match engine sample rate).
    pub sample_rate: Option<f32>,
    pub pitch: f32,
    pub decay: f32,
    pub start: f32,
    pub length: f32,
    /// Current decay envelope level.
    pub(super) envelope: f32,
    /// Smoothed playback ratio derived from `pitch`.
    pub(super) rate: ParameterSmoother,
    pub(super) cached_decay_bits: u32,
    cached_decay_sr_bits: u32,
    cached_decay_coeff: f32,
}

impl Default for RemixSlotState {
    fn default() -> Self {
        Self {
            active: false,
            playhead_frames: 0.0,
            volume: UNITY,
            velocity_gain: UNITY,
            mode: SlotTriggerMode::OneShot,
            muted: false,
            group_id: 0,
            audio_data: Arc::new(Vec::new()),
            channels: SlotChannelLayout::Stereo,
            sample_rate: None,
            pitch: RemixSlotParam::Pitch.default_value(),
            decay: RemixSlotParam::Decay.default_value(),
            start: RemixSlotParam::Start.default_value(),
            length: RemixSlotParam::Length.default_value(),
            envelope: UNITY,
            rate: ParameterSmoother::new(UNITY, rate_smoother_alpha(DEFAULT_SAMPLE_RATE_F32)),
            cached_decay_bits: u32::MAX,
            cached_decay_sr_bits: 0,
            cached_decay_coeff: UNITY,
        }
    }
}

impl RemixSlotState {
    #[cfg(test)]
    #[must_use]
    pub(super) fn with_stereo_samples(data: Vec<f32>) -> Self {
        Self {
            audio_data: Arc::new(data),
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn param(&self, param: RemixSlotParam) -> f32 {
        match param {
            RemixSlotParam::Pitch => self.pitch,
            RemixSlotParam::Decay => self.decay,
            RemixSlotParam::Start => self.start,
            RemixSlotParam::Length => self.length,
        }
    }

    pub const fn set_param(&mut self, param: RemixSlotParam, value: f32) {
        let value = value.clamp(0.0, UNITY);
        match param {
            RemixSlotParam::Pitch => self.pitch = value,
            RemixSlotParam::Decay => self.decay = value,
            RemixSlotParam::Start => self.start = value,
            RemixSlotParam::Length => self.length = value,
        }
    }

    #[inline]
    #[must_use]
    fn total_frames(&self) -> usize {
        self.channels.total_frames(self.audio_data.len())
    }

    /// Sample-rate compensation ratio (`slot_sr / engine_sr`), returning `1.0` when the
    /// slot inherits the engine sample rate or either rate is non-finite / non-positive.
    #[inline]
    #[must_use]
    pub fn sample_rate_ratio(&self, engine_sample_rate: f32) -> f32 {
        match self.sample_rate {
            Some(slot_sr)
                if slot_sr.is_finite()
                    && slot_sr > 0.0
                    && engine_sample_rate.is_finite()
                    && engine_sample_rate > 0.0 =>
            {
                (slot_sr / engine_sample_rate).clamp(MIN_SAMPLE_RATE_RATIO, MAX_SAMPLE_RATE_RATIO)
            }
            _ => UNITY,
        }
    }

    /// Clears the loaded audio data with a caller-supplied empty buffer and resets metadata.
    pub(super) fn clear_sample_with(&mut self, empty: Arc<Vec<f32>>) {
        self.audio_data = empty;
        self.channels = SlotChannelLayout::Stereo;
        self.sample_rate = None;
        self.stop();
    }

    /// Clears the loaded sample without allocating when already empty.
    pub(super) fn clear_sample(&mut self) {
        if !self.audio_data.is_empty() {
            self.audio_data = Arc::new(Vec::new());
        }
        self.channels = SlotChannelLayout::Stereo;
        self.sample_rate = None;
        self.stop();
    }

    /// Playback ratio set by `pitch` (1.0 = original rate).
    #[must_use]
    pub fn playback_ratio(&self) -> f32 {
        let semitones = (self.pitch - PITCH_CENTRE) * 2.0 * SLOT_PITCH_RANGE_SEMITONES;
        crate::fast_math::exp2_exact_f32(semitones / SEMITONES_PER_OCTAVE)
    }

    /// Per-sample envelope multiplier set by `decay` (1.0 = hold).
    #[must_use]
    pub fn decay_coefficient(&self, sample_rate: f64) -> f32 {
        self.decay_coefficient_f32(crate::fast_math::sample_rate_f32_or(
            sample_rate,
            DEFAULT_SAMPLE_RATE_F32,
        ))
    }

    /// Pure-`f32` per-sample envelope multiplier set by `decay` (`1.0` = hold).
    #[must_use]
    pub fn decay_coefficient_f32(&self, sample_rate: f32) -> f32 {
        if self.decay >= SLOT_DECAY_HOLD {
            return UNITY;
        }
        let span = self.decay / SLOT_DECAY_HOLD;
        let seconds =
            MIN_DECAY_SECONDS * crate::fast_math::exp2_exact_f32(span * LOG2_DECAY_SPAN_RATIO);
        let samples = (seconds * sample_rate.max(UNITY)).max(UNITY);
        libm::expf(-UNITY / samples)
    }

    /// Cached per-slot decay multiplier avoiding redundant `exp2f` / `expf` calls on steady blocks.
    #[inline]
    pub fn decay_coefficient_cached(&mut self, sample_rate: f32) -> f32 {
        let decay_bits = self.decay.to_bits();
        let sr_bits = sample_rate.to_bits();
        if decay_bits == self.cached_decay_bits && sr_bits == self.cached_decay_sr_bits {
            return self.cached_decay_coeff;
        }
        let coeff = self.decay_coefficient_f32(sample_rate);
        self.cached_decay_bits = decay_bits;
        self.cached_decay_sr_bits = sr_bits;
        self.cached_decay_coeff = coeff;
        coeff
    }

    /// Play region from the slot's start/length combined with the deck-wide
    /// start offset (added) and length scale (multiplied).
    #[must_use]
    pub fn region(&self, deck_start: f32, deck_length: f32) -> SlotRegion {
        let total = self.total_frames() as f32;
        let safe_deck_start = if deck_start.is_finite() {
            deck_start
        } else {
            0.0
        };
        let safe_deck_length = if deck_length.is_finite() {
            deck_length
        } else {
            UNITY
        };
        let start_norm = (safe_deck_start + self.start).clamp(0.0, UNITY);
        let length_norm = (safe_deck_length * self.length).clamp(0.0, UNITY);
        let last_frame = (total - MIN_REGION_FRAMES).max(0.0);
        let start_frame = (start_norm * total).fast_floor().min(last_frame);
        let remaining = total - start_frame;
        SlotRegion {
            start_frame,
            length_frames: (length_norm * remaining)
                .max(MIN_REGION_FRAMES)
                .min(remaining),
        }
    }

    pub(super) fn trigger(&mut self) {
        self.active = true;
        self.playhead_frames = 0.0;
        self.velocity_gain = UNITY;
        self.envelope = UNITY;
        self.rate.set_immediate(self.playback_ratio());
    }

    pub(super) fn trigger_with_velocity(&mut self, raw_velocity: f32) {
        let vel_norm = VelocityMatrix::normalize_midi_velocity(raw_velocity);
        self.active = true;
        self.playhead_frames = 0.0;
        self.velocity_gain = MIDI_VEL_FLOOR + MIDI_VEL_SPAN * vel_norm;
        self.envelope = UNITY;
        self.rate.set_immediate(self.playback_ratio());
    }

    pub(super) const fn stop(&mut self) {
        self.active = false;
        self.playhead_frames = 0.0;
    }

    #[inline]
    #[must_use]
    pub(super) fn is_audible(&self) -> bool {
        self.active && !self.muted && self.total_frames() > 0
    }

    /// Interpolated stereo frame at the playhead, scaled by volume and envelope.
    pub(super) fn render_frame(&self, region: SlotRegion) -> Option<(f32, f32)> {
        let position = (region.start_frame + self.playhead_frames).max(0.0);
        if !position.is_finite() {
            return None;
        }
        let pos_floor = position.fast_floor();
        let frame = pos_floor as usize;
        let frac = (position - pos_floor).clamp(0.0, UNITY);
        let (left, right) = match self.channels {
            SlotChannelLayout::Mono => {
                let s0 = *self.audio_data.get(frame)?;
                let sample = match frame
                    .checked_add(1)
                    .and_then(|idx| self.audio_data.get(idx))
                {
                    Some(&s1) => s0 + frac * (s1 - s0),
                    None => s0,
                };
                (sample, sample)
            }
            SlotChannelLayout::Stereo => {
                interpolate_interleaved_pair(&self.audio_data, frame, SLOT_CHANNELS, frac)?
            }
            SlotChannelLayout::Multi(stride) => {
                interpolate_interleaved_pair(&self.audio_data, frame, stride.get(), frac)?
            }
        };
        let gain = self.volume * self.velocity_gain * self.envelope;
        Some((left * gain, right * gain))
    }

    /// Moves the playhead by `speed` times the smoothed pitch ratio, applies
    /// the decay envelope and the trigger mode at the region end.
    pub(super) fn advance(&mut self, speed: f32, decay_coefficient: f32, region: SlotRegion) {
        let step = speed * self.rate.process();
        if step.is_finite() {
            self.playhead_frames += step;
        }
        self.envelope *= decay_coefficient;
        if self.envelope < ENVELOPE_SILENCE_FLOOR {
            self.stop();
            return;
        }
        if self.playhead_frames < region.length_frames {
            return;
        }
        match self.mode {
            SlotTriggerMode::OneShot | SlotTriggerMode::Gate => self.stop(),
            SlotTriggerMode::Loop => {
                let len = region.length_frames.max(MIN_REGION_FRAMES);
                let wraps = (self.playhead_frames / len).fast_floor();
                self.playhead_frames = (self.playhead_frames - wraps * len).clamp(0.0, len);
            }
        }
    }
}
