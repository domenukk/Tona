use alloc::{boxed::Box, vec, vec::Vec};

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{dsp::LiteEnvelope, fast_math::FastMathExt, graph::DataValue};

mod midi;
mod render;
#[cfg(test)]
mod tests;

const BINS: usize = 512;
/// Maximum partial count supported by the RP2350 additive engine (§14.7).
pub const MAX_PARTIALS: usize = 12;
/// Maximum polyphonic coupled-quadrature partials per voice (`12` embedded, `24` desktop/Wasm).
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
pub(super) const MAX_POLY_PARTIALS: usize = MAX_PARTIALS;
/// Maximum polyphonic coupled-quadrature partials per voice (`12` embedded, `24` desktop/Wasm).
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
pub(super) const MAX_POLY_PARTIALS: usize = 24;
/// Maximum simultaneous polyphonic voices for [`AdditiveNode`] (embedded target).
#[cfg(feature = "embedded-dsp")]
pub const MAX_ADDITIVE_VOICES: usize = 4;
/// Maximum simultaneous polyphonic voices for [`AdditiveNode`] (desktop / WebAssembly).
#[cfg(not(feature = "embedded-dsp"))]
pub const MAX_ADDITIVE_VOICES: usize = 16;
#[cfg(feature = "embedded-dsp")]
const ACTIVE_PARTIAL_CAP: usize = MAX_PARTIALS;
#[cfg(not(feature = "embedded-dsp"))]
const ACTIVE_PARTIAL_CAP: usize = BINS;
#[cfg(feature = "embedded-dsp")]
const PARTIAL_GAINS_LEN: usize = MAX_PARTIALS + 1;
#[cfg(not(feature = "embedded-dsp"))]
const PARTIAL_GAINS_LEN: usize = BINS;

#[derive(Clone, Copy, Default)]
pub(super) struct ActivePartial {
    pub(super) bin: usize,
    pub(super) mag: f32,
    pub(super) harmonic_ratio: f32,
}

/// Single polyphonic voice state for [`AdditiveNode`].
#[derive(Debug, Clone)]
pub struct AdditiveVoice {
    pub note: u8,
    pub freq: f32,
    pub velocity: f32,
    pub env: LiteEnvelope,
    pub phases: [f32; MAX_POLY_PARTIALS + 1],
    /// Fast-decaying harmonic percussion envelope (`0.0 -> 1.0 -> 0.0`) on note onset.
    pub perc_env: f32,
    /// Remaining samples of smooth key-percussion attack ramp (`~1.5 ms`).
    pub perc_attack_rem: u16,
    pub perc_attack_step: f32,
    /// Remaining samples of `2.5 ms` voice-steal linear fade-to-zero before retriggering.
    pub steal_fade_rem: u16,
    pub steal_fade_level: f32,
    pub steal_fade_step: f32,
    pub pending_freq: f32,
    pub pending_velocity: f32,
    pub pending_release: bool,
    pub active: bool,
    pub age: u64,
}

impl Default for AdditiveVoice {
    fn default() -> Self {
        Self {
            note: 69,
            freq: 440.0,
            velocity: 1.0,
            env: LiteEnvelope::default(),
            phases: [0.0; MAX_POLY_PARTIALS + 1],
            perc_env: 0.0,
            perc_attack_rem: 0,
            perc_attack_step: 0.0,
            steal_fade_rem: 0,
            steal_fade_level: 0.0,
            steal_fade_step: 0.0,
            pending_freq: 440.0,
            pending_velocity: 1.0,
            pending_release: false,
            active: bool::default(),
            age: 0,
        }
    }
}

/// Serialized state for the `AdditiveNode`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdditiveState {
    pub magnitudes: Vec<f32>,
    pub gain: f32,
    pub mix: f32,
    pub blur: f32,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub inharmonicity: f32,
    pub partials_count: f32,
    pub tilt: f32,
    pub even_odd: f32,
    pub fund: f32,
    pub shimmer: f32,
    pub spread: f32,
    pub env_rate: f32,
    pub percussion: f32,
}

