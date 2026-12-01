//! Exhaustive integration tests for Sampler with `LoopMode::Off` and offset < `loop_start`,
//! verifying audio generates from (offset * `total_frames`) and does not terminate immediately.

#![cfg(feature = "super-nodes")]

extern crate alloc;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, LoopMode, ProcessContext,
    },
    modules::sampler::SamplerNode,
};

#[test]
fn test_sampler_loop_off_with_offset_less_than_loop_start() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 44100.0f32;
    let total_sample_frames = 1000;

    // Create a distinctive audio sample: constant DC amplitude of 0.85
    let sample_data = vec![0.85f32; total_sample_frames];

    let mut sampler = SamplerNode {
        attack: 0.0,
        decay: 0.0,
        sustain: 1.0,
        release: 0.0,
        cutoff: 1.0,
        ..SamplerNode::new(8)
    };

    sampler.handle_message_impl(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    sampler.handle_message_impl(GraphMessage::SetLoopMode(LoopMode::Off));

    // Configure zone: offset = 0.1 (frame 100), loop_start = 0.5 (frame 500 > offset), end = 0.8 (frame 800)
    assert!(
        !sampler.zones.is_empty(),
        "Sampler must have at least one zone loaded"
    );
    sampler.zones[0].loop_mode = LoopMode::Off;
    sampler.zones[0].offset = 0.10; // 100 frames
    sampler.zones[0].loop_start = 0.50; // 500 frames (> offset!)
    sampler.zones[0].end = 0.80; // 800 frames
    sampler.zones[0].loop_end = 0.80;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: f64::from(sample_rate),
        ..ProcessContext::default()
    };

    // Trigger NoteOn at note 60 (Middle C)
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let batch1 = DataBatch::new(vec![
        DataValue::Midi(midi_buf),
        DataValue::Control(0.0), // pitch
        DataValue::Control(1.0), // cutoff
        DataValue::Control(0.0), // res
    ]);

    // Process first 256 frames (frames 100..356 of sample)
    let out1 = sampler.process_buffer(batch1, 256, &mut pool, &ctx);
    let Some(DataValue::Audio(out1_buf)) = out1.get(0) else {
        panic!("Expected audio buffer from sampler");
    };

    // Verify audio does NOT terminate immediately: it should produce full amplitude 0.85
    let raw1 = out1_buf.as_raw();
    assert_eq!(raw1.len(), 256);

    let mut active_samples_count = 0;
    for &s in raw1 {
        if s.abs() > 0.5 {
            active_samples_count += 1;
        }
    }
    assert!(
        active_samples_count > 250,
        "Sampler with offset < loop_start must generate continuous audio from offset, got only {active_samples_count} active samples in block 1"
    );

    // Process second 256 frames (frames 356..612 of sample, crossing loop_start=500 without interruption)
    let batch2 = DataBatch::new(vec![
        DataValue::Midi(pool.get_midi_buffer()),
        DataValue::Control(0.0),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
    ]);

    let out2 = sampler.process_buffer(batch2, 256, &mut pool, &ctx);
    let Some(DataValue::Audio(out2_buf)) = out2.get(0) else {
        panic!("Expected audio buffer from sampler");
    };

    let raw2 = out2_buf.as_raw();
    let mut active_samples_count2 = 0;
    for &s in raw2 {
        if s.abs() > 0.5 {
            active_samples_count2 += 1;
        }
    }
    assert!(
        active_samples_count2 > 250,
        "Sampler should continue playing past loop_start position smoothly, got {active_samples_count2} active samples"
    );

    // Process third block of 256 frames (frames 612..868): should play up to end=800 (188 frames) and then finish
    let batch3 = DataBatch::new(vec![
        DataValue::Midi(pool.get_midi_buffer()),
        DataValue::Control(0.0),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
    ]);

    let out3 = sampler.process_buffer(batch3, 256, &mut pool, &ctx);
    let Some(DataValue::Audio(out3_buf)) = out3.get(0) else {
        panic!("Expected audio buffer from sampler");
    };

    let raw3 = out3_buf.as_raw();
    // After frame 800 - 612 = 188, output should drop to silence (0.0)
    let non_zero_count3 = raw3.iter().filter(|&&s| s.abs() > 0.1).count();
    assert!(
        (180..=200).contains(&non_zero_count3),
        "Sampler should stop playback exactly at end position (800 frames), got {non_zero_count3} non-zero frames in block 3"
    );

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_sampler_loop_off_zero_offset_high_loop_start() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 44100.0f32;
    let total_sample_frames = 500;
    let sample_data = vec![0.75f32; total_sample_frames];

    let mut sampler = SamplerNode {
        attack: 0.0,
        decay: 0.0,
        sustain: 1.0,
        release: 0.0,
        cutoff: 1.0,
        ..SamplerNode::new(8)
    };

    sampler.handle_message_impl(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    sampler.handle_message_impl(GraphMessage::SetLoopMode(LoopMode::Off));

    sampler.zones[0].loop_mode = LoopMode::Off;
    sampler.zones[0].offset = 0.0; // frame 0
    sampler.zones[0].loop_start = 0.60; // frame 300 (> offset=0)
    sampler.zones[0].end = 1.0; // frame 500
    sampler.zones[0].loop_end = 1.0;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: f64::from(sample_rate),
        ..ProcessContext::default()
    };

    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let batch = DataBatch::new(vec![
        DataValue::Midi(midi_buf),
        DataValue::Control(0.0),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
    ]);

    let out = sampler.process_buffer(batch, 256, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer");
    };

    let raw = out_buf.as_raw();
    for (i, &s) in raw.iter().enumerate() {
        assert!(
            (s - 0.75).abs() < 0.05,
            "Sample at frame {i} should be 0.75, got {s}"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}
