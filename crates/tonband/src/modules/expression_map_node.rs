use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    data_model::expression_map::ExpressionMap,
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

/// `ExpressionMapNodeState` struct.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ExpressionMapNodeState {
    pub map: ExpressionMap,
}

/// `ExpressionMapNode` processes MIDI events through an expression map.
///
/// It applies articulation switching via keyswitches, velocity layers, CC
/// mapping, and program changes. Supports both latching and momentary keyswitch
/// modes.
#[derive(Debug, Default)]
#[audio_node]
#[node(
    name = "ExpressionMap",
    doc = "docs/modules/expression_map.md",
    manual_state
)]
#[inputs(midi_in(Midi, required, doc = "MIDI Input events"))]
#[outputs(midi_out(Midi, required, doc = "Processed MIDI events"))]
pub struct ExpressionMapNode {
    pub map: ExpressionMap,
}

impl ExpressionMapNode {
    pub(crate) fn process(
        &mut self,
        inputs: ExpressionMapNodeInputs,
        outputs: &mut ExpressionMapNodeOutputsWriter,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        let mut midi_out_buffer = pool.get_midi_buffer();

        if let Some(events) = inputs.midi_in {
            for timed_event in events.iter() {
                let event = timed_event.event;

                // Evaluate triggers based on event type
                match event {
                    MidiEvent::NoteOn {
                        channel: _,
                        note,
                        velocity,
                    } => {
                        self.map
                            .evaluate_trigger(true, note, (velocity * 127.0) as u8);
                    }
                    MidiEvent::NoteOff {
                        channel: _,
                        note,
                        velocity: _,
                    } => {
                        // Handle momentary keyswitch release
                        self.map.handle_note_off(note);
                    }
                    MidiEvent::ControlChange {
                        channel: _,
                        controller,
                        value,
                    } => {
                        self.map
                            .evaluate_trigger(false, controller, (value * 127.0) as u8);
                    }
                    MidiEvent::ProgramChange {
                        channel: _,
                        program,
                    } => {
                        self.map.evaluate_trigger(false, program, 0);
                    }
                    _ => {}
                }

                // Apply articulation offsets to the event
                let modified_event = self.map.apply_articulation(event);

                midi_out_buffer.as_vec_mut().push(TimedMidiEvent {
                    timing: timed_event.timing,
                    event: modified_event,
                });
            }
            pool.return_midi_buffer(events);
        }

        outputs.set_midi_out(midi_out_buffer, pool);
    }
}

