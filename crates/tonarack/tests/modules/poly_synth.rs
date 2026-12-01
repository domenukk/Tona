use tonarack::{
    audio::graph::{DataValue, GraphNode},
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::poly_synth::PolySynthNode,
};

use crate::common::{TestContextBuilder, create_control_input, expect_audio_output};

const fn create_note_on(note: u8) -> TimedMidiEvent {
    TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note,
            velocity: 0.8,
        },
    }
}

#[test]
fn test_poly_synth_voice_allocation() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = PolySynthNode::new(8);
    let frames = 64;

    // Trigger chord
    let midi_input = DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(vec![
        create_note_on(60),
        create_note_on(64),
        create_note_on(67),
    ]));
    let inputs = [
        midi_input,
        create_control_input(0.5), // Gain/Volume control
    ];

    let mut safe_inputs = vec![inputs[0].clone_with_pool(&mut pool)];
    safe_inputs.extend((0..10).map(|_| create_control_input(0.5)));

    // Process multiple blocks (wait up to 50 * 64 = 3200 samples ~ 72ms) to let attack complete
    for i in 0..50 {
        let loop_inputs = if i == 0 {
            safe_inputs
                .iter()
                .map(|v| v.clone_with_pool(&mut pool))
                .collect()
        } else {
            let mut next_inputs = safe_inputs
                .iter()
                .map(|v| v.clone_with_pool(&mut pool))
                .collect::<Vec<_>>();
            next_inputs[0] =
                DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(Vec::<
                    tonarack::core::data_model::TimedMidiEvent,
                >::new(
                )));
            next_inputs
        };

        let loop_inputs = tonarack::audio::graph::DataBatch::new(loop_inputs);
        let outputs = node
            .process_buffer(loop_inputs, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, 2);

        // Verify all output samples are finite
        for (i, &sample) in out_buf.iter().enumerate() {
            assert!(
                sample.is_finite(),
                "Non-finite sample at index {i}: {sample}"
            );
        }

        let max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        if max > 0.001 {
            // Verify output is in a reasonable range (not clipping excessively)
            assert!(
                max <= 2.0,
                "PolySynth output amplitude {max} exceeds reasonable range"
            );
            return;
        }
    }
    panic!("PolySynth remained silent after 50 blocks — voice allocation may be broken");
}
