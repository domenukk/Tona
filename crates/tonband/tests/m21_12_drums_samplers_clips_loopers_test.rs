//! Integration and behavioral verification suite:
//! Drums, Samplers, Clips & Loopers — Pitch, Fades, Chokes & Sample-Accurate Starts.

use std::sync::Arc;

use tonband::{
    buffer_pool::{AudioBufferPool, PooledBuffer, TEST_MUTEX, set_allow_pool_expansion},
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AudioBuffer, DataBatch, DataValue, GraphMessage, GraphNode, NodeId, ProcessContext,
        Transport,
    },
    modules::{
        audio_clip::AudioClipNode,
        drum_circuits::{KickSynthNode, SnareSynthNode},
        drum_machine::{
            DrumMachineNode, NOTE_CLOSED_HAT_1, NOTE_CRASH, NOTE_KICK, NOTE_OPEN_HAT,
            PAD_IDX_CLOSED_HAT, PAD_IDX_KICK, PAD_IDX_OPEN_HAT, PAD_IDX_TOM_1,
        },
        drum_rack::{DrumRackNode, downmix_and_resample_mono},
        looper::LooperNode,
        sampler::SamplerNode,
        tape_loop::TapeLoopNode,
    },
};

fn max_second_diff(samples: &[f32]) -> f32 {
    let mut max_d2 = 0.0_f32;
    for w in samples.windows(3) {
        let d2 = (w[2] - 2.0 * w[1] + w[0]).abs();
        if d2 > max_d2 {
            max_d2 = d2;
        }
    }
    max_d2
}

const fn note_on(timing: u32, note: u8, velocity: f32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOn {
            channel: 0,
            note,
            velocity,
        },
    }
}

fn load_mono_sample(note: u8, data: Vec<f32>, sr: f32) -> GraphMessage {
    GraphMessage::LoadSample {
        note,
        data: Arc::new(data),
        sample_rate: Some(sr),
        channels: Some(1),
        base_bpm: None,
        layer: 0,
        note_range: None,
        velocity_range: None,
    }
}

fn goertzel_mag(samples: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let n = samples.len() as f64;
    let omega = core::f64::consts::TAU * freq_hz / sample_rate;
    let coeff = 2.0 * omega.cos();
    let mut s0;
    let mut s1 = 0.0_f64;
    let mut s2 = 0.0_f64;
    for (i, &x) in samples.iter().enumerate() {
        let win = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / (n - 1.0).max(1.0)).cos());
        s0 = f64::from(x) * win + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (power.max(0.0).sqrt()) * (4.0 / n)
}

