use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

/// Defines a trigger for a specific articulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArticulationTrigger {
    /// A specific MIDI note triggers the articulation (Keyswitch).
    KeySwitch { note: u8 },
    /// A specific Program Change message triggers the articulation.
    ProgramChange { program: u8 },
    /// A MIDI Continuous Controller (CC) range triggers the articulation.
    ControlChange {
        cc: u8,
        min_value: u8,
        max_value: u8,
    },
    /// A note range that triggers an articulation change (keyswitch zone).
    KeySwitchZone {
        /// Lowest note in the zone (inclusive).
        low_note: u8,
        /// Highest note in the zone (inclusive).
        high_note: u8,
    },
    /// Velocity-based layer switching: select articulations based on velocity ranges.
    VelocityLayer {
        /// Minimum velocity (0–127, inclusive).
        min_velocity: u8,
        /// Maximum velocity (0–127, inclusive).
        max_velocity: u8,
    },
    /// CC-based switching with a threshold value.
    CcThreshold {
        /// The CC number to monitor.
        cc: u8,
        /// The threshold value: articulation activates when CC value >= threshold.
        threshold: u8,
    },
}

/// Keyswitch mode: latching retains the articulation, momentary resets on note-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KeyswitchMode {
    /// Latching: the articulation stays active until a different keyswitch is triggered.
    #[default]
    Latch,
    /// Momentary: the articulation is only active while the keyswitch note is held.
    Momentary,
}

/// A specific articulation definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Articulation {
    /// Human-readable name of the articulation (e.g., "Staccato", "Legato").
    pub name: String,
    /// The trigger condition that activates this articulation.
    pub trigger: ArticulationTrigger,
    /// A unique color or symbol index for the UI representation.
    pub color_index: usize,
    /// Offset values to apply to outgoing MIDI notes when active.
    pub note_offset: i8,
    /// Offset to apply to velocity.
    pub velocity_offset: i8,
    /// The keyswitch mode for this articulation.
    pub mode: KeyswitchMode,
}

/// An Expression Map contains advanced routing and articulation definitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ExpressionMap {
    /// The name of this map (e.g., "Violin Spiccato Map").
    pub name: String,
    /// A list of articulations defined in this map.
    pub articulations: Vec<Articulation>,
    /// The currently active articulation index.
    pub active_articulation: Option<usize>,
    /// Tracks which momentary keyswitches are currently held (note -> articulation index).
    pub held_momentary_notes: Vec<(u8, usize)>,
    /// Stores the previous articulation for restoring after a momentary release.
    pub previous_articulation: Option<usize>,
}

impl ExpressionMap {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            articulations: Vec::new(),
            active_articulation: None,
            held_momentary_notes: Vec::new(),
            previous_articulation: None,
        }
    }

    /// Adds an articulation to this expression map.
    pub fn add_articulation(&mut self, articulation: Articulation) {
        self.articulations.push(articulation);
    }

    /// Evaluates incoming MIDI events to determine if an articulation switch is triggered.
    ///
    /// Returns `true` if an articulation was switched.
    pub fn evaluate_trigger(&mut self, is_note_on: bool, note_or_cc: u8, value: u8) -> bool {
        // First pass: determine which articulation to activate (immutable borrow only).
        // We collect into a local to avoid conflicting borrows with activate_articulation.
        let mut activation: Option<(usize, KeyswitchMode, u8)> = None;

        for (i, articulation) in self.articulations.iter().enumerate() {
            match &articulation.trigger {
                ArticulationTrigger::KeySwitch { note } => {
                    if is_note_on && *note == note_or_cc {
                        activation = Some((i, articulation.mode, note_or_cc));
                    }
                }
                ArticulationTrigger::ControlChange {
                    cc,
                    min_value,
                    max_value,
                } => {
                    if !is_note_on
                        && *cc == note_or_cc
                        && value >= *min_value
                        && value <= *max_value
                    {
                        // CC triggers always use Latch semantics
                        activation = Some((i, KeyswitchMode::Latch, note_or_cc));
                    }
                }
                ArticulationTrigger::ProgramChange { program } => {
                    if !is_note_on && *program == note_or_cc {
                        activation = Some((i, KeyswitchMode::Latch, note_or_cc));
                    }
                }
                ArticulationTrigger::KeySwitchZone {
                    low_note,
                    high_note,
                } => {
                    if is_note_on && note_or_cc >= *low_note && note_or_cc <= *high_note {
                        activation = Some((i, articulation.mode, note_or_cc));
                    }
                }
                ArticulationTrigger::VelocityLayer {
                    min_velocity,
                    max_velocity,
                } => {
                    if is_note_on && value >= *min_velocity && value <= *max_velocity {
                        activation = Some((i, KeyswitchMode::Latch, note_or_cc));
                    }
                }
                ArticulationTrigger::CcThreshold { cc, threshold } => {
                    if !is_note_on && *cc == note_or_cc && value >= *threshold {
                        activation = Some((i, KeyswitchMode::Latch, note_or_cc));
                    }
                }
            }
        }

        // Second pass: apply activation (mutable borrow, no conflict with iteration)
        if let Some((idx, mode, note)) = activation {
            self.activate_articulation(idx, mode, note);
            true
        } else {
            false
        }
    }

    /// Handles note-off events for momentary keyswitch mode.
    ///
    /// Returns `true` if an articulation was restored.
    pub fn handle_note_off(&mut self, note: u8) -> bool {
        if let Some(pos) = self
            .held_momentary_notes
            .iter()
            .position(|(n, _)| *n == note)
        {
            self.held_momentary_notes.remove(pos);
            // Restore previous articulation if no other momentary keys are held
            if self.held_momentary_notes.is_empty() {
                self.active_articulation = self.previous_articulation.take();
            } else {
                // Use the most recent held momentary note's articulation
                let (_, art_idx) = self.held_momentary_notes[self.held_momentary_notes.len() - 1];
                self.active_articulation = Some(art_idx);
            }
            return true;
        }
        false
    }

    /// Activates an articulation, handling latch vs. momentary mode.
    fn activate_articulation(&mut self, index: usize, mode: KeyswitchMode, note: u8) {
        match mode {
            KeyswitchMode::Latch => {
                self.active_articulation = Some(index);
                // Clear any momentary state when latching
                self.held_momentary_notes.clear();
                self.previous_articulation = None;
            }
            KeyswitchMode::Momentary => {
                // Save the current articulation before switching (only if not already in momentary)
                if self.held_momentary_notes.is_empty() {
                    self.previous_articulation = self.active_articulation;
                }
                self.held_momentary_notes.push((note, index));
                self.active_articulation = Some(index);
            }
        }
    }

    /// Applies the currently active articulation's note/velocity offsets to a MIDI event.
    #[must_use]
    pub fn apply_articulation(
        &self,
        mut event: crate::events::MidiEvent,
    ) -> crate::events::MidiEvent {
        if let Some(idx) = self.active_articulation
            && let Some(articulation) = self.articulations.get(idx)
        {
            match &mut event {
                crate::events::MidiEvent::NoteOn { note, velocity, .. }
                | crate::events::MidiEvent::NoteOff { note, velocity, .. } => {
                    let new_note = (i16::from(*note) + i16::from(articulation.note_offset))
                        .clamp(0, 127) as u8;
                    *note = new_note;

                    let vel_offset = f32::from(articulation.velocity_offset) / 127.0;
                    *velocity = (*velocity + vel_offset).clamp(0.0, 1.0);
                }
                _ => {}
            }
        }
        event
    }
}
