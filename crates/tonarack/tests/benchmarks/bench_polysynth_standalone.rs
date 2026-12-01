#[test]
fn bench_polysynth_performance() {
    use std::time::Instant;

    use bevy::prelude::*;
    use tonarack::{audio::graph::*, core::data_model::TimedMidiEvent};

    // (monitor channel created for AudioThreadState but unused in this benchmark)
    drop(crossbeam_channel::unbounded::<()>());

    let mut poly = tonarack::modules::poly_synth::PolySynthNode::new(8);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        channels: 2,
        budget_start_time: None,
        budget_micros: 0,
        delta_time: 512.0 / 44100.0,
        transport: &Transport::default(),
        parameters: &[],
        ..Default::default()
    };

    // Send 32 NoteOns
    let mut events = Vec::new();
    for i in 0..32 {
        events.push(TimedMidiEvent {
            timing: 0,
            event: tonarack::core::data_model::MidiEvent::NoteOn {
                channel: 0,
                note: 40 + u8::try_from(i).unwrap(),
                velocity: 1.0,
            },
        });
    }

    // 1st Block: Trigger notes
    let inputs = vec![DataValue::Midi(
        audio_engine::graph::AudioBufferPool::midi_from(events),
    )];
    let inputs = DataBatch::new(inputs);
    let out = poly
        .process_buffer(inputs, 512, &mut pool, &context)
        .into_inner();
    pool.return_data_value_vec(out);

    // Benchmark subsequent blocks (processing 32 active voices)
    let start = Instant::now();
    let iters = 1000;

    for _ in 0..iters {
        let inputs = DataBatch::new(vec![DataValue::Midi(pool.get_midi_buffer())]);
        let out = poly
            .process_buffer(inputs, 512, &mut pool, &context)
            .into_inner();
        pool.return_data_value_vec(out);
    }

    let duration = start.elapsed();
    println!("PolySynth (32 voices) {iters} iterations took {duration:?}");
    println!("Avg time per block: {:?}", duration / iters);

    // Verify benchmark completed in reasonable time
    assert!(
        duration.as_secs() < 30,
        "PolySynth benchmark took too long: {duration:?}"
    );
}
