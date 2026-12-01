use super::*;
use crate::graph::GraphNode;

/// Sample rate used by the slot-level DSP tests.
const TEST_SAMPLE_RATE: f64 = 48_000.0;
/// One second of audio at [`TEST_SAMPLE_RATE`].
const TEST_FRAMES: usize = 48_000;
/// Float tolerance for exact-position checks.
const EPSILON: f32 = 1e-4;

/// Stereo slot whose left/right value at frame `n` equals `n` (ramp), so the
/// rendered value tells which frame was read.
fn ramp_slot(frames: usize) -> RemixSlotState {
    RemixSlotState::with_stereo_samples(
        (0..frames)
            .flat_map(|frame| {
                let value = frame as f32;
                [value, value]
            })
            .collect(),
    )
}

/// Stereo slot filled with a constant level.
fn constant_slot(frames: usize, level: f32) -> RemixSlotState {
    RemixSlotState::with_stereo_samples(vec![level; frames * SLOT_CHANNELS])
}

/// Renders `frames` left-channel samples the same way `process` does.
fn render(slot: &mut RemixSlotState, frames: usize) -> Vec<f32> {
    let region = slot.region(0.0, UNITY);
    let decay = slot.decay_coefficient(TEST_SAMPLE_RATE);
    slot.rate.set_target(slot.playback_ratio());
    (0..frames)
        .map(|_| {
            if !slot.active {
                return 0.0;
            }
            let left = slot.render_frame(region).map_or(0.0, |(left, _)| left);
            slot.advance(UNITY, decay, region);
            left
        })
        .collect()
}

fn energy(samples: &[f32]) -> f32 {
    samples.iter().map(|s| s * s).sum()
}

#[test]
fn test_remix_deck_default_state() {
    let deck = DjRemixDeckNode::default();
    assert_eq!(deck.speed, 1.0);
    assert_eq!(deck.sync_quantize, 0.0);
    assert_eq!(deck.slots.len(), REMIX_DECK_SLOTS);
    assert_eq!(deck.pending_midi.len(), 0);
    assert_eq!(deck.active_mask, 0);
}

#[test]
fn test_remix_deck_4x4_grid_size() {
    assert_eq!(
        REMIX_DECK_SLOTS, 16,
        "Remix deck should have 4x4 = 16 slots"
    );
    let deck = DjRemixDeckNode::default();
    assert_eq!(deck.slots.len(), 16);
}

#[test]
fn test_remix_slot_default_state() {
    let slot = RemixSlotState::default();
    assert!(!slot.active);
    assert_eq!(slot.playhead_frames, 0.0);
    assert_eq!(slot.volume, 1.0);
    assert!(matches!(slot.mode, SlotTriggerMode::OneShot));
    assert!(!slot.muted);
    assert_eq!(slot.group_id, 0);
    assert_eq!(slot.audio_data.len(), 0);
    for param in RemixSlotParam::ALL {
        assert_eq!(slot.param(param), param.default_value(), "{param:?}");
    }
    assert!((slot.playback_ratio() - UNITY).abs() < EPSILON);
    assert_eq!(slot.decay_coefficient(TEST_SAMPLE_RATE), UNITY);
}

#[test]
fn test_midi_pad_mapping() {
    let expected_notes: [u8; 16] = [
        36, 38, 42, 46, 39, 49, 51, 56, 41, 43, 45, 47, 48, 50, 53, 55,
    ];
    let mut mapped_slots = alloc::vec::Vec::new();

    for &note in &expected_notes {
        let slot = DjRemixDeckNode::pad_for_note(note);
        assert!(slot.is_some(), "Note {note} should map to a pad slot");
        mapped_slots.push(slot.unwrap());
    }

    mapped_slots.sort_unstable();
    mapped_slots.dedup();
    assert_eq!(
        mapped_slots.len(),
        16,
        "All 16 pad mappings should be unique"
    );

    assert!(DjRemixDeckNode::pad_for_note(0).is_none());
    assert!(DjRemixDeckNode::pad_for_note(127).is_none());
    assert!(DjRemixDeckNode::pad_for_note(37).is_none());
}

