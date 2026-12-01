#![cfg(feature = "super-nodes")]

use std::sync::Arc;

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    data_model::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode, LoopMode, ProcessContext},
    modules::sampler::{SampleData, SampleZone, SamplerNode},
};

extern crate alloc;

#[test]
fn test_sampler_output() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 10_000);
    let mut sampler = SamplerNode::new(8);

    let mut dummy_pcm = alloc::vec::Vec::new();
    for i in 0..1000 {
        dummy_pcm.push((i as f32) / 1000.0);
    }
    sampler.zones.push(SampleZone {
        ampeg_attack: Some(0.0),
        ampeg_decay: Some(0.0),
        ampeg_sustain: Some(1.0),
        ampeg_release: Some(0.1),
        loop_mode: LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        channels: 1,
        note_range: (0, 127),
        velocity_range: (0.0, 1.0),
        data: SampleData::Ram(Arc::new(dummy_pcm)),
        attenuation_db: 0.0,
        layer: 0,
        pan: 0.0,
        root_note: 60,
        sample_rate: 44_100.0,
        base_bpm: None,
        tune_cents: 0,
        loop_crossfade_samples: 0,
    });

    let event_vec = alloc::vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36,
            velocity: 1.0,
        },
    }];

    let mut inputs = pool.get_data_batch(1);
    inputs
        .0
        .as_vec_mut()
        .push(DataValue::Midi(tonband::buffer_pool::PooledBuffer::new(
            event_vec,
        )));

    sampler.time_stretch = 0.0;

    let outputs = sampler.process_buffer(inputs, 256, &mut pool, &ctx);

    let mut max_sample: f32 = 0.0;
    for out in outputs.0.as_vec() {
        if let DataValue::Audio(audio) = out {
            let slice = audio.buffer.as_vec();
            for (i, &sample) in slice.iter().enumerate().take(20) {
                println!("sample[{i}]: {sample}");
                if sample.abs() > max_sample {
                    max_sample = sample.abs();
                }
            }
        }
    }
    assert!(
        max_sample > 0.0,
        "Output from manual sampler is completely silent"
    );
}
