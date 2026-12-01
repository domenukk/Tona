//! Real-time polyphonic MIDI chord generator.
//!
//! Supports continuous note-by-note voicing glide, independent bass split/voicing, harmonic
//! extensions, key-lock diatonic snapping, multi-octave strum/harp sweeps, unordered finger-drop
//! slop, and rhythmic comping.

use alloc::{boxed::Box, string::String, vec::Vec};

use audio_engine_macros::audio_node;
use fast_rands::{Rand, StdRand};
use heapless::Vec as HeaplessVec;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::{
    events::{MidiEvent, TimedMidiEvent},
    fast_math::FastMathExt,
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

pub mod voicing;
pub use voicing::{
    ChordExtension, ChordKeyScale, ChordScheme, ChordType, CompPattern,
    DEFAULT_VOICING_OCTAVE_SPAN, MAX_BASE_CHORD_NOTES, MAX_BASS_SPLIT_MIDI, MAX_CHORD_NOTES,
    MAX_STRUM_OCTAVES, MIN_BASS_SPLIT_MIDI, StrumDirection, apply_continuous_chord_voicing,
    build_base_chord_notes, compute_bass_split_note, expand_multi_octave_notes,
    rotate_chord_inversion_steps, snap_root_and_quality_to_key,
};

#[must_use]
fn matches_note_on(ev: MidiEvent, channel: u8, note: u8) -> bool {
    matches!(ev, MidiEvent::NoteOn { channel: ch, note: n, velocity: v } if ch == channel && n == note && v > 0.0)
}

#[must_use]
const fn matches_note_off(ev: MidiEvent, channel: u8, note: u8) -> bool {
    matches!(ev, MidiEvent::NoteOff { channel: ch, note: n, .. } if ch == channel && n == note)
}

fn push_note_off(node: &mut ChordifierNode, abs_timing: u64, channel: u8, note: u8) {
    node.push_pending(PendingEvent {
        abs_timing,
        event: MidiEvent::NoteOff {
            channel,
            note,
            velocity: 0.0,
        },
    });
}

#[cfg(test)]
mod tests;

/// Deterministic PRNG seed used on construction and reset.
const DEFAULT_RNG_SEED: u64 = 0x5EED_C0DE;
/// Maximum queued future MIDI events (`Box`-backed inline `heapless::Vec`, zero RT heap allocs).
const MAX_PENDING_EVENTS: usize = 256;
/// Number of MIDI channels tracked for active voice reference counting.
const MIDI_CHANNELS: usize = 16;
/// Number of valid 7-bit MIDI pitches (`0..=127`).
const MIDI_NOTES: usize = 128;
/// Maximum strum delay per voice in milliseconds.
const MAX_STRUM_MS: f32 = 500.0;
/// Maximum unordered chord-attack timing slop in milliseconds.
const MAX_SLOP_MS: f32 = 60.0;
/// Subtle per-voice velocity variation added by `slop` (`±8%`).
const SLOP_VELOCITY_VARIATION: f32 = 0.08;
/// Maximum humanize timing jitter in seconds (`20 ms`).
const HUMANIZE_MAX_JITTER_SECS: f32 = 0.02;
/// Minimum safe BPM used when computing rhythmic comping step durations.
const MIN_COMP_BPM: f32 = 20.0;
/// Default gate fraction for rhythmic comping re-triggers (`80%` of one 16th-note step).
const COMP_GATE_FRACTION: f32 = 0.80;
/// Number of 16th-note steps per quarter-note beat.
const SIXTEENTHS_PER_BEAT: f32 = 4.0;
/// Seconds per minute for tempo conversions.
const SECONDS_PER_MINUTE: f32 = 60.0;
/// Milliseconds per second.
const MS_PER_SECOND: f32 = 1000.0;

/// Parameter name constants (`SSOT`).
pub const PARAM_SCHEME: &str = "scheme";
pub const PARAM_CHORD_TYPE: &str = "chord_type";
pub const PARAM_INVERSION: &str = "inversion";
pub const PARAM_VOICING: &str = "voicing";
pub const PARAM_BASS_SPLIT: &str = "bass_split";
pub const PARAM_BASS_VOICING: &str = "bass_voicing";
pub const PARAM_EXTENSION: &str = "extension";
pub const PARAM_STRUM: &str = "strum";
pub const PARAM_STRUM_OCTAVES: &str = "strum_octaves";
pub const PARAM_STRUM_DIRECTION: &str = "strum_direction";
pub const PARAM_SLOP: &str = "slop";
pub const PARAM_VEL_SPREAD: &str = "vel_spread";
pub const PARAM_HUMANIZE: &str = "humanize";
pub const PARAM_KEY_LOCK: &str = "key_lock";
pub const PARAM_KEY_ROOT: &str = "key_root";
pub const PARAM_KEY_SCALE: &str = "key_scale";
pub const PARAM_COMP_PATTERN: &str = "comp_pattern";
pub const PARAM_BYPASS: &str = "bypass";

/// State for the [`ChordifierNode`], suitable for serialization.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChordifierState {
    /// Base chord interval quality.
    pub scheme: ChordScheme,
    /// Stackable harmonic extension (`None`, `6`, `m7`, `M7`, `9`, `add9`).
    pub extension: ChordExtension,
    /// Discrete legacy inversion offset (`-3..=3`).
    pub inversion: i32,
    /// Continuous note-by-note voicing glide (`-1.0..=+1.0`, sweeping `±3` octaves).
    pub voicing: f32,
    /// Enables an independent root-following bass split voice.
    pub bass_split: bool,
    /// Independent bass voicing control (`-2.0..=+2.0`).
    pub bass_voicing: f32,
    /// Velocity spread amount (`0.0..=1.0`).
    pub velocity_spread: f32,
    /// Ordered strum delay per voice in milliseconds (`0.0..=500.0 ms`).
    pub strum_ms: f32,
    /// Multi-octave strum/harp sweep span (`1..=3` octaves).
    pub strum_octaves: u8,
    /// Multi-octave strum/harp direction (`Up`, `Down`, `UpDown`).
    pub strum_direction: StrumDirection,
    /// Unordered finger-drop chord-attack timing slop in milliseconds (`0.0..=60.0 ms`).
    pub slop_ms: f32,
    /// Legacy humanization timing jitter (`0.0..=1.0`).
    pub humanize: f32,
    /// Locks input roots and triad qualities to `(key_root, key_scale)`.
    pub key_lock: bool,
    /// Key-lock tonic pitch class (`0 = C .. 11 = B`).
    pub key_root: u8,
    /// Key-lock scale mode (`Major` or `Minor`).
    pub key_scale: ChordKeyScale,
    /// Rhythmic chord comping pattern applied while keys are held.
    pub comp_pattern: CompPattern,
    /// Whether chord generation is bypassed (passing MIDI directly).
    pub bypass: bool,
}