#[test]
fn test_trigger_slot_activates_and_resets_playhead() {
    let mut deck = DjRemixDeckNode::default();
    deck.slots[0].playhead_frames = 100.0;
    deck.slots[0].active = false;

    deck.trigger_slot(0);
    assert!(deck.slots[0].active);
    assert_eq!(deck.slots[0].playhead_frames, 0.0);
}

#[test]
fn test_trigger_slot_out_of_bounds_is_safe() {
    let mut deck = DjRemixDeckNode::default();
    deck.trigger_slot(100);
}

#[test]
fn test_choke_group_stops_other_slots() {
    let mut deck = DjRemixDeckNode::default();
    deck.slots[0].group_id = 1;
    deck.slots[1].group_id = 1;
    deck.slots[2].group_id = 1;
    deck.slots[3].group_id = 2;

    deck.trigger_slot(0);
    assert!(deck.slots[0].active);

    deck.trigger_slot(3);
    assert!(deck.slots[0].active);
    assert!(deck.slots[3].active);

    deck.trigger_slot(2);
    assert!(!deck.slots[0].active, "Slot 0 should be choked by slot 2");
    assert!(
        deck.slots[3].active,
        "Slot 3 should not be choked by slot 2"
    );
    assert!(deck.slots[2].active, "Slot 2 should be active");
}

#[test]
fn test_choke_group_zero_does_not_choke() {
    let mut deck = DjRemixDeckNode::default();
    deck.slots[0].group_id = 0;
    deck.slots[1].group_id = 0;

    deck.trigger_slot(0);
    deck.trigger_slot(1);

    assert!(deck.slots[0].active);
    assert!(deck.slots[1].active);
}

#[test]
fn test_stop_slot() {
    let mut deck = DjRemixDeckNode::default();
    deck.trigger_slot(5);
    assert!(deck.slots[5].active);

    deck.stop_slot(5);
    assert!(!deck.slots[5].active);

    deck.stop_slot(100);
}

#[test]
fn test_oneshot_mode_deactivates_at_end() {
    let mut slot = constant_slot(2, 0.5);
    slot.trigger();
    let region = slot.region(0.0, UNITY);

    slot.advance(UNITY, UNITY, region);
    assert!(slot.active, "OneShot should still play its second frame");
    slot.advance(UNITY, UNITY, region);

    assert!(!slot.active, "OneShot should deactivate at end");
    assert_eq!(slot.playhead_frames, 0.0);
}

#[test]
fn test_loop_mode_wraps_playhead() {
    let mut slot = constant_slot(100, 0.5);
    slot.mode = SlotTriggerMode::Loop;
    slot.trigger();
    slot.playhead_frames = 149.0;
    let region = slot.region(0.0, UNITY);

    slot.advance(UNITY, UNITY, region);

    assert!(
        (slot.playhead_frames - 50.0).abs() < 1e-4,
        "Loop should wrap playhead: got {}",
        slot.playhead_frames
    );
    assert!(slot.active, "Loop mode should stay active");
}

#[test]
fn test_hard_stop_silences_every_slot() {
    let mut deck = DjRemixDeckNode::default();
    for slot_idx in 0..REMIX_DECK_SLOTS {
        deck.trigger_slot(slot_idx);
    }
    assert!(deck.slots.iter().all(|slot| slot.active));

    deck.handle_message_impl(crate::graph::GraphMessage::HardStop);

    assert!(deck.slots.iter().all(|slot| !slot.active));
    assert_eq!(deck.active_mask, 0);
    assert_eq!(deck.pending_midi.len(), 0);
}

#[test]
fn test_slot_param_names_round_trip() {
    for slot in 0..REMIX_DECK_SLOTS {
        for param in RemixSlotParam::ALL {
            let name = param.name(slot);
            assert_eq!(RemixSlotParam::parse(&name), Some((slot, param)), "{name}");
        }
    }
    assert_eq!(RemixSlotParam::Decay.name(3), "slot3_decay");
    assert_eq!(RemixSlotParam::parse("slot16_decay"), None);
    assert_eq!(RemixSlotParam::parse("slot3_bogus"), None);
    assert_eq!(RemixSlotParam::parse("slotx_pitch"), None);
    assert_eq!(RemixSlotParam::parse("pad3_pitch"), None);
    assert_eq!(RemixSlotParam::parse("decay"), None);
}

