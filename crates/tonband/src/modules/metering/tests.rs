use super::{
    control_test_support::{
        CONTROL_TEST_BLOCK_FRAMES, MONO, STEREO, control_samples, dbfs_amplitude, output_names,
        render_sine, run_block, sine_block,
    },
    *,
};
use crate::{
    GraphNode,
    buffer_pool::set_allow_pool_expansion,
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
};

#[test]
fn test_true_peak_tracking() {
    let mut node = TruePeakMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer_zeroed(32, 1);

    let raw = buf.as_raw_mut();
    raw[5] = 0.5;
    raw[10] = -0.8;
    raw[15] = 1.0;

    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Audio(buf));
    let ctx = ProcessContext::new(48000.0, 1, 0);

    node.process_buffer(batch, 32, &mut pool, &ctx);
    if let Some(crate::status::StatusUpdate::TruePeak(_, peak)) = node.poll_status() {
        assert!((peak - 1.0).abs() < f32::EPSILON);
    } else {
        panic!("Expected TruePeak status");
    }
}

#[test]
fn test_true_peak_overshoot() {
    let mut node = TruePeakMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer_zeroed(32, 1);

    let raw = buf.as_raw_mut();
    raw[5] = 0.0;
    raw[6] = 1.0;
    raw[7] = 1.0;
    raw[8] = 0.0;

    let mut batch = DataBatch::new(Vec::default());
    batch.push(DataValue::Audio(buf));
    let ctx = ProcessContext::new(48000.0, 1, 0);

    node.process_buffer(batch, 32, &mut pool, &ctx);
    if let Some(crate::status::StatusUpdate::TruePeak(_, peak)) = node.poll_status() {
        assert!(
            peak > 1.0,
            "Expected true peak to be greater than 1.0, got {peak}"
        );
        // Two adjacent unit samples reconstruct to 2·sinc(½) = 4/π between them.
        let band_limited_peak = 4.0 / core::f32::consts::PI;
        assert!(
            (peak - band_limited_peak).abs() < 0.02,
            "Expected true peak to be around {band_limited_peak}, got {peak}"
        );
    } else {
        panic!("Expected TruePeak status");
    }
}

#[test]
fn test_lufs_metering_silence() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut node = LufsMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48000.0, 2, 0);
    for _ in 0..5 {
        let buf = pool.get_audio_buffer_zeroed(960, 2);
        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Audio(buf));
        let batch = node.process_buffer(batch, 960, &mut pool, &ctx);
        batch.return_to_pool(&mut pool);
    }
    if let Some(crate::status::StatusUpdate::Lufs {
        integrated,
        momentary,
        short_term,
        ..
    }) = node.poll_status()
    {
        assert!(
            integrated <= -69.0,
            "Integrated LUFS {integrated} should be silent"
        );
        assert!(
            momentary <= -69.0,
            "Momentary LUFS {momentary} should be silent"
        );
        assert!(
            short_term <= -69.0,
            "Short term LUFS {short_term} should be silent"
        );
    } else {
        panic!("Expected Lufs status");
    }
}

#[test]
fn test_lufs_metering_energy() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut node = LufsMeterNode::new();
    let mut pool = AudioBufferPool::new();

    let ctx = ProcessContext::new(48000.0, 2, 0);

    // Feed 5 seconds of signal
    for _ in 0..250 {
        let mut buf = pool.get_audio_buffer_zeroed(960, 2);
        let raw = buf.as_raw_mut();
        for f_idx in 0..960 {
            let s = if f_idx % 4 < 2 { 0.5 } else { -0.5 };
            raw[f_idx * 2] = s;
            raw[f_idx * 2 + 1] = s;
        }
        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Audio(buf));
        let batch = node.process_buffer(batch, 960, &mut pool, &ctx);
        batch.return_to_pool(&mut pool);
    }

    if let Some(crate::status::StatusUpdate::Lufs {
        integrated,
        momentary,
        short_term,
        ..
    }) = node.poll_status()
    {
        assert!(
            integrated > -50.0,
            "Integrated LUFS {integrated} should not be silent"
        );
        assert!(
            momentary > -50.0,
            "Momentary LUFS {momentary} should not be silent"
        );
        assert!(
            short_term > -50.0,
            "Short term LUFS {short_term} should not be silent"
        );
    } else {
        panic!("Expected Lufs status");
    }
}