impl Default for ChordifierState {
    fn default() -> Self {
        Self {
            scheme: ChordScheme::Major,
            extension: ChordExtension::None,
            inversion: 0,
            voicing: 0.0,
            bass_split: false,
            bass_voicing: -1.0,
            velocity_spread: 0.0,
            strum_ms: 0.0,
            strum_octaves: 1,
            strum_direction: StrumDirection::Up,
            slop_ms: 0.0,
            humanize: 0.0,
            key_lock: false,
            key_root: 0,
            key_scale: ChordKeyScale::Major,
            comp_pattern: CompPattern::Off,
            bypass: false,
        }
    }
}

crate::impl_node_state!(ChordifierState, "Chordifier", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control().filter(|x| x.is_finite()) {
            match name {
                PARAM_SCHEME | PARAM_CHORD_TYPE => {
                    self.scheme = ChordScheme::from_index(v.fast_round() as i32);
                }
                PARAM_EXTENSION => {
                    self.extension = ChordExtension::from_index(v.fast_round() as i32);
                }
                PARAM_INVERSION => {
                    self.inversion = (v.fast_round() as i32).clamp(-12, 12);
                }
                PARAM_VOICING => self.voicing = v.clamp(-1.0, 1.0),
                PARAM_BASS_SPLIT => self.bass_split = v > 0.5,
                PARAM_BASS_VOICING => self.bass_voicing = v.clamp(-2.0, 2.0),
                PARAM_VEL_SPREAD => self.velocity_spread = v.clamp(0.0, 1.0),
                PARAM_STRUM => self.strum_ms = v.clamp(0.0, MAX_STRUM_MS),
                PARAM_STRUM_OCTAVES => {
                    self.strum_octaves =
                        (v.fast_round() as i32).clamp(1, i32::from(MAX_STRUM_OCTAVES)) as u8;
                }
                PARAM_STRUM_DIRECTION => {
                    self.strum_direction = StrumDirection::from_index(v.fast_round() as i32);
                }
                PARAM_SLOP => self.slop_ms = v.clamp(0.0, MAX_SLOP_MS),
                PARAM_HUMANIZE => self.humanize = v.clamp(0.0, 1.0),
                PARAM_KEY_LOCK => self.key_lock = v > 0.5,
                PARAM_KEY_ROOT | "root" => {
                    self.key_root = (v.fast_round() as i32).rem_euclid(12) as u8;
                }
                PARAM_KEY_SCALE | "scale" => {
                    self.key_scale = ChordKeyScale::from_index(v.fast_round() as i32);
                }
                PARAM_COMP_PATTERN | "pattern" => {
                    self.comp_pattern = CompPattern::from_index(v.fast_round() as i32);
                }
                PARAM_BYPASS => self.bypass = v > 0.5,
                _ => {}
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            PARAM_SCHEME | PARAM_CHORD_TYPE => Some(DataValue::Control(self.scheme.to_index())),
            PARAM_EXTENSION => Some(DataValue::Control(self.extension.to_index())),
            PARAM_INVERSION => Some(DataValue::Control(self.inversion as f32)),
            PARAM_VOICING => Some(DataValue::Control(self.voicing)),
            PARAM_BASS_SPLIT => Some(DataValue::Control(if self.bass_split { 1.0 } else { 0.0 })),
            PARAM_BASS_VOICING => Some(DataValue::Control(self.bass_voicing)),
            PARAM_VEL_SPREAD => Some(DataValue::Control(self.velocity_spread)),
            PARAM_STRUM => Some(DataValue::Control(self.strum_ms)),
            PARAM_STRUM_OCTAVES => Some(DataValue::Control(f32::from(self.strum_octaves))),
            PARAM_STRUM_DIRECTION => Some(DataValue::Control(self.strum_direction.to_index())),
            PARAM_SLOP => Some(DataValue::Control(self.slop_ms)),
            PARAM_HUMANIZE => Some(DataValue::Control(self.humanize)),
            PARAM_KEY_LOCK => Some(DataValue::Control(if self.key_lock { 1.0 } else { 0.0 })),
            PARAM_KEY_ROOT | "root" => Some(DataValue::Control(f32::from(self.key_root))),
            PARAM_KEY_SCALE | "scale" => Some(DataValue::Control(self.key_scale.to_index())),
            PARAM_COMP_PATTERN | "pattern" => {
                Some(DataValue::Control(self.comp_pattern.to_index()))
            }
            PARAM_BYPASS => Some(DataValue::Control(if self.bypass { 1.0 } else { 0.0 })),
            _ => None,
        }
    }
});

