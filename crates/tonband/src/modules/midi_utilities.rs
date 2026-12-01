use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    events::MidiEvent,
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

/// Audio node that converts MIDI note numbers to frequency values.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "NoteToFrequency",
    doc = "docs/modules/note_to_frequency.md",
    manual_state,
    source
)]
#[inputs(
    r#in(Any, required, doc = "MIDI Note events or Note Number (Control)."),
    events(Any, doc = "Alias for 'in' (Legacy)")
)]
#[outputs(
    out(Control, doc = "Frequency (Hz) of last note."),
    gate(Control, doc = "Gate signal (1.0 = Note On, 0.0 = Note Off).")
)]
pub struct NoteToFrequencyNode {
    pub current_note: Option<u8>,
    pub held_notes: Vec<u8>, // Stack of held notes for priority
    pub pending_midi: Vec<crate::events::TimedMidiEvent>,
    pub current_frequency: f32,
}

impl Default for NoteToFrequencyNode {
    fn default() -> Self {
        Self {
            current_note: None,
            held_notes: Vec::new(),
            pending_midi: Vec::new(),
            current_frequency: 440.0,
        }
    }
}

impl NoteToFrequencyNode {
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        self.current_note.is_some() as u32
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::MidiEvent(events) = message {
            self.pending_midi.extend(events);
        }
    }

    pub fn reset_impl(&mut self) {
        self.current_note = None;
        self.held_notes.clear();
        self.pending_midi.clear();
        self.current_frequency = 440.0;
    }

    fn apply_midi_event(&mut self, event: MidiEvent) {
        match event {
            MidiEvent::NoteOn {
                note,
                velocity: vel,
                ..
            } => {
                if vel > 0.0 {
                    self.held_notes.push(note);
                    self.current_note = Some(note);
                } else {
                    self.held_notes.retain(|n| *n != note);
                    self.current_note = self.held_notes.last().copied();
                }
            }
            MidiEvent::NoteOff { note, .. } => {
                self.held_notes.retain(|n| *n != note);
                self.current_note = self.held_notes.last().copied();
            }
            _ => {}
        }
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub(crate) fn process(
        &mut self,
        inputs: NoteToFrequencyNodeInputs,
        outputs: &mut NoteToFrequencyNodeOutputsWriter,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        for timed_event in core::mem::take(&mut self.pending_midi) {
            self.apply_midi_event(timed_event.event);
        }

        // Handle input from 'in' port
        if let Some(val) = inputs.r#in {
            match val {
                DataValue::Midi(events) => {
                    for timed_event in events.iter() {
                        self.apply_midi_event(timed_event.event);
                    }
                }
                DataValue::Control(val) => {
                    let note = val.clamp(0.0, 127.0) as u8;
                    if note > 0 && val > 0.001 {
                        self.current_note = Some(note);
                    }
                }
                _ => {}
            }
        }

        // Handle input from 'events' port (Legacy Alias)
        if let Some(val) = inputs.events {
            match val {
                DataValue::Midi(events) => {
                    for timed_event in events.iter() {
                        self.apply_midi_event(timed_event.event);
                    }
                }
                DataValue::Control(val) => {
                    let note = val.clamp(0.0, 127.0) as u8;
                    if note > 0 && val > 0.001 {
                        self.current_note = Some(note);
                    }
                }
                _ => {}
            }
        }

        if let Some(note) = self.current_note {
            self.current_frequency = crate::fast_math::midi_note_to_freq(note);
        }

        let gate = if self.current_note.is_some() {
            1.0
        } else {
            0.0
        };

        outputs.set_out(self.current_frequency, pool);
        outputs.set_gate(gate, pool);
    }
}

