#![cfg(feature = "std")]

use tonband::{
    commands::AudioCommand,
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    modules::poly_synth::PolySynthNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_sample_accurate_timing() {
    let mut context = OfflineRenderContext::new(48_000.0, 1);
    let synth_id = NodeId::new();

    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(PolySynthNode::new(1)),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.midi_input_node = Some(synth_id);

    // Warm up
    context.render(0.1, |_| {});

    let offset_samples = 42; // Schedule exactly at sample 42 of the next block

    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: offset_samples,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            })
            .unwrap();
    }

    // Process exactly one block (e.g. 128 samples)
    let block_size = 128;
    // We render an exact amount of samples if we do context.render which processes in steps. Let's render 128 samples, which is 128 / 48_000.0 seconds.
    let duration = block_size as f32 / 48_000.0;

    let samples = context.render(f64::from(duration), |_| {});

    // Up to offset_samples, the output must be perfectly zero.
    for (i, &sample) in samples.iter().take(offset_samples as usize).enumerate() {
        assert_eq!(
            sample, 0.0,
            "Sample at index {i} before offset was not silent!"
        );
    }

    let first_nonzero = samples
        .iter()
        .position(|&s| s.abs() > 0.0)
        .expect("Output was completely silent");

    println!("First non-zero sample: {first_nonzero}");
    assert!(
        first_nonzero == offset_samples as usize || first_nonzero == (offset_samples + 1) as usize,
        "Sample-accurate timing failed! Expected activation at or immediately adjacent to {offset_samples}, found at {first_nonzero}"
    );
}
