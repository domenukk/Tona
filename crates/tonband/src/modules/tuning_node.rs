use alloc::string::String;

use serde::{Deserialize, Serialize};

use crate::{
    ProcessContext,
    buffer_pool::AudioBufferPool,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition, PortType},
    tuning::Tuning,
};

/// State for the Tuning module.
///
/// This struct holds the Scala scale data and MPE channel allocation state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TuningState {
    /// The `scl_data`.
    pub scl_data: String,
    /// Optional Scala keyboard mapping (`.kbm`) definition persisted across loads.
    pub kbm_data: String,
    /// The `tuning`.
    #[serde(skip)]
    pub tuning: Option<Tuning>,
    /// The `active_channels`.
    pub active_channels: [Option<u8>; 15], // Channels 1-15 for voices (0 is global/omni)
    /// The `pitch_bend_range_semitones`.
    pub pitch_bend_range_semitones: f32,
}

impl Default for TuningState {
    fn default() -> Self {
        Self {
            scl_data: String::new(),
            kbm_data: String::new(),
            tuning: None,
            active_channels: [None; 15],
            pitch_bend_range_semitones: 48.0, // Standard MPE bend range is 48 semitones
        }
    }
}

const PARAM_IDX_PITCH_BEND_RANGE: u32 = 0;
const PARAM_KBM_DATA: &str = "kbm_data";

crate::impl_node_state!(TuningState, "Tuning", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        if name == PARAM_PITCH_BEND_RANGE {
            Some(PARAM_IDX_PITCH_BEND_RANGE)
        } else {
            None
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if idx == PARAM_IDX_PITCH_BEND_RANGE && value.is_finite() {
            self.pitch_bend_range_semitones = value.clamp(
                MIN_PITCH_BEND_RANGE_SEMITONES,
                MAX_PITCH_BEND_RANGE_SEMITONES,
            );
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        if idx == PARAM_IDX_PITCH_BEND_RANGE {
            Some(self.pitch_bend_range_semitones)
        } else {
            None
        }
    }
    fn set_string_parameter(&mut self, name: &str, value: &str) {
        if name == PARAM_SCL_DATA {
            self.scl_data = value.into();
            let kbm = (!self.kbm_data.is_empty()).then_some(self.kbm_data.as_str());
            match Tuning::from_scl(value, kbm) {
                Ok(parsed) => {
                    self.tuning = Some(parsed);
                }
                Err(err) => {
                    crate::logging::debug!("Invalid Scala tuning data: {err:?}");
                    self.tuning = None;
                }
            }
        } else if name == PARAM_KBM_DATA {
            self.kbm_data = value.into();
            if !value.is_empty() {
                match crate::tuning::KeyboardMapping::from_kbm(value) {
                    Ok(kbm) => {
                        if let Some(ref mut tuning) = self.tuning {
                            tuning.set_keyboard_mapping(kbm);
                        }
                    }
                    Err(err) => {
                        crate::logging::debug!("Invalid Scala keyboard mapping data: {err:?}");
                    }
                }
            }
        }
    }
    fn get_string_parameter(&self, name: &str) -> Option<String> {
        if name == PARAM_SCL_DATA {
            Some(self.scl_data.clone())
        } else if name == PARAM_KBM_DATA {
            Some(self.kbm_data.clone())
        } else {
            None
        }
    }
});

/// A node that applies microtonal tuning to MIDI events.
///
/// It parses Scala (`.scl`) files and maps incoming MIDI notes to precise frequencies
/// by utilizing MPE (MIDI Polyphonic Expression) pitch bend messages on separate channels.
#[derive(Debug, Default)]
pub struct TuningNode {
    /// The `state`.
    pub state: TuningState,
}

const NODE_NAME: &str = "Tuning Fork";
const PORT_MIDI_IN: &str = "midi_in";
const PORT_MIDI_IN_DOC: &str = "MIDI Input";
const PORT_MIDI_OUT: &str = "midi_out";
const PORT_MIDI_OUT_DOC: &str = "Microtonal MPE MIDI";
const MPE_VOICE_CHANNEL_COUNT: usize = 15;
const PARAM_SCL_DATA: &str = "scl_data";
const PARAM_PITCH_BEND_RANGE: &str = "pitch_bend_range";
const MIN_PITCH_BEND_RANGE_SEMITONES: f32 = 1.0;
const MAX_PITCH_BEND_RANGE_SEMITONES: f32 = 96.0;
const DEFAULT_PITCH_BEND_RANGE_SEMITONES: f32 = 48.0;

