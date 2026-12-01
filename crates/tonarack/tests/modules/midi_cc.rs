#[cfg(test)]
mod tests {
    use tonarack::{
        audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
        core::{
            data_model::{MidiEvent, TimedMidiEvent},
            module::TonaRackModule,
            state::NodeState,
        },
        modules::midi_cc::{MidiCCModule, MidiCCNode, MidiCCState},
    };

    #[test]
    fn test_midi_cc_creation() {
        let module = MidiCCModule;
        assert_eq!(module.name(), "MIDI CC");
        assert_eq!(module.category(), "IO");
        assert_eq!(
            module.documentation(),
            tonarack::resolve_embedded_module_doc(MidiCCNode::NODE_DOC, module.name())
        );

        let state = module.default_state();
        assert!(state.get_parameter("cc").is_some());

        let mut _node = module.spawn_audio_node();
    }

    #[test]
    fn test_midi_cc_parameters() {
        let mut state = MidiCCState::default();

        // Default values check
        if let Some(audio_engine::graph::DataValue::Control(val)) = state.get_parameter("cc") {
            assert_eq!(val, 1.0);
        } else {
            panic!("wrong param value");
        }
        if let Some(audio_engine::graph::DataValue::Control(val)) = state.get_parameter("channel") {
            assert_eq!(val, 0.0);
        } else {
            panic!("wrong param value");
        }
        if let Some(audio_engine::graph::DataValue::Control(val)) = state.get_parameter("min") {
            assert_eq!(val, 0.0);
        } else {
            panic!("wrong param value");
        }
        if let Some(audio_engine::graph::DataValue::Control(val)) = state.get_parameter("max") {
            assert_eq!(val, 1.0);
        } else {
            panic!("wrong param value");
        }

        // Set and get parameters
        state.set_parameter("cc", DataValue::Control(7.0));
        if let Some(audio_engine::graph::DataValue::Control(val)) = state.get_parameter("cc") {
            assert_eq!(val, 7.0);
        } else {
            panic!("wrong param value");
        }

        state.set_parameter("channel", DataValue::Control(-1.0)); // Omni
        if let Some(audio_engine::graph::DataValue::Control(val)) = state.get_parameter("channel") {
            assert_eq!(val, -1.0);
        } else {
            panic!("wrong param value");
        }

        state.set_parameter("min", DataValue::Control(10.0));
        if let Some(audio_engine::graph::DataValue::Control(val)) = state.get_parameter("min") {
            assert_eq!(val, 10.0);
        } else {
            panic!("wrong param value");
        }

        state.set_parameter("max", DataValue::Control(100.0));
        if let Some(audio_engine::graph::DataValue::Control(val)) = state.get_parameter("max") {
            assert_eq!(val, 100.0);
        } else {
            panic!("wrong param value");
        }

        // Known param resolves its index; unknown param returns None.
        assert!(state.get_parameter("unknown").is_none());
        assert_eq!(state.parameter_index("cc"), Some(0));
        assert_eq!(state.parameter_index("unknown"), None);
    }

    #[test]
    fn test_midi_cc_process_buffer() {
        let mut node = MidiCCNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        // In a process test, we want to simulate an incoming CC event and verify it modifies `out` control.
        let mut midi_buf = pool.get_midi_buffer();
        {
            let vec = midi_buf.as_vec_mut();
            vec.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: 1, // Default CC number for MidiCCNode is 1.0 (Mod Wheel)
                    value: 0.5, // This translates to value * (max - min) + min. Defaults are min:0, max:1
                },
            });
        }

        // Set parameters using the input DataBatch
        // inputs: midi_in, cc, channel, min, max
        let inputs = DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            DataValue::Control(1.0), // cc
            DataValue::Control(0.0), // channel
            DataValue::Control(0.0), // min
            DataValue::Control(1.0), // max
        ]);

        let outputs = node.process_buffer(inputs, 64, &mut pool, &context);
        let output_vals = outputs.into_inner();

        assert_eq!(output_vals.len(), 1, "Expected 1 output");
        if let DataValue::Control(val) = output_vals[0] {
            assert!(
                (val - 0.5).abs() < 0.001,
                "Expected output value to be approx 0.5, but got {val}"
            );
        } else {
            panic!("Output should be a control value");
        }

        // Test with CC mismatch (should ignore and keep current value)
        let mut pool2 = AudioBufferPool::new();
        let mut midi_buf2 = pool2.get_midi_buffer();
        {
            let vec = midi_buf2.as_vec_mut();
            vec.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: 2, // Different CC
                    value: 1.0,
                },
            });
        }

        let inputs2 = DataBatch::new(vec![
            DataValue::Midi(midi_buf2),
            DataValue::Control(1.0), // cc
            DataValue::Control(0.0), // channel
            DataValue::Control(0.0), // min
            DataValue::Control(1.0), // max
        ]);

        let outputs2 = node.process_buffer(inputs2, 64, &mut pool2, &context);
        let output_vals2 = outputs2.into_inner();

        if let DataValue::Control(val) = output_vals2[0] {
            assert!(
                (val - 0.5).abs() < 0.001,
                "Expected output value to remain 0.5 (previous value), but got {val}"
            );
        } else {
            panic!("Output should be a control value");
        }

        // Test with channel mismatch
        let mut pool3 = AudioBufferPool::new();
        let mut midi_buf3 = pool3.get_midi_buffer();
        {
            let vec = midi_buf3.as_vec_mut();
            vec.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 1,    // Different Channel
                    controller: 1, // Correct CC
                    value: 1.0,
                },
            });
        }

        let inputs3 = DataBatch::new(vec![
            DataValue::Midi(midi_buf3),
            DataValue::Control(1.0), // cc
            DataValue::Control(0.0), // channel
            DataValue::Control(0.0), // min
            DataValue::Control(1.0), // max
        ]);

        let outputs3 = node.process_buffer(inputs3, 64, &mut pool3, &context);
        let output_vals3 = outputs3.into_inner();

        if let DataValue::Control(val) = output_vals3[0] {
            assert!(
                (val - 0.5).abs() < 0.001,
                "Expected output value to remain 0.5, but got {val}"
            );
        } else {
            panic!("Output should be a control value");
        }
    }

    #[test]
    fn test_midi_cc_node_methods() {
        let mut node = MidiCCNode::default();

        let def = node.definition();
        assert_eq!(def.inputs.len(), 5);
        assert_eq!(def.outputs.len(), 1);

        let active_voices = node.active_voices();
        assert_eq!(active_voices, 0);

        let latency = node.latency_samples();
        assert_eq!(latency, 0);

        let status = node.poll_status();
        assert!(status.is_none());

        node.reset();
    }
}