/// Timestamped future MIDI event held in [`ChordifierNode`]'s fixed-capacity queue.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PendingEvent {
    pub(crate) abs_timing: u64,
    pub(crate) event: MidiEvent,
}

/// Per-input-key held state enabling live voicing glides and rhythmic comping.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct HeldChordMeta {
    pub(crate) active: bool,
    pub(crate) channel: u8,
    pub(crate) velocity: f32,
    pub(crate) trigger_abs_sample: u64,
    pub(crate) last_comp_step: i64,
}

/// Snapshot of voicing-affecting parameters to detect live automation changes on held chords.
#[derive(Debug, Clone, Copy, PartialEq)]
struct VoicingSignature {
    scheme: ChordType,
    extension: ChordExtension,
    inversion: i32,
    voicing: f32,
    bass_split: bool,
    bass_voicing: f32,
    strum_octaves: u8,
    strum_direction: StrumDirection,
    key_lock: bool,
    key_root: u8,
    key_scale: ChordKeyScale,
}

impl From<&ChordifierState> for VoicingSignature {
    fn from(s: &ChordifierState) -> Self {
        Self {
            scheme: s.scheme,
            extension: s.extension,
            inversion: s.inversion,
            voicing: s.voicing,
            bass_split: s.bass_split,
            bass_voicing: s.bass_voicing,
            strum_octaves: s.strum_octaves,
            strum_direction: s.strum_direction,
            key_lock: s.key_lock,
            key_root: s.key_root,
            key_scale: s.key_scale,
        }
    }
}

#[inline]
#[must_use]
const fn is_sounding_note_on(event: &MidiEvent) -> bool {
    matches!(event, MidiEvent::NoteOn { velocity, .. } if *velocity > 0.0)
}

#[inline]
#[must_use]
const fn is_note_off_event(event: &MidiEvent) -> bool {
    matches!(
        event,
        MidiEvent::NoteOff { .. } | MidiEvent::NoteOn { velocity: 0.0, .. }
    )
}

/// A graph node that generates chords from single MIDI notes.
///
/// Supports continuous note-by-note voicing glides, independent bass split/voicing,
/// harmonic extensions, key-lock diatonic snapping, multi-octave strum/harp sweeps,
/// unordered finger-drop slop, and rhythmic comping with zero real-time heap allocations.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "Chordifier",
    doc = "docs/modules/chordifier.md",
    bypassable,
    manual_state
)]
#[inputs(r#in(Midi, required, doc = "MIDI Input"))]
#[outputs(out(Midi, required, doc = "MIDI Output"))]
pub struct ChordifierNode {
    #[parameter(
        label = "Scheme",
        enum_type = ChordType,
        default = 0.0,
        doc = "Chord interval scheme"
    )]
    pub scheme: f32,
    last_synced_scheme: f32,
    last_voicing_sig: VoicingSignature,
    last_comp_pattern: CompPattern,
    pub state: ChordifierState,
    pub sample_rate: f32,
    pub current_abs_sample: u64,
    pub rng: StdRand,
    pub active_chords: Box<[SmallVec<[u8; MAX_CHORD_NOTES]>; MIDI_NOTES]>,
    held_meta: Box<[HeldChordMeta; MIDI_NOTES]>,
    sounding_counts: Box<[[u8; MIDI_NOTES]; MIDI_CHANNELS]>,
    pub pending_events: Box<HeaplessVec<PendingEvent, MAX_PENDING_EVENTS>>,
}

impl Default for ChordifierNode {
    fn default() -> Self {
        let state = ChordifierState::default();
        let last_voicing_sig = VoicingSignature::from(&state);
        let last_comp_pattern = state.comp_pattern;
        Self {
            scheme: 0.0,
            last_synced_scheme: 0.0,
            last_voicing_sig,
            last_comp_pattern,
            state,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            current_abs_sample: 0,
            rng: StdRand::with_seed(DEFAULT_RNG_SEED),
            active_chords: Box::new(core::array::from_fn(|_| SmallVec::new())),
            held_meta: Box::new([HeldChordMeta::default(); MIDI_NOTES]),
            sounding_counts: Box::new([[0_u8; MIDI_NOTES]; MIDI_CHANNELS]),
            pending_events: Box::new(HeaplessVec::new()),
        }
    }
}

