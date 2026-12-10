mod note_triggers;
mod playback;
#[cfg(test)]
mod tests;

use alloc::vec::Vec;

use fast_rands::{Rand, StdRand};

// Re-export types so existing `engine::PendingNote` etc. paths keep working.
pub use super::types::{
    ActiveSlide, DeferredTrackCvEvent, DeferredTrackMidiEvent, NoteParams, NoteTriggerParams,
    PendingNote, StepActions, TimingOffsetParams, TriggerContext,
};
use crate::events::{MidiEvent, TimedMidiEvent};

/// Convert a track index to a MIDI channel byte.
/// Logs an error if the value exceeds u8 range (indicates a real bug),
/// but clamps rather than panicking on the RT thread.
#[inline]
fn track_to_channel(track_idx: usize) -> u8 {
    match u8::try_from(track_idx) {
        Ok(ch) => ch,
        Err(e) => {
            crate::logging::error!(
                "SequencerEngine: track_idx {track_idx} exceeds u8::MAX ({e}) — this is a bug! Clamping to 0."
            );
            debug_assert!(false, "track_idx {track_idx} exceeds u8 range");
            0
        }
    }
}

type ParameterLockEntry = (alloc::borrow::Cow<'static, str>, f32);

#[derive(Debug, Clone, Copy)]
pub(super) struct FiredStepNote {
    pub(super) note_idx: usize,
    pub(super) human_samples_q32: i64,
    pub(super) onset_timing: u32,
}

/// Pre-allocated runtime scratch buffers for [`SequencerEngine`], boxed together
/// to keep `SequencerNode` inline struct size compact (`<= 1,024 B`).
#[derive(Debug, Clone)]
pub struct SequencerEngineScratch {
    /// Per-track 128-bit mask of MIDI CCs currently overridden by step parameter locks.
    pub track_locked_cc_masks: Vec<[u64; 2]>,
    /// Pre-allocated recycled `parameter_locks` buffers paired with `scratch_notes` (`0` RT alloc/dealloc).
    pub(super) scratch_lock_vecs: Vec<Vec<ParameterLockEntry>>,
    /// Pre-allocated subset of step notes that passed condition and probability gates (`0` RT alloc).
    pub(super) fired_step_notes: Vec<FiredStepNote>,
}

impl Default for SequencerEngineScratch {
    fn default() -> Self {
        let mut pool = Vec::with_capacity(SCRATCH_LOCK_VEC_SLOTS);
        for _ in 0..SCRATCH_LOCK_VEC_SLOTS {
            pool.push(Vec::with_capacity(SCRATCH_LOCKS_PER_NOTE_CAPACITY));
        }
        Self {
            track_locked_cc_masks: vec![[0u64; 2]; crate::constants::MAX_SEQUENCER_TRACKS],
            scratch_lock_vecs: pool,
            fired_step_notes: Vec::with_capacity(SCRATCH_NOTES_CAPACITY),
        }
    }
}

/// Core playback engine for the sequencer.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SequencerEngine {
    /// Active tracking for `NoteOff` events.
    pub active_notes: Vec<PendingNote>,
    /// Active tracking for parameter slides.
    pub active_slides: Vec<ActiveSlide>,
    /// Random number generator for probability and random playback.
    pub rng: StdRand,
    /// Tracking for conditional triggers (per track).
    pub track_last_fired: Vec<bool>,
    /// Tracking for pattern cycles (per track).
    pub track_cycle_count: Vec<u32>,
    /// MPE round-robin channel assignment (1-15).
    pub next_mpe_channel: u8,
    /// Tracking for last sent CC values (per track, per CC).
    pub track_last_cc_values: Vec<Vec<f32>>,
    /// Scratch buffer for notes to avoid allocation.
    pub scratch_notes: Vec<crate::data_model::NoteEvent>,
    /// Boxed runtime scratch for CC lock masks and recycled note parameter-lock pools.
    #[serde(skip, default)]
    #[doc(hidden)]
    pub scratch: alloc::boxed::Box<SequencerEngineScratch>,
    /// Deferred MIDI events whose trigger offset extends into a future audio block.
    #[serde(default)]
    pub deferred_events: Vec<DeferredTrackMidiEvent>,
    /// Deferred CV events whose trigger offset extends into a future audio block.
    #[serde(default)]
    pub deferred_cv_events: Vec<DeferredTrackCvEvent>,
}