#[test]
fn test_lufs_stereo_vs_mono_math() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    // Test mono
    let mut mono_node = LufsMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let mono_ctx = ProcessContext::new(48000.0, 1, 0);

    // Feed 1 second of sine-like signal
    for _ in 0..50 {
        let mut buf = pool.get_audio_buffer_zeroed(960, 1);
        let raw = buf.as_raw_mut();
        for (f_idx, item) in raw.iter_mut().enumerate().take(960) {
            let s = if f_idx % 4 < 2 { 0.1 } else { -0.1 };
            *item = s;
        }
        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Audio(buf));
        let batch = mono_node.process_buffer(batch, 960, &mut pool, &mono_ctx);
        batch.return_to_pool(&mut pool);
    }

    let Some(crate::status::StatusUpdate::Lufs {
        integrated: mono_lufs,
        ..
    }) = mono_node.poll_status()
    else {
        panic!("Expected Lufs status");
    };

    // Test stereo (identical channels)
    let mut stereo_node = LufsMeterNode::new();
    let stereo_ctx = ProcessContext::new(48000.0, 2, 0);

    for _ in 0..50 {
        let mut buf = pool.get_audio_buffer_zeroed(960, 2);
        let raw = buf.as_raw_mut();
        for f_idx in 0..960 {
            let s = if f_idx % 4 < 2 { 0.1 } else { -0.1 };
            raw[f_idx * 2] = s;
            raw[f_idx * 2 + 1] = s;
        }
        let mut batch = DataBatch::new(Vec::default());
        batch.push(DataValue::Audio(buf));
        let batch = stereo_node.process_buffer(batch, 960, &mut pool, &stereo_ctx);
        batch.return_to_pool(&mut pool);
    }

    let Some(crate::status::StatusUpdate::Lufs {
        integrated: stereo_lufs,
        ..
    }) = stereo_node.poll_status()
    else {
        panic!("Expected Lufs status");
    };

    // Stereo dual mono should be exactly 3.01 dB louder than mono:
    // L_stereo = L_mono + 3.01
    let diff = stereo_lufs - mono_lufs;
    assert!(
        (diff - 3.0103).abs() < 0.05,
        "Expected stereo dual-mono to be ~3 dB louder than mono, got mono={mono_lufs:.2}, stereo={stereo_lufs:.2}, diff={diff:.2}"
    );
}

#[test]
fn lufs_short_term_output_reads_dual_mono_minus_20_dbfs_sine() {
    // BS.1770: a 1 kHz sine reads its RMS level per channel (-23.01 dB at -20 dBFS peak), and
    // two identical channels add 3.01 LU, so the dual-mono tone reads -20.0 LUFS.
    const TONE_DBFS: f32 = -20.0;
    const EXPECTED_LUFS: f32 = -20.0;
    const TOLERANCE_LU: f32 = 0.5;
    const SHORT_TERM_WINDOW_S: f32 = 3.0;
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut node = LufsMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let outputs = render_sine(
        &mut node,
        SHORT_TERM_WINDOW_S,
        STEREO,
        dbfs_amplitude(TONE_DBFS),
        &mut pool,
    );
    let short_term = control_samples(&outputs, LufsMeterNode::OUTPUT_SHORT_TERM_LUFS);
    let reading = *short_term.last().expect("non-empty block");
    assert!(
        (reading - EXPECTED_LUFS).abs() < TOLERANCE_LU,
        "short_term_lufs {reading} should be {EXPECTED_LUFS} ± {TOLERANCE_LU}"
    );
    outputs.return_to_pool(&mut pool);
}

#[test]
fn lufs_outputs_hold_floor_until_first_block_then_switch_at_the_hop_frame() {
    // The first 400 ms momentary block completes at frame 4 · 4800 = 19 200, i.e. frame 200
    // (index 199) of the 20th 1000-frame block.
    const FIRST_MOMENTARY_FRAME: usize = 19_200;
    const AMPLITUDE: f32 = 0.5;
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut node = LufsMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let block_index = (FIRST_MOMENTARY_FRAME - 1) / CONTROL_TEST_BLOCK_FRAMES;
    let hop_frame = (FIRST_MOMENTARY_FRAME - 1) % CONTROL_TEST_BLOCK_FRAMES;
    for block in 0..=block_index {
        let samples = sine_block(
            block * CONTROL_TEST_BLOCK_FRAMES,
            CONTROL_TEST_BLOCK_FRAMES,
            MONO,
            AMPLITUDE,
        );
        let outputs = run_block(&mut node, &samples, MONO, &mut pool);
        let momentary = control_samples(&outputs, LufsMeterNode::OUTPUT_MOMENTARY_LUFS);
        let held_until = if block == block_index {
            hop_frame
        } else {
            momentary.len()
        };
        assert!(
            momentary[..held_until]
                .iter()
                .all(|&lufs| lufs == LUFS_METER_FLOOR),
            "block {block}: momentary_lufs must hold the floor before the first gated block"
        );
        if block == block_index {
            let reading = momentary[hop_frame];
            assert!(
                reading > LUFS_METER_FLOOR,
                "the hop frame must carry the new reading"
            );
            assert!(
                momentary[hop_frame..].iter().all(|&lufs| lufs == reading),
                "the reading must be held until the next hop"
            );
        }
        outputs.return_to_pool(&mut pool);
    }
}