#[test]
fn test_slot_params_set_and_get_through_graph_node() {
    let mut deck = DjRemixDeckNode::default();
    deck.set_parameter("slot3_decay", DataValue::Control(0.2));
    deck.set_parameter("slot3_pitch", DataValue::Control(2.0));
    deck.set_parameter("slot15_start", DataValue::Control(-1.0));

    assert_eq!(deck.slots[3].decay, 0.2);
    assert_eq!(deck.slots[3].pitch, UNITY, "values clamp to 0..=1");
    assert_eq!(deck.slots[15].start, 0.0, "values clamp to 0..=1");
    assert_eq!(deck.slots[2].decay, RemixSlotParam::Decay.default_value());
    assert!(matches!(
        deck.get_parameter("slot3_decay"),
        Some(DataValue::Control(v)) if (v - 0.2).abs() < EPSILON
    ));
    assert!(deck.get_parameter("slot16_decay").is_none());

    deck.set_parameter("speed", DataValue::Control(2.0));
    assert_eq!(deck.speed, 2.0);
}

#[test]
fn test_decay_shortens_tail() {
    let mut held = constant_slot(TEST_FRAMES, UNITY);
    let mut decayed = constant_slot(TEST_FRAMES, UNITY);
    decayed.set_param(RemixSlotParam::Decay, 0.0);
    held.trigger();
    decayed.trigger();

    let tail_window = TEST_FRAMES / 4;
    let held_out = render(&mut held, tail_window);
    let decayed_out = render(&mut decayed, tail_window);

    assert!(held.active, "held slot keeps playing");
    assert!(
        !decayed.active,
        "decay 0 finishes well before the sample end"
    );
    assert!(
        energy(&decayed_out) < energy(&held_out) * 0.1,
        "decayed energy {} vs held {}",
        energy(&decayed_out),
        energy(&held_out)
    );
    assert!(
        decayed_out[1] < decayed_out[0],
        "envelope falls from the first sample"
    );
}

#[test]
fn test_longer_decay_keeps_more_energy() {
    let mut short = constant_slot(TEST_FRAMES, UNITY);
    let mut long = constant_slot(TEST_FRAMES, UNITY);
    short.set_param(RemixSlotParam::Decay, 0.2);
    long.set_param(RemixSlotParam::Decay, 0.6);
    short.trigger();
    long.trigger();

    let short_out = render(&mut short, TEST_FRAMES);
    let long_out = render(&mut long, TEST_FRAMES);

    assert!(energy(&long_out) > energy(&short_out));
}

#[test]
fn test_pitch_changes_playback_rate() {
    let cases = [(0.5, 1.0), (UNITY, 4.0), (0.0, 0.25), (0.75, 2.0)];
    for (pitch, expected_ratio) in cases {
        let mut slot = ramp_slot(TEST_FRAMES);
        slot.set_param(RemixSlotParam::Pitch, pitch);
        slot.trigger();
        let steps = 100;
        let out = render(&mut slot, steps + 1);
        let read_frame = out[steps];
        let expected = steps as f32 * expected_ratio;
        assert!(
            (read_frame - expected).abs() < EPSILON * expected.max(UNITY) * 10.0,
            "pitch {pitch}: read frame {read_frame}, expected {expected}"
        );
    }
}

#[test]
fn test_pitch_change_while_playing_is_smoothed() {
    let mut slot = ramp_slot(TEST_FRAMES);
    slot.trigger();
    let region = slot.region(0.0, UNITY);
    slot.set_param(RemixSlotParam::Pitch, UNITY);
    slot.rate.set_target(slot.playback_ratio());

    slot.advance(UNITY, UNITY, region);
    let first_step = slot.playhead_frames;
    assert!(
        first_step > 1.0 && first_step < 4.0,
        "first step {first_step} must glide, not jump to 4x"
    );
}