const EMBEDDED_BUILD: bool = cfg!(any(target_os = "none", feature = "embedded-dsp"));
/// Default PRNG seed for deterministic sequencer probability and random step playback.
const DEFAULT_SEQUENCER_RNG_SEED: u64 = 0x5E00_CE11_BEEF_CAFE;
const SCRATCH_NOTES_CAPACITY: usize = if EMBEDDED_BUILD { 16 } else { 32 };
const SCRATCH_LOCK_VEC_SLOTS: usize = if EMBEDDED_BUILD { 8 } else { 16 };
const SCRATCH_LOCKS_PER_NOTE_CAPACITY: usize = if EMBEDDED_BUILD { 8 } else { 16 };
const ACTIVE_NOTES_CAPACITY: usize = if EMBEDDED_BUILD { 32 } else { 128 };
const ACTIVE_SLIDES_CAPACITY: usize = if EMBEDDED_BUILD { 16 } else { 64 };
const DEFERRED_EVENTS_CAPACITY: usize = if EMBEDDED_BUILD { 32 } else { 128 };
const LOCK_PRESET: &str = "preset";
const LOCK_SOUND: &str = "sound";
const LOCK_SLIDE: &str = "slide";
const LOCK_SAMPLE_START: &str = "sample_start";

const STATIC_CC_LOCK_NAMES: [&str; 128] = [
    "cc_0", "cc_1", "cc_2", "cc_3", "cc_4", "cc_5", "cc_6", "cc_7", "cc_8", "cc_9", "cc_10",
    "cc_11", "cc_12", "cc_13", "cc_14", "cc_15", "cc_16", "cc_17", "cc_18", "cc_19", "cc_20",
    "cc_21", "cc_22", "cc_23", "cc_24", "cc_25", "cc_26", "cc_27", "cc_28", "cc_29", "cc_30",
    "cc_31", "cc_32", "cc_33", "cc_34", "cc_35", "cc_36", "cc_37", "cc_38", "cc_39", "cc_40",
    "cc_41", "cc_42", "cc_43", "cc_44", "cc_45", "cc_46", "cc_47", "cc_48", "cc_49", "cc_50",
    "cc_51", "cc_52", "cc_53", "cc_54", "cc_55", "cc_56", "cc_57", "cc_58", "cc_59", "cc_60",
    "cc_61", "cc_62", "cc_63", "cc_64", "cc_65", "cc_66", "cc_67", "cc_68", "cc_69", "cc_70",
    "cc_71", "cc_72", "cc_73", "cc_74", "cc_75", "cc_76", "cc_77", "cc_78", "cc_79", "cc_80",
    "cc_81", "cc_82", "cc_83", "cc_84", "cc_85", "cc_86", "cc_87", "cc_88", "cc_89", "cc_90",
    "cc_91", "cc_92", "cc_93", "cc_94", "cc_95", "cc_96", "cc_97", "cc_98", "cc_99", "cc_100",
    "cc_101", "cc_102", "cc_103", "cc_104", "cc_105", "cc_106", "cc_107", "cc_108", "cc_109",
    "cc_110", "cc_111", "cc_112", "cc_113", "cc_114", "cc_115", "cc_116", "cc_117", "cc_118",
    "cc_119", "cc_120", "cc_121", "cc_122", "cc_123", "cc_124", "cc_125", "cc_126", "cc_127",
];