crate::impl_node_state!(ExpressionMapNodeState, "Expression Map", {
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
    use crate::data_model::{
        NodeState,
        expression_map::{Articulation, ArticulationTrigger, KeyswitchMode},
    };

    /// Helper to create a simple articulation with latch mode.
    fn make_articulation(
        name: &str,
        trigger: ArticulationTrigger,
        note_offset: i8,
        velocity_offset: i8,
    ) -> Articulation {
        Articulation {
            name: name.into(),
            trigger,
            color_index: 0,
            note_offset,
            velocity_offset,
            mode: KeyswitchMode::Latch,
        }
    }

    /// Helper to create a momentary articulation.
    fn make_momentary_articulation(
        name: &str,
        trigger: ArticulationTrigger,
        note_offset: i8,
    ) -> Articulation {
        Articulation {
            name: name.into(),
            trigger,
            color_index: 0,
            note_offset,
            velocity_offset: 0,
            mode: KeyswitchMode::Momentary,
        }
    }

    #[test]
    fn test_expression_map_node_default() {
        let node = ExpressionMapNode::default();
        assert!(
            node.map.articulations.is_empty(),
            "Default expression map should have no articulations"
        );
    }

    #[test]
    fn test_expression_map_state_default() {
        let state = ExpressionMapNodeState::default();
        assert!(
            state.map.articulations.is_empty(),
            "Default state should have no map articulations"
        );
    }

    #[test]
    fn test_expression_map_state_parameter_noop() {
        let mut state = ExpressionMapNodeState::default();
        // set_parameter should be a no-op
        state.set_parameter("anything", DataValue::Control(1.0));
        // get_parameter should always return None
        assert!(
            state.get_parameter("anything").is_none(),
            "ExpressionMap state should have no accessible parameters"
        );
    }

    #[test]
    fn test_expression_map_state_parameter_index_none() {
        let state = ExpressionMapNodeState::default();
        assert!(
            state.parameter_index("anything").is_none(),
            "ExpressionMap state should have no parameter indices"
        );
    }

    #[test]
    fn test_expression_map_process_empty_midi() {
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let mut node = ExpressionMapNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        // Empty MIDI buffer
        let midi_buf = pool.get_midi_buffer();
        let inputs = DataBatch::new(alloc::vec![DataValue::Midi(midi_buf)]);
        let out = node.process_buffer(inputs, 64, &mut pool, &ctx);

        assert_eq!(out.len(), 1);
        if let Some(DataValue::Midi(midi_out)) = out.get(0) {
            assert!(
                midi_out.as_vec().is_empty(),
                "Empty MIDI input should produce empty MIDI output"
            );
        } else {
            panic!("Expected MIDI output");
        }
    }

    #[test]
    fn test_keyswitch_zone_detection() {
        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Staccato",
            ArticulationTrigger::KeySwitchZone {
                low_note: 0,
                high_note: 23,
            },
            0,
            20,
        ));
        map.add_articulation(make_articulation(
            "Legato",
            ArticulationTrigger::KeySwitchZone {
                low_note: 24,
                high_note: 35,
            },
            0,
            -10,
        ));

        // Note 10 should trigger "Staccato" (zone 0-23)
        assert!(map.evaluate_trigger(true, 10, 100));
        assert_eq!(map.active_articulation, Some(0));

        // Note 30 should trigger "Legato" (zone 24-35)
        assert!(map.evaluate_trigger(true, 30, 100));
        assert_eq!(map.active_articulation, Some(1));

        // Note 60 should not trigger any zone
        assert!(!map.evaluate_trigger(true, 60, 100));
        // Should still be on the last triggered articulation
        assert_eq!(map.active_articulation, Some(1));
    }

    #[test]
    fn test_velocity_layer_switching() {
        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Piano",
            ArticulationTrigger::VelocityLayer {
                min_velocity: 0,
                max_velocity: 63,
            },
            0,
            0,
        ));
        map.add_articulation(make_articulation(
            "Forte",
            ArticulationTrigger::VelocityLayer {
                min_velocity: 64,
                max_velocity: 127,
            },
            0,
            0,
        ));

        // Soft velocity → Piano
        assert!(map.evaluate_trigger(true, 60, 30));
        assert_eq!(map.active_articulation, Some(0));

        // Hard velocity → Forte
        assert!(map.evaluate_trigger(true, 60, 100));
        assert_eq!(map.active_articulation, Some(1));

        // Boundary: velocity 63 → Piano
        assert!(map.evaluate_trigger(true, 60, 63));
        assert_eq!(map.active_articulation, Some(0));

        // Boundary: velocity 64 → Forte
        assert!(map.evaluate_trigger(true, 60, 64));
        assert_eq!(map.active_articulation, Some(1));
    }

    #[test]
    fn test_cc_threshold_mapping() {
        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Sustain On",
            ArticulationTrigger::CcThreshold {
                cc: 64,
                threshold: 64,
            },
            0,
            0,
        ));

        // CC 64 value below threshold — should not trigger
        assert!(!map.evaluate_trigger(false, 64, 63));
        assert_eq!(map.active_articulation, None);

        // CC 64 value at threshold — should trigger
        assert!(map.evaluate_trigger(false, 64, 64));
        assert_eq!(map.active_articulation, Some(0));

        // CC 64 value above threshold — should trigger
        assert!(map.evaluate_trigger(false, 64, 127));
        assert_eq!(map.active_articulation, Some(0));

        // Wrong CC number — should not trigger
        map.active_articulation = None;
        assert!(!map.evaluate_trigger(false, 65, 127));
        assert_eq!(map.active_articulation, None);
    }

    #[test]
    fn test_cc_range_mapping() {
        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Vibrato",
            ArticulationTrigger::ControlChange {
                cc: 1,
                min_value: 64,
                max_value: 127,
            },
            0,
            5,
        ));

        // CC 1 value within range
        assert!(map.evaluate_trigger(false, 1, 80));
        assert_eq!(map.active_articulation, Some(0));

        // CC 1 value below range
        map.active_articulation = None;
        assert!(!map.evaluate_trigger(false, 1, 63));
        assert_eq!(map.active_articulation, None);
    }

    #[test]
    fn test_latch_mode_persists_after_noteoff() {
        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Staccato",
            ArticulationTrigger::KeySwitch { note: 24 },
            -12,
            0,
        ));

        // Trigger keyswitch
        map.evaluate_trigger(true, 24, 100);
        assert_eq!(map.active_articulation, Some(0));

        // Release keyswitch — articulation should persist (latch mode)
        map.handle_note_off(24);
        assert_eq!(
            map.active_articulation,
            Some(0),
            "Latch mode: articulation should persist after note-off"
        );
    }

    #[test]
    fn test_momentary_mode_resets_on_noteoff() {
        let mut map = ExpressionMap::new("test");
        // Set up a default latch articulation
        map.add_articulation(make_articulation(
            "Normal",
            ArticulationTrigger::KeySwitch { note: 22 },
            0,
            0,
        ));
        // Set up a momentary articulation
        map.add_articulation(make_momentary_articulation(
            "Trill",
            ArticulationTrigger::KeySwitch { note: 24 },
            7,
        ));

        // First activate "Normal" via latch
        map.evaluate_trigger(true, 22, 100);
        assert_eq!(map.active_articulation, Some(0));

        // Now hold momentary keyswitch → should switch to "Trill"
        map.evaluate_trigger(true, 24, 100);
        assert_eq!(map.active_articulation, Some(1));

        // Release momentary keyswitch → should revert to "Normal"
        map.handle_note_off(24);
        assert_eq!(
            map.active_articulation,
            Some(0),
            "Momentary mode: should revert to previous articulation on note-off"
        );
    }

    #[test]
    fn test_edge_case_no_articulations() {
        let mut map = ExpressionMap::new("empty");
        // No articulations at all — should not crash, should return false
        assert!(!map.evaluate_trigger(true, 60, 100));
        assert_eq!(map.active_articulation, None);

        // Apply articulation to an event should pass through unchanged
        let event = MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.5,
        };
        let result = map.apply_articulation(event);
        assert_eq!(result, event);
    }

    #[test]
    fn test_midi_passthrough_unmodified_events() {
        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Staccato",
            ArticulationTrigger::KeySwitch { note: 24 },
            12,
            0,
        ));

        // Non-note/velocity events should pass through unmodified
        let cc_event = MidiEvent::ControlChange {
            channel: 0,
            controller: 1,
            value: 0.5,
        };
        let result = map.apply_articulation(cc_event);
        assert_eq!(result, cc_event, "CC events should pass through unmodified");

        let pitch_event = MidiEvent::PitchBend {
            channel: 0,
            value: 0.3,
        };
        let result = map.apply_articulation(pitch_event);
        assert_eq!(
            result, pitch_event,
            "PitchBend events should pass through unmodified"
        );
    }

    #[test]
    fn test_keyswitch_applies_note_offset() {
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Octave Down",
            ArticulationTrigger::KeySwitch { note: 24 },
            -12,
            0,
        ));

        let mut node = ExpressionMapNode { map };
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        let mut midi_buf = pool.get_midi_buffer();
        // Keyswitch
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 24,
                velocity: 1.0,
            },
        });
        // Normal note to be shifted
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 10,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });

        let inputs = DataBatch::new(alloc::vec![DataValue::Midi(midi_buf)]);
        let out = node.process_buffer(inputs, 64, &mut pool, &ctx);

        if let Some(DataValue::Midi(midi_out)) = out.get(0) {
            let events = midi_out.as_vec();
            assert_eq!(events.len(), 2);
            // Second event should have note shifted down by 12
            match events[1].event {
                MidiEvent::NoteOn { note, .. } => {
                    assert_eq!(note, 48, "Note 60 - 12 should be 48");
                }
                _ => panic!("Expected NoteOn"),
            }
        } else {
            panic!("Expected MIDI output");
        }
    }

    #[test]
    fn test_velocity_layer_note_offset_clamping() {
        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Down a lot",
            ArticulationTrigger::VelocityLayer {
                min_velocity: 0,
                max_velocity: 127,
            },
            -127, // Extreme negative offset
            -127,
        ));

        // Trigger the velocity layer
        map.evaluate_trigger(true, 5, 50);
        assert_eq!(map.active_articulation, Some(0));

        // Apply to a note — should clamp to 0
        let event = MidiEvent::NoteOn {
            channel: 0,
            note: 10,
            velocity: 0.5,
        };
        let result = map.apply_articulation(event);
        match result {
            MidiEvent::NoteOn { note, velocity, .. } => {
                assert_eq!(note, 0, "Note should clamp to 0");
                assert!(
                    velocity >= 0.0,
                    "Velocity should clamp to >= 0.0, got {velocity}"
                );
            }
            _ => panic!("Expected NoteOn"),
        }
    }

    #[test]
    fn test_program_change_trigger() {
        let mut map = ExpressionMap::new("test");
        map.add_articulation(make_articulation(
            "Program 5",
            ArticulationTrigger::ProgramChange { program: 5 },
            3,
            0,
        ));

        // Program change should trigger
        assert!(map.evaluate_trigger(false, 5, 0));
        assert_eq!(map.active_articulation, Some(0));

        // Wrong program should not trigger
        map.active_articulation = None;
        assert!(!map.evaluate_trigger(false, 6, 0));
        assert_eq!(map.active_articulation, None);
    }
}