impl Default for AdditiveState {
    fn default() -> Self {
        let mut s = Self {
            magnitudes: vec![0.0; BINS],
            gain: 1.0,
            mix: 1.0,
            blur: 0.0,
            attack: 0.01,
            decay: 0.2,
            sustain: 0.8,
            release: 0.3,
            inharmonicity: 0.0,
            partials_count: MAX_PARTIALS as f32,
            tilt: 0.0,
            even_odd: 0.5,
            fund: 1.0,
            shimmer: 0.0,
            spread: 0.0,
            env_rate: 1.0,
            percussion: 0.0,
        };
        s.recompute_magnitudes();
        s
    }
}

/// `AdditiveCommand` enum.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub enum AdditiveCommand {
    /// Set the magnitudes of the partials.
    SetMagnitudes(Vec<f32>),
}

const DEFAULT_MIX: f32 = 1.0;
const DEFAULT_BLUR: f32 = 0.0;
const DEFAULT_ATTACK_S: f32 = 0.01;
const MIN_ATTACK_S: f32 = 0.001;
const MAX_ATTACK_S: f32 = 5.0;
const DEFAULT_DECAY_S: f32 = 0.2;
const DEFAULT_RELEASE_S: f32 = 0.3;
const MIN_DECAY_RELEASE_S: f32 = 0.001;
const MAX_DECAY_RELEASE_S: f32 = 10.0;
const DEFAULT_SUSTAIN: f32 = 0.8;
const DEFAULT_ENV_RATE: f32 = 1.0;
const MIN_ENV_RATE: f32 = 0.1;
const MAX_ENV_RATE: f32 = 10.0;
const DEFAULT_TILT: f32 = 0.0;
const DEFAULT_EVEN_ODD: f32 = 0.5;
const MIN_SAFE_TILT: f32 = -12.0;
const MAX_SAFE_TILT: f32 = 12.0;
const MAX_SAFE_FUND: f32 = 65_535.0;
const TILT_EXPONENT_SCALE: f32 = -0.5;

#[inline]
const fn sanitize_finite_clamped(value: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        fallback
    }
}

#[inline]
const fn sanitize_unit_magnitude(value: f32) -> f32 {
    sanitize_finite_clamped(value, 0.0, 1.0, 0.0)
}

fn recompute_harmonic_magnitudes(
    magnitudes: &mut [f32],
    base_magnitudes: Option<&[f32; MAX_PARTIALS]>,
    (partials_count, fund, tilt, even_odd): (f32, f32, f32, f32),
) {
    if let Some(first) = magnitudes.first_mut() {
        *first = 0.0;
    }
    let safe_partials =
        sanitize_finite_clamped(partials_count, 0.0, BINS as f32, MAX_PARTIALS as f32);
    let safe_fund = sanitize_finite_clamped(fund, 0.0, MAX_SAFE_FUND, 0.0);
    let safe_tilt = sanitize_finite_clamped(tilt, MIN_SAFE_TILT, MAX_SAFE_TILT, DEFAULT_TILT);
    let safe_even_odd = sanitize_finite_clamped(even_odd, 0.0, 1.0, DEFAULT_EVEN_ODD);
    let tilt_exp = TILT_EXPONENT_SCALE * safe_tilt;
    for (i, slot) in magnitudes.iter_mut().enumerate().take(BINS).skip(1) {
        let h = i as f32;
        if h > safe_partials {
            *slot = 0.0;
            continue;
        }
        let base = base_magnitudes.map_or(1.0 / h, |b| {
            b.get(i - 1).copied().map_or(0.0, sanitize_unit_magnitude)
        });
        let parity = if i % 2 == 0 {
            safe_even_odd * 2.0
        } else {
            (1.0 - safe_even_odd) * 2.0
        };
        let tilt_gain = h.fast_powf(tilt_exp);
        let raw = if tilt_gain.is_finite() {
            base * safe_fund * tilt_gain * parity
        } else {
            0.0
        };
        *slot = sanitize_unit_magnitude(raw);
    }
    for slot in magnitudes.iter_mut().skip(BINS) {
        *slot = 0.0;
    }
}

