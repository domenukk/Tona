use alloc::vec::Vec;

#[cfg(feature = "bevy")]
use bevy_reflect::{Reflect, prelude::ReflectDefault};
use serde::{Deserialize, Serialize};

use super::{FollowAction, PlaybackDirection, QuantizeGrid, TrigCondition};
use crate::fast_math::FastMathExt;

#[must_use]
pub const fn default_pattern_color() -> [u8; 3] {
    [80, 50, 20]
}

#[must_use]
pub const fn default_velocity_multiplier() -> f32 {
    1.0
}

#[must_use]
pub const fn default_pattern_length() -> usize {
    32
}

#[must_use]
pub const fn default_time_division() -> f32 {
    1.0
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
pub struct Pattern {
    /// Heuristic auto-name label (e.g., "DRUM", "CYBE")
    #[serde(default)]
    pub name: alloc::borrow::Cow<'static, str>,
    /// Unique identifier for this pattern instance
    #[serde(default)]
    pub id: alloc::borrow::Cow<'static, str>,
    /// ID used to track ancestry and variants
    #[serde(default)]
    pub parent_id: Option<alloc::borrow::Cow<'static, str>>,
    /// List of notes in the pattern.
    pub notes: Vec<NoteEvent>,
    /// List of notes in the B variation.
    #[serde(default)]
    pub notes_b: Vec<NoteEvent>,
    /// List of notes in the Fill variation.
    #[serde(default)]
    pub fill_notes: Vec<NoteEvent>,
    /// List of automation lanes in the pattern.
    #[serde(default)]
    pub automation_lanes: Vec<(
        alloc::borrow::Cow<'static, str>,
        crate::data_model::automation::AutomationLane<f32>,
    )>,
    /// List of automation lanes in the B variation.
    #[serde(default)]
    pub automation_lanes_b: Vec<(
        alloc::borrow::Cow<'static, str>,
        crate::data_model::automation::AutomationLane<f32>,
    )>,
    /// List of automation lanes in the Fill variation.
    #[serde(default)]
    pub fill_automation_lanes: Vec<(
        alloc::borrow::Cow<'static, str>,
        crate::data_model::automation::AutomationLane<f32>,
    )>,
    /// Is the B variation active?
    #[serde(default)]
    pub b_variation_active: bool,
    /// Is the fill active?
    #[serde(default)]
    pub fill_active: bool,
    /// Length of the pattern in steps (e.g., 16, 32, 64).
    #[serde(default = "default_pattern_length")]
    pub length: usize,
    /// Time division relative to 1/16th notes (e.g., 2.0 for 1/8th notes, 0.5 for 1/32nd).
    #[serde(default = "default_time_division")]
    pub time_division: f32,
    /// Playback direction for this pattern.
    #[serde(default)]
    pub playback_direction: PlaybackDirection,
    /// Per-pattern swing amount (0.0 to 1.0).
    #[serde(default)]
    pub swing: f32,
    /// Explicit per-pattern swing override (`Some(0.0)` forces straight timing over global swing).
    #[serde(default)]
    pub swing_override: Option<f32>,
    /// Starting step offset (0..length).
    #[serde(default)]
    pub offset: usize,
    /// Humanization amount (random nudge scale).
    #[serde(default)]
    pub humanize: f32,
    /// Transpose amount in semitones.
    #[serde(default)]
    pub transpose: i8,
    /// Global velocity multiplier (0.0 to 1.0).
    #[serde(default = "default_velocity_multiplier")]
    pub velocity_multiplier: f32,
    #[serde(default = "default_pattern_color")]
    pub color: [u8; 3],
    /// Action to take at the end of the pattern's playback
    #[serde(default)]
    pub follow_action: FollowAction,
    /// Per-pattern quantize grid. Overrides global grid if set.
    #[serde(default)]
    pub quantize_grid: Option<QuantizeGrid>,
}

impl Default for Pattern {
    fn default() -> Self {
        Self {
            name: alloc::borrow::Cow::default(),
            id: alloc::borrow::Cow::default(),
            parent_id: None,
            notes: Vec::new(),
            notes_b: Vec::new(),
            fill_notes: Vec::new(),
            automation_lanes: Vec::new(),
            automation_lanes_b: Vec::new(),
            fill_automation_lanes: Vec::new(),
            b_variation_active: false,
            fill_active: false,
            length: 32,
            time_division: default_time_division(),
            playback_direction: PlaybackDirection::default(),
            swing: 0.0,
            swing_override: None,
            offset: 0,
            humanize: 0.0,
            transpose: 0,
            velocity_multiplier: 1.0,
            color: default_pattern_color(),
            follow_action: FollowAction::default(),
            quantize_grid: None,
        }
    }
}

impl Pattern {
    #[must_use]
    pub const fn active_notes(&self) -> &Vec<NoteEvent> {
        if self.b_variation_active {
            &self.notes_b
        } else {
            &self.notes
        }
    }

    pub const fn active_notes_mut(&mut self) -> &mut Vec<NoteEvent> {
        if self.b_variation_active {
            &mut self.notes_b
        } else {
            &mut self.notes
        }
    }

    #[must_use]
    pub const fn active_automation_lanes(
        &self,
    ) -> &Vec<(
        alloc::borrow::Cow<'static, str>,
        crate::data_model::automation::AutomationLane<f32>,
    )> {
        if self.b_variation_active {
            &self.automation_lanes_b
        } else {
            &self.automation_lanes
        }
    }

    pub const fn active_automation_lanes_mut(
        &mut self,
    ) -> &mut Vec<(
        alloc::borrow::Cow<'static, str>,
        crate::data_model::automation::AutomationLane<f32>,
    )> {
        if self.b_variation_active {
            &mut self.automation_lanes_b
        } else {
            &mut self.automation_lanes
        }
    }

    /// Clears all notes from the pattern.
    pub fn clear(&mut self) {
        self.active_notes_mut().clear();
    }

    /// Adds a note to the pattern.
    pub fn add_note(&mut self, note: NoteEvent) {
        self.active_notes_mut().push(note);
    }

    /// Removes a note at the specified step and index.
    pub fn remove_note(&mut self, step: f32, note_index: usize) {
        self.active_notes_mut()
            .retain(|n| (n.step - step).abs() > 0.001 || n.note_index != note_index);
    }

    /// Rotates all steps in the pattern by the specified delta.
    pub fn rotate_steps(&mut self, delta: i32) {
        let len = self.length as f32;
        for note in self.active_notes_mut() {
            let raw = note.step + delta as f32;
            let new_step = raw - crate::fast_math::floor_f32(raw / len) * len;
            note.step = new_step;
        }
    }

    /// Quantizes all notes in the pattern to the specified grid.
    pub fn quantize(&mut self, grid: QuantizeGrid, strength: f32) {
        let grid_size = grid.to_step_size();
        for note in self.active_notes_mut() {
            let target_step = (note.step / grid_size).fast_round() * grid_size;
            note.step += (target_step - note.step) * strength;
        }
    }
}
#[must_use]
pub const fn default_trigger() -> bool {
    true
}

/// Velocity ramp mode for ratcheted notes.
///
/// Controls how velocity is distributed across repeated triggers within a single step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[repr(u8)]
pub enum VelocityRamp {
    /// Constant velocity across all ratchet triggers.
    #[default]
    Flat = 0,
    /// Velocity increases from soft to full across ratchet triggers.
    Rising = 1,
    /// Velocity decreases from full to soft across ratchet triggers.
    Falling = 2,
    /// Each ratchet trigger uses a random velocity.
    Random = 3,
}

impl From<u8> for VelocityRamp {
    fn from(value: u8) -> Self {
        match value {
            1 => Self::Rising,
            2 => Self::Falling,
            3 => Self::Random,
            _ => Self::Flat,
        }
    }
}

impl From<VelocityRamp> for u8 {
    fn from(value: VelocityRamp) -> Self {
        value as Self
    }
}

impl Serialize for VelocityRamp {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for VelocityRamp {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = u8::deserialize(deserializer)?;
        Ok(Self::from(value))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(Reflect))]
#[cfg_attr(feature = "bevy", reflect(Default))]
#[serde(default)]
/// Event representing a single note trigger.
pub struct NoteEvent {
    /// Start time in steps.
    pub step: f32, // Start time in steps
    /// Whether this event triggers a note (true) or just parameter locks (false)
    #[serde(default = "default_trigger")]
    pub trigger: bool,
    /// MIDI Note (0-127)
    pub note: u8,
    /// Note pitch index (Scale degree or Kit index).
    pub note_index: usize, // Pitch
    /// Note duration in steps.
    pub duration: f32, // Length in steps
    /// Note velocity (0.0 to 1.0).
    pub velocity: f32, // 0.0 to 1.0
    /// CV 1 output value (0.0 to 1.0)
    pub cv1: f32,
    /// CV 2 output value (0.0 to 1.0)
    pub cv2: f32,
    /// Probability of the note triggering (0.0 to 1.0).
    #[serde(default = "default_probability")]
    pub probability: f32,
    /// Micro-timing nudge (-0.5 to 0.5 steps).
    #[serde(default)]
    pub nudge: f32,
    /// Ratcheting (number of triggers per step).
    #[serde(default = "default_ratchet")]
    pub ratchet: u8,
    /// Retrigger rate (musical duration in steps between retriggers, e.g. 0.25 for 1/16th notes).
    #[serde(default)]
    pub retrigger_rate: f32,
    /// Velocity ramp mode for ratchets.
    #[serde(default)]
    pub velocity_ramp: VelocityRamp,
    /// Trigger condition.
    #[serde(default)]
    pub condition: TrigCondition,
    /// Parameter locks for this step.
    #[serde(default)]
    pub parameter_locks: Vec<(alloc::borrow::Cow<'static, str>, f32)>,
    /// Step action: conditionally jump to a relative step offset.
    #[serde(default)]
    pub jump_target: Option<i8>,
    /// Step action: conditionally reverse playback direction globally for the track.
    #[serde(default)]
    pub reverse_playback: bool,
    /// Probability for the step actions (jump/reverse) to trigger (0.0 to 1.0).
    #[serde(default = "default_probability")]
    pub action_probability: f32,
    /// Pitch bend (-1.0 to 1.0).
    #[serde(default)]
    pub pitch_bend: f32,
    /// Pressure / Aftertouch (0.0 to 1.0).
    #[serde(default)]
    pub pressure: f32,
    /// Timbre / CC74 (0.0 to 1.0).
    #[serde(default)]
    pub timbre: f32,
}

const fn default_probability() -> f32 {
    1.0
}

const fn default_ratchet() -> u8 {
    1
}

impl Default for NoteEvent {
    fn default() -> Self {
        Self {
            step: 0.0,
            trigger: true,
            note: 60,
            note_index: 0,
            duration: 1.0,
            velocity: 0.8,
            velocity_ramp: VelocityRamp::Flat,
            cv1: 0.0,
            cv2: 0.0,
            probability: 1.0,
            nudge: 0.0,
            ratchet: 1,
            retrigger_rate: 0.0,
            condition: TrigCondition::Always,
            parameter_locks: Vec::new(),
            jump_target: None,
            reverse_playback: false,
            action_probability: 1.0,
            pitch_bend: 0.0,
            pressure: 0.0,
            timbre: 0.0,
        }
    }
}
