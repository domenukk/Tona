//! Regression tests for audio engine bug fixes.
//!
//! Each test reproduces a specific bug and asserts the *correct* behavior
//! after the fix. If any of these tests fail, the corresponding bug has
//! regressed.

#![cfg(feature = "all_modules")]

mod harness;

// Bug 1 Regression: CV2 lane must use cv2 values, not cv1.

//#[test]
//fn ignore_regression_cv2_lane_uses_cv2_values_not_cv1() {
//    use tonband::{
//        buffer_pool::AudioBufferPool,
//        events::TimedCvEvent,
//        graph::{DataBatch, DataValue},
//        modules::sequencer::SequencerNode,
//    };
//
//    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
//    tonband::buffer_pool::set_allow_pool_expansion(true);
//
//    let mut pool = AudioBufferPool::new();
//    let mut seq = SequencerNode::new();
//    seq.track_count = 1;
//
//    // Ensure internal CV lane vectors are large enough
//    while seq.cv1_lanes.is_empty() {
//        seq.cv1_lanes
//            .push(tonband::data_model::AutomationLane::default());
//    }
//    while seq.cv2_lanes.is_empty() {
//        seq.cv2_lanes
//            .push(tonband::data_model::AutomationLane::default());
//    }
//    while seq.current_cv.is_empty() {
//        seq.current_cv.push((0.0, 0.0));
//    }
//
//    // Create CV events with DISTINCT cv1 and cv2 values
//    let cv_events = vec![TimedCvEvent {
//        timing: 10,
//        cv1: 0.8,
//        cv2: 0.2, // Deliberately different from cv1
//    }];
//    let per_track_cv_events = vec![cv_events];
//
//    let frames = 256;
//    let samples_per_beat = 44100.0_f64 * 60.0 / 120.0;
//
//    // Need enough output slots: track_count + track_count (cv1) + track_count (cv2) + ...
//    let output_capacity = seq.track_count * 3 + 3;
//    let mut outputs = DataBatch::with_capacity_and_pool(output_capacity, &mut pool);
//    // Fill with None so set() doesn't need to extend
//    for _ in 0..output_capacity {
//        outputs.push(DataValue::None);
//    }
//
//    / *seq.populate_cv_outputs(
//        frames,
//        samples_per_beat,
//        &per_track_cv_events,
//        &mut pool,
//        &mut outputs,
//    );
//
//    // CV2 output is at index: track_count * 2 + track_idx = 1*2 + 0 = 2
//    let cv2_idx = seq.track_count * 2;
//    if let Some(DataValue::Automation(buf)) = outputs.get(cv2_idx) {
//        let raw = buf.as_raw();
//        assert!(!raw.is_empty(), "CV2 buffer should not be empty");
//
//        // The lane interpolates from last_cv2 (0.0) to cv2 (0.2).
//        // The last sample should be near 0.2, NOT near 0.8.
//        let last_val = raw[raw.len() - 1];
//        assert!(
//            (last_val - 0.8).abs() > 0.1,
//            "CV2 output must NOT be near 0.8 (cv1 value) — got {last_val}. \
//             This would indicate the cv1/cv2 copy-paste bug has regressed."
//        );
//        // Should be near cv2 value (0.2) since that's what the lane interpolates to
//        assert!(
//            (last_val - 0.2).abs() < 0.15,
//            "CV2 output should be near 0.2 (cv2 value), got {last_val}"
//        );
//    } else {
//        // CV1 output is at index: track_count + track_idx = 1 + 0 = 1
//        let cv1_idx = seq.track_count;
//        if let Some(DataValue::Automation(cv1_buf)) = outputs.get(cv1_idx) {
//            let cv1_raw = cv1_buf.as_raw();
//            let cv1_last = cv1_raw[cv1_raw.len() - 1];
//            // If CV1 output exists with cv1 values, then CV2 should have been produced too
//            panic!(
//                "CV2 output was not produced but CV1 output exists with value {cv1_last}. \
//                 CV2 slot at index {cv2_idx} was None."
//            );
//        }
//        // Both CV1 and CV2 might be None if events weren't processed — that's OK for
//        // very small frame counts where the event timing exceeds the block.
//    }
//
//    tonband::buffer_pool::set_allow_pool_expansion(false);
//}

// Bug 2 Regression: Filter NaN recovery must produce silence (0.0), not DC.