#[test]
fn test_start_and_length_set_the_play_region() {
    let mut slot = ramp_slot(TEST_FRAMES);
    slot.set_param(RemixSlotParam::Start, 0.5);
    slot.set_param(RemixSlotParam::Length, 0.25);
    slot.trigger();

    let half = TEST_FRAMES / 2;
    let region_frames = half / 4;
    let out = render(&mut slot, region_frames + 1);

    assert!(
        (out[0] - half as f32).abs() < EPSILON,
        "starts at {}",
        out[0]
    );
    assert!(!slot.active, "one-shot stops at the end of its region");
    assert_eq!(out[region_frames], 0.0);
    assert!((out[region_frames - 1] - (half + region_frames - 1) as f32).abs() < EPSILON);
}

#[test]
fn test_deck_start_and_length_combine_with_slot_values() {
    let mut slot = ramp_slot(TEST_FRAMES);
    slot.set_param(RemixSlotParam::Start, 0.25);
    slot.set_param(RemixSlotParam::Length, 0.5);

    let region = slot.region(0.25, 0.5);
    let total = TEST_FRAMES as f32;
    assert!((region.start_frame - total * 0.5).abs() < EPSILON);
    assert!((region.length_frames - total * 0.5 * 0.25).abs() < EPSILON);

    let clamped = slot.region(UNITY, 0.0);
    assert!(clamped.start_frame <= total - MIN_REGION_FRAMES);
    assert!((clamped.length_frames - MIN_REGION_FRAMES).abs() < EPSILON);
}

#[test]
fn test_remix_deck_idle_fast_path_skips_inactive_slots_and_wakes_on_trigger() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(TEST_SAMPLE_RATE as f32, 2, 0);

    let mut deck = DjRemixDeckNode {
        sync_quantize: 0.0,
        ..Default::default()
    };
    deck.slots[0] = constant_slot(4096, 0.75);
    deck.set_parameter("slot0_pitch", DataValue::Control(UNITY));
    deck.set_parameter("slot0_decay", DataValue::Control(0.4));

    let idle_batch = crate::graph::DataBatch::new(vec![DataValue::Midi(pool.get_midi_buffer())]);
    let idle_out = deck.process_buffer(idle_batch, 256, &mut pool, &ctx);
    let Some(idle_audio) = idle_out[0].as_audio() else {
        panic!("Expected audio output on idle remix deck");
    };
    assert!(idle_audio.is_silent());
    assert_eq!(deck.active_mask, 0);
    assert!(
        (deck.slots[0].rate.target - UNITY).abs() < EPSILON,
        "Idle fast-path must skip per-slot region/decay/smoother updates when active_mask == 0"
    );
    idle_out.return_to_pool(&mut pool);

    let mut trig_midi = pool.get_midi_buffer();
    trig_midi.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36,
            velocity: 1.0,
        },
    });
    let trig_batch = crate::graph::DataBatch::new(vec![DataValue::Midi(trig_midi)]);
    let trig_out = deck.process_buffer(trig_batch, 256, &mut pool, &ctx);
    let Some(trig_audio) = trig_out[0].as_audio() else {
        panic!("Expected audio output on triggered remix deck");
    };
    let peak = trig_audio
        .as_raw()
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak > 0.5, "Triggered remix slot must render audio");
    assert_eq!(deck.active_mask, 1);
    assert_eq!(deck.slots[0].cached_decay_bits, 0.4_f32.to_bits());
    trig_out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_load_sample_is_zero_copy_shared_buffer() {
    let mut deck = DjRemixDeckNode::default();
    let shared = alloc::sync::Arc::new(vec![0.25_f32; 128]);
    let expected_ptr = shared.as_ptr();
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: alloc::sync::Arc::clone(&shared),
        sample_rate: Some(44_100.0),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    assert!(
        Arc::ptr_eq(&deck.slots[0].audio_data, &shared),
        "LoadSample must retain the exact caller Arc instance via zero-copy refcount bump"
    );
    assert_eq!(
        deck.slots[0].audio_data.as_ptr(),
        expected_ptr,
        "LoadSample must share the caller Arc buffer without deep-copying"
    );
}

