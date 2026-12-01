use super::*;

#[test]
fn test_live_looper_default_state() {
    let node = LiveLooperNode::new();
    assert!(!node.is_recording);
    assert!(!node.is_playing);
    assert_eq!(node.loop_length, 0);
    assert_eq!(node.write_cursor, 0);
    assert_eq!(node.read_cursor, 0.0);
}

#[test]
fn test_live_looper_reset_clears_buffers_and_state() {
    let mut node = LiveLooperNode::new();
    node.activate_impl(48_000.0, 256);
    node.base_buffer[0] = 0.75;
    node.layers[0][0] = 0.5;
    node.redo_buffer[0] = 0.25;
    node.write_cursor = 128;
    node.read_cursor = 64.0;
    node.loop_length = 256;
    node.is_recording = true;
    node.is_playing = true;
    node.active_layers = 4;
    node.oldest_layer_idx = 2;
    node.layer_mutes[0] = true;
    node.hp_state = [0.2, -0.2];
    node.lp_state = [0.3, -0.3];
    node.hp_prev_input = [0.1, -0.1];
    node.pending_record = true;
    node.pending_stop = true;
    node.sync_offset = Some(42);
    node.last_playing = true;
    node.merging_oldest_layer = true;
    node.last_record_trigger = 1.0;
    node.last_play_trigger = 1.0;

    node.reset_impl();

    assert_eq!(node.base_buffer[0], 0.0);
    assert_eq!(node.layers[0][0], 0.0);
    assert_eq!(node.redo_buffer[0], 0.0);
    assert_eq!(node.write_cursor, 0);
    assert_eq!(node.read_cursor, 0.0);
    assert_eq!(node.loop_length, 0);
    assert!(!node.is_recording);
    assert!(!node.is_playing);
    assert_eq!(node.active_layers, 1);
    assert_eq!(node.oldest_layer_idx, 0);
    assert_eq!(node.layer_mutes, [false; MAX_LAYERS]);
    assert_eq!(node.hp_state, [0.0; 2]);
    assert_eq!(node.lp_state, [0.0; 2]);
    assert_eq!(node.hp_prev_input, [0.0; 2]);
    assert!(!node.pending_record);
    assert!(!node.pending_stop);
    assert!(node.sync_offset.is_none());
    assert!(!node.last_playing);
    assert!(!node.merging_oldest_layer);
    assert_eq!(node.last_record_trigger, 0.0);
    assert_eq!(node.last_play_trigger, 0.0);
}

#[test]
fn test_overdub_records_loop_with_block_larger_than_pool_prewarm() {
    // Regression test for the buffer-pool clone under-allocation bug.
    //
    // With a processing block whose sample count (frames * channels) exceeds
    // the pool's pre-warmed size (MAX_FRAMES * MAX_CHANNELS), the input audio
    // buffer must still be cloned at full length. A prior bug in
    // `AudioBufferPool::get_vec_f32` returned an emergency-scratch vec that was
    // smaller than requested, which made `PooledBuffer::clone_f32_with_pool`
    // silently return an EMPTY buffer. The looper's record loop then wrote no
    // samples, so `loop_length` stayed 0 and playback never auto-started.
    //
    // BUFFER_SIZE (512) * CHANNELS (2) = 1024 samples deliberately exceeds the
    // no-`std`-feature pool pre-warm of MAX_FRAMES * MAX_CHANNELS = 512 to
    // exercise the exact oversized-request path that used to fail.
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, node::GraphNode};
    const SR: f32 = 44_100.0;
    const CH: usize = 2;
    const BUF: usize = 512;

    let mut looper = LiveLooperNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR, CH, 0);

    // Block 1: hold record -> start recording.
    looper.record = 1.0;
    let mut b1 = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut in1 = pool.get_audio_buffer(BUF, CH);
    in1.as_raw_mut()[0] = 0.5;
    b1.set(0, DataValue::Audio(in1), &mut pool);
    let out1 = looper.process_buffer(b1, BUF, &mut pool, &ctx);
    assert!(!out1.is_empty());
    assert!(
        looper.is_recording,
        "should be recording after record gate high"
    );
    assert!(
        looper.write_cursor > 0,
        "record loop must advance write_cursor (input buffer was cloned at full length)"
    );

    // Block 2: release record -> finalize loop and auto-start playback.
    looper.record = 0.0;
    let mut b2 = DataBatch::with_capacity_and_pool(1, &mut pool);
    let in2 = pool.get_audio_buffer(BUF, CH);
    b2.set(0, DataValue::Audio(in2), &mut pool);
    let out2 = looper.process_buffer(b2, BUF, &mut pool, &ctx);
    assert!(!out2.is_empty());

    assert!(
        !looper.is_recording,
        "should stop recording after record gate low"
    );
    assert!(
        looper.loop_length > 0,
        "loop_length must be established from the recorded block"
    );
    assert!(
        looper.is_playing,
        "playback must auto-start once a non-empty loop is recorded"
    );
}