#[test]
fn test_f5_1_drum_rack_stereo_downmix_and_sample_rate_conversion() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let src_sr = 44_100.0_f32;
    let dst_sr = 48_000.0_f32;
    let frames_44k = 22_050usize; // 0.5 s at 44.1 kHz
    let mut stereo_interleaved = Vec::with_capacity(frames_44k * 2);
    for i in 0..frames_44k {
        let phase = core::f32::consts::TAU * 1000.0 * (i as f32) / src_sr;
        let s = phase.sin() * 0.8;
        stereo_interleaved.push(s);
        stereo_interleaved.push(s);
    }

    let mono_resampled = downmix_and_resample_mono(&stereo_interleaved, 2, src_sr, dst_sr);
    let expected_len =
        ((frames_44k as f64) * f64::from(dst_sr) / f64::from(src_sr)).round() as usize;
    assert!(
        mono_resampled.len().abs_diff(expected_len) <= 1,
        "Expected resampled length {}±1, got {}",
        expected_len,
        mono_resampled.len()
    );

    let mut rack = DrumRackNode::new();
    rack.sample_rate = dst_sr;
    let starts = rack.slice_sample_to_pads(&mono_resampled, 1, Some(1));
    assert_eq!(starts, vec![0]);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(dst_sr, 2, 0);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36,
            velocity: 1.0,
        },
    });
    let inputs = DataBatch::new(vec![DataValue::Midi(midi_buf)]);
    let outputs = rack.process_buffer(inputs, expected_len, &mut pool, &ctx);
    let DataValue::Audio(ref out_buf) = outputs[0] else {
        panic!("Expected audio output");
    };
    let left: Vec<f32> = out_buf.as_raw().iter().step_by(2).copied().collect();

    // Estimate fundamental frequency over steady interior [1000..20000]
    let slice = &left[1000..20_000];
    let mut best_freq = 0.0_f64;
    let mut best_mag = 0.0_f64;
    for f_int in 950..=1050 {
        let f = f_int as f64;
        let mag = goertzel_mag(slice, f, f64::from(dst_sr));
        if mag > best_mag {
            best_mag = mag;
            best_freq = f;
        }
    }
    assert!(
        (best_freq - 1000.0).abs() <= 5.0,
        "Expected 1000±5 Hz fundamental after stereo 44.1k->48k slice_to_drum_rack, got {best_freq} Hz"
    );

    // Check energy above 20 kHz is < -80 dB relative to 1 kHz peak
    let mut max_hf_mag = 0.0_f64;
    for f_khz in (20_200..23_800).step_by(200) {
        let mag = goertzel_mag(slice, f_khz as f64, f64::from(dst_sr));
        if mag > max_hf_mag {
            max_hf_mag = mag;
        }
    }
    let hf_rel_db = 20.0 * (max_hf_mag.max(1e-12) / best_mag.max(1e-12)).log10();
    assert!(
        hf_rel_db < -80.0,
        "Expected energy above 20 kHz to be < -80 dB relative to fundamental, got {hf_rel_db:.2} dB"
    );

    outputs.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_2_drum_machine_sample_pitch_and_sample_rate_handling() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let src_sr = 44_100.0_f32;
    let engine_sr = 48_000.0_f32;
    let len_44k = 22_050usize;
    let sine_440: Vec<f32> = (0..len_44k)
        .map(|i| (core::f32::consts::TAU * 440.0 * (i as f32) / src_sr).sin() * 0.8)
        .collect();

    let mut node = DrumMachineNode::new();
    node.activate_impl(f64::from(engine_sr), 512);
    assert!(
        (node.pad_pitches[PAD_IDX_TOM_1] - 0.85).abs() < 1e-6,
        "Pad 8 (Tom 1) default synth pitch must remain 0.85"
    );

    node.handle_message_impl(load_mono_sample(60, sine_440, src_sr));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(engine_sr, 2, 0);
    let mut inputs = node.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(vec![DataValue::Midi(PooledBuffer::new(vec![note_on(
        0, 60, 1.0,
    )]))]);

    let render_frames = 24_000usize;
    let out_batch = node.process_buffer(inputs, render_frames, &mut pool, &ctx);
    let DataValue::Audio(ref out_buf) = out_batch[0] else {
        panic!("Expected audio output");
    };
    let left: Vec<f32> = out_buf.as_raw().iter().step_by(2).copied().collect();
    let interior = &left[1000..20_000];

    // Estimate frequency by zero crossings in the interior
    let mut crossings = Vec::new();
    for i in 1..interior.len() {
        if interior[i - 1] <= 0.0 && interior[i] > 0.0 {
            let frac = -interior[i - 1] / (interior[i] - interior[i - 1]);
            crossings.push((i - 1) as f64 + f64::from(frac));
        }
    }
    assert!(crossings.len() > 50, "Expected > 50 cycles of 440 Hz");
    let total_samples = crossings.last().copied().unwrap_or(1.0) - crossings[0];
    let detected_hz = ((crossings.len() - 1) as f64) * f64::from(engine_sr) / total_samples;
    assert!(
        (detected_hz - 440.0).abs() <= 2.0,
        "Expected 440±2 Hz on Note 60 sample playback, got {detected_hz:.2} Hz"
    );

    out_batch.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_3_drum_machine_bandlimited_sample_playback_suppresses_aliasing() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let sr = 48_000.0_f32;
    let src_len = 16_384usize;
    let sine_15k: Vec<f32> = (0..src_len)
        .map(|i| (core::f32::consts::TAU * 15_000.0 * (i as f32) / sr).sin())
        .collect();

    let mut node = DrumMachineNode::new();
    node.activate_impl(f64::from(sr), 512);
    node.handle_message_impl(load_mono_sample(NOTE_KICK, sine_15k, sr));
    // +12 semitones on Kick pad (default pitch 0.5 -> 1.0 gives (1.0 - 0.5)*24 = +12 st -> rate = 2.0)
    node.pad_pitches[PAD_IDX_KICK] = 1.0;
    node.pad_articulations[PAD_IDX_KICK]
        .velocity_matrix
        .vel_to_cutoff_st = 0.0;
    node.pad_articulations[PAD_IDX_KICK].base_lp_cutoff_hz = 20_000.0;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);
    let mut inputs = node.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(vec![DataValue::Midi(PooledBuffer::new(vec![note_on(
        0, NOTE_KICK, 1.0,
    )]))]);

    let out_batch = node.process_buffer(inputs, 4096, &mut pool, &ctx);
    let DataValue::Audio(ref out_buf) = out_batch[0] else {
        panic!("Expected audio output");
    };
    let interior = &out_buf.as_raw()[256..3840];
    // 15 kHz pitched up 2x = 30 kHz -> folds around 48 kHz to 18 kHz
    let alias_18k = goertzel_mag(interior, 18_000.0, f64::from(sr));
    let alias_db = 20.0 * alias_18k.max(1e-12).log10();
    assert!(
        alias_db < -70.0,
        "Expected 18 kHz folded alias to be < -70 dBc, got {alias_db:.2} dBc"
    );

    out_batch.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_4_drum_machine_click_free_choke_steal_and_budget_limiter() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let sr = 48_000.0_f32;
    let sine_200: Vec<f32> = (0..8000)
        .map(|i| 0.8 * (core::f32::consts::TAU * 200.0 * (i as f32) / sr).sin())
        .collect();

    let mut node = DrumMachineNode::new();
    node.activate_impl(f64::from(sr), 2048);
    node.pad_chokes[PAD_IDX_CLOSED_HAT] = 1.0;
    node.pad_chokes[PAD_IDX_OPEN_HAT] = 1.0;
    node.spread = 0.0;
    node.handle_message_impl(load_mono_sample(NOTE_OPEN_HAT, sine_200.clone(), sr));
    node.handle_message_impl(load_mono_sample(NOTE_CLOSED_HAT_1, sine_200, sr));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);
    let mut inputs = node.create_input_batch(&mut pool);
    // At sample 1000, 200 Hz at 48 kHz is at 1000 * 200 / 48000 = 4.1667 cycles (non-zero crossing)
    inputs.0 = PooledBuffer::new(vec![DataValue::Midi(PooledBuffer::new(vec![
        note_on(0, NOTE_OPEN_HAT, 1.0),
        note_on(1000, NOTE_CLOSED_HAT_1, 1.0),
    ]))]);

    let out_batch = node.process_buffer(inputs, 2048, &mut pool, &ctx);
    let DataValue::Audio(ref out_buf) = out_batch[0] else {
        panic!("Expected audio output");
    };
    let window = &out_buf.as_raw()[990..1100];
    let max_d2 = max_second_diff(window);
    assert!(
        max_d2 < 0.02,
        "Expected max |Δ²y| < 0.02 across sample choke at frame 1000, got {max_d2}"
    );
    out_batch.return_to_pool(&mut pool);

    // Budget limiter test: 20 synth crash voices with budget_exceeded active
    let mut crash_node = DrumMachineNode::new();
    crash_node.activate_impl(f64::from(sr), 512);
    for _ in 0..20 {
        crash_node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_CRASH,
                velocity: 0.35,
            },
        });
    }
    let warm_in = crash_node.create_input_batch(&mut pool);
    let warm_out = crash_node.process_buffer(warm_in, 256, &mut pool, &ctx);
    let DataValue::Audio(ref warm_buf) = warm_out[0] else {
        panic!("Expected warm audio output");
    };
    let last_warm_sample = *warm_buf.as_raw().last().unwrap_or(&0.0);
    warm_out.return_to_pool(&mut pool);

    let transport = Transport::default();
    let exceeded_ctx = ProcessContext {
        sample_rate: f64::from(sr),
        transport: &transport,
        delta_time: 256.0 / sr,
        channels: 1,
        node_id: NodeId::default(),
        precision: tonband::graph::context::ProcessingPrecision::F32,
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: true,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        budget_start_time: None,
        budget_micros: 0,
        hardware_input: None,
        realtime_safety_checks: true,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        active_take: None,
    };
    let lim_in = crash_node.create_input_batch(&mut pool);
    let lim_out = crash_node.process_buffer(lim_in, 256, &mut pool, &exceeded_ctx);
    let DataValue::Audio(ref lim_buf) = lim_out[0] else {
        panic!("Expected budget-limited audio output");
    };
    let boundary_step = (lim_buf.as_raw()[0] - last_warm_sample).abs();
    assert!(
        boundary_step < 0.05,
        "Expected budget limiter boundary step < 0.05, got {boundary_step}"
    );
    lim_out.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_5_slice_start_and_end_fades_across_drum_machine_drum_rack_and_sampler() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let sr = 48_000.0_f32;
    let dc_sample = vec![0.5_f32; 4096];
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);

    // 1. DrumMachineNode with slice_start = 0.37, slice_len = 0.21
    let mut dm = DrumMachineNode::new();
    dm.activate_impl(f64::from(sr), 2048);
    dm.spread = 0.0;
    dm.pad_slice_starts[PAD_IDX_KICK] = 0.37;
    dm.pad_slice_lens[PAD_IDX_KICK] = 0.21;
    dm.handle_message_impl(load_mono_sample(NOTE_KICK, dc_sample.clone(), sr));
    let mut dm_in = dm.create_input_batch(&mut pool);
    dm_in.0 = PooledBuffer::new(vec![DataValue::Midi(PooledBuffer::new(vec![note_on(
        10, NOTE_KICK, 1.0,
    )]))]);
    let dm_out = dm.process_buffer(dm_in, 2048, &mut pool, &ctx);
    let DataValue::Audio(ref dm_buf) = dm_out[0] else {
        panic!("Expected DrumMachine audio");
    };
    let dm_d2 = max_second_diff(dm_buf.as_raw());
    assert!(
        dm_d2 < 0.01,
        "DrumMachine slice edge max |Δ²y| must be < 0.01, got {dm_d2}"
    );
    dm_out.return_to_pool(&mut pool);

    // 2. DrumRackNode slice
    let mut rack = DrumRackNode::new();
    rack.sample_rate = sr;
    let slice_starts = rack.slice_sample_to_pads(&dc_sample, 4, Some(1));
    assert_eq!(slice_starts.len(), 4);
    let ctx_stereo = ProcessContext::new(sr, 2, 0);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.push(note_on(10, 37, 1.0));
    let rack_out = rack.process_buffer(
        DataBatch::new(vec![DataValue::Midi(midi_buf)]),
        2048,
        &mut pool,
        &ctx_stereo,
    );
    let DataValue::Audio(ref rack_buf) = rack_out[0] else {
        panic!("Expected DrumRack audio");
    };
    let rack_l: Vec<f32> = rack_buf.as_raw().iter().step_by(2).copied().collect();
    let rack_d2 = max_second_diff(&rack_l);
    assert!(
        rack_d2 < 0.01,
        "DrumRack slice edge max |Δ²y| must be < 0.01, got {rack_d2}"
    );
    rack_out.return_to_pool(&mut pool);

    // 3. SamplerNode with sample_start = 0.37, sample_end = 0.58
    let mut sampler = SamplerNode::new(16);
    GraphNode::activate(&mut sampler, f64::from(sr), 2048);
    sampler.sample_start = 0.37;
    sampler.sample_end = 0.58;
    sampler.attack = 0.0;
    sampler.release = 0.05;
    sampler.handle_message_impl(load_mono_sample(60, dc_sample, sr));
    let mut samp_in = sampler.create_input_batch(&mut pool);
    samp_in.set(
        0,
        DataValue::Midi(PooledBuffer::new(vec![note_on(10, 60, 1.0)])),
        &mut pool,
    );
    let samp_out = sampler.process_buffer(samp_in, 2048, &mut pool, &ctx);
    let DataValue::Audio(ref samp_buf) = samp_out[0] else {
        panic!("Expected Sampler audio");
    };
    let samp_d2 = max_second_diff(samp_buf.as_raw());
    assert!(
        samp_d2 < 0.01,
        "Sampler slice edge max |Δ²y| must be < 0.01, got {samp_d2}"
    );
    samp_out.return_to_pool(&mut pool);

    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_6_drum_rack_default_hat_choke_group_excludes_toms() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let mut rack = DrumRackNode::new();
    assert_eq!(rack.pads[42].choke_group, Some(1));
    assert_eq!(rack.pads[44].choke_group, Some(1));
    assert_eq!(rack.pads[46].choke_group, Some(1));
    assert_eq!(
        rack.pads[43].choke_group, None,
        "Floor tom (43) must not be in hat choke group"
    );
    assert_eq!(
        rack.pads[45].choke_group, None,
        "Low tom (45) must not be in hat choke group"
    );

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 46,
            velocity: 1.0,
        },
    });
    midi_buf.push(TimedMidiEvent {
        timing: 2000,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 43,
            velocity: 1.0,
        },
    });
    let out = rack.process_buffer(
        DataBatch::new(vec![DataValue::Midi(midi_buf)]),
        8000,
        &mut pool,
        &ctx,
    );
    let DataValue::Audio(ref hat_open_buf) = out[4] else {
        panic!("Expected out_hat_open audio");
    };
    let raw = hat_open_buf.as_raw();
    let rms_before: f32 = ((1000..2000)
        .map(|i| {
            let s = raw[i * 2];
            s * s
        })
        .sum::<f32>()
        / 1000.0)
        .sqrt();
    let rms_after: f32 = ((2200..6000)
        .map(|i| {
            let s = raw[i * 2];
            s * s
        })
        .sum::<f32>()
        / 3800.0)
        .sqrt();
    assert!(
        rms_after > 0.5 * rms_before,
        "Open hat must keep ringing when Tom 43 triggers (rms_before={rms_before}, rms_after={rms_after})"
    );

    out.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_7_audio_clip_sample_accurate_subblock_onset() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let sr = 48_000.0_f32;
    let bpm = 120.0_f32;
    let beats_per_sample = f64::from(bpm) / (60.0 * f64::from(sr));
    let target_onset_frame = 300usize;
    let start_beat = (target_onset_frame as f64 * beats_per_sample) as f32;

    let mut impulse_data = vec![0.0_f32; 4096];
    impulse_data[0] = 1.0;
    let sample_arc = Arc::new(impulse_data);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 2, 0);

    for &block_size in &[64usize, 256, 512, 1024] {
        let mut clip = AudioClipNode {
            sample_data: Some(Arc::clone(&sample_arc)),
            channels: 1,
            sample_rate: sr,
            source_bpm: bpm,
            target_bpm: bpm,
            start_beat,
            length_beats: 2.0,
            ..Default::default()
        };
        clip.activate_impl(f64::from(sr), block_size);

        let total_frames = 1024usize;
        let mut rendered_l = Vec::with_capacity(total_frames);
        let num_blocks = total_frames / block_size;
        for b in 0..num_blocks {
            let block_start = b * block_size;
            let pos_vec: Vec<f32> = (0..block_size)
                .map(|i| ((block_start + i) as f64 * beats_per_sample) as f32)
                .collect();
            let pos_buf = AudioBuffer::from_pooled(PooledBuffer::new(pos_vec), 1);
            let out = clip.process_buffer(
                DataBatch::new(vec![DataValue::Audio(pos_buf)]),
                block_size,
                &mut pool,
                &ctx,
            );
            let DataValue::Audio(ref buf) = out[0] else {
                panic!("Expected AudioClip output");
            };
            rendered_l.extend(buf.as_raw().iter().step_by(2).copied());
            out.return_to_pool(&mut pool);
        }

        let (peak_frame, peak_val) = rendered_l
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap();
        assert!(
            peak_frame.abs_diff(target_onset_frame) <= 1,
            "block_size={block_size}: expected impulse peak at frame {target_onset_frame}±1, got {peak_frame}"
        );
        let peak_db = 20.0 * peak_val.abs().max(1e-12).log10();
        assert!(
            peak_db.abs() <= 1.0,
            "block_size={block_size}: expected peak within 1 dB of unity, got {peak_db:.2} dB"
        );
    }

    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_8_audio_clip_60s_44k1_on_48k_zero_cumulative_drift() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let src_sr = 44_100.0_f32;
    let engine_sr = 48_000.0_f32;
    let bpm = 120.0_f32;
    // 60 seconds = 120 beats; at 44.1 kHz, 1 beat (0.5 s) = 22_050 samples
    let total_beats = 120usize;
    let src_samples_per_beat = 22_050usize;
    let mut click_track = vec![0.0_f32; (total_beats + 1) * src_samples_per_beat];
    for beat in 0..total_beats {
        click_track[beat * src_samples_per_beat] = 1.0;
    }

    let block_size = 128usize;
    let mut clip = AudioClipNode {
        sample_data: Some(Arc::new(click_track)),
        channels: 1,
        sample_rate: src_sr,
        source_bpm: bpm,
        target_bpm: bpm,
        start_beat: 0.0,
        length_beats: total_beats as f32,
        loop_enabled: false,
        ..Default::default()
    };
    clip.activate_impl(f64::from(engine_sr), block_size);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(engine_sr, 2, 0);
    let beats_per_sample = f64::from(bpm) / (60.0 * f64::from(engine_sr));
    let total_engine_frames = total_beats * 24_000;
    let num_blocks = total_engine_frames / block_size;

    let mut rendered_l = Vec::with_capacity(total_engine_frames);
    for b in 0..num_blocks {
        let frame0 = b * block_size;
        let pos0 = (frame0 as f64 * beats_per_sample) as f32;
        let pos_buf = AudioBuffer::from_pooled(PooledBuffer::new(vec![pos0]), 1);
        let out = clip.process_buffer(
            DataBatch::new(vec![DataValue::Audio(pos_buf)]),
            block_size,
            &mut pool,
            &ctx,
        );
        let DataValue::Audio(ref buf) = out[0] else {
            panic!("Expected AudioClip output");
        };
        rendered_l.extend(buf.as_raw().iter().step_by(2).copied());
        out.return_to_pool(&mut pool);
    }

    let mut prev_onset = 0usize;
    for beat in 0..total_beats {
        let expected_frame = beat * 24_000;
        let win_start = expected_frame.saturating_sub(200);
        let win_end = (expected_frame + 200).min(rendered_l.len());
        let (rel_idx, &peak) = rendered_l[win_start..win_end]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap();
        let actual_frame = win_start + rel_idx;
        assert!(
            peak > 0.25,
            "Beat {beat}: expected click impulse peak > 0.25 near {expected_frame}, got {peak}"
        );
        let offset_ms =
            (actual_frame as f64 - expected_frame as f64).abs() * 1000.0 / f64::from(engine_sr);
        assert!(
            offset_ms < 2.0,
            "Beat {beat}: click drifted by {offset_ms:.3} ms (actual={actual_frame}, expected={expected_frame})"
        );
        if beat > 0 {
            let spacing_err_ms = ((actual_frame - prev_onset) as f64 - 24_000.0).abs() * 1000.0
                / f64::from(engine_sr);
            assert!(
                spacing_err_ms < 1.0,
                "Beat {beat}: onset spacing jumped by {spacing_err_ms:.3} ms"
            );
        }
        prev_onset = actual_frame;
    }

    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_9_looper_transport_phase_lock_and_click_free_wrap_and_punch() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let sr = 48_000.0_f32;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 2, 0);
    let mut looper = LooperNode::new();
    looper.bars = 0.25;
    looper.play = 1.0;
    looper.record = 0.0;
    looper.mix = 1.0;
    let loop_frames = 24_000usize;
    let preroll_frames = 12_345usize;

    // 1. Pre-roll with play=1, record=0
    let pre_in = pool.get_audio_buffer_zeroed(preroll_frames, 2);
    let pre_out = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(pre_in),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]),
        preroll_frames,
        &mut pool,
        &ctx,
    );
    pre_out.return_to_pool(&mut pool);

    // 2. Record 1 loop with an impulse at sample 0 (the bar line)
    let mut rec_in = pool.get_audio_buffer_zeroed(loop_frames, 2);
    rec_in.as_raw_mut()[0] = 1.0;
    rec_in.as_raw_mut()[1] = 1.0;
    let rec_out = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(rec_in),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]),
        loop_frames,
        &mut pool,
        &ctx,
    );
    rec_out.return_to_pool(&mut pool);

    // 3. Play back 1 loop with record=0, play=1 and verify the impulse lands at sample 0±1
    let play_in = pool.get_audio_buffer_zeroed(loop_frames, 2);
    let play_out = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(play_in),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]),
        loop_frames,
        &mut pool,
        &ctx,
    );
    let DataValue::Audio(ref play_buf) = play_out[0] else {
        panic!("Expected Looper playback output");
    };
    let (peak_idx, &peak_val) = play_buf
        .as_raw()
        .iter()
        .step_by(2)
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .unwrap();
    assert!(
        peak_idx <= 1 && peak_val > 0.9,
        "Expected played-back impulse at sample 0±1 with peak > 0.9, got sample {peak_idx} (peak={peak_val})"
    );
    play_out.return_to_pool(&mut pool);

    // 4. Feed a 200 Hz sine (starting at non-zero phase 0.7 rad) and verify max |Δ²y| < 0.02 across punch & wrap
    let mut sine_looper = LooperNode::new();
    sine_looper.bars = 0.25;
    sine_looper.play = 1.0;
    sine_looper.record = 0.0;
    sine_looper.mix = 1.0;
    let mut transport = Transport::default();
    transport.bpm = 137.0;
    let sine_ctx = ProcessContext {
        sample_rate: f64::from(sr),
        transport: &transport,
        delta_time: 512.0 / sr,
        channels: 2,
        node_id: NodeId::default(),
        precision: tonband::graph::context::ProcessingPrecision::F32,
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        budget_start_time: None,
        budget_micros: u64::MAX,
        hardware_input: None,
        realtime_safety_checks: false,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        active_take: None,
    };
    let loop_len_137 = ((f64::from(sr) * 60.0 / 137.0).round()) as usize;
    let mut all_out_l = Vec::new();
    let mut sample_counter = 0usize;
    for phase_gate in [0.0_f32, 1.0_f32, 0.0_f32] {
        let mut blk = pool.get_audio_buffer_zeroed(loop_len_137, 2);
        for i in 0..loop_len_137 {
            let ph = 0.7 + core::f64::consts::TAU * 200.0 * (sample_counter as f64) / f64::from(sr);
            let s = (ph.sin() * 0.8) as f32;
            blk.as_raw_mut()[i * 2] = s;
            blk.as_raw_mut()[i * 2 + 1] = s;
            sample_counter += 1;
        }
        let out = sine_looper.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(blk),
                DataValue::Control(phase_gate),
                DataValue::Control(1.0),
                DataValue::Control(0.0),
                DataValue::Control(1.0),
                DataValue::Control(1.0),
            ]),
            loop_len_137,
            &mut pool,
            &sine_ctx,
        );
        let DataValue::Audio(ref b) = out[0] else {
            panic!("Expected Looper sine output");
        };
        all_out_l.extend(b.as_raw().iter().step_by(2).copied());
        out.return_to_pool(&mut pool);
    }

    let max_d2 = max_second_diff(&all_out_l);
    assert!(
        max_d2 < 0.02,
        "Expected Looper 200 Hz sine punch & wrap max |Δ²y| < 0.02, got {max_d2}"
    );

    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_10_kick_synth_and_snare_synth_click_free_retrigger() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let sr = 44_100.0_f32;
    let frames = 4096usize;
    let retrigger_frame = 3_571usize;
    let mut trig_vec = vec![0.0_f32; frames];
    trig_vec[0] = 1.0;
    trig_vec[retrigger_frame] = 1.0;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);

    // 1. KickSynthNode with click = 0.0
    let mut kick = KickSynthNode::default();
    kick.activate_impl(f64::from(sr), frames);
    let trig_buf = AudioBuffer::from_pooled(PooledBuffer::new(trig_vec.clone()), 1);
    let kick_out = kick.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(trig_buf),
            DataValue::Control(48.0),
            DataValue::Control(0.35),
            DataValue::Control(110.0),
            DataValue::Control(0.045),
            DataValue::Control(0.0), // click = 0
            DataValue::Control(0.25),
        ]),
        frames,
        &mut pool,
        &ctx,
    );
    let DataValue::Audio(ref kick_audio) = kick_out[0] else {
        panic!("Expected KickSynth output");
    };
    let kick_win = &kick_audio.as_raw()[retrigger_frame - 4..=retrigger_frame + 4];
    let kick_d2 = max_second_diff(kick_win);
    assert!(
        kick_d2 < 0.05,
        "Expected KickSynth retrigger max |Δ²y| < 0.05 around frame {retrigger_frame}, got {kick_d2}"
    );
    kick_out.return_to_pool(&mut pool);

    // 2. SnareSynthNode with snappy = 0.0
    let mut snare = SnareSynthNode::default();
    snare.activate_impl(f64::from(sr), frames);
    let trig_buf2 = AudioBuffer::from_pooled(PooledBuffer::new(trig_vec), 1);
    let snare_out = snare.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(trig_buf2),
            DataValue::Control(180.0),
            DataValue::Control(0.20),
            DataValue::Control(0.0), // snappy = 0
            DataValue::Control(0.25),
            DataValue::Control(0.50),
        ]),
        frames,
        &mut pool,
        &ctx,
    );
    let DataValue::Audio(ref snare_audio) = snare_out[0] else {
        panic!("Expected SnareSynth output");
    };
    let snare_win = &snare_audio.as_raw()[retrigger_frame - 4..=retrigger_frame + 4];
    let snare_d2 = max_second_diff(snare_win);
    assert!(
        snare_d2 < 0.05,
        "Expected SnareSynth retrigger max |Δ²y| < 0.05 around frame {retrigger_frame}, got {snare_d2}"
    );
    snare_out.return_to_pool(&mut pool);

    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_11_tape_loop_click_free_read_write_head_crossing() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let sr = 48_000.0_f32;
    let total_frames = 48_000 * 3; // 3 seconds
    let mut node = TapeLoopNode {
        length: 500.0,
        speed: 1.5,
        pitch: 0.0,
        mix: 1.0,
        ..Default::default()
    };

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 2, 0);
    let mut in_buf = pool.get_audio_buffer_zeroed(total_frames, 2);
    for i in 0..total_frames {
        let s = ((core::f64::consts::TAU * 220.0 * (i as f64) / f64::from(sr)).sin() * 0.5) as f32;
        in_buf.as_raw_mut()[i * 2] = s;
        in_buf.as_raw_mut()[i * 2 + 1] = s;
    }

    let out = node.process_buffer(
        DataBatch::new(vec![DataValue::Audio(in_buf)]),
        total_frames,
        &mut pool,
        &ctx,
    );
    let DataValue::Audio(ref out_buf) = out[0] else {
        panic!("Expected TapeLoop output");
    };
    let left: Vec<f32> = out_buf.as_raw().iter().step_by(2).copied().collect();
    // Skip first 0.5 s tape fill, check remaining 2.5 s (which crosses read/write head multiple times)
    let steady = &left[24_000..];
    let max_d2 = max_second_diff(steady);
    assert!(
        max_d2 < 0.05,
        "Expected TapeLoop speed=1.5 max |Δ²y| < 0.05 across read/write crossings, got {max_d2}"
    );

    out.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);
}