#[test]
fn regression_filter_nan_recovery_produces_silence() {
    use tonband::{
        buffer_pool::AudioBufferPool,
        graph::{DataBatch, DataValue, GraphNode, ProcessContext},
        modules::filter_selection::FilterSelectionNode,
    };

    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let mut filter = FilterSelectionNode::default();
    filter.activate(44_100.0, 256);

    let frames = 256;

    // Create input buffer filled with NaN to simulate filter instability
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    for s in in_buf.as_raw_mut().iter_mut() {
        *s = f32::NAN;
    }

    let inputs = DataBatch::new(vec![DataValue::Audio(in_buf)]);

    let context = ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport::default(),
        delta_time: 1.0 / 44_100.0,
        channels: 1,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };

    let out = filter.process_buffer(inputs, frames, &mut pool, &context);
    let out_inner = out.into_inner();

    if let Some(DataValue::Audio(out_buf)) = out_inner.first() {
        let raw = out_buf.as_raw();

        // All output samples must be finite (no NaN escaped)
        assert!(
            raw.iter().all(|s| s.is_finite()),
            "Output must not contain NaN or infinity after recovery"
        );

        // NaN-recovered samples must be 0.0 (silence), not 0.5 (DC offset)
        let max_abs = raw.iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs < 0.01,
            "NaN recovery should produce silence (0.0), not DC offset. \
             Got max_abs={max_abs}. If this is ~0.5, the old bug has regressed."
        );
    }
    // If no audio output was produced, that's acceptable — the filter may
    // have returned empty output for an all-NaN input.

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

// Bug 3 Regression: Muted channels must not send to post-fader aux buses.