#[test]
fn test_live_looper_node_default_has_eight_layers() {
    let node = LiveLooperNode::new();
    assert_eq!(node.layers.len(), MAX_LAYERS);
    assert_eq!(node.active_layers, 1);
    assert_eq!(node.layer_mutes, [false; MAX_LAYERS]);
}

#[test]
fn test_live_looper_state_default_values() {
    let state = LiveLooperState::default();
    assert_eq!(state.mix, DEFAULT_MIX);
    assert_eq!(state.overdub, DEFAULT_OVERDUB);
    assert_eq!(state.decay, DEFAULT_DECAY);
    assert_eq!(state.speed, DEFAULT_SPEED);
    assert!(!state.reverse);
    assert_eq!(state.low_cut, DEFAULT_LOW_CUT);
    assert_eq!(state.high_cut, DEFAULT_HIGH_CUT);
}

#[test]
fn test_live_looper_command_variants_exist() {
    // Verify all command variants are constructible
    let cmds: [LiveLooperCommand; 5] = [
        LiveLooperCommand::ToggleLayerMute(0),
        LiveLooperCommand::ClearLoop,
        LiveLooperCommand::UndoLayer,
        LiveLooperCommand::RedoLayer,
        LiveLooperCommand::ToggleReverse,
    ];
    // Just verify they can be debug-printed (tests Debug impl)
    for cmd in &cmds {
        let debug_str = alloc::format!("{cmd:?}");
        assert_ne!(debug_str.len(), 0);
    }
}

#[test]
fn test_advance_read_cursor_forward() {
    let mut node = LiveLooperNode::new();
    node.loop_length = 100;
    node.speed = 1.0;
    node.read_cursor = 50.0;
    node.advance_read_cursor_scaled(false, 1.0);
    assert!(
        (node.read_cursor - 51.0).abs() < 0.01,
        "Forward advance should increment by speed"
    );
}

#[test]
fn test_live_looper_clear_loop_resets_state() {
    let mut node = LiveLooperNode::new();
    node.activate_impl(48_000.0, 256);
    // Simulate some state
    node.is_recording = true;
    node.is_playing = true;
    node.loop_length = 1000;
    node.write_cursor = 500;
    node.read_cursor = 250.0;
    node.active_layers = 3;
    node.base_buffer[0] = 1.0;
    node.layers[0][0] = 0.5;

    // Send ClearLoop command
    node.handle_message_impl(crate::graph::GraphMessage::Custom(alloc::sync::Arc::new(
        LiveLooperCommand::ClearLoop,
    )));

    assert!(!node.is_recording);
    assert!(!node.is_playing);
    assert_eq!(node.loop_length, 0);
    assert_eq!(node.write_cursor, 0);
    assert!((node.read_cursor - 0.0).abs() < f32::EPSILON);
    assert_eq!(node.active_layers, 1);
    assert_eq!(node.oldest_layer_idx, 0);
    assert!(
        node.base_buffer[0].abs() < f32::EPSILON,
        "ClearLoop should zero the base buffer"
    );
}

#[test]
fn test_live_looper_toggle_reverse() {
    let mut node = LiveLooperNode::new();
    assert!(
        node.reverse.abs() < f32::EPSILON,
        "Default reverse should be 0.0"
    );

    // Toggle to on
    node.handle_message_impl(crate::graph::GraphMessage::Custom(alloc::sync::Arc::new(
        LiveLooperCommand::ToggleReverse,
    )));
    assert!(
        (node.reverse - 1.0).abs() < f32::EPSILON,
        "First toggle should set reverse to 1.0"
    );

    // Toggle back to off
    node.handle_message_impl(crate::graph::GraphMessage::Custom(alloc::sync::Arc::new(
        LiveLooperCommand::ToggleReverse,
    )));
    assert!(
        node.reverse.abs() < f32::EPSILON,
        "Second toggle should set reverse back to 0.0"
    );
}