#[test]
fn test_load_sample_mono_duplicates_to_stereo_at_1x_speed() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);

    let mut deck = DjRemixDeckNode {
        sync_quantize: 0.0,
        ..Default::default()
    };
    let mono_pcm = alloc::sync::Arc::new(vec![0.1_f32, 0.2, 0.3, 0.4, 0.5, 0.6]);
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: mono_pcm,
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    deck.trigger_slot(0);
    let batch = crate::graph::DataBatch::new(vec![DataValue::Midi(pool.get_midi_buffer())]);
    let out = deck.process_buffer(batch, 8, &mut pool, &ctx);
    let Some(audio) = out[0].as_audio() else {
        panic!("Expected audio output");
    };
    let raw = audio.as_raw();
    let expected = [0.1_f32, 0.2, 0.3, 0.4, 0.5, 0.6, 0.0, 0.0];
    for (frame, &want) in expected.iter().enumerate() {
        let l = raw[frame * 2];
        let r = raw[frame * 2 + 1];
        assert!(
            (l - want).abs() < EPSILON && (r - want).abs() < EPSILON,
            "mono frame {frame}: got L={l}, R={r}, expected both={want}"
        );
    }
    assert!(
        !deck.slots[0].active,
        "one-shot must end after 6 mono frames"
    );
    out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_load_sample_stereo_preserves_lr_separation() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);

    let mut deck = DjRemixDeckNode {
        sync_quantize: 0.0,
        ..Default::default()
    };
    let stereo_pcm = alloc::sync::Arc::new(vec![0.25_f32, -0.75, 0.5, -0.5, 0.75, -0.25]);
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: stereo_pcm,
        sample_rate: Some(44_100.0),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    deck.trigger_slot(0);
    let batch = crate::graph::DataBatch::new(vec![DataValue::Midi(pool.get_midi_buffer())]);
    let out = deck.process_buffer(batch, 4, &mut pool, &ctx);
    let raw = out[0].as_audio().expect("audio").as_raw();
    assert!((raw[0] - 0.25).abs() < EPSILON && (raw[1] - (-0.75)).abs() < EPSILON);
    assert!((raw[2] - 0.5).abs() < EPSILON && (raw[3] - (-0.5)).abs() < EPSILON);
    assert!((raw[4] - 0.75).abs() < EPSILON && (raw[5] - (-0.25)).abs() < EPSILON);
    assert!((raw[6]).abs() < EPSILON && (raw[7]).abs() < EPSILON);
    out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_load_sample_rate_mismatch_compensates_playback_speed() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let engine_sr = 44_100.0_f32;
    let sample_sr = 48_000.0_f32;
    let ctx = ProcessContext::new(engine_sr, 2, 0);

    let mut deck = DjRemixDeckNode {
        sync_quantize: 0.0,
        ..Default::default()
    };
    let frames = 2048usize;
    let ramp: Vec<f32> = (0..frames).map(|i| i as f32).collect();
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: alloc::sync::Arc::new(ramp),
        sample_rate: Some(sample_sr),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    deck.trigger_slot(0);
    let step_frames = 100usize;
    let batch = crate::graph::DataBatch::new(vec![DataValue::Midi(pool.get_midi_buffer())]);
    let out = deck.process_buffer(batch, step_frames, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);

    let expected_pos = (step_frames as f32) * (sample_sr / engine_sr);
    assert!(
        (deck.slots[0].playhead_frames - expected_pos).abs() < 0.05,
        "48k sample in 44.1k engine should advance to {expected_pos}, got {}",
        deck.slots[0].playhead_frames
    );
}