#[test]
fn test_f5_12_drum_rack_synth_pad_monotonic_pitch_and_smooth_tail() {
    let sr = 48_000.0_f32;
    let mut voice = tonband::modules::drum_rack::ActivePadVoice::default();
    voice.trigger(36, sr, 1.0, 1.0, 0.0, None);

    let frames_300ms = (0.300 * sr) as usize;
    let mut samples = Vec::with_capacity(frames_300ms);
    for _ in 0..frames_300ms {
        let Some((l, _)) = voice.render_next_stereo(None) else {
            break;
        };
        samples.push(l);
    }

    let mut crossings = Vec::new();
    for i in 1..samples.len() {
        if samples[i - 1] <= 0.0 && samples[i] > 0.0 {
            let frac = -samples[i - 1] / (samples[i] - samples[i - 1]);
            crossings.push((i - 1) as f64 + f64::from(frac));
        }
    }
    assert!(crossings.len() >= 15, "Expected >= 15 cycles in 0..300 ms");

    let mut prev_freq = f64::INFINITY;
    for w in crossings.windows(2) {
        let period_samples = w[1] - w[0];
        let freq_hz = f64::from(sr) / period_samples;
        assert!(
            freq_hz >= 51.0,
            "Kick instantaneous pitch dipped below 51 Hz: {freq_hz:.2} Hz"
        );
        assert!(
            freq_hz <= prev_freq + 0.5,
            "Kick pitch was not monotonically non-increasing: {prev_freq:.2} Hz -> {freq_hz:.2} Hz"
        );
        prev_freq = freq_hz;
    }

    // Pad 49 tail smoothness test
    let mut cym = tonband::modules::drum_rack::ActivePadVoice::default();
    cym.trigger(49, sr, 1.0, 1.0, 0.0, None);
    let mut last_nonzero = 0.0_f32;
    while let Some((l, _)) = cym.render_next_stereo(None) {
        if l.abs() > 0.0 {
            last_nonzero = l.abs();
        }
    }
    assert!(
        last_nonzero < 1e-3,
        "Expected pad 49 last nonzero sample < 1e-3, got {last_nonzero}"
    );
}