impl AdditiveState {
    /// Recomputes partial magnitudes from `fund`, `tilt`, `even_odd`, and `partials_count`.
    pub fn recompute_magnitudes(&mut self) {
        let params = (self.partials_count, self.fund, self.tilt, self.even_odd);
        recompute_harmonic_magnitudes(&mut self.magnitudes, None, params);
    }
}

crate::impl_node_state!(AdditiveState, "Additive", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control().filter(|v| v.is_finite()) else {
            return;
        };
        let mut changed = true;
        match name {
            "partials" => {
                self.partials_count = if v <= 1.0 {
                    1.0 + v * ((BINS - 2) as f32)
                } else {
                    v
                };
            }
            "partials_count" => self.partials_count = v.clamp(1.0, MAX_POLY_PARTIALS as f32),
            "tilt" => self.tilt = v,
            "even_odd" => self.even_odd = v,
            "fund" => self.fund = v,
            _ => {
                changed = false;
                match name {
                    "gain" => self.gain = v.clamp(0.0, 4.0),
                    "mix" => self.mix = v,
                    "blur" => self.blur = v,
                    "attack" => self.attack = v,
                    "decay" => self.decay = v,
                    "sustain" => self.sustain = v,
                    "release" => self.release = v,
                    "inharmonicity" => self.inharmonicity = v,
                    "shimmer" => self.shimmer = v,
                    "spread" => self.spread = v,
                    "env_rate" => self.env_rate = v,
                    "percussion" => self.percussion = v.clamp(0.0, 1.0),
                    _ => {}
                }
            }
        }
        if changed {
            self.recompute_magnitudes();
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        let val = match name {
            "gain" => self.gain,
            "mix" => self.mix,
            "blur" => self.blur,
            "attack" => self.attack,
            "decay" => self.decay,
            "sustain" => self.sustain,
            "release" => self.release,
            "inharmonicity" => self.inharmonicity,
            "partials_count" => self.partials_count,
            "tilt" => self.tilt,
            "even_odd" => self.even_odd,
            "fund" => self.fund,
            "shimmer" => self.shimmer,
            "spread" => self.spread,
            "env_rate" => self.env_rate,
            "percussion" => self.percussion,
            _ => return None,
        };
        Some(DataValue::Control(val))
    }
});

/// Continuous-phase band-limited harmonic oscillator bank additive synthesizer.
#[audio_node]
#[node(
    name = "Additive",
    doc = "docs/modules/additive.md",
    source,
    manual_state
)]
#[inputs(
    midi(Midi, doc = "MIDI Input"),
    mix(Control, doc = "Wet/Dry Mix"),
    blur(Control, doc = "Phase Blur")
)]
#[outputs(out(Audio, required, doc = "Stereo/Mono Output"))]
pub struct AdditiveNode {
    pub magnitudes: Vec<f32>,
    pub base_magnitudes: [f32; MAX_PARTIALS],
    #[parameter(default = 1.0, min = 0.0, max = 4.0, label = "Gain")]
    pub gain: f32,
    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Wet/Dry Mix")]
    pub mix: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Phase Blur")]
    pub blur: f32,
    pub freq: f32,
    pub pitch: f32,
    pub last_velocity: f32,
    pub env: LiteEnvelope,
    #[parameter(default = 0.01, min = 0.001, max = 2.0, label = "Attack", unit = "s")]
    pub attack: f32,
    #[parameter(default = 0.2, min = 0.001, max = 5.0, label = "Decay", unit = "s")]
    pub decay: f32,
    #[parameter(default = 0.8, min = 0.0, max = 1.0, label = "Sustain")]
    pub sustain: f32,
    #[parameter(default = 0.3, min = 0.001, max = 5.0, label = "Release", unit = "s")]
    pub release: f32,
    pub pending_midi: Box<heapless::Vec<crate::events::TimedMidiEvent, 256>>,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Inharmonicity")]
    pub inharmonicity: f32,
    #[parameter(default = 12.0, min = 1.0, max = 24.0, label = "Partials Count")]
    pub partials_count: f32,
    #[parameter(default = 0.0, min = -2.0, max = 5.0, label = "Spectral Tilt")]
    pub tilt: f32,
    #[parameter(default = 0.5, min = 0.0, max = 1.0, label = "Even/Odd")]
    pub even_odd: f32,
    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Fundamental")]
    pub fund: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Shimmer")]
    pub shimmer: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Spread")]
    pub spread: f32,
    #[parameter(default = 1.0, min = 0.1, max = 10.0, label = "Env Rate")]
    pub env_rate: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Percussion")]
    pub percussion: f32,
    pub smoothed_magnitudes: Vec<f32>,
    pub phases: Vec<f32>,
    pub mod_phase: f32,
    pub voices: Box<[AdditiveVoice; MAX_ADDITIVE_VOICES]>,
    /// Tracks MIDI channel (`0..=15`) owning each voice slot for channel-matched `NoteOff`.
    #[doc(hidden)]
    pub voice_channels: [u8; MAX_ADDITIVE_VOICES],
    pub voice_age_counter: u64,
    pub latest_voice_idx: usize,
    pub smoothed_voice_norm: f32,
    pub prev_fund: f32,
    pub prev_partials_count: f32,
    pub prev_tilt: f32,
    pub prev_even_odd: f32,
    pub tuning_table: Option<alloc::sync::Arc<crate::tuning::Tuning>>,
    pub smoothed_gain: f32,
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
    active_partials_scratch: Vec<ActivePartial>,
    partial_gains_scratch: Vec<(f32, f32)>,
    block_midi_scratch: Vec<crate::events::TimedMidiEvent>,
}