#[test]
fn lufs_control_outputs_match_the_status_readings() {
    const SECONDS: f32 = 4.0;
    const AMPLITUDE: f32 = 0.25;
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut node = LufsMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let outputs = render_sine(&mut node, SECONDS, STEREO, AMPLITUDE, &mut pool);
    let last = |port| {
        *control_samples(&outputs, port)
            .last()
            .expect("non-empty block")
    };
    assert_eq!(
        last(LufsMeterNode::OUTPUT_MOMENTARY_LUFS),
        node.momentary_lufs
    );
    assert_eq!(
        last(LufsMeterNode::OUTPUT_SHORT_TERM_LUFS),
        node.short_term_lufs
    );
    assert_eq!(
        last(LufsMeterNode::OUTPUT_INTEGRATED_LUFS),
        node.integrated_lufs
    );
    assert!(node.integrated_lufs > LUFS_METER_FLOOR);
    outputs.return_to_pool(&mut pool);
}

#[test]
fn lufs_meter_keeps_audio_passthrough_as_first_output() {
    let node = LufsMeterNode::new();
    assert_eq!(
        output_names(&node),
        [
            "out",
            "momentary_lufs",
            "short_term_lufs",
            "integrated_lufs"
        ]
    );
    assert_eq!(LufsMeterNode::OUTPUT_OUT, 0);
}

#[test]
fn true_peak_db_output_reads_minus_6_dbtp_for_half_amplitude_sine() {
    const AMPLITUDE: f32 = 0.5;
    const EXPECTED_DBTP: f32 = -6.02;
    const TOLERANCE_DB: f32 = 0.1;
    const SECONDS: f32 = 0.2;
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut node = TruePeakMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let outputs = render_sine(&mut node, SECONDS, STEREO, AMPLITUDE, &mut pool);
    let reading = *control_samples(&outputs, TruePeakMeterNode::OUTPUT_TRUE_PEAK_DB)
        .last()
        .expect("non-empty block");
    assert!(
        (reading - EXPECTED_DBTP).abs() < TOLERANCE_DB,
        "true_peak_db {reading} should be {EXPECTED_DBTP} ± {TOLERANCE_DB}"
    );
    assert_eq!(reading, node.max_true_peak_db());
    outputs.return_to_pool(&mut pool);
}

#[test]
fn true_peak_db_output_holds_the_running_maximum_through_quieter_audio() {
    const LOUD_AMPLITUDE: f32 = 0.8;
    const QUIET_AMPLITUDE: f32 = 0.1;
    const SECONDS: f32 = 0.1;
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut node = TruePeakMeterNode::new();
    let mut pool = AudioBufferPool::new();
    render_sine(&mut node, SECONDS, MONO, LOUD_AMPLITUDE, &mut pool).return_to_pool(&mut pool);
    let loud_peak_db = node.max_true_peak_db();
    let outputs = render_sine(&mut node, SECONDS, MONO, QUIET_AMPLITUDE, &mut pool);
    let held = control_samples(&outputs, TruePeakMeterNode::OUTPUT_TRUE_PEAK_DB);
    assert!(
        held.iter().all(|&db| db == loud_peak_db),
        "quieter audio must not lower the running maximum {loud_peak_db}"
    );
    outputs.return_to_pool(&mut pool);
}

#[test]
fn true_peak_db_output_is_the_floor_for_silence_and_after_reset() {
    const AMPLITUDE: f32 = 0.5;
    const SECONDS: f32 = 0.05;
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut node = TruePeakMeterNode::new();
    let mut pool = AudioBufferPool::new();
    let silent = run_block(
        &mut node,
        &[0.0; CONTROL_TEST_BLOCK_FRAMES],
        MONO,
        &mut pool,
    );
    assert!(
        control_samples(&silent, TruePeakMeterNode::OUTPUT_TRUE_PEAK_DB)
            .iter()
            .all(|&db| db == TRUE_PEAK_METER_FLOOR_DBTP)
    );
    silent.return_to_pool(&mut pool);
    render_sine(&mut node, SECONDS, MONO, AMPLITUDE, &mut pool).return_to_pool(&mut pool);
    assert!(node.max_true_peak_db() > TRUE_PEAK_METER_FLOOR_DBTP);
    node.reset();
    assert_eq!(node.max_true_peak_db(), TRUE_PEAK_METER_FLOOR_DBTP);
}

#[test]
fn true_peak_meter_keeps_audio_passthrough_as_first_output() {
    let node = TruePeakMeterNode::new();
    assert_eq!(output_names(&node), ["out", "true_peak_db"]);
    assert_eq!(TruePeakMeterNode::OUTPUT_OUT, 0);
}