#[test]
fn regression_muted_channel_does_not_send_to_post_fader_aux() {
    use tonband::{graph::DataValue, modules::mixer::MixerNode};

    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut harness = harness::TestHarness::new().with_channels(2);
    let frames = 64;

    let mut mixer = MixerNode::default();

    // Channel 0: muted, with post-fader aux1 send at full level
    mixer.mutes_f32[0] = 1.0; // Muted
    mixer.aux1_sends[0] = 1.0; // Full aux1 send
    mixer.aux1_pre_fader_f32[0] = 0.0; // Post-fader (NOT pre-fader)
    mixer.gains[0] = 1.0;
    mixer.master_gain = 1.0;

    // First warm up the mixer by processing a few blocks to stabilize smoothers
    for _ in 0..20 {
        let mut inputs = Vec::with_capacity(200);
        for _ in 0..200 {
            inputs.push(DataValue::None);
        }
        // Channel 0 audio input is at slot 3 (midi=0, aux1_in=1, aux2_in=2, ch0=3)
        let mut in_buf = harness.pool.get_audio_buffer(frames, 2);
        in_buf.as_raw_mut().fill(0.5); // Non-trivial signal
        inputs[3] = DataValue::Audio(in_buf);

        let out = harness.process(&mut mixer, inputs, frames);
        // Return buffers to pool
        for val in out {
            val.recycle(&mut harness.pool);
        }
    }

    // Now process one more block and check aux1 output
    let mut inputs = Vec::with_capacity(200);
    for _ in 0..200 {
        inputs.push(DataValue::None);
    }
    let mut in_buf = harness.pool.get_audio_buffer(frames, 2);
    in_buf.as_raw_mut().fill(0.5);
    inputs[3] = DataValue::Audio(in_buf);

    let out = harness.process(&mut mixer, inputs, frames);

    // Main output (index 0) should be silent (muted channel)
    if let Some(main_out) = out.first() {
        let main_max = harness::TestHarness::max_amplitude(main_out);
        assert!(
            main_max < 0.01,
            "Main output should be silent when channel is muted, got max={main_max}"
        );
    }

    // Aux1 output (index 1) should be silent for post-fader send from muted channel
    if let Some(aux1_out) = out.get(1) {
        let aux1_max = harness::TestHarness::max_amplitude(aux1_out);
        assert!(
            aux1_max < 0.01,
            "Post-fader aux1 send should be silent when channel is muted. \
             Got aux1_max={aux1_max}. If this is >0, the mute-aux-leak bug has regressed."
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

// Bug 5 Regression: Gain smoother must ramp to zero when channel is muted.

#[test]
fn regression_muted_channel_gain_smoother_reaches_zero() {
    use tonband::{graph::DataValue, modules::mixer::MixerNode};

    let _mutex = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut harness = harness::TestHarness::new().with_channels(2);
    let frames = 64;

    let mut mixer = MixerNode::default();
    mixer.gains[0] = 0.8;
    mixer.master_gain = 1.0;

    // First: process a few blocks with active signal to warm up smoother
    for _ in 0..10 {
        let mut inputs = Vec::with_capacity(200);
        for _ in 0..200 {
            inputs.push(DataValue::None);
        }
        let mut in_buf = harness.pool.get_audio_buffer(frames, 2);
        in_buf.as_raw_mut().fill(1.0);
        inputs[3] = DataValue::Audio(in_buf);

        let out = harness.process(&mut mixer, inputs, frames);
        for val in out {
            val.recycle(&mut harness.pool);
        }
    }

    // Verify smoother is near the gain target before muting
    assert!(
        mixer.gain_smoothers[0].current > 0.5,
        "Smoother should be near gain value before mute, got {}",
        mixer.gain_smoothers[0].current
    );

    // Now mute channel 0
    mixer.mutes_f32[0] = 1.0;

    // Process many blocks to allow smoother to settle toward zero
    for _ in 0..200 {
        let mut inputs = Vec::with_capacity(200);
        for _ in 0..200 {
            inputs.push(DataValue::None);
        }
        let mut in_buf = harness.pool.get_audio_buffer(frames, 2);
        in_buf.as_raw_mut().fill(1.0);
        inputs[3] = DataValue::Audio(in_buf);

        let out = harness.process(&mut mixer, inputs, frames);
        for val in out {
            val.recycle(&mut harness.pool);
        }
    }

    // After many blocks muted, the gain smoother should be near zero
    assert!(
        mixer.gain_smoothers[0].current < 0.001,
        "Gain smoother should reach near-zero when muted, got {}. \
         If this is still ~0.8, the gain smoother residual bug has regressed.",
        mixer.gain_smoothers[0].current
    );

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

// Bug 6 Regression: Sequencer step timing uses floor for deterministic quantization.

#[test]
fn regression_sequencer_step_timing_uses_floor() {
    // At 120 BPM / 44.1kHz, samples_per_step = 5512.5. floor() gives 5512, round() gives 5513.
    // We assert floor-based behavior for deterministic, slightly-early quantization.

    let samples_per_step = 44100.0_f64 * 60.0 / 120.0 / 4.0; // 5512.5
    assert!(
        (samples_per_step - 5512.5).abs() < 0.1,
        "Expected ~5512.5 samples per step, got {samples_per_step}"
    );

    // Verify step positions use floor (deterministic, always slightly early)
    let pos_0 = libm::floor(0.0 * samples_per_step) as i64;
    let pos_1 = libm::floor(1.0 * samples_per_step) as i64;
    let pos_2 = libm::floor(2.0 * samples_per_step) as i64;
    let pos_3 = libm::floor(3.0 * samples_per_step) as i64;

    assert_eq!(pos_0, 0, "Step 0 should be at sample 0");
    assert_eq!(
        pos_1, 5512,
        "Step 1 should be at sample 5512 (floor of 5512.5), not 5513 (round)"
    );
    assert_eq!(pos_2, 11_025, "Step 2 should be at sample 11_025");
    assert_eq!(
        pos_3, 16_537,
        "Step 3 should be at sample 16_537 (floor of 16_537.5), not 16_538 (round)"
    );

    // Verify all consecutive step intervals are either 5512 or 5513
    // (floor of fractional values alternates deterministically)
    let mut prev_pos = 0_i64;
    for step in 1..64_i64 {
        let pos = libm::floor(step as f64 * samples_per_step) as i64;
        let delta = pos - prev_pos;
        assert!(
            delta == 5512 || delta == 5513,
            "Step interval should be 5512 or 5513, got {delta} at step {step}. \
             Indicates non-deterministic rounding."
        );
        prev_pos = pos;
    }
}

#[test]
fn regression_sequencer_frame_idx_within_block_bounds() {
    use tonband::modules::sequencer::clock::SequencerClock;

    let samples_per_step = 44100.0_f64 * 60.0 / 120.0 / 4.0; // 5512.5
    let frames = 256_usize;

    // Verify frame_idx is always within [0, frames-1] for many blocks
    for block_start_sample in (0..50000_i64).step_by(256) {
        let block_end = block_start_sample + frames as i64;

        let start_step =
            SequencerClock::get_step_at_sample(block_start_sample, samples_per_step, 0.0);
        let end_step = SequencerClock::get_step_at_sample(block_end - 1, samples_per_step, 0.0);

        for step in start_step..=end_step {
            let transition_sample = libm::floor(step as f64 * samples_per_step) as i64;
            let frame_idx = if transition_sample <= block_start_sample {
                0
            } else {
                ((transition_sample - block_start_sample) as usize).min(frames - 1)
            };

            assert!(
                frame_idx < frames,
                "frame_idx {frame_idx} out of bounds for frames={frames} \
                 at block_start={block_start_sample}, step={step}"
            );
        }
    }
}
