use std::path::Path;

use audio_engine::{
    events::{MidiEvent, TimedMidiEvent},
    modules::sampler::SamplerNode,
};
use tonarack::audio::{
    decoder::decode_audio_file,
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext, Transport,
    },
};

#[test]
fn test_sampler_mp3_slicing() {
    const SAMPLER_MAX_FRAMES: usize = 128;
    let mut pool = AudioBufferPool::new();
    tonarack::audio::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(8);

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let local_asset = manifest_dir.join("assets/audio/rock_sub_beat_120bpm.mp3");
    let asset_path = if local_asset.is_file() {
        local_asset
    } else {
        manifest_dir.join("../../assets/audio/rock_sub_beat_120bpm.mp3")
    };
    assert!(
        asset_path.is_file(),
        "Expected test audio fixture at {}",
        asset_path.display()
    );

    // 1. Load MP3
    let decoded = decode_audio_file(&asset_path).unwrap();
    println!(
        "Loaded MP3: {} samples, {} Hz, {} channels",
        decoded.samples.len(),
        decoded.sample_rate,
        decoded.channels
    );
    println!("First 20 samples: {:?}", &decoded.samples[..20]);

    // Verify NOT silent
    let total_energy: f32 = decoded.samples.iter().map(|s| s.abs()).sum();
    let first_nz = decoded.samples.iter().position(|&s| s.abs() > 0.0);
    println!("First non-zero sample at index: {first_nz:?}");
    assert!(total_energy > 0.0, "Decoded MP3 is all silent!");

    // 2. Load into Sampler
    node.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: std::sync::Arc::new(decoded.samples.clone()),
        sample_rate: Some(decoded.sample_rate as f32),
        channels: Some(decoded.channels as usize),
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
        layer: 0,
    });

    // 3. Set Slices (Split into 4 equal parts)
    let total_frames = decoded.samples.len() / (decoded.channels as usize);
    let slice_len = total_frames / 4;
    let slices = vec![
        (0, slice_len),
        (slice_len, slice_len * 2),
        (slice_len * 2, slice_len * 3),
        (slice_len * 3, total_frames),
    ];

    node.handle_message(GraphMessage::SetSlices {
        slices: slices
            .into_iter()
            .map(|(a, b)| (a as f32, b as f32))
            .collect(),
    });

    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: &Transport::default(),
        delta_time: 0.0,
        channels: 2, // Stereo output
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        ..Default::default()
    };

    // 4. Trigger Slice 1 (Note 1) - Should be reliable audio
    let frames = SAMPLER_MAX_FRAMES;
    let mut inputs = DataBatch::new(Vec::default());

    // Sampler has 4 inputs: midi, pitch, cutoff, res
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36, // Maps to Slice 0
            velocity: 1.0,
        },
    });
    inputs.push(DataValue::Midi(midi_buf)); // 0: Midi
    inputs.push(DataValue::Control(24.0)); // 1: Pitch (+24st to offset C1 trigger on C3 root zone)
    inputs.push(DataValue::Control(1.0)); // 2: Cutoff
    inputs.push(DataValue::Control(0.0)); // 3: Res

    let mut energy = 0.0;
    let mut iter_nz = 0;
    let mut raw = Vec::new();

    // Loop to get past the padding and the smoother
    for _ in 0..200 {
        let mut outputs = node.process_buffer(
            inputs.clone_with_pool(&mut pool),
            frames,
            &mut pool,
            &context,
        );
        let out_val = outputs.pop_audio_or_zeroed(&mut pool, frames, 2);
        let out_buf = out_val.as_audio().unwrap();

        raw = out_buf.as_raw().to_vec();
        iter_nz = raw.iter().filter(|&&s| s.abs() > 0.0).count();
        energy = raw.iter().map(|s| s.abs()).sum();

        if energy > 0.0 {
            break;
        }

        // Clear MIDI for subsequent iterations
        inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Midi(pool.get_midi_buffer())); // 0: Midi empty
        inputs.push(DataValue::Control(24.0)); // 1: Pitch
        inputs.push(DataValue::Control(1.0)); // 2: Cutoff
        inputs.push(DataValue::Control(0.0)); // 3: Res
    }

    println!("Slice 1 (Note 36) Energy: {energy}, Non-zero samples: {iter_nz}");

    println!(
        "Voice 0 state: playing={}, pos={}, slice_range={:?}",
        node.voices[0].playing, node.voices[0].pos, node.voices[0].slice_range
    );

    assert!(energy > 0.0, "Slice 1 (mid-file) should play audio");

    // 5. Trigger Slice 2 (Note 2)
    let mut inputs2 = DataBatch::new(Vec::default());
    let mut midi_buf2 = pool.get_midi_buffer();
    midi_buf2.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 37, // Maps to Slice 1
            velocity: 1.0,
        },
    });
    inputs2.push(DataValue::Midi(midi_buf2)); // 0: Midi
    inputs2.push(DataValue::Control(24.0)); // 1: Pitch (+24st to offset C1 trigger on C3 root zone)
    inputs2.push(DataValue::Control(1.0)); // 2: Cutoff
    inputs2.push(DataValue::Control(0.0)); // 3: Res

    let mut energy2 = 0.0;
    let mut raw2 = Vec::new();

    for _ in 0..200 {
        let mut outputs2 = node.process_buffer(
            inputs2.clone_with_pool(&mut pool),
            frames,
            &mut pool,
            &context,
        );
        let out_val2 = outputs2.pop_audio_or_zeroed(&mut pool, frames, 2);
        let out_buf2 = out_val2.as_audio().unwrap();

        raw2 = out_buf2.as_raw().to_vec();
        energy2 = raw2.iter().map(|s| s.abs()).sum();

        if energy2 > 0.0 {
            break;
        }

        // Clear MIDI for subsequent iterations
        inputs2 = DataBatch::new(Vec::default());
        inputs2.push(DataValue::Midi(pool.get_midi_buffer())); // 0: Midi empty
        inputs2.push(DataValue::Control(24.0)); // 1: Pitch
        inputs2.push(DataValue::Control(1.0)); // 2: Cutoff
        inputs2.push(DataValue::Control(0.0)); // 3: Res
    }

    println!("Slice 2 Energy: {energy2}");
    assert!(energy2 > 0.0, "Slice 2 should play audio");

    // Verify they are different
    assert_ne!(raw, raw2, "Slice 1 and Slice 2 outputs should differ");
}