#[test]
fn test_load_sample_empty_sentinel_and_zero_channels_clear_only_target_slot() {
    let mut deck = DjRemixDeckNode::default();
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: alloc::sync::Arc::new(vec![0.5_f32; 64]),
        sample_rate: Some(44_100.0),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 38,
        data: alloc::sync::Arc::new(vec![0.75_f32; 64]),
        sample_rate: Some(44_100.0),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    deck.trigger_slot(0);
    assert!(deck.slots[0].active);

    // Empty sentinel clears slot 0 while preserving slot 1.
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: alloc::sync::Arc::new(Vec::new()),
        sample_rate: None,
        channels: None,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    assert!(deck.slots[0].audio_data.is_empty());
    assert!(!deck.slots[0].active);
    assert_eq!(deck.slots[1].audio_data.len(), 64);

    // Invalid channels: Some(0) is rejected cleanly without panicking and clears target slot.
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 38,
        data: alloc::sync::Arc::new(vec![0.9_f32; 32]),
        sample_rate: Some(44_100.0),
        channels: Some(0),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    assert!(
        deck.slots[1].audio_data.is_empty(),
        "channels=Some(0) must reject sample and clear target slot"
    );
    assert!(!deck.slots[1].active);
}

#[test]
fn test_load_sample_down_ratio_quad_channel_and_bad_metadata_guards() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    // Reverse sample-rate ratio: 44.1 kHz sample played inside a 48 kHz engine.
    let engine_sr = 48_000.0_f32;
    let sample_sr = 44_100.0_f32;
    let ctx_48k = ProcessContext::new(engine_sr, 2, 0);
    let mut deck = DjRemixDeckNode {
        sync_quantize: 0.0,
        ..Default::default()
    };
    let quad_frames = 256usize;
    let mut quad_pcm = Vec::with_capacity(quad_frames * 4);
    for f in 0..quad_frames {
        let base = (f as f32) * 0.001;
        quad_pcm.extend_from_slice(&[base, -base, 99.0, -99.0]);
    }
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: Arc::new(quad_pcm),
        sample_rate: Some(sample_sr),
        channels: Some(4),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    assert_eq!(deck.slots[0].channels.count(), 4);
    deck.trigger_slot(0);
    let out = deck.process_buffer(
        crate::graph::DataBatch::new(vec![DataValue::Midi(pool.get_midi_buffer())]),
        100,
        &mut pool,
        &ctx_48k,
    );
    let raw = out[0].as_audio().expect("audio").as_raw();
    assert!(raw.iter().all(|&s| s.is_finite() && s.abs() < 1.0));
    out.return_to_pool(&mut pool);
    let expected_pos = 100.0 * (sample_sr / engine_sr);
    assert!(
        (deck.slots[0].playhead_frames - expected_pos).abs() < 0.05,
        "44.1k quad sample in 48k engine should advance to {expected_pos}, got {}",
        deck.slots[0].playhead_frames
    );

    // Non-finite / non-positive `sample_rate` normalizes to `None` (engine-rate fallback).
    for bad_sr in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -44_100.0, 0.0] {
        deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
            note: 36,
            data: Arc::new(vec![0.25_f32; 8]),
            sample_rate: Some(bad_sr),
            channels: Some(2),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        assert_eq!(
            deck.slots[0].sample_rate, None,
            "bad sample_rate {bad_sr:?} must fall back to None"
        );
    }

    // Truncated stereo buffer (`len = 1 < 2`) has 0 complete frames and must clear the slot.
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: Arc::new(vec![0.5_f32]),
        sample_rate: Some(44_100.0),
        channels: Some(2),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    assert!(deck.slots[0].audio_data.is_empty());

    // Non-finite `context.sample_rate` keeps `smoothing_sample_rate` finite and output clean.
    deck.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: 36,
        data: Arc::new(vec![0.5_f32; 64]),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    deck.trigger_slot(0);
    let mut inf_ctx = ProcessContext::new(engine_sr, 2, 0);
    inf_ctx.sample_rate = f64::INFINITY;
    let inf_out = deck.process_buffer(
        crate::graph::DataBatch::new(vec![DataValue::Midi(pool.get_midi_buffer())]),
        16,
        &mut pool,
        &inf_ctx,
    );
    assert!(deck.smoothing_sample_rate.is_finite() && deck.smoothing_sample_rate > 0.0);
    assert!(
        inf_out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .iter()
            .all(|s| s.is_finite())
    );
    inf_out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}