impl core::fmt::Debug for AdditiveNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AdditiveNode")
            .field("mix", &self.mix)
            .field("blur", &self.blur)
            .field("freq", &self.freq)
            .finish_non_exhaustive()
    }
}

impl AdditiveNode {
    /// Recomputes partial magnitudes across `1..=partials_count`.
    pub fn recompute_magnitudes(&mut self) {
        let params = (self.partials_count, self.fund, self.tilt, self.even_odd);
        recompute_harmonic_magnitudes(&mut self.magnitudes, Some(&self.base_magnitudes), params);
    }
}

impl Default for AdditiveNode {
    fn default() -> Self {
        let mut node = Self {
            magnitudes: vec![0.0; BINS],
            base_magnitudes: core::array::from_fn(|i| 1.0 / ((i + 1) as f32)),
            gain: 1.0,
            mix: 1.0,
            blur: 0.0,
            freq: 440.0,
            pitch: 0.0,
            last_velocity: 1.0,
            env: LiteEnvelope::default(),
            attack: 0.01,
            decay: 0.2,
            sustain: 0.8,
            release: 0.3,
            pending_midi: Box::new(heapless::Vec::new()),
            inharmonicity: 0.0,
            partials_count: MAX_PARTIALS as f32,
            tilt: 0.0,
            even_odd: 0.5,
            fund: 1.0,
            shimmer: 0.0,
            spread: 0.0,
            env_rate: 1.0,
            percussion: 0.0,
            smoothed_magnitudes: vec![0.0; BINS],
            phases: vec![0.0; BINS],
            mod_phase: 0.0,
            voices: Box::new(core::array::from_fn(|_| AdditiveVoice::default())),
            voice_channels: [0; MAX_ADDITIVE_VOICES],
            voice_age_counter: 0,
            latest_voice_idx: 0,
            smoothed_voice_norm: 1.0,
            prev_fund: 1.0,
            prev_partials_count: MAX_PARTIALS as f32,
            prev_tilt: 0.0,
            prev_even_odd: 0.5,
            tuning_table: None,
            smoothed_gain: 1.0,
            smoothed_mix: 1.0,
            smoother_initialized: false,
            active_partials_scratch: vec![ActivePartial::default(); ACTIVE_PARTIAL_CAP],
            partial_gains_scratch: vec![(1.0_f32, 1.0_f32); PARTIAL_GAINS_LEN],
            block_midi_scratch: Vec::with_capacity(
                crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK,
            ),
        };
        node.recompute_magnitudes();
        node.smoothed_magnitudes.copy_from_slice(&node.magnitudes);
        node
    }
}