#[test]
fn test_sampler_pitch_loop() {
    use audio_engine::graph::LoopMode;
    // 1. Setup
    let mut pool = AudioBufferPool::new();
    tonarack::audio::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(8);
    let context = ProcessContext::default();

    // Create a ramp sample 0.0 to 1.0 over 100 samples
    let sample_len = 100;
    let data: Vec<f32> = (0..sample_len)
        .map(|i| i as f32 / sample_len as f32)
        .collect();

    node.attack = 0.0;
    node.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: std::sync::Arc::new(data.clone()),
        sample_rate: Some(44100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
        layer: 0,
    });
    // Set instant attack to avoid attenuation
    node.set_parameter("attack", DataValue::Control(0.0));

    // 2. Test Pitch +12st (2x Speed)
    // Input 3 is Pitch.
    let frames = 10;
    let mut inputs = DataBatch::new(Vec::default());

    // Gate
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs.push(DataValue::Midi(midi_buf)); // 0: Midi
    inputs.push(DataValue::Control(12.0)); // 1: Pitch (12st = 2x speed)
    inputs.push(DataValue::Control(1.0)); // 2: Cutoff
    inputs.push(DataValue::Control(0.0)); // 3: Res

    let mut outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_val = outputs.pop_audio_or_zeroed(&mut pool, frames, 2);
    let out_buf = out_val.as_audio().unwrap();
    let out = out_buf.as_raw();

    println!("Pitch Output: {out:?}");
    // Stereo interleaved: L0, R0, L1, R1...
    // Check L1 > L0
    assert!(out[2] > out[0], "Should increase");
    // Pitch is smoothed, so it won't hit 2x instantly, but will ramp up.
    // It might start slower than 1x due to smoothing.
    assert!(out[2] > 0.0, "Pitch should be ramping up, got {}", out[2]);

    // 3. Test Reverse Loop
    // Reload to reset state/pos
    node.handle_message(GraphMessage::LoadSample {
        note: 60,
        data: std::sync::Arc::new(data),
        sample_rate: Some(44100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
        layer: 0,
    });
    node.attack = 0.0;
    node.handle_message(GraphMessage::SetLoopMode(LoopMode::Reverse));

    // Clear ghost voices from earlier step so they don't add into output
    for v in &mut node.voices {
        v.playing = false;
    }

    // Trigger again
    let mut inputs2 = DataBatch::new(Vec::default());
    let mut midi_buf2 = pool.get_midi_buffer();
    midi_buf2.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs2.push(DataValue::Midi(midi_buf2)); // 0: Midi
    inputs2.push(DataValue::Control(0.0)); // 1: Pitch
    inputs2.push(DataValue::Control(1.0)); // 2: Cutoff
    inputs2.push(DataValue::Control(0.0)); // 3: Res

    let mut outputs2 = node.process_buffer(inputs2, frames, &mut pool, &context);
    let out_val2 = outputs2.pop_audio_or_zeroed(&mut pool, frames, 2);
    let out_buf2 = out_val2.as_audio().unwrap();
    let out2 = out_buf2.as_raw();

    println!("Reverse Output: {out2:?}");
    assert!(out2[2] > 0.6, "Should start near end, got {}", out2[2]);
    assert!(out2[4] < out2[2], "Should decrease in reverse mode");
}