/// `NoteToFrequencyState` struct.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct NoteToFrequencyState;
crate::impl_node_state!(NoteToFrequencyState, "Note to Freq", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, _name: &str, _value: DataValue) {}
    fn get_parameter(&self, _name: &str) -> Option<DataValue> {
        None
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_model::NodeState;

    #[test]
    fn test_note_to_freq_default() {
        let node = NoteToFrequencyNode::default();
        assert!(node.current_note.is_none());
        assert_eq!(node.held_notes.len(), 0);
        assert!((node.current_frequency - 440.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_note_to_freq_conversion() {
        // MIDI note 69 = A4 = 440 Hz
        let freq = crate::fast_math::midi_note_to_freq(69);
        assert!(
            (freq - 440.0).abs() < 1.0,
            "MIDI note 69 should be ~440 Hz, got {freq}"
        );
    }

    #[test]
    fn test_note_to_freq_octave_relationship() {
        // An octave up (note + 12) should double the frequency
        let freq_a4 = crate::fast_math::midi_note_to_freq(69);
        let freq_a5 = crate::fast_math::midi_note_to_freq(81);
        let ratio = freq_a5 / freq_a4;
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "Octave should double frequency, ratio = {ratio}"
        );
    }

    #[test]
    fn test_note_to_freq_middle_c() {
        // MIDI note 60 = C4 ≈ 261.63 Hz
        let freq = crate::fast_math::midi_note_to_freq(60);
        assert!(
            (freq - 261.63).abs() < 1.0,
            "MIDI note 60 should be ~261.63 Hz, got {freq}"
        );
    }

    #[test]
    fn test_held_notes_stack_priority() {
        let mut node = NoteToFrequencyNode::default();
        // Play two notes, most recent should be current
        node.held_notes.push(60);
        node.current_note = Some(60);
        node.held_notes.push(64);
        node.current_note = Some(64);

        assert_eq!(node.current_note, Some(64));

        // Release top note, should fall back to previous
        node.held_notes.retain(|n| *n != 64);
        node.current_note = node.held_notes.last().copied();
        assert_eq!(node.current_note, Some(60));
    }

    #[test]
    fn test_held_notes_all_released() {
        let mut node = NoteToFrequencyNode::default();
        node.held_notes.push(60);
        node.current_note = Some(60);

        node.held_notes.retain(|n| *n != 60);
        node.current_note = node.held_notes.last().copied();
        assert!(node.current_note.is_none());
    }

    #[test]
    fn test_gate_signal_logic() {
        let node = NoteToFrequencyNode::default();
        let gate = if node.current_note.is_some() {
            1.0_f32
        } else {
            0.0
        };
        assert!(gate.abs() < f32::EPSILON, "No note → gate should be 0");

        let node_on = NoteToFrequencyNode {
            current_note: Some(60),
            ..NoteToFrequencyNode::default()
        };
        let gate = if node_on.current_note.is_some() {
            1.0_f32
        } else {
            0.0
        };
        assert!(
            (gate - 1.0).abs() < f32::EPSILON,
            "Note held → gate should be 1"
        );
    }

    #[test]
    fn test_control_input_clamps_note() {
        // val.clamp(0.0, 127.0) as u8
        let val = 150.0_f32;
        let note = val.clamp(0.0, 127.0) as u8;
        assert_eq!(note, 127);

        let val = -10.0_f32;
        let note = val.clamp(0.0, 127.0) as u8;
        assert_eq!(note, 0);
    }

    #[test]
    fn test_note_to_frequency_state_default() {
        let state = NoteToFrequencyState;
        assert!(state.get_parameter("anything").is_none());
    }

    #[test]
    fn test_note_to_freq_is_generator_and_reports_active_voice() {
        use crate::graph::GraphNode;
        let mut node = NoteToFrequencyNode::default();
        assert!(
            node.is_generator(),
            "NoteToFrequencyNode must be marked as a continuous control generator so it is never silence-suspended to 0 Hz"
        );
        assert_eq!(node.active_voices(), 0);
        node.current_note = Some(60);
        assert_eq!(node.active_voices(), 1);
    }
}