impl Default for SequencerEngine {
    fn default() -> Self {
        Self {
            active_notes: Vec::with_capacity(ACTIVE_NOTES_CAPACITY),
            active_slides: Vec::with_capacity(ACTIVE_SLIDES_CAPACITY),
            rng: StdRand::with_seed(DEFAULT_SEQUENCER_RNG_SEED),
            track_last_fired: vec![false; crate::constants::MAX_SEQUENCER_TRACKS],
            track_cycle_count: vec![0; crate::constants::MAX_SEQUENCER_TRACKS],
            next_mpe_channel: 1,
            track_last_cc_values: vec![
                vec![0.0; crate::constants::MAX_MIDI_CC];
                crate::constants::MAX_SEQUENCER_TRACKS
            ],
            scratch_notes: Vec::with_capacity(SCRATCH_NOTES_CAPACITY),
            scratch: alloc::boxed::Box::default(),
            deferred_events: Vec::with_capacity(DEFERRED_EVENTS_CAPACITY),
            deferred_cv_events: Vec::with_capacity(DEFERRED_EVENTS_CAPACITY),
        }
    }
}

impl SequencerEngine {
    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-reserves all transient note, slide, deferred-event, and per-step scratch buffers off-RT.
    pub(crate) fn ensure_rt_capacities(&mut self, track_count: usize) {
        let min_tracks = track_count.max(crate::constants::MAX_SEQUENCER_TRACKS);
        if self.active_notes.capacity() < ACTIVE_NOTES_CAPACITY {
            self.active_notes
                .reserve(ACTIVE_NOTES_CAPACITY - self.active_notes.len());
        }
        if self.active_slides.capacity() < ACTIVE_SLIDES_CAPACITY {
            self.active_slides
                .reserve(ACTIVE_SLIDES_CAPACITY - self.active_slides.len());
        }
        if self.scratch_notes.capacity() < SCRATCH_NOTES_CAPACITY {
            self.scratch_notes
                .reserve(SCRATCH_NOTES_CAPACITY - self.scratch_notes.len());
        }
        if self.deferred_events.capacity() < DEFERRED_EVENTS_CAPACITY {
            self.deferred_events
                .reserve(DEFERRED_EVENTS_CAPACITY - self.deferred_events.len());
        }
        if self.deferred_cv_events.capacity() < DEFERRED_EVENTS_CAPACITY {
            self.deferred_cv_events
                .reserve(DEFERRED_EVENTS_CAPACITY - self.deferred_cv_events.len());
        }
        if self.track_last_fired.len() < min_tracks {
            self.track_last_fired.resize(min_tracks, false);
        }
        if self.track_cycle_count.len() < min_tracks {
            self.track_cycle_count.resize(min_tracks, 0);
        }
        while self.track_last_cc_values.len() < min_tracks {
            self.track_last_cc_values
                .push(vec![0.0; crate::constants::MAX_MIDI_CC]);
        }
        for row in &mut self.track_last_cc_values {
            if row.len() < crate::constants::MAX_MIDI_CC {
                row.resize(crate::constants::MAX_MIDI_CC, 0.0);
            }
        }
        if self.scratch.track_locked_cc_masks.len() < min_tracks {
            self.scratch
                .track_locked_cc_masks
                .resize(min_tracks, [0u64; 2]);
        }
        if self.scratch.scratch_lock_vecs.capacity() < SCRATCH_LOCK_VEC_SLOTS {
            self.scratch
                .scratch_lock_vecs
                .reserve(SCRATCH_LOCK_VEC_SLOTS - self.scratch.scratch_lock_vecs.len());
        }
        while self.scratch.scratch_lock_vecs.len() < SCRATCH_LOCK_VEC_SLOTS {
            self.scratch
                .scratch_lock_vecs
                .push(Vec::with_capacity(SCRATCH_LOCKS_PER_NOTE_CAPACITY));
        }
        if self.scratch.fired_step_notes.capacity() < SCRATCH_NOTES_CAPACITY {
            self.scratch
                .fired_step_notes
                .reserve(SCRATCH_NOTES_CAPACITY - self.scratch.fired_step_notes.len());
        }
    }