impl ChordifierNode {
    #[must_use]
    pub fn extra_parameters_impl(&self) -> Vec<crate::graph::ParameterDefinition> {
        use crate::graph::ParameterDefinition;
        let ext_labels = ["none", "sixth", "m7", "maj7", "ninth", "add9"]
            .into_iter()
            .map(String::from)
            .collect();
        let dir_labels = ["up", "down", "updown"]
            .into_iter()
            .map(String::from)
            .collect();
        let scale_labels = ["major", "minor"].into_iter().map(String::from).collect();
        let comp_labels = [
            "off",
            "quarter",
            "offbeat",
            "bossa",
            "broken",
            "syncopated",
            "waltz",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        alloc::vec![
            ParameterDefinition::new_enum(PARAM_EXTENSION, "Extension", ext_labels, 0),
            ParameterDefinition::new_int(PARAM_INVERSION, "Inversion", -3.0, 3.0, 0.0),
            ParameterDefinition::new(PARAM_VOICING, "Voicing", -1.0, 1.0, 0.0),
            ParameterDefinition::new_int(PARAM_BASS_SPLIT, "Bass Split", 0.0, 1.0, 0.0),
            ParameterDefinition::new(PARAM_BASS_VOICING, "Bass Voicing", -2.0, 2.0, -1.0),
            ParameterDefinition::new(PARAM_VEL_SPREAD, "Vel Spread", 0.0, 1.0, 0.0),
            ParameterDefinition::new(PARAM_STRUM, "Strum", 0.0, MAX_STRUM_MS, 0.0).with_unit("ms"),
            ParameterDefinition::new_int(
                PARAM_STRUM_OCTAVES,
                "Strum Octaves",
                1.0,
                f32::from(MAX_STRUM_OCTAVES),
                1.0,
            ),
            ParameterDefinition::new_enum(PARAM_STRUM_DIRECTION, "Strum Dir", dir_labels, 0),
            ParameterDefinition::new(PARAM_SLOP, "Slop", 0.0, MAX_SLOP_MS, 0.0).with_unit("ms"),
            ParameterDefinition::new(PARAM_HUMANIZE, "Humanize", 0.0, 1.0, 0.0),
            ParameterDefinition::new_int(PARAM_KEY_LOCK, "Key Lock", 0.0, 1.0, 0.0),
            ParameterDefinition::new_int(PARAM_KEY_ROOT, "Key Root", 0.0, 11.0, 0.0),
            ParameterDefinition::new_enum(PARAM_KEY_SCALE, "Key Scale", scale_labels, 0),
            ParameterDefinition::new_enum(PARAM_COMP_PATTERN, "Comp Pattern", comp_labels, 0),
        ]
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        use crate::data_model::NodeState;
        self.state.get_parameter(name)
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        use crate::data_model::NodeState;
        self.state.set_parameter(name, value);
        if matches!(name, PARAM_SCHEME | PARAM_CHORD_TYPE) {
            self.scheme = self.state.scheme.to_index();
            self.last_synced_scheme = self.scheme;
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(state_any) = message
            && let Some(state) = state_any.as_any().downcast_ref::<ChordifierState>()
        {
            self.state = state.clone();
            self.scheme = self.state.scheme.to_index();
            self.last_synced_scheme = self.scheme;
        }
    }

    /// Pushes `event` into the bounded pending queue. Never drops a `NoteOff`: when full,
    /// evicts the latest queued future `NoteOn` so active voices can always release cleanly.
    fn push_pending(&mut self, event: PendingEvent) {
        if self.pending_events.is_full() && is_note_off_event(&event.event) {
            let victim = self
                .pending_events
                .iter()
                .enumerate()
                .filter(|(_, pe)| is_sounding_note_on(&pe.event))
                .max_by_key(|(_, pe)| pe.abs_timing)
                .map(|(idx, _)| idx);
            if let Some(idx) = victim {
                let evicted = self.pending_events.swap_remove(idx);
                crate::logging::debug!(
                    "Evicted future NoteOn at timing={} to guarantee NoteOff delivery",
                    evicted.abs_timing
                );
            }
        }
        if let Err(dropped) = self.pending_events.push(event) {
            crate::logging::debug!(
                "Chordifier pending MIDI queue reached capacity ({MAX_PENDING_EVENTS}) at timing={}",
                dropped.abs_timing
            );
        }
    }

    /// Computes `(attack_len, unique_len)` for `input_note`:
    /// - `attack_out[..attack_len]` preserves repeated bounce pitches in [`StrumDirection::UpDown`].
    /// - `unique_out[..unique_len]` stores the deduplicated pitch set for `active_chords` tracking.
    fn compute_chord_notes_for_input(
        &self,
        input_note: u8,
        attack_out: &mut [u8; MAX_CHORD_NOTES],
        unique_out: &mut [u8; MAX_CHORD_NOTES],
    ) -> (usize, usize) {
        let (eff_root, eff_scheme) = if self.state.key_lock {
            snap_root_and_quality_to_key(input_note, self.state.key_root, self.state.key_scale)
        } else {
            (input_note, self.state.scheme)
        };
        let mut base = [0_i32; MAX_BASE_CHORD_NOTES];
        let base_len =
            build_base_chord_notes(eff_root, eff_scheme, self.state.extension, &mut base);
        let bass_opt = if self.state.bass_split {
            compute_bass_split_note(eff_root, &base[..base_len], self.state.bass_voicing)
        } else {
            None
        };
        rotate_chord_inversion_steps(&mut base[..base_len], self.state.inversion);
        apply_continuous_chord_voicing(
            &mut base[..base_len],
            self.state.voicing,
            DEFAULT_VOICING_OCTAVE_SPAN,
        );
        let mut expanded = [0_i32; MAX_CHORD_NOTES];
        let exp_len = expand_multi_octave_notes(
            &base[..base_len],
            self.state.strum_octaves,
            self.state.strum_direction,
            &mut expanded,
        );
        let preserve_repeats = self.state.strum_direction == StrumDirection::UpDown;
        let mut attack_len = 0_usize;
        let mut unique_len = 0_usize;
        if let Some(bass) = bass_opt {
            let first_matches = expanded.first().copied() == Some(i32::from(bass)) && exp_len > 0;
            if !first_matches {
                attack_out[attack_len] = bass;
                attack_len += 1;
            }
            unique_out[unique_len] = bass;
            unique_len += 1;
        }
        for &p in &expanded[..exp_len] {
            if (0..=127).contains(&p) {
                let midi = p as u8;
                if attack_len < MAX_CHORD_NOTES
                    && (preserve_repeats || !attack_out[..attack_len].contains(&midi))
                {
                    attack_out[attack_len] = midi;
                    attack_len += 1;
                }
                if unique_len < MAX_CHORD_NOTES && !unique_out[..unique_len].contains(&midi) {
                    unique_out[unique_len] = midi;
                    unique_len += 1;
                }
            }
        }
        (attack_len, unique_len)
    }

    fn schedule_chord_attack(
        &mut self,
        notes: &[u8],
        channel: u8,
        velocity: f32,
        start_abs: u64,
        gate_samples: Option<u64>,
    ) {
        let count = notes.len().min(MAX_CHORD_NOTES);
        if count == 0 {
            return;
        }
        let mut order = [0_usize; MAX_CHORD_NOTES];
        for (i, slot) in order.iter_mut().take(count).enumerate() {
            *slot = i;
        }
        if self.state.slop_ms > 0.0 && count > 1 {
            for i in (1..count).rev() {
                let j = (self.rng.next() as usize) % (i + 1);
                order.swap(i, j);
            }
        }
        let strum_samples = (self.state.strum_ms * self.sample_rate / MS_PER_SECOND) as u64;
        let slop_max_samples = self.state.slop_ms * self.sample_rate / MS_PER_SECOND;
        let mut scheduled = [(0_u64, 0_u8, 0.0_f32); MAX_CHORD_NOTES];
        for (pos, &voice_idx) in order.iter().take(count).enumerate() {
            let out_note = notes[voice_idx];
            let mut delay = if self.state.strum_ms > 0.0 {
                (voice_idx as u64) * strum_samples
            } else {
                0
            };
            if self.state.slop_ms > 0.0 {
                let frac = if pos == 0 {
                    0.0
                } else {
                    (self.rng.next() % 1000) as f32 / 1000.0
                };
                delay += (frac * slop_max_samples) as u64;
            }
            if self.state.humanize > 0.0 {
                let jitter = (self.rng.next() % 1000) as f32 / 1000.0;
                delay +=
                    (jitter * self.state.humanize * HUMANIZE_MAX_JITTER_SECS * self.sample_rate)
                        as u64;
            }
            let mut final_vel = velocity;
            if self.state.velocity_spread > 0.0 {
                let rnd = (self.rng.next() % 100) as f32 / 50.0 - 1.0;
                final_vel = (final_vel + rnd * self.state.velocity_spread * 0.3).clamp(0.01, 1.0);
            }
            if self.state.slop_ms > 0.0 {
                let rnd = (self.rng.next() % 200) as f32 / 100.0 - 1.0;
                final_vel = (final_vel * (1.0 + rnd * SLOP_VELOCITY_VARIATION)).clamp(0.01, 1.0);
            }
            scheduled[pos] = (start_abs + delay, out_note, final_vel);
        }
        scheduled[..count].sort_unstable_by_key(|&(t, n, _)| (t, n));
        for idx in 0..count {
            let (on_time, out_note, final_vel) = scheduled[idx];
            if idx > 0 && scheduled[idx - 1].0 == on_time && scheduled[idx - 1].1 == out_note {
                continue;
            }
            if self
                .pending_events
                .iter()
                .any(|pe| pe.abs_timing == on_time && matches_note_on(pe.event, channel, out_note))
            {
                continue;
            }
            let earliest_future_on = self
                .pending_events
                .iter()
                .filter_map(|pe| {
                    (pe.abs_timing > on_time && matches_note_on(pe.event, channel, out_note))
                        .then_some(pe.abs_timing)
                })
                .min();
            let mut rem = 0_usize;
            while rem < self.pending_events.len() {
                let pe = self.pending_events[rem];
                let is_stale_off = pe.abs_timing > on_time
                    && earliest_future_on.is_none_or(|t_next| pe.abs_timing < t_next)
                    && matches_note_off(pe.event, channel, out_note);
                if is_stale_off {
                    let removed = self.pending_events.swap_remove(rem);
                    debug_assert_eq!(removed.abs_timing, pe.abs_timing);
                } else {
                    rem += 1;
                }
            }
            if self.is_pitch_active_before(channel, out_note, on_time)
                && !self.has_pending_note_off_at(channel, out_note, on_time)
            {
                push_note_off(self, on_time, channel, out_note);
            }
            self.push_pending(PendingEvent {
                abs_timing: on_time,
                event: MidiEvent::NoteOn {
                    channel,
                    note: out_note,
                    velocity: final_vel,
                },
            });
            let off_time = match (gate_samples.map(|g| on_time + g.max(1)), earliest_future_on) {
                (Some(gate_end), Some(t_next)) => Some(gate_end.min(t_next)),
                (Some(gate_end), None) => Some(gate_end),
                (None, Some(t_next)) => Some(t_next),
                (None, None) => None,
            };
            if let Some(t_off) = off_time
                && !self.has_pending_note_off_at(channel, out_note, t_off)
            {
                push_note_off(self, t_off, channel, out_note);
            }
        }
    }

    fn has_pending_note_off_at(&self, channel: u8, out_note: u8, at_abs: u64) -> bool {
        self.pending_events
            .iter()
            .any(|pe| pe.abs_timing == at_abs && matches_note_off(pe.event, channel, out_note))
    }

    fn is_pitch_active_before(&self, channel: u8, out_note: u8, at_abs: u64) -> bool {
        let mut latest: Option<(u64, u8, bool)> = None;
        for pe in &*self.pending_events {
            if pe.abs_timing >= at_abs {
                continue;
            }
            let state = match pe.event {
                MidiEvent::NoteOn {
                    channel: ch,
                    note: n,
                    velocity: v,
                } if ch == channel && n == out_note => Some((u8::from(v > 0.0), v > 0.0)),
                MidiEvent::NoteOff {
                    channel: ch,
                    note: n,
                    ..
                } if ch == channel && n == out_note => Some((0, false)),
                _ => None,
            };
            if let Some((phase, is_on)) = state
                && latest.is_none_or(|(t, p, _)| (pe.abs_timing, phase) >= (t, p))
            {
                latest = Some((pe.abs_timing, phase, is_on));
            }
        }
        if let Some((_, _, is_on)) = latest {
            return is_on;
        }
        let ch_idx = usize::from(channel) % MIDI_CHANNELS;
        let note_idx = usize::from(out_note);
        note_idx < MIDI_NOTES && self.sounding_counts[ch_idx][note_idx] > 0
    }

    fn is_pitch_held_by_other_key(
        &self,
        excluded_key: Option<usize>,
        channel: u8,
        out_note: u8,
    ) -> bool {
        for key_idx in 0..MIDI_NOTES {
            if Some(key_idx) == excluded_key {
                continue;
            }
            let meta = self.held_meta[key_idx];
            if meta.active
                && meta.channel == channel
                && self.active_chords[key_idx].contains(&out_note)
            {
                return true;
            }
        }
        false
    }

    fn cancel_future_events_and_release_if_sounding(
        &mut self,
        excluded_key: Option<usize>,
        channel: u8,
        out_note: u8,
        at_abs: u64,
    ) {
        if self.is_pitch_held_by_other_key(excluded_key, channel, out_note) {
            return;
        }
        let mut i = 0_usize;
        while i < self.pending_events.len() {
            let pe = self.pending_events[i];
            let matches_pitch = match pe.event {
                MidiEvent::NoteOn {
                    channel: ch,
                    note: n,
                    ..
                }
                | MidiEvent::NoteOff {
                    channel: ch,
                    note: n,
                    ..
                } => ch == channel && n == out_note,
                _ => false,
            };
            if pe.abs_timing >= at_abs && matches_pitch {
                let removed = self.pending_events.swap_remove(i);
                debug_assert_eq!(removed.abs_timing, pe.abs_timing);
            } else {
                i += 1;
            }
        }
        if self.is_pitch_active_before(channel, out_note, at_abs)
            && !self.is_pitch_held_by_other_key(excluded_key, channel, out_note)
        {
            self.push_pending(PendingEvent {
                abs_timing: at_abs,
                event: MidiEvent::NoteOff {
                    channel,
                    note: out_note,
                    velocity: 0.0,
                },
            });
        }
    }

    fn release_input_key(&mut self, note_idx: usize, channel: u8, at_abs: u64) {
        let mut snapshot = [0_u8; MAX_CHORD_NOTES];
        let chord_len = self.active_chords[note_idx].len().min(MAX_CHORD_NOTES);
        snapshot[..chord_len].copy_from_slice(&self.active_chords[note_idx][..chord_len]);
        self.active_chords[note_idx].clear();
        self.held_meta[note_idx] = HeldChordMeta::default();
        for &out_note in &snapshot[..chord_len] {
            self.cancel_future_events_and_release_if_sounding(
                Some(note_idx),
                channel,
                out_note,
                at_abs,
            );
        }
    }

    fn flush_all_sounding_notes(&mut self, out: &mut Vec<TimedMidiEvent>, timing: u32) {
        self.pending_events.clear();
        for (ch_idx, ch_counts) in self.sounding_counts.iter_mut().enumerate() {
            for (note_idx, count) in ch_counts.iter_mut().enumerate() {
                if *count > 0 {
                    *count = 0;
                    out.push(TimedMidiEvent {
                        timing,
                        event: MidiEvent::NoteOff {
                            channel: ch_idx as u8,
                            note: note_idx as u8,
                            velocity: 0.0,
                        },
                    });
                }
            }
        }
        self.active_chords.iter_mut().for_each(SmallVec::clear);
        self.held_meta.fill(HeldChordMeta::default());
    }

    fn apply_live_voicing_update(&mut self, at_abs: u64) {
        let is_sustained = self.state.comp_pattern == CompPattern::Off;
        for input_note in 0..MIDI_NOTES {
            let meta = self.held_meta[input_note];
            if !meta.active {
                continue;
            }
            let mut next_attack = [0_u8; MAX_CHORD_NOTES];
            let mut next_unique = [0_u8; MAX_CHORD_NOTES];
            let (_, next_len) = self.compute_chord_notes_for_input(
                input_note as u8,
                &mut next_attack,
                &mut next_unique,
            );
            let next_slice = &next_unique[..next_len];

            let mut old_notes = [0_u8; MAX_CHORD_NOTES];
            let old_len = self.active_chords[input_note].len().min(MAX_CHORD_NOTES);
            old_notes[..old_len].copy_from_slice(&self.active_chords[input_note][..old_len]);
            let old_slice = &old_notes[..old_len];

            self.active_chords[input_note].clear();
            self.active_chords[input_note].extend_from_slice(next_slice);

            if is_sustained {
                for &prev_n in old_slice {
                    if !next_slice.contains(&prev_n) {
                        self.cancel_future_events_and_release_if_sounding(
                            Some(input_note),
                            meta.channel,
                            prev_n,
                            at_abs,
                        );
                    }
                }
                for &new_n in next_slice {
                    if !old_slice.contains(&new_n)
                        && !self.is_pitch_held_by_other_key(Some(input_note), meta.channel, new_n)
                    {
                        self.push_pending(PendingEvent {
                            abs_timing: at_abs,
                            event: MidiEvent::NoteOn {
                                channel: meta.channel,
                                note: new_n,
                                velocity: meta.velocity,
                            },
                        });
                    }
                }
            }
        }
    }

    fn handle_comp_pattern_transition(&mut self, at_abs: u64) {
        let mut i = 0_usize;
        while i < self.pending_events.len() {
            let pe = self.pending_events[i];
            if pe.abs_timing >= at_abs
                && matches!(
                    pe.event,
                    MidiEvent::NoteOn { .. } | MidiEvent::NoteOff { .. }
                )
            {
                let removed = self.pending_events.swap_remove(i);
                debug_assert_eq!(removed.abs_timing, pe.abs_timing);
            } else {
                i += 1;
            }
        }
        let mut to_release = [(0_u8, 0_u8); MAX_PENDING_EVENTS];
        let mut release_len = 0_usize;
        for (ch_idx, ch_counts) in self.sounding_counts.iter().enumerate() {
            for (note_idx, &count) in ch_counts.iter().enumerate() {
                if count > 0 && release_len < MAX_PENDING_EVENTS {
                    to_release[release_len] = (ch_idx as u8, note_idx as u8);
                    release_len += 1;
                }
            }
        }
        for &(channel, note) in &to_release[..release_len] {
            self.push_pending(PendingEvent {
                abs_timing: at_abs,
                event: MidiEvent::NoteOff {
                    channel,
                    note,
                    velocity: 0.0,
                },
            });
        }
        for key_idx in 0..MIDI_NOTES {
            if self.held_meta[key_idx].active {
                self.held_meta[key_idx].trigger_abs_sample = at_abs;
                self.held_meta[key_idx].last_comp_step = -1;
                let meta = self.held_meta[key_idx];
                let mut atk = [0_u8; MAX_CHORD_NOTES];
                let mut uniq = [0_u8; MAX_CHORD_NOTES];
                let (atk_len, uniq_len) =
                    self.compute_chord_notes_for_input(key_idx as u8, &mut atk, &mut uniq);
                self.active_chords[key_idx].clear();
                self.active_chords[key_idx].extend_from_slice(&uniq[..uniq_len]);
                if self.state.comp_pattern == CompPattern::Off {
                    self.schedule_chord_attack(
                        &atk[..atk_len],
                        meta.channel,
                        meta.velocity,
                        at_abs,
                        None,
                    );
                }
            }
        }
    }

    fn advance_comping_for_block(&mut self, frames: usize, bpm: f32) {
        let mask = self.state.comp_pattern.step_mask();
        if mask.is_empty() {
            return;
        }
        let safe_bpm = if bpm.is_finite() {
            bpm.max(MIN_COMP_BPM)
        } else {
            120.0
        };
        let step_samples_f =
            (SECONDS_PER_MINUTE / safe_bpm / SIXTEENTHS_PER_BEAT) * self.sample_rate;
        let step_samples = (step_samples_f as u64).max(1);
        let gate_samples = ((step_samples_f * COMP_GATE_FRACTION) as u64).max(1);
        let block_start = self.current_abs_sample;
        let block_end = block_start + frames as u64;

        for input_note in 0..MIDI_NOTES {
            let meta = self.held_meta[input_note];
            if !meta.active || self.active_chords[input_note].is_empty() {
                continue;
            }
            let elapsed_end = block_end.saturating_sub(meta.trigger_abs_sample);
            let max_step = (elapsed_end / step_samples) as i64;
            let mut next_step = meta.last_comp_step + 1;
            while next_step <= max_step {
                let step_abs = meta.trigger_abs_sample + (next_step as u64) * step_samples;
                if step_abs >= block_end {
                    break;
                }
                if step_abs >= block_start {
                    let tier = mask[(next_step as usize) % mask.len()];
                    if tier > 0 {
                        let vel_mult = match tier {
                            1 => 0.58,
                            2 => 0.80,
                            _ => 1.0,
                        };
                        let mut atk = [0_u8; MAX_CHORD_NOTES];
                        let mut uniq = [0_u8; MAX_CHORD_NOTES];
                        let (full_len, uniq_len) = self.compute_chord_notes_for_input(
                            input_note as u8,
                            &mut atk,
                            &mut uniq,
                        );
                        let slice_len = if self.state.comp_pattern == CompPattern::BrokenHarp
                            && tier == 1
                            && uniq_len > 1
                        {
                            atk[0] = uniq[uniq_len - 1];
                            1
                        } else {
                            full_len
                        };
                        let step_vel = (meta.velocity * vel_mult).clamp(0.01, 1.0);
                        self.schedule_chord_attack(
                            &atk[..slice_len],
                            meta.channel,
                            step_vel,
                            step_abs,
                            Some(gate_samples),
                        );
                    }
                }
                self.held_meta[input_note].last_comp_step = next_step;
                next_step += 1;
            }
        }
    }

    fn record_emitted_event(&mut self, event: &MidiEvent) {
        match *event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } if usize::from(note) < MIDI_NOTES => {
                let ch = usize::from(channel) % MIDI_CHANNELS;
                let slot = &mut self.sounding_counts[ch][usize::from(note)];
                if velocity > 0.0 {
                    *slot = slot.saturating_add(1);
                } else {
                    *slot = slot.saturating_sub(1);
                }
            }
            MidiEvent::NoteOff { channel, note, .. } if usize::from(note) < MIDI_NOTES => {
                let ch = usize::from(channel) % MIDI_CHANNELS;
                let slot = &mut self.sounding_counts[ch][usize::from(note)];
                *slot = slot.saturating_sub(1);
            }
            _ => {}
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: ChordifierNodeInputs,
        outputs: &mut ChordifierNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        if (self.scheme - self.last_synced_scheme).abs() > f32::EPSILON {
            self.state.scheme = self.scheme_enum();
            self.last_synced_scheme = self.scheme;
        }

        let mut midi_out_buffer = pool.get_midi_buffer();
        let transport_pos = context.transport.position_samples.max(0) as u64;
        if context.transport.playing {
            if (transport_pos as i64 - self.current_abs_sample as i64).abs() > frames as i64 * 4 {
                self.flush_all_sounding_notes(midi_out_buffer.as_vec_mut(), 0);
            }
            self.current_abs_sample = transport_pos;
        }

        let midi_in_buf = inputs.r#in;
        if self.state.bypass {
            self.flush_all_sounding_notes(midi_out_buffer.as_vec_mut(), 0);
            if let Some(events) = midi_in_buf {
                midi_out_buffer.as_vec_mut().extend(events.iter().copied());
                pool.return_midi_buffer(events);
            }
            self.current_abs_sample += frames as u64;
            outputs.set_out(midi_out_buffer, pool);
            return;
        }

        if self.state.comp_pattern != self.last_comp_pattern {
            self.handle_comp_pattern_transition(self.current_abs_sample);
            self.last_comp_pattern = self.state.comp_pattern;
            self.last_voicing_sig = VoicingSignature::from(&self.state);
        }

        let current_sig = VoicingSignature::from(&self.state);
        if current_sig != self.last_voicing_sig {
            self.apply_live_voicing_update(self.current_abs_sample);
            self.last_voicing_sig = current_sig;
        }

        if let Some(events) = &midi_in_buf {
            for timed_event in events.iter() {
                let current_frame_abs = self.current_abs_sample + u64::from(timed_event.timing);
                match timed_event.event {
                    MidiEvent::NoteOn {
                        channel,
                        note,
                        velocity,
                    } if velocity > 0.0 => {
                        let note_idx = usize::from(note);
                        if note_idx >= MIDI_NOTES {
                            continue;
                        }
                        if self.held_meta[note_idx].active {
                            let prev_ch = self.held_meta[note_idx].channel;
                            self.release_input_key(note_idx, prev_ch, current_frame_abs);
                        }
                        let mut attack_notes = [0_u8; MAX_CHORD_NOTES];
                        let mut unique_notes = [0_u8; MAX_CHORD_NOTES];
                        let (attack_count, unique_count) = self.compute_chord_notes_for_input(
                            note,
                            &mut attack_notes,
                            &mut unique_notes,
                        );
                        self.active_chords[note_idx].clear();
                        self.active_chords[note_idx]
                            .extend_from_slice(&unique_notes[..unique_count]);
                        self.held_meta[note_idx] = HeldChordMeta {
                            active: true,
                            channel,
                            velocity,
                            trigger_abs_sample: current_frame_abs,
                            last_comp_step: -1,
                        };
                        if self.state.comp_pattern == CompPattern::Off {
                            self.schedule_chord_attack(
                                &attack_notes[..attack_count],
                                channel,
                                velocity,
                                current_frame_abs,
                                None,
                            );
                        }
                    }
                    MidiEvent::NoteOff { channel, note, .. }
                    | MidiEvent::NoteOn {
                        channel,
                        note,
                        velocity: 0.0,
                        ..
                    } => {
                        let note_idx = usize::from(note);
                        if note_idx >= MIDI_NOTES {
                            continue;
                        }
                        if self.held_meta[note_idx].active
                            && self.held_meta[note_idx].channel == channel
                        {
                            self.release_input_key(note_idx, channel, current_frame_abs);
                        }
                    }
                    _ => {
                        self.push_pending(PendingEvent {
                            abs_timing: current_frame_abs,
                            event: timed_event.event,
                        });
                    }
                }
            }
        }

        if self.state.comp_pattern != CompPattern::Off {
            self.advance_comping_for_block(frames, context.transport.bpm);
        }

        let buffer_end_time = self.current_abs_sample + frames as u64;
        let start_out_len = midi_out_buffer.as_vec().len();
        let mut i = 0_usize;
        while i < self.pending_events.len() {
            let pe = self.pending_events[i];
            if pe.abs_timing < buffer_end_time {
                let rel_time = if pe.abs_timing >= self.current_abs_sample {
                    (pe.abs_timing - self.current_abs_sample) as u32
                } else {
                    0
                };
                midi_out_buffer.as_vec_mut().push(TimedMidiEvent {
                    timing: rel_time,
                    event: pe.event,
                });
                let emitted = self.pending_events.swap_remove(i);
                debug_assert_eq!(emitted.abs_timing, pe.abs_timing);
            } else {
                i += 1;
            }
        }

        // Order emitted MIDI events chronologically with NoteOff strictly before NoteOn on ties.
        midi_out_buffer.as_vec_mut()[start_out_len..].sort_unstable_by_key(|ev| {
            let phase = if is_note_off_event(&ev.event) {
                0_u8
            } else if is_sounding_note_on(&ev.event) {
                2_u8
            } else {
                1_u8
            };
            (ev.timing, phase)
        });
        for idx in start_out_len..midi_out_buffer.as_vec().len() {
            let ev = midi_out_buffer.as_vec()[idx].event;
            self.record_emitted_event(&ev);
        }

        if let Some(events) = midi_in_buf {
            pool.return_midi_buffer(events);
        }
        self.current_abs_sample += frames as u64;
        outputs.set_out(midi_out_buffer, pool);
    }

    /// Resets the internal sample counter, RNG, active chords, sounding counts, held metadata,
    /// and pending events while preserving all user parameters.
    pub fn reset_impl(&mut self) {
        self.current_abs_sample = 0;
        self.rng = StdRand::with_seed(DEFAULT_RNG_SEED);
        for chord in &mut *self.active_chords {
            chord.clear();
        }
        self.held_meta.fill(HeldChordMeta::default());
        for ch_counts in &mut *self.sounding_counts {
            ch_counts.fill(0);
        }
        self.pending_events.clear();
        self.last_voicing_sig = VoicingSignature::from(&self.state);
        self.last_comp_pattern = self.state.comp_pattern;
    }
}