#[test]
fn test_f5_13_drum_machine_synth_vel_to_amp_and_sample_lpf_coeff() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let sr = 48_000.0_f32;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 1, 0);

    let mut peaks = Vec::new();
    for &vel in &[0.2_f32, 1.0_f32] {
        let mut node = DrumMachineNode::new();
        node.activate_impl(f64::from(sr), 2048);
        node.set_parameter_impl("vel_to_amp", DataValue::Control(0.0));
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_KICK,
                velocity: vel,
            },
        });
        let inp = node.create_input_batch(&mut pool);
        let out = node.process_buffer(inp, 2048, &mut pool, &ctx);
        let DataValue::Audio(ref buf) = out[0] else {
            panic!("Expected Kick output");
        };
        let peak = buf
            .as_raw()
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        peaks.push(peak);
        out.return_to_pool(&mut pool);
    }

    let diff_db = (20.0 * (peaks[1] / peaks[0].max(1e-12)).log10()).abs();
    assert!(
        diff_db <= 0.5,
        "Expected vel_to_amp=0.0 kick peaks at vel 0.2 and 1.0 to match within 0.5 dB, got {diff_db:.2} dB"
    );

    // Sample LPF -3 dB point at 10 kHz test
    let len = 16_384usize;
    let mut measure_tone_gain = |freq_hz: f32| -> f64 {
        let tone: Vec<f32> = (0..len)
            .map(|i| (core::f32::consts::TAU * freq_hz * (i as f32) / sr).sin())
            .collect();
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(f64::from(sr), 4096);
        dm.spread = 0.0;
        dm.pad_articulations[PAD_IDX_KICK]
            .velocity_matrix
            .vel_to_amp = 0.0;
        dm.pad_articulations[PAD_IDX_KICK].base_lp_cutoff_hz = 10_000.0;
        dm.pad_articulations[PAD_IDX_KICK]
            .velocity_matrix
            .vel_to_cutoff_st = 0.0;
        dm.pad_articulations[PAD_IDX_KICK]
            .layers
            .push(tonband::modules::drum_machine::DrumSampleLayer::new_full_range(Arc::new(tone)));
        dm.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_KICK,
                velocity: 1.0,
            },
        });
        let inp = dm.create_input_batch(&mut pool);
        let out = dm.process_buffer(inp, 4096, &mut pool, &ctx);
        let DataValue::Audio(ref buf) = out[0] else {
            panic!("Expected filtered sample output");
        };
        let mag = goertzel_mag(&buf.as_raw()[512..3584], f64::from(freq_hz), f64::from(sr));
        out.return_to_pool(&mut pool);
        mag
    };

    let ref_mag = measure_tone_gain(200.0);
    let mag_10k = measure_tone_gain(10_000.0);
    let atten_10k_db = 20.0 * (mag_10k / ref_mag.max(1e-12)).log10();
    assert!(
        (-4.0..=-1.8).contains(&atten_10k_db),
        "Expected ~-3 dB attenuation at 10 kHz cutoff, got {atten_10k_db:.2} dB"
    );

    set_allow_pool_expansion(false);
}
