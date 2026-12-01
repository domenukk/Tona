use audio_engine::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
};
use tonarack::modules::poly_synth::PolySynthNode;

#[test]
fn test_poly_synth_timing_precision() {
    let mut node = PolySynthNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: &Transport::default(),
        delta_time: 256.0 / 44100.0,
        channels: 1,
        budget_start_time: None,
        budget_micros: 1000,
        parameters: &[],
        ..Default::default()
    };

    let target_offset = 64;
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: target_offset as u32,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let inputs = DataBatch::new(vec![DataValue::Midi(midi_buf)]);

    let mut output = node.process_buffer(inputs, 256, &mut pool, &context);
    let audio = output.remove(0).into_audio().unwrap();
    let samples = audio.as_raw();

    // Note: PolySynth might have a tiny fade-in or adsr attack, but it should definitely be zero before.
    // Verify silence before
    for (i, &sample) in samples.iter().enumerate().take(target_offset) {
        assert!(
            sample.abs() < 0.001,
            "Expected silence before note at index {i}, got {sample}"
        );
    }

    // Sample 64 is exactly the start of the attack envelope (which starts from 0.0).
    // So sample 64 might equal exactly 0.0, but sample 65 must be non-zero as it attacks.
    assert!(
        samples[target_offset + 1].abs() > 0.0,
        "Sample 65 (one tick after target) should be non-zero as the attack phase starts"
    );
}