impl AdditiveNode {
    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        if self.pending_midi.push(event).is_err() {
            if crate::dsp::sub_block_slicer::is_note_release_event(&event.event)
                && let Some(evict_idx) = self.pending_midi.iter().rposition(|slot| {
                    !crate::dsp::sub_block_slicer::is_note_release_event(&slot.event)
                })
            {
                let last_idx = self.pending_midi.len() - 1;
                self.pending_midi.copy_within((evict_idx + 1).., evict_idx);
                self.pending_midi[last_idx] = event;
            } else {
                crate::logging::warn!("Additive: pending_midi full, dropping event");
            }
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::{buffer_pool::Poolable, events::MidiEvent, graph::GraphMessage};
        match message {
            GraphMessage::HardStop => {
                self.pending_midi.clear();
                self.silence_all_voices(0);
                self.voice_channels = [0; MAX_ADDITIVE_VOICES];
            }
            GraphMessage::KillLowestPriorityVoice => self.kill_lowest_priority_voice(),
            GraphMessage::TriggerNote { note, velocity } => {
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity,
                    },
                });
            }
            GraphMessage::ReleaseNote { note } => {
                let target_channel = self
                    .voices
                    .iter()
                    .enumerate()
                    .find(|(_, v)| v.active && v.note == note && !v.env.is_idle())
                    .map_or(0, |(idx, _)| self.voice_channels[idx]);
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: target_channel,
                        note,
                        velocity: 0.0,
                    },
                });
            }
            GraphMessage::LoadScl { data } => {
                super::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            GraphMessage::LoadKbm { data } => {
                super::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            GraphMessage::MidiEvent(events) => {
                for &ev in &events {
                    self.handle_midi_event_impl(ev);
                }
                crate::events::TimedMidiEvent::return_to_global(events);
            }
            GraphMessage::Custom(custom) => self.apply_custom_message(custom.as_ref()),
            _ => crate::logging::debug!("[AdditiveNode] Ignoring unhandled message: {message:?}"),
        }
    }

    fn apply_custom_message(&mut self, custom: &dyn crate::graph::CustomGraphMessage) {
        if let Some(AdditiveCommand::SetMagnitudes(mags)) = custom.as_any().downcast_ref() {
            self.magnitudes.fill(0.0);
            for (dst, &src) in self.magnitudes.iter_mut().zip(mags.iter()) {
                *dst = sanitize_unit_magnitude(src);
            }
            if let Some(dc) = self.magnitudes.first_mut() {
                *dc = 0.0;
            }
            for (i, slot) in self.base_magnitudes.iter_mut().enumerate() {
                *slot = mags
                    .get(i + 1)
                    .copied()
                    .map_or(0.0, sanitize_unit_magnitude);
            }
        } else if let Some(s) = custom.as_any().downcast_ref::<AdditiveState>() {
            self.magnitudes.fill(0.0);
            for (dst, &src) in self.magnitudes.iter_mut().zip(s.magnitudes.iter()) {
                *dst = sanitize_unit_magnitude(src);
            }
            if let Some(dc) = self.magnitudes.first_mut() {
                *dc = 0.0;
            }
            self.mix = sanitize_finite_clamped(s.mix, 0.0, 1.0, DEFAULT_MIX);
            self.blur = sanitize_finite_clamped(s.blur, 0.0, 1.0, DEFAULT_BLUR);
            self.attack =
                sanitize_finite_clamped(s.attack, MIN_ATTACK_S, MAX_ATTACK_S, DEFAULT_ATTACK_S);
            self.decay = sanitize_finite_clamped(
                s.decay,
                MIN_DECAY_RELEASE_S,
                MAX_DECAY_RELEASE_S,
                DEFAULT_DECAY_S,
            );
            self.sustain = sanitize_finite_clamped(s.sustain, 0.0, 1.0, DEFAULT_SUSTAIN);
            self.release = sanitize_finite_clamped(
                s.release,
                MIN_DECAY_RELEASE_S,
                MAX_DECAY_RELEASE_S,
                DEFAULT_RELEASE_S,
            );
            self.inharmonicity = sanitize_finite_clamped(s.inharmonicity, 0.0, 1.0, 0.0);
            self.partials_count =
                sanitize_finite_clamped(s.partials_count, 0.0, BINS as f32, MAX_PARTIALS as f32);
            self.tilt = sanitize_finite_clamped(s.tilt, MIN_SAFE_TILT, MAX_SAFE_TILT, DEFAULT_TILT);
            self.even_odd = sanitize_finite_clamped(s.even_odd, 0.0, 1.0, DEFAULT_EVEN_ODD);
            self.fund = sanitize_finite_clamped(s.fund, 0.0, MAX_SAFE_FUND, 0.0);
            self.shimmer = sanitize_finite_clamped(s.shimmer, 0.0, 1.0, 0.0);
            self.spread = sanitize_finite_clamped(s.spread, 0.0, 1.0, 0.0);
            self.env_rate =
                sanitize_finite_clamped(s.env_rate, MIN_ENV_RATE, MAX_ENV_RATE, DEFAULT_ENV_RATE);
            self.percussion = sanitize_finite_clamped(s.percussion, 0.0, 1.0, 0.0);
            (
                self.prev_fund,
                self.prev_partials_count,
                self.prev_tilt,
                self.prev_even_odd,
            ) = (self.fund, self.partials_count, self.tilt, self.even_odd);
        }
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        let count = self
            .voices
            .iter()
            .filter(|v| {
                v.active && (v.env.state != crate::dsp::EnvelopeState::Idle || v.steal_fade_rem > 0)
            })
            .count() as u32;
        if count > 0 {
            count
        } else {
            u32::from(
                !self.pending_midi.is_empty() || self.env.state != crate::dsp::EnvelopeState::Idle,
            )
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub fn reset_impl(&mut self) {
        self.env = LiteEnvelope::default();
        self.voices.fill_with(AdditiveVoice::default);
        self.voice_channels = [0; MAX_ADDITIVE_VOICES];
        (self.voice_age_counter, self.latest_voice_idx) = (0, 0);
        (self.smoothed_voice_norm, self.mod_phase) = (1.0, 0.0);
        self.pending_midi.clear();
        self.block_midi_scratch.clear();
        self.phases.fill(0.0);
        self.smoothed_magnitudes.copy_from_slice(&self.magnitudes);
        self.smoother_initialized = false;
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control().filter(|v| v.is_finite()) else {
            return;
        };
        match name {
            "gain" | "vol" | "volume" | "level" => self.gain = v.clamp(0.0, 4.0),
            "mix" => self.mix = v.clamp(0.0, 1.0),
            "blur" => self.blur = v.clamp(0.0, 1.0),
            "freq" | "frequency" => {
                self.freq = v.clamp(20.0, 20000.0);
                for voice in self.voices.iter_mut().filter(|vx| vx.active) {
                    voice.freq = self.freq;
                }
            }
            "pitch" | "pitch_offset" => self.pitch = v.clamp(-24.0, 24.0),
            "attack" => self.attack = v.clamp(0.001, 5.0),
            "decay" => self.decay = v.clamp(0.001, 10.0),
            "sustain" => self.sustain = v.clamp(0.0, 1.0),
            "release" => self.release = v.clamp(0.001, 10.0),
            "inharmonicity" => self.inharmonicity = v.clamp(0.0, 1.0),
            "partials" => self.partials_count = v.clamp(1.0, BINS as f32),
            "partials_count" => self.partials_count = v.clamp(1.0, MAX_POLY_PARTIALS as f32),
            "tilt" => self.tilt = v.clamp(-2.0, 5.0),
            "even_odd" => self.even_odd = v.clamp(0.0, 1.0),
            "fund" => self.fund = v.clamp(0.0, 1.0),
            "shimmer" => self.shimmer = v.clamp(0.0, 1.0),
            "spread" => self.spread = v.clamp(0.0, 1.0),
            "env_rate" => self.env_rate = v.clamp(0.1, 10.0),
            "percussion" => self.percussion = v.clamp(0.0, 1.0),
            _ => {}
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        let v = match name {
            "gain" | "vol" | "volume" | "level" => self.gain,
            "mix" => self.mix,
            "blur" => self.blur,
            "freq" | "frequency" => self.freq,
            "pitch" | "pitch_offset" => self.pitch,
            "attack" => self.attack,
            "decay" => self.decay,
            "sustain" => self.sustain,
            "release" => self.release,
            "inharmonicity" => self.inharmonicity,
            "partials" | "partials_count" => self.partials_count,
            "tilt" => self.tilt,
            "even_odd" => self.even_odd,
            "fund" => self.fund,
            "shimmer" => self.shimmer,
            "spread" => self.spread,
            "env_rate" => self.env_rate,
            "percussion" => self.percussion,
            _ => return None,
        };
        Some(DataValue::Control(v))
    }
}

#[cfg(test)]
mod non_finite_tests {
    use alloc::sync::Arc;

    use super::*;
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataBatch, GraphMessage, GraphNode, ProcessContext},
    };

    const NON_FINITE_CASES: [f32; 5] = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
    ];

    fn assert_strictly_bounded_magnitudes(mags: &[f32]) {
        assert_ne!(mags.len(), 0);
        assert_eq!(mags[0], 0.0);
        for (bin, &m) in mags.iter().enumerate() {
            assert!(
                m.is_finite() && (0.0..=1.0).contains(&m),
                "bin {bin} magnitude must be finite in [0.0, 1.0], got {m}",
            );
        }
    }

    #[test]
    fn recompute_magnitudes_and_render_stay_strictly_finite_under_nan_and_inf() {
        for &bad in &NON_FINITE_CASES {
            for (partials_count, fund, tilt, even_odd) in [
                (bad, 1.0, 0.0, 0.5),
                (12.0, bad, 0.0, 0.5),
                (12.0, 1.0, bad, 0.5),
                (12.0, 1.0, 0.0, bad),
                (bad, bad, bad, bad),
            ] {
                let mut state = AdditiveState {
                    magnitudes: vec![f32::NAN; BINS + 8],
                    partials_count,
                    fund,
                    tilt,
                    even_odd,
                    ..AdditiveState::default()
                };
                state.recompute_magnitudes();
                assert_strictly_bounded_magnitudes(&state.magnitudes);
            }
        }

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 44_100.0,
            ..ProcessContext::default()
        };
        for &bad in &NON_FINITE_CASES {
            let mut node = AdditiveNode::default();
            node.base_magnitudes[0] = bad;
            node.base_magnitudes[1] = f32::NAN;
            node.partials_count = bad;
            node.fund = bad;
            node.tilt = bad;
            node.even_odd = bad;
            node.recompute_magnitudes();
            assert_strictly_bounded_magnitudes(&node.magnitudes);

            // Restore an audible fundamental alongside poisoned tilt/even_odd/partials and render.
            node.base_magnitudes[0] = 1.0;
            node.fund = 1.0;
            node.partials_count = bad;
            node.tilt = bad;
            node.even_odd = bad;
            node.handle_midi_event_impl(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.9,
                },
            });
            let out = node.process_buffer(DataBatch::new(Vec::new()), 128, &mut pool, &ctx);
            assert_strictly_bounded_magnitudes(&node.magnitudes);
            let audio = out
                .first()
                .and_then(|v| v.as_audio())
                .expect("expected rendered stereo audio output");
            assert!(
                audio.as_raw().iter().all(|s| s.is_finite()),
                "rendered audio contained non-finite sample for bad={bad}",
            );

            // Deserialized/injected AdditiveState and SetMagnitudes with non-finite values stay finite.
            let poisoned_state = AdditiveState {
                magnitudes: vec![bad; BINS],
                partials_count: bad,
                fund: bad,
                tilt: bad,
                even_odd: bad,
                mix: bad,
                blur: bad,
                ..AdditiveState::default()
            };
            node.handle_message_impl(GraphMessage::Custom(Arc::new(poisoned_state)));
            assert_strictly_bounded_magnitudes(&node.magnitudes);
            let out2 = node.process_buffer(DataBatch::new(Vec::new()), 64, &mut pool, &ctx);
            let audio2 = out2
                .first()
                .and_then(|v| v.as_audio())
                .expect("expected rendered stereo audio after poisoned state");
            assert!(audio2.as_raw().iter().all(|s| s.is_finite()));
        }
    }
}
