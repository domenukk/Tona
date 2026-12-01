#![cfg(any(feature = "all_modules", feature = "default"))]

mod harness;

use core::sync::atomic::Ordering;

use tonband::{
    buffer_pool::{
        self, AudioBufferPool, clear_global_pool, get_leaked_buffers, set_allow_pool_expansion,
    },
    modules::amplifier::AmplifierNode,
};

#[test]
fn test_audio_processing_nodes_handle_denormals() {
    let _guard = buffer_pool::TEST_MUTEX.lock();
    let mut harness = harness::TestHarness::new().with_channels(1);
    clear_global_pool();
    set_allow_pool_expansion(true);

    let frames = 128;

    // Create an input signal containing various denormal and near-zero numbers
    let denormals = [
        1e-38_f32,
        -1e-40_f32,
        f32::MIN_POSITIVE / 2.0,
        1e-45_f32,
        -f32::MIN_POSITIVE / 4.0,
        0.0,
        1e-25_f32,
        -1e-30_f32,
    ];
    let input_data: Vec<f32> = (0..frames)
        .map(|i| denormals[i % denormals.len()])
        .collect();

    let mut amplifier = AmplifierNode::default();
    let in_signal = harness.create_audio(&input_data, 1);
    let gain_param = harness.create_control(1.0);
    let pan_param = harness.create_control(0.0);

    let outputs = harness.process(
        &mut amplifier,
        vec![in_signal, gain_param, pan_param],
        frames,
    );

    assert_eq!(outputs.len(), 1);
    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);
    for (i, &val) in out_data.iter().enumerate().take(frames) {
        assert!(
            !val.is_nan(),
            "Sample at frame {i} became NaN when processing denormals"
        );
        assert!(
            !val.is_infinite(),
            "Sample at frame {i} became Infinite when processing denormals"
        );
        assert!(
            val.abs() < 1.0,
            "Sample at frame {i} clipped when processing denormals (val={val})"
        );
    }

    // Ensure no memory leaks occurred
    assert_eq!(
        get_leaked_buffers(),
        0,
        "Buffer leak detected after denormal processing"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn test_audio_processing_nodes_handle_extreme_parameter_changes() {
    let _guard = buffer_pool::TEST_MUTEX.lock();
    let mut harness = harness::TestHarness::new().with_channels(1);
    clear_global_pool();
    set_allow_pool_expansion(true);

    let frames = 128;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
        .collect();

    let mut amplifier = AmplifierNode::default();

    // Extreme gain jumps across consecutive processing blocks
    let extreme_gains = [
        0.000_001_f32,
        1000.0_f32,
        -1000.0_f32,
        0.0_f32,
        100_000.0_f32,
        -0.000_001_f32,
        1.0_f32,
    ];

    let max_possible_gain = 100_000.0_f32;
    for (block_idx, &gain_val) in extreme_gains.iter().enumerate() {
        let in_signal = harness.create_audio(&input_data, 1);
        let gain_param = harness.create_control(gain_val);
        let pan_param = harness.create_control(0.0);

        let outputs = harness.process(
            &mut amplifier,
            vec![in_signal, gain_param, pan_param],
            frames,
        );

        let out_data = harness::TestHarness::get_audio_data(&outputs[0]);
        for (i, &val) in out_data.iter().enumerate().take(frames) {
            assert!(
                !val.is_nan(),
                "Sample at frame {i} became NaN during block {block_idx} (gain={gain_val})"
            );
            assert!(
                !val.is_infinite(),
                "Sample at frame {i} became Infinite during block {block_idx} (gain={gain_val})"
            );
            assert!(
                val.abs() <= max_possible_gain * 0.5 + 1.0,
                "Sample at frame {i} exceeded upper bound during block {block_idx} (val={val})"
            );
        }
    }

    // Verify parameter smoothing converges cleanly after extreme changes without oscillation or glitching
    let settle_blocks = 500;
    for idx in 0..settle_blocks {
        let in_signal = harness.create_audio(&input_data, 1);
        let gain_param = harness.create_control(1.0);
        let pan_param = harness.create_control(0.0);
        harness.process(
            &mut amplifier,
            vec![in_signal, gain_param, pan_param],
            frames,
        );
        if idx % 10 == 0 {
            clear_global_pool();
        }
    }

    // After settling, output should converge to 1.0 * input_data
    let in_signal = harness.create_audio(&input_data, 1);
    let gain_param = harness.create_control(1.0);
    let pan_param = harness.create_control(0.0);
    let outputs = harness.process(
        &mut amplifier,
        vec![in_signal, gain_param, pan_param],
        frames,
    );
    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);
    for (i, &val) in out_data.iter().enumerate().take(frames) {
        assert!(
            (val - input_data[i]).abs() < 1e-3,
            "After settling from extreme gain, output did not converge to expected value at frame {}: val={}, expected={}",
            i,
            val,
            input_data[i]
        );
    }

    assert_eq!(
        get_leaked_buffers(),
        0,
        "Buffer leak detected after extreme parameter changes"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn test_buffer_pool_recycling_without_clipping_glitching_or_leaks() {
    let _guard = buffer_pool::TEST_MUTEX.lock();
    clear_global_pool();
    set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let frames = 256;
    let channels = 2;

    // Simulate 500 real-time audio callback cycles
    for iteration in 0..500 {
        // 1. Request audio buffer
        let mut audio_buf = pool.get_audio_buffer(frames, channels);
        assert_eq!(audio_buf.frames(), frames);
        assert_eq!(audio_buf.channels(), channels);

        // Verify recycled audio buffer is cleanly zeroed by pool (no glitching from stale audio)
        let raw = audio_buf.as_raw();
        for (i, &sample) in raw.iter().enumerate() {
            assert_eq!(
                sample, 0.0,
                "Recycled audio buffer not zeroed at sample {i} on iteration {iteration}"
            );
        }

        // Simulate writing audio signal
        let raw_mut = audio_buf.as_raw_mut();
        for (i, sample) in raw_mut.iter_mut().enumerate() {
            *sample = if i % 2 == 0 { 0.8 } else { -0.8 };
        }

        // 2. Request automation buffer (note: pool does not pre-zero automation buffers as they are overwritten by generators)
        let mut auto_buf = pool.get_automation_buffer(frames);
        for i in 0..frames {
            auto_buf.audio.buffer[i] = (i as f32) / (frames as f32);
        }

        // 3. Request MIDI buffer
        let midi_buf = pool.get_midi_buffer();
        assert!(
            midi_buf.as_vec().is_empty(),
            "Recycled MIDI buffer should be empty on iteration {iteration}"
        );

        // Return all buffers to pool for recycling
        pool.return_audio_buffer(audio_buf);
        pool.return_f32_buffer(auto_buf.audio.buffer);
        pool.return_midi_buffer(midi_buf);

        if iteration % 10 == 0 {
            clear_global_pool();
        }
    }

    assert_eq!(
        get_leaked_buffers(),
        0,
        "Buffer leak detected during 500 recycling iterations"
    );
    assert_eq!(
        tonband::buffer_pool::POOL_EXHAUSTION_COUNT.load(Ordering::Relaxed),
        0,
        "Pool exhaustion occurred during recycling"
    );

    set_allow_pool_expansion(false);
}