impl TuningNode {
    /// Documentation path for this module.
    pub const NODE_DOC: &'static str = "docs/modules/tuning.md";

    /// Exposes `scl_data` and `pitch_bend_range` to [`crate::modules::registry::ModuleRegistry`].
    #[must_use]
    pub fn extra_parameters_impl(&self) -> alloc::vec::Vec<crate::graph::ParameterDefinition> {
        alloc::vec![
            crate::graph::ParameterDefinition::new(PARAM_SCL_DATA, "Scala Data", 0.0, 1.0, 0.0)
                .with_unit(crate::graph::ParameterDefinition::UNIT_STRING),
            crate::graph::ParameterDefinition::new(
                PARAM_PITCH_BEND_RANGE,
                "Pitch Bend Range",
                MIN_PITCH_BEND_RANGE_SEMITONES,
                MAX_PITCH_BEND_RANGE_SEMITONES,
                DEFAULT_PITCH_BEND_RANGE_SEMITONES,
            )
            .with_unit(crate::graph::ParamUnit::SEMITONES),
        ]
    }

    /// Updates numeric parameters (`pitch_bend_range`) on this node.
    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if name == PARAM_PITCH_BEND_RANGE
            && let Some(v) = value.as_control()
            && v.is_finite()
        {
            self.state.pitch_bend_range_semitones = v.clamp(
                MIN_PITCH_BEND_RANGE_SEMITONES,
                MAX_PITCH_BEND_RANGE_SEMITONES,
            );
        }
    }

    /// Reads numeric parameters (`pitch_bend_range`) on this node.
    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        if name == PARAM_PITCH_BEND_RANGE {
            Some(crate::graph::DataValue::Control(
                self.state.pitch_bend_range_semitones,
            ))
        } else {
            None
        }
    }

    /// Applies `LoadScl` / `LoadKbm` graph messages to the node's tuning table.
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::LoadScl { data } => match core::str::from_utf8(&data) {
                Ok(text) => {
                    use crate::data_model::NodeState as _;
                    self.state.set_string_parameter(PARAM_SCL_DATA, text);
                }
                Err(err) => {
                    crate::logging::debug!("Invalid UTF-8 in TuningNode LoadScl: {err}");
                }
            },
            crate::graph::GraphMessage::LoadKbm { data } => match core::str::from_utf8(&data) {
                Ok(text) => {
                    use crate::data_model::NodeState as _;
                    self.state.set_string_parameter(PARAM_KBM_DATA, text);
                }
                Err(err) => {
                    crate::logging::debug!("Invalid UTF-8 in TuningNode LoadKbm: {err}");
                }
            },
            _ => {}
        }
    }

    fn allocate_channel(&mut self, note: u8) -> Option<u8> {
        for (i, slot) in self.state.active_channels.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(note);
                return Some((i + 1) as u8); // Channel 1-15
            }
        }
        None
    }

    fn free_channel(&mut self, note: u8) -> Option<u8> {
        for (i, slot) in self.state.active_channels.iter_mut().enumerate() {
            if *slot == Some(note) {
                *slot = None;
                return Some((i + 1) as u8);
            }
        }
        None
    }

    fn calculate_pitch_bend(&self, target_hz: f32, original_note: u8) -> f32 {
        // 12-TET frequency of the original note
        let standard_hz = crate::theory::midi_to_freq(f64::from(original_note)) as f32;
        // Ratio between target microtonal freq and standard freq
        let ratio = target_hz / standard_hz;
        // Convert ratio to semitones diff
        let diff_semitones = crate::constants::SEMITONES_PER_OCTAVE * libm::log2f(ratio);

        // Map diff to -1.0..1.0 PitchBend range based on MPE PB range (usually 48),
        // clamping against 0.0 / non-finite deserialized values.
        let bend_range = if self.state.pitch_bend_range_semitones.is_finite() {
            self.state.pitch_bend_range_semitones.clamp(
                MIN_PITCH_BEND_RANGE_SEMITONES,
                MAX_PITCH_BEND_RANGE_SEMITONES,
            )
        } else {
            DEFAULT_PITCH_BEND_RANGE_SEMITONES
        };
        let bend_normalized = diff_semitones / bend_range;
        bend_normalized.clamp(-1.0, 1.0)
    }
}