#[test]
fn test_advance_read_cursor_reverse() {
    let mut node = LiveLooperNode::new();
    node.loop_length = 100;
    node.speed = 1.0;
    node.read_cursor = 50.0;
    node.advance_read_cursor_scaled(true, 1.0);
    assert!(
        (node.read_cursor - 49.0).abs() < 0.01,
        "Reverse advance should decrement by speed"
    );
}

#[test]
fn test_advance_read_cursor_wraps_forward() {
    let mut node = LiveLooperNode::new();
    node.loop_length = 100;
    node.speed = 1.0;
    node.read_cursor = 99.5;
    node.advance_read_cursor_scaled(false, 1.0);
    assert!(
        node.read_cursor < 100.0 && node.read_cursor >= 0.0,
        "Cursor should wrap around: got {}",
        node.read_cursor
    );
}

#[test]
fn test_advance_read_cursor_wraps_reverse() {
    let mut node = LiveLooperNode::new();
    node.loop_length = 100;
    node.speed = 1.0;
    node.read_cursor = 0.3;
    node.advance_read_cursor_scaled(true, 1.0);
    assert!(
        node.read_cursor >= 0.0 && node.read_cursor < 100.0,
        "Reverse wrap should stay in bounds: got {}",
        node.read_cursor
    );
}

#[test]
fn test_poll_status_returns_none_when_empty() {
    let mut node = LiveLooperNode::new();
    assert_eq!(node.loop_length, 0);
    assert!(
        node.poll_status_impl().is_none(),
        "Should return None when no loop is recorded"
    );
}

#[test]
fn test_poll_status_returns_waveform_when_loop_exists() {
    // Simulate a recorded loop: 4800 stereo frames → 9600 interleaved samples.
    const FRAMES: usize = 4800;
    const CHANNELS: usize = 2;
    let mut node = LiveLooperNode::new();
    node.activate_impl(48_000.0, 256);
    node.loop_length = FRAMES;

    // Write a known pattern into the base buffer.
    for i in 0..(FRAMES * CHANNELS) {
        if i < node.base_buffer.len() {
            node.base_buffer[i] = if i % 2 == 0 { 0.5 } else { -0.25 };
        }
    }

    let update = node.poll_status_impl();
    assert!(update.is_some(), "Should return Some when loop_length > 0");

    if let Some(crate::status::StatusUpdate::LooperWaveform {
        samples,
        len,
        playhead,
    }) = update
    {
        assert!(len > 0, "Valid length must be > 0");
        assert!(playhead.is_none(), "Stopped looper reports playhead = None");
        assert!(
            len <= crate::status::LOOPER_WAVEFORM_CACHE_LEN,
            "len must not exceed cache capacity"
        );
        // Every bin should be > 0 because we put non-zero data in the buffer.
        for (i, &val) in samples.iter().enumerate().take(len) {
            assert!(val > 0.0, "Bin {i} should have a positive peak, got {val}");
        }
    } else {
        panic!("Expected LooperWaveform variant");
    }
}

#[test]
fn test_poll_status_respects_layer_mutes() {
    const FRAMES: usize = 4800;
    const CHANNELS: usize = 2;
    let mut node = LiveLooperNode::new();
    node.activate_impl(48_000.0, 256);
    node.loop_length = FRAMES;

    // Base buffer is silent.
    node.base_buffer.fill(0.0);

    // Put loud data in layer 0 (the only active layer).
    for i in 0..(FRAMES * CHANNELS) {
        if i < node.layers[0].len() {
            node.layers[0][i] = 0.8;
        }
    }

    // Unmuted: should have data.
    let update = node.poll_status_impl();
    if let Some(crate::status::StatusUpdate::LooperWaveform { samples, len, .. }) = update {
        assert!(len > 0);
        assert!(samples[0] > 0.0, "Unmuted layer should contribute to peak");
    } else {
        panic!("Expected LooperWaveform");
    }

    // Mute layer 0 (base_buffer): overdub layer `layers[0]` (slot 1) MUST stay audible!
    node.layer_mutes[0] = true;
    let update = node.poll_status_impl();
    if let Some(crate::status::StatusUpdate::LooperWaveform { samples, len, .. }) = update {
        assert!(len > 0);
        assert!(
            samples[0] > 0.0,
            "Muting base layer 0 must leave overdub layer 1 audible"
        );
    } else {
        panic!("Expected LooperWaveform");
    }

    // Mute layer 1 (overdub `layers[0]`): peaks should now be zero (base buffer is silent).
    node.layer_mutes[1] = true;
    let update = node.poll_status_impl();
    if let Some(crate::status::StatusUpdate::LooperWaveform { samples, len, .. }) = update {
        for (i, &val) in samples.iter().enumerate().take(len) {
            assert!(
                val.abs() < f32::EPSILON,
                "Muted layer should not contribute; bin {i} = {val}"
            );
        }
    } else {
        panic!("Expected LooperWaveform");
    }
}