    /// Resets transient playback state and PRNG without reallocating scratch storage.
    pub fn reset(&mut self) {
        self.active_notes.clear();
        self.active_slides.clear();
        self.rng = StdRand::with_seed(DEFAULT_SEQUENCER_RNG_SEED);
        self.track_last_fired.fill(false);
        self.track_cycle_count.fill(0);
        self.next_mpe_channel = Self::MPE_FIRST_MEMBER_CHANNEL;
        for row in &mut self.track_last_cc_values {
            row.fill(0.0);
        }
        self.scratch.track_locked_cc_masks.fill([0u64; 2]);
        self.scratch.fired_step_notes.clear();
        self.recycle_scratch_notes();
        self.deferred_events.clear();
        self.deferred_cv_events.clear();
    }

    #[inline]
    fn intern_lock_name(name: &str) -> alloc::borrow::Cow<'static, str> {
        match name {
            LOCK_PRESET => alloc::borrow::Cow::Borrowed(LOCK_PRESET),
            LOCK_SOUND => alloc::borrow::Cow::Borrowed(LOCK_SOUND),
            LOCK_SLIDE => alloc::borrow::Cow::Borrowed(LOCK_SLIDE),
            LOCK_SAMPLE_START => alloc::borrow::Cow::Borrowed(LOCK_SAMPLE_START),
            _ => {
                let cc = Self::map_param_name_to_cc(name);
                alloc::borrow::Cow::Borrowed(STATIC_CC_LOCK_NAMES[usize::from(cc).min(127)])
            }
        }
    }

    fn recycle_scratch_notes(&mut self) {
        for note in &mut self.scratch_notes {
            let mut locks = core::mem::take(&mut note.parameter_locks);
            if locks.capacity() > 0 {
                locks.clear();
                if self.scratch.scratch_lock_vecs.len() < self.scratch.scratch_lock_vecs.capacity()
                {
                    self.scratch.scratch_lock_vecs.push(locks);
                }
            }
        }
        self.scratch_notes.clear();
    }

    /// Resolves the active playback pattern for `track_data`.
    ///
    /// When `fill_mode` is active and `fill_patterns[pattern_index]` contains
    /// notes, that dedicated fill pattern is played. When `fill_patterns[pattern_index]`
    /// is empty, playback falls back to the main `patterns[pattern_index]` so steps
    /// tagged `TrigCondition::Fill` fire and `TrigCondition::NotFill` steps mute.
    #[inline]
    #[must_use]
    pub(super) fn resolve_playback_pattern(
        track_data: &crate::data_model::TrackData,
        pattern_index: usize,
        fill_mode: bool,
    ) -> Option<&crate::data_model::Pattern> {
        if fill_mode {
            track_data
                .fill_patterns
                .get(pattern_index)
                .filter(|pat| !pat.active_notes().is_empty())
                .or_else(|| track_data.patterns.get(pattern_index))
        } else {
            track_data.patterns.get(pattern_index)
        }
    }

    fn populate_scratch_notes_zero_alloc(
        &mut self,
        data: &crate::data_model::SequencerData,
        track_idx: usize,
        step: usize,
        pattern_index: usize,
    ) {
        use crate::fast_math::FastMathExt;

        self.recycle_scratch_notes();
        if self.scratch_notes.capacity() == 0 {
            #[cfg(feature = "std")]
            let in_rt = crate::safety::is_in_real_time_context();
            #[cfg(not(feature = "std"))]
            let in_rt = true;
            if !in_rt {
                self.scratch_notes.reserve(SCRATCH_NOTES_CAPACITY);
            }
        }

        let Some(track_data) = data.tracks.get(track_idx) else {
            return;
        };
        let Some(pattern) =
            Self::resolve_playback_pattern(track_data, pattern_index, data.fill_mode)
        else {
            return;
        };

        for src in pattern.active_notes() {
            if src.step < 0.0 || (src.step.fast_floor() as usize) != step {
                continue;
            }
            if self.scratch_notes.len() >= self.scratch_notes.capacity() {
                break;
            }
            let locks = if src.parameter_locks.is_empty() {
                Vec::new()
            } else if let Some(mut pooled) = self.scratch.scratch_lock_vecs.pop() {
                pooled.clear();
                for (name, val) in &src.parameter_locks {
                    if pooled.len() >= pooled.capacity() {
                        break;
                    }
                    pooled.push((Self::intern_lock_name(name), *val));
                }
                pooled
            } else {
                Vec::new()
            };
            self.scratch_notes.push(crate::data_model::NoteEvent {
                step: src.step,
                trigger: src.trigger,
                note: src.note,
                note_index: src.note_index,
                duration: src.duration,
                velocity: src.velocity,
                cv1: src.cv1,
                cv2: src.cv2,
                probability: src.probability,
                nudge: src.nudge,
                ratchet: src.ratchet,
                retrigger_rate: src.retrigger_rate,
                velocity_ramp: src.velocity_ramp,
                condition: src.condition,
                parameter_locks: locks,
                jump_target: src.jump_target,
                reverse_playback: src.reverse_playback,
                action_probability: src.action_probability,
                pitch_bend: src.pitch_bend,
                pressure: src.pressure,
                timbre: src.timbre,
            });
        }
    }

    /// MPE Lower Zone Master / Global channel (0-indexed MIDI Ch 1).
    pub const MPE_MASTER_CHANNEL: u8 = 0;
    /// First MPE Lower Zone per-voice member channel (0-indexed MIDI Ch 2).
    pub const MPE_FIRST_MEMBER_CHANNEL: u8 = 1;
    /// Last MPE Lower Zone per-voice member channel (0-indexed MIDI Ch 16).
    pub const MPE_LAST_MEMBER_CHANNEL: u8 = 15;
    /// MIDI CC used for portamento / pitch glide time.
    pub const CC_PORTAMENTO_TIME: u8 = 5;
    /// MIDI CC used for portamento / legato switch on/off.
    pub const CC_PORTAMENTO_SWITCH: u8 = 65;
    /// MIDI CC used for per-step sample start offset locks.
    pub const CC_SAMPLE_START_OFFSET: u8 = 103;

    /// Maps a `preset` / `sound` parameter lock value to a 7-bit MIDI `ProgramChange` index.
    ///
    /// Integer preset indices `>= 1.0` pass through directly (rounded & clamped to `1..=127`),
    /// while normalized values in `(0.0, 1.0)` map proportionally onto `0..=127`.
    #[inline]
    #[must_use]
    pub fn resolve_program_change_value(val: f32) -> u8 {
        if !val.is_finite() || val <= 0.0 {
            return 0;
        }
        if val >= 1.0 {
            crate::fast_math::FastMathExt::fast_round(val).clamp(0.0, 127.0) as u8
        } else {
            (val * 127.0 + 0.5).clamp(0.0, 127.0) as u8
        }
    }

    /// Default unlocked CC value emitted when clearing a prior step's parameter lock.
    #[inline]
    #[must_use]
    pub(super) const fn default_unlocked_cc_value(controller: u8) -> f32 {
        match controller {
            7 | 74 => 1.0,
            10 => 0.5,
            _ => 0.0,
        }
    }

    /// Maps a parameter lock name to a MIDI CC number.
    #[must_use]
    pub fn map_param_name_to_cc(name: &str) -> u8 {
        match name {
            "cutoff" | "filter_cutoff" => 74,
            "res" | "resonance" | "filter_res" => 71,
            "attack" => 73,
            "decay" => 75,
            "sustain" => 79,
            "release" => 72,
            "pan" => 10,
            "vol" | "volume" => 7,
            "slide" | "glide" | "portamento" => Self::CC_PORTAMENTO_TIME,
            "sample_start" => Self::CC_SAMPLE_START_OFFSET,
            n if n.starts_with("cc_") => n
                .strip_prefix("cc_")
                .unwrap_or("102")
                .parse::<u8>()
                .unwrap_or(102),
            _ => 102, // Default to first unused generic CC
        }
    }

    /// `audition_step` function.
    pub fn audition_step(
        &mut self,
        data: &crate::data_model::SequencerData,
        track_idx: usize,
        step: usize,
        pattern_index: usize,
        per_track_events: &mut [Vec<TimedMidiEvent>],
    ) {
        self.populate_scratch_notes_zero_alloc(data, track_idx, step, pattern_index);
        for note in &self.scratch_notes {
            let pitch = Self::calculate_pitch_for_track(
                data,
                track_idx,
                note.note,
                note.note_index,
                0,
                None,
            );

            // Send param locks
            for (name, val) in &note.parameter_locks {
                if name == "preset" || name == "sound" {
                    let program = Self::resolve_program_change_value(*val);
                    per_track_events[track_idx].push(TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::ProgramChange {
                            channel: track_to_channel(track_idx),
                            program,
                        },
                    });
                    continue;
                }

                let cc = Self::map_param_name_to_cc(name);
                per_track_events[track_idx].push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: track_to_channel(track_idx),
                        controller: cc,
                        value: *val,
                    },
                });
            }

            per_track_events[track_idx].push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: track_to_channel(track_idx),
                    note: pitch,
                    velocity: note.velocity,
                },
            });
        }
    }

    /// `stop_audition` function.
    pub fn stop_audition(
        &mut self,
        data: &crate::data_model::SequencerData,
        track_idx: usize,
        step: usize,
        pattern_index: usize,
        per_track_events: &mut [Vec<TimedMidiEvent>],
    ) {
        self.populate_scratch_notes_zero_alloc(data, track_idx, step, pattern_index);
        for note in &self.scratch_notes {
            let pitch = Self::calculate_pitch_for_track(
                data,
                track_idx,
                note.note,
                note.note_index,
                0,
                None,
            );
            per_track_events[track_idx].push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: track_to_channel(track_idx),
                    note: pitch,
                    velocity: 0.0,
                },
            });
        }
    }

    /// Triggers notes for a specific track, handling probability, nudge, ratchet, and arp modes.
    pub fn trigger_step_notes_for_track(&mut self, ctx: &mut TriggerContext<'_>) -> StepActions {
        let mut actions = StepActions::default();
        if !Self::is_track_audible(ctx.data, ctx.track_idx) {
            return actions;
        }

        let (cycle_count, last_fired_curr, last_fired_prev) =
            self.gather_track_trigger_state(ctx.track_idx);

        self.populate_scratch_notes_zero_alloc(
            ctx.data,
            ctx.track_idx,
            ctx.step,
            ctx.pattern_index,
        );

        Self::generate_euclidean_notes(
            &mut self.rng,
            &mut self.scratch_notes,
            ctx.track_idx,
            ctx.pattern_index,
            ctx.step,
            ctx.data,
        );

        let arp_mode = ctx
            .data
            .tracks
            .get(ctx.track_idx)
            .map_or(crate::data_model::ArpMode::Off, |t| t.arp_mode);
        Self::sort_arp_notes(&mut self.rng, &mut self.scratch_notes, arp_mode);

        let note_count =
            if arp_mode != crate::data_model::ArpMode::Off && self.scratch_notes.len() > 1 {
                self.scratch_notes.len()
            } else {
                1
            };

        let had_notes = !self.scratch_notes.is_empty();
        let any_fired = self.process_note_triggers(
            ctx,
            &mut actions,
            cycle_count,
            last_fired_curr,
            last_fired_prev,
            note_count,
        );

        if had_notes {
            self.track_last_fired[ctx.track_idx] = any_fired;
        }
        actions
    }

    /// Gathers cycle count and last-fired state for a track and its predecessor.
    fn gather_track_trigger_state(&self, track_idx: usize) -> (u32, bool, bool) {
        let cycle_count = self.track_cycle_count.get(track_idx).map_or(0, |&c| c);
        let last_fired_curr = self.track_last_fired.get(track_idx).is_some_and(|&f| f);
        let last_fired_prev =
            track_idx > 0 && self.track_last_fired.get(track_idx - 1).is_some_and(|&f| f);
        (cycle_count, last_fired_curr, last_fired_prev)
    }

    /// Iterates through scratch notes, evaluating conditions/probability first into pre-reserved
    /// scratch before restoring unlocked CCs at `<= min_fired_note_onset_timing` and emitting triggers.
    fn process_note_triggers(
        &mut self,
        ctx: &mut TriggerContext<'_>,
        actions: &mut StepActions,
        cycle_count: u32,
        last_fired_curr: bool,
        last_fired_prev: bool,
        note_count: usize,
    ) -> bool {
        const PROBABILITY_MODULUS: u64 = 1_000;
        const PROBABILITY_SCALE: f32 = 1_000.0;

        self.scratch.fired_step_notes.clear();
        if self.scratch_notes.is_empty() {
            return false;
        }
        if self.scratch.fired_step_notes.capacity() == 0 {
            #[cfg(feature = "std")]
            let in_rt = crate::safety::is_in_real_time_context();
            #[cfg(not(feature = "std"))]
            let in_rt = true;
            if !in_rt {
                self.scratch
                    .fired_step_notes
                    .reserve(SCRATCH_NOTES_CAPACITY);
            }
        }

        let step_timing = Self::compute_step_timing_context_q32(ctx);
        let mut min_onset_timing = u32::MAX;

        for note_idx in 0..self.scratch_notes.len() {
            let condition = self.scratch_notes[note_idx].condition;
            let probability = self.scratch_notes[note_idx].probability;

            let random_coin =
                f32::from((self.rng.next() % PROBABILITY_MODULUS) as u16) / PROBABILITY_SCALE;
            if !Self::evaluate_condition(
                condition,
                cycle_count,
                last_fired_curr,
                last_fired_prev,
                ctx.data.fill_mode,
                random_coin,
            ) {
                continue;
            }

            if probability < 1.0 {
                let r_u16 = (self.rng.next() % PROBABILITY_MODULUS) as u16;
                let r = f32::from(r_u16) / PROBABILITY_SCALE;
                if r >= probability {
                    continue;
                }
            }

            if self.scratch.fired_step_notes.len() >= self.scratch.fired_step_notes.capacity() {
                break;
            }

            let human_samples_q32 =
                crate::modules::sequencer::clock::SequencerClock::organic_timing_jitter_q32(
                    &mut self.rng,
                    ctx.humanize,
                    step_timing.max_human_q32,
                );
            let onset_timing = self.compute_note_onset_timing_u32(
                note_idx,
                note_count,
                human_samples_q32,
                &step_timing,
            );
            min_onset_timing = min_onset_timing.min(onset_timing);
            self.scratch.fired_step_notes.push(FiredStepNote {
                note_idx,
                human_samples_q32,
                onset_timing,
            });
        }

        if self.scratch.fired_step_notes.is_empty() {
            return false;
        }

        self.restore_unlocked_step_parameter_locks(ctx, min_onset_timing);

        let fired_len = self.scratch.fired_step_notes.len();
        for fired_pos in 0..fired_len {
            let fired = self.scratch.fired_step_notes[fired_pos];
            let note_idx = fired.note_idx;
            let params = NoteParams {
                note_idx,
                note_pitch: self.scratch_notes[note_idx].note,
                note_index: self.scratch_notes[note_idx].note_index,
                velocity: self.scratch_notes[note_idx].velocity,
                duration: self.scratch_notes[note_idx].duration,
                nudge: self.scratch_notes[note_idx].nudge,
                ratchet: self.scratch_notes[note_idx].ratchet.max(1),
                note_count,
            };
            self.emit_note_with_ratchets(
                &params,
                fired,
                fired_pos == 0,
                &step_timing,
                ctx,
                actions,
            );
        }
        true
    }
}