impl GraphNode for TuningNode {
    crate::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: NODE_NAME.into(),
            inputs: alloc::vec![PortDefinition::new(
                PORT_MIDI_IN,
                alloc::vec![DataType::Midi],
                PortType::Mandatory,
                PORT_MIDI_IN_DOC,
            )],
            outputs: alloc::vec![PortDefinition::new(
                PORT_MIDI_OUT,
                alloc::vec![DataType::Midi],
                PortType::Mandatory,
                PORT_MIDI_OUT_DOC,
            )],
        }
    }

    fn parameters(&self) -> alloc::vec::Vec<crate::graph::ParameterDefinition> {
        self.extra_parameters_impl()
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        self.set_parameter_impl(name, value);
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        self.get_parameter_impl(name)
    }

    fn set_string_parameter(&mut self, name: &str, value: &str) {
        use crate::data_model::NodeState as _;
        self.state.set_string_parameter(name, value);
    }

    fn get_string_parameter(&self, name: &str) -> Option<String> {
        use crate::data_model::NodeState as _;
        self.state.get_string_parameter(name)
    }

    fn handle_message(&mut self, message: crate::graph::GraphMessage) {
        self.handle_message_impl(message);
    }

    fn reset(&mut self) {
        self.state.active_channels = [None; MPE_VOICE_CHANNEL_COUNT];
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) -> DataBatch {
        let midi_in = if inputs.is_empty() {
            None
        } else {
            match core::mem::replace(&mut inputs.0[0], DataValue::None) {
                DataValue::Midi(buf) => Some(buf),
                other => {
                    other.recycle(pool);
                    None
                }
            }
        };
        inputs.return_to_pool(pool);

        let mut out_midi = pool.get_midi_buffer();

        if let Some(midi_in) = midi_in {
            for &timed_evt in midi_in.iter() {
                match timed_evt.event {
                    MidiEvent::NoteOn {
                        channel: _,
                        note,
                        velocity,
                    } => {
                        if velocity > 0.0 {
                            // Only do microtonal mapping if we have a custom tuning loaded
                            if let Some(target_freq) = self
                                .state
                                .tuning
                                .as_ref()
                                .map(|tuning| tuning.note_to_freq(note))
                            {
                                if let Some(mpe_channel) = self.allocate_channel(note) {
                                    // Calculate required pitch bend for that Hz
                                    let pb_val = self.calculate_pitch_bend(target_freq, note);

                                    // 3. Send PitchBend *before* NoteOn to pre-tune the voice
                                    out_midi.as_vec_mut().push(TimedMidiEvent {
                                        timing: timed_evt.timing,
                                        event: MidiEvent::PitchBend {
                                            channel: mpe_channel,
                                            value: pb_val,
                                        },
                                    });

                                    // 4. Send NoteOn on the new MPE channel
                                    out_midi.as_vec_mut().push(TimedMidiEvent {
                                        timing: timed_evt.timing,
                                        event: MidiEvent::NoteOn {
                                            channel: mpe_channel,
                                            note,
                                            velocity,
                                        },
                                    });
                                } else {
                                    // Voice stealing / out of channels fallback
                                    out_midi.as_vec_mut().push(timed_evt);
                                }
                            } else {
                                // Pass through
                                out_midi.as_vec_mut().push(timed_evt);
                            }
                        } else {
                            // Note Off representation via velocity 0
                            if let Some(mpe_channel) = self.free_channel(note) {
                                out_midi.as_vec_mut().push(TimedMidiEvent {
                                    timing: timed_evt.timing,
                                    event: MidiEvent::NoteOn {
                                        channel: mpe_channel,
                                        note,
                                        velocity: 0.0,
                                    },
                                });
                                // Reset PB to 0 just in case
                                out_midi.as_vec_mut().push(TimedMidiEvent {
                                    timing: timed_evt.timing,
                                    event: MidiEvent::PitchBend {
                                        channel: mpe_channel,
                                        value: 0.0,
                                    },
                                });
                            } else {
                                out_midi.as_vec_mut().push(timed_evt);
                            }
                        }
                    }
                    MidiEvent::NoteOff {
                        channel: _, note, ..
                    } => {
                        if let Some(mpe_channel) = self.free_channel(note) {
                            out_midi.as_vec_mut().push(TimedMidiEvent {
                                timing: timed_evt.timing,
                                event: MidiEvent::NoteOff {
                                    channel: mpe_channel,
                                    note,
                                    velocity: 0.0,
                                },
                            });
                            out_midi.as_vec_mut().push(TimedMidiEvent {
                                timing: timed_evt.timing,
                                event: MidiEvent::PitchBend {
                                    channel: mpe_channel,
                                    value: 0.0,
                                },
                            });
                        } else {
                            out_midi.as_vec_mut().push(timed_evt);
                        }
                    }
                    _ => {
                        out_midi.as_vec_mut().push(timed_evt);
                    }
                }
            }
            pool.return_midi_buffer(midi_in);
        }

        let mut outputs = pool.get_data_batch(1);
        outputs.push(DataValue::Midi(out_midi));
        outputs
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::{
        GraphNode,
        data_model::NodeState,
        events::MidiEvent,
        graph::{DataBatch, DataValue},
    };

    #[test]
    fn test_tuning_node_mpe_allocation() {
        let mut node = TuningNode::default();
        let scl = "! 19-TET\n!\n19-TET Test\n19\n!\n63.1578947\n126.315789\n189.473684\n252.631578\n315.789473\n378.947368\n442.105263\n505.263157\n568.421052\n631.578947\n694.736842\n757.894736\n821.052631\n884.210526\n947.368421\n1010.526315\n1073.68421\n1136.84210\n2/1\n";
        node.state.set_string_parameter("scl_data", scl);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        let mut in_midi = pool.get_midi_buffer();
        in_midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });

        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Midi(in_midi));

        let out_batch = node.process_buffer(batch, 100, &mut pool, &ctx);
        let out_midi = out_batch.get(0).unwrap().as_midi().unwrap();

        // We expect 2 events: A PitchBend followed by a NoteOn on MPE channel 1
        assert_eq!(out_midi.len(), 2);

        let evt1 = out_midi[0];
        let evt2 = out_midi[1];

        match evt1.event {
            MidiEvent::PitchBend { channel, value } => {
                assert_eq!(channel, 1);
                assert!(value != 0.0);
            }
            _ => panic!("Expected PitchBend first"),
        }

        match evt2.event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                assert_eq!(channel, 1);
                assert_eq!(note, 60);
                assert!((velocity - 1.0).abs() < f32::EPSILON);
            }
            _ => panic!("Expected NoteOn second"),
        }

        // Now test freeing the channel
        let mut in_midi2 = pool.get_midi_buffer();
        in_midi2.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        });

        let mut batch2 = DataBatch::new(Vec::default());
        batch2.push(DataValue::Midi(in_midi2));

        let out_batch2 = node.process_buffer(batch2, 100, &mut pool, &ctx);
        let out_midi2 = out_batch2.get(0).unwrap().as_midi().unwrap();

        // Expect NoteOff on channel 1, and PitchBend reset to 0
        assert_eq!(out_midi2.len(), 2);
        match out_midi2[0].event {
            MidiEvent::NoteOff { channel, note, .. } => {
                assert_eq!(channel, 1);
                assert_eq!(note, 60);
            }
            _ => panic!("Expected NoteOff"),
        }
        match out_midi2[1].event {
            MidiEvent::PitchBend { channel, value } => {
                assert_eq!(channel, 1);
                assert!(value.abs() < f32::EPSILON);
            }
            _ => panic!("Expected PitchBend Reset"),
        }
    }

    #[test]
    fn test_tuning_node_passthrough_without_tuning() {
        // Without a tuning loaded, MIDI events should pass through unchanged
        let mut node = TuningNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        let mut in_midi = pool.get_midi_buffer();
        in_midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });

        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Midi(in_midi));

        let out_batch = node.process_buffer(batch, 100, &mut pool, &ctx);
        let out_midi = out_batch.get(0).unwrap().as_midi().unwrap();

        // Should be 1 event (pass-through, no PitchBend added)
        assert_eq!(out_midi.len(), 1);
        match out_midi[0].event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                assert_eq!(channel, 0);
                assert_eq!(note, 60);
                assert!((velocity - 0.8).abs() < f32::EPSILON);
            }
            _ => panic!("Expected passthrough NoteOn"),
        }
    }

    #[test]
    fn test_tuning_node_multiple_notes_use_different_channels() {
        let mut node = TuningNode::default();
        let scl = "! 19-TET\n!\n19-TET Test\n19\n!\n63.1578947\n126.315789\n189.473684\n252.631578\n315.789473\n378.947368\n442.105263\n505.263157\n568.421052\n631.578947\n694.736842\n757.894736\n821.052631\n884.210526\n947.368421\n1010.526315\n1073.68421\n1136.84210\n2/1\n";
        node.state.set_string_parameter("scl_data", scl);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        let mut in_midi = pool.get_midi_buffer();
        in_midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });
        in_midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 64,
                velocity: 1.0,
            },
        });

        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Midi(in_midi));

        let out_batch = node.process_buffer(batch, 100, &mut pool, &ctx);
        let out_midi = out_batch.get(0).unwrap().as_midi().unwrap();

        // 2 notes × 2 events each (PitchBend + NoteOn) = 4 events
        assert_eq!(out_midi.len(), 4);

        // First note on channel 1, second note on channel 2
        match out_midi[1].event {
            MidiEvent::NoteOn { channel, note, .. } => {
                assert_eq!(channel, 1);
                assert_eq!(note, 60);
            }
            _ => panic!("Expected NoteOn for first note"),
        }
        match out_midi[3].event {
            MidiEvent::NoteOn { channel, note, .. } => {
                assert_eq!(channel, 2);
                assert_eq!(note, 64);
            }
            _ => panic!("Expected NoteOn for second note"),
        }
    }

    #[test]
    fn test_tuning_node_note_off_via_zero_velocity() {
        let mut node = TuningNode::default();
        let scl = "! 19-TET\n!\n19-TET Test\n19\n!\n63.1578947\n126.315789\n189.473684\n252.631578\n315.789473\n378.947368\n442.105263\n505.263157\n568.421052\n631.578947\n694.736842\n757.894736\n821.052631\n884.210526\n947.368421\n1010.526315\n1073.68421\n1136.84210\n2/1\n";
        node.state.set_string_parameter("scl_data", scl);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        // Send NoteOn
        let mut in_midi = pool.get_midi_buffer();
        in_midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });
        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Midi(in_midi));
        let _result = node.process_buffer(batch, 100, &mut pool, &ctx);

        // Send NoteOn with velocity 0 (acts as NoteOff)
        let mut in_midi2 = pool.get_midi_buffer();
        in_midi2.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        });
        let mut batch2 = DataBatch::new(Vec::default());
        batch2.push(DataValue::Midi(in_midi2));
        let out = node.process_buffer(batch2, 100, &mut pool, &ctx);
        let out_midi = out.get(0).unwrap().as_midi().unwrap();

        // Should get NoteOn(vel=0) on MPE channel + PitchBend reset
        assert_eq!(out_midi.len(), 2);
        match out_midi[0].event {
            MidiEvent::NoteOn {
                channel, velocity, ..
            } => {
                assert_eq!(channel, 1);
                assert!(velocity.abs() < f32::EPSILON); // velocity 0
            }
            _ => panic!("Expected NoteOn with vel=0"),
        }
    }

    #[test]
    fn test_tuning_node_non_midi_events_pass_through() {
        let mut node = TuningNode::default();
        let scl = "! 19-TET\n!\n19-TET Test\n19\n!\n63.1578947\n126.315789\n189.473684\n252.631578\n315.789473\n378.947368\n442.105263\n505.263157\n568.421052\n631.578947\n694.736842\n757.894736\n821.052631\n884.210526\n947.368421\n1010.526315\n1073.68421\n1136.84210\n2/1\n";
        node.state.set_string_parameter("scl_data", scl);

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        let mut in_midi = pool.get_midi_buffer();
        in_midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 1,
                value: 0.5,
            },
        });
        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Midi(in_midi));
        let out = node.process_buffer(batch, 100, &mut pool, &ctx);
        let out_midi = out.get(0).unwrap().as_midi().unwrap();

        // CC events should pass through unchanged
        assert_eq!(out_midi.len(), 1);
        match out_midi[0].event {
            MidiEvent::ControlChange {
                channel,
                controller,
                value,
            } => {
                assert_eq!(channel, 0);
                assert_eq!(controller, 1);
                assert!((value - 0.5).abs() < f32::EPSILON);
            }
            _ => panic!("Expected ControlChange passthrough"),
        }
    }
}