#[test]
fn test_poll_status_reports_real_normalized_dsp_playhead() {
    const FRAMES: usize = 4000;
    let mut node = LiveLooperNode::new();
    node.loop_length = FRAMES;
    node.is_playing = true;
    node.read_cursor = 1000.0;

    let Some(crate::status::StatusUpdate::LooperWaveform {
        playhead: Some(pos),
        ..
    }) = node.poll_status_impl()
    else {
        panic!("Expected LooperWaveform with Some(playhead) when playing");
    };
    assert!(
        (pos - 0.25).abs() < 1e-5,
        "Expected normalized DSP playhead 0.25, got {pos}"
    );
}

#[test]
fn test_live_looper_active_voices() {
    let mut node = LiveLooperNode::new();
    assert_eq!(node.active_voices_impl(), 0);

    node.is_playing = true;
    assert_eq!(node.active_voices_impl(), 1);

    node.is_playing = false;
    node.is_recording = true;
    assert_eq!(node.active_voices_impl(), 1);

    node.is_recording = false;
    assert_eq!(node.active_voices_impl(), 0);
}

#[test]
fn test_poll_status_pooled_slices_recycle_and_handle_exhaustion_gracefully() {
    const FRAMES: usize = 4_800;
    let mut node = LiveLooperNode::new();
    node.activate_impl(48_000.0, 256);
    node.loop_length = FRAMES;
    node.base_buffer[..FRAMES * 2].fill(0.4);

    let mut held = alloc::vec::Vec::new();
    for _ in 0..crate::status::LOOPER_WAVEFORM_POOL_SLOTS {
        let status = node
            .poll_status_impl()
            .expect("pre-allocated waveform slot must be available");
        held.push(status);
    }
    assert!(
        node.poll_status_impl().is_none(),
        "when all waveform pool slots are checked out, RT poll must return None without allocating"
    );

    // Dropping one checked-out status recycles its backing slice back to the pool.
    let recycled_one = held.pop();
    assert!(recycled_one.is_some());
    drop(recycled_one);

    assert!(
        node.poll_status_impl().is_some(),
        "recycled waveform slot must be immediately reusable"
    );
}

#[test]
fn test_embedded_two_overdub_layers_and_two_step_undo_redo() {
    use crate::graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext,
    };

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    let mut looper = LiveLooperNode::new_embedded_pool();
    looper.activate(44_100.0, 256);

    assert_eq!(looper.base_buffer.len(), 0);
    assert_eq!(looper.layers.len(), 0);
    let slabs = looper
        .embedded_slabs
        .as_ref()
        .expect("Embedded pool must populate EmbeddedLooperSlabs");
    assert_eq!(slabs.base.len(), EMBEDDED_LOOPER_SAMPLES);
    assert_eq!(slabs.layers[0].len(), EMBEDDED_LOOPER_SAMPLES);
    assert_eq!(slabs.layers[1].len(), EMBEDDED_LOOPER_SAMPLES);

    let step =
        |node: &mut LiveLooperNode, pool: &mut AudioBufferPool, rec: f32, play: f32, v: f32| {
            let mut in_buf = pool.get_audio_buffer(256, 2);
            in_buf.as_raw_mut().fill(v);
            let out = node.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(rec),
                    DataValue::Control(play),
                    DataValue::Control(1.0),
                    DataValue::Control(0.0),
                    DataValue::Control(1.0),
                ]),
                256,
                pool,
                &ctx,
            );
            let mid = out[0].as_audio().expect("looper audio").as_raw()[128];
            out.return_to_pool(pool);
            mid
        };

    let r0 = step(&mut looper, &mut pool, 1.0, 0.0, 0.25);
    assert!(r0.is_finite());
    let base = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    assert!((base - 0.25).abs() < 0.02);

    let r1 = step(&mut looper, &mut pool, 1.0, 1.0, 0.15);
    assert!(r1.is_finite());
    let od1 = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    assert!((od1 - 0.40).abs() < 0.03);

    let r2 = step(&mut looper, &mut pool, 1.0, 1.0, 0.20);
    assert!(r2.is_finite());
    let od2 = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    assert!((od2 - 0.60).abs() < 0.03);

    looper.handle_message(GraphMessage::Custom(alloc::sync::Arc::new(
        LiveLooperCommand::UndoLayer,
    )));
    let u1 = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    assert!(
        (u1 - 0.40).abs() < 0.03,
        "Undo #1 must remove layer 2 and retain layer 1 (0.40), got {u1}"
    );

    looper.handle_message(GraphMessage::Custom(alloc::sync::Arc::new(
        LiveLooperCommand::UndoLayer,
    )));
    let u2 = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    assert!(
        (u2 - 0.25).abs() < 0.03,
        "Undo #2 must remove layer 1 and retain base loop (0.25), got {u2}"
    );

    // Three consecutive overdubs (+0.10, +0.15, +0.20) fold the oldest layer into `base`
    // while keeping the latest two overdubs (+0.15, +0.20) independently undoable (`0` reallocs).
    let (ptr0, ptr1) = {
        let slabs = looper.embedded_slabs.as_ref().expect("embedded slabs");
        (slabs.layers[0].as_ptr(), slabs.layers[1].as_ptr())
    };
    let f1 = step(&mut looper, &mut pool, 1.0, 1.0, 0.10);
    let p1 = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    let f2 = step(&mut looper, &mut pool, 1.0, 1.0, 0.15);
    let p2 = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    let f3 = step(&mut looper, &mut pool, 1.0, 1.0, 0.20);
    assert!(f1.is_finite() && f2.is_finite() && f3.is_finite() && p1.is_finite() && p2.is_finite());
    let od3 = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    assert!(
        (od3 - 0.70).abs() < 0.04,
        "3-pass embedded fold total must be ~0.70, got {od3}"
    );
    let (after_ptr0, after_ptr1) = {
        let slabs = looper.embedded_slabs.as_ref().expect("embedded slabs");
        (slabs.layers[0].as_ptr(), slabs.layers[1].as_ptr())
    };
    assert!(
        (after_ptr0 == ptr1 && after_ptr1 == ptr0) || (after_ptr0 == ptr0 && after_ptr1 == ptr1),
        "Embedded layer rotation must swap existing PSRAM slabs in O(1) with zero reallocations"
    );
    looper.handle_message(GraphMessage::Custom(alloc::sync::Arc::new(
        LiveLooperCommand::UndoLayer,
    )));
    looper.handle_message(GraphMessage::Custom(alloc::sync::Arc::new(
        LiveLooperCommand::UndoLayer,
    )));
    let after_fold_undos = step(&mut looper, &mut pool, 0.0, 1.0, 0.0);
    assert!(
        (after_fold_undos - 0.35).abs() < 0.03,
        "Two UndoLayers after 3 overdubs must return to folded base+od1 (0.35), got {after_fold_undos}"
    );
}

#[test]
fn activate_at_44100_does_not_reallocate_std_buffers_during_process() {
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    const SR_44100_F64: f64 = 44_100.0;
    const SR_44100_F32: f32 = 44_100.0;
    const EXPECTED_STD_CAP: usize = 44_100 * 2 * 10;
    const FRAMES: usize = 256;
    const CHANNELS: usize = 2;

    let mut looper = LiveLooperNode::new_with_pool(false);
    looper.activate_impl(SR_44100_F64, FRAMES);
    assert_eq!(looper.base_buffer.len(), EXPECTED_STD_CAP);
    assert_eq!(looper.redo_buffer.len(), EXPECTED_STD_CAP);
    let base_ptr = looper.base_buffer.as_ptr();
    let base_cap = looper.base_buffer.capacity();
    let redo_ptr = looper.redo_buffer.as_ptr();
    let layer_ptrs: alloc::vec::Vec<(*const f32, usize)> = looper
        .layers
        .iter()
        .map(|layer| (layer.as_ptr(), layer.capacity()))
        .collect();

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_44100_F32, CHANNELS, 0);
    let in_buf = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
    let out = looper.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
        ]),
        FRAMES,
        &mut pool,
        &ctx,
    );
    out.return_to_pool(&mut pool);

    assert_eq!(looper.base_buffer.len(), EXPECTED_STD_CAP);
    assert_eq!(looper.base_buffer.as_ptr(), base_ptr);
    assert_eq!(looper.base_buffer.capacity(), base_cap);
    assert_eq!(looper.redo_buffer.as_ptr(), redo_ptr);
    for (layer, (prev_ptr, prev_cap)) in looper.layers.iter().zip(layer_ptrs) {
        assert_eq!(layer.len(), EXPECTED_STD_CAP);
        assert_eq!(layer.as_ptr(), prev_ptr);
        assert_eq!(layer.capacity(), prev_cap);
    }
}
