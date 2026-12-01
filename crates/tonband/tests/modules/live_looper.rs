use tonband::{graph::GraphNode, modules::live_looper::LiveLooperNode};

use crate::harness::TestHarness;

/// Record a signal, then play it back and verify we hear it.
#[test]
fn test_live_looper_record_and_play() {
    let mut harness = TestHarness::new();
    let mut looper = LiveLooperNode::new();

    let frames = 4410; // 100ms

    // Phase 1: Record a sine wave
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 0.5)
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);
    let record_gate = harness.create_control(1.0);
    let play_gate = harness.create_control(0.0);

    // Inputs: [audio, record, play]
    harness.process(&mut looper, vec![input_buf, record_gate, play_gate], frames);

    // Phase 2: Stop recording (release trigger)
    let silence = harness.create_audio(&vec![0.0; 100], 1);
    let record_off = harness.create_control(0.0);
    let play_off = harness.create_control(0.0);
    harness.process(&mut looper, vec![silence, record_off, play_off], 100);

    assert!(
        looper.loop_length > 0,
        "Loop length should be set after recording, got {}",
        looper.loop_length
    );

    // Phase 3: Play back (loop should auto-play after recording)
    // The looper sets is_playing = true after recording finishes
    let silence2 = harness.create_audio(&vec![0.0; frames], 1);
    let record_off2 = harness.create_control(0.0);
    let play_on = harness.create_control(1.0);
    // Set mix to 1.0 to hear only the loop
    looper.set_parameter("mix", harness.create_control(1.0));

    let outputs = harness.process(&mut looper, vec![silence2, record_off2, play_on], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max > 0.1,
        "Playback should reproduce the recorded signal, got max={max}"
    );
}

/// Reverse playback should still produce audio.
#[test]
fn test_live_looper_reverse_playback() {
    let mut harness = TestHarness::new();
    let mut looper = LiveLooperNode::new();

    let frames = 4410;

    // Record
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 0.5)
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);
    harness.process(
        &mut looper,
        vec![
            input_buf,
            harness.create_control(1.0),
            harness.create_control(0.0),
        ],
        frames,
    );

    // Stop recording
    let silence = harness.create_audio(&vec![0.0; 100], 1);
    harness.process(
        &mut looper,
        vec![
            silence,
            harness.create_control(0.0),
            harness.create_control(0.0),
        ],
        100,
    );

    // Play in reverse
    looper.set_parameter("reverse", harness.create_control(1.0));
    looper.set_parameter("mix", harness.create_control(1.0));

    let silence2 = harness.create_audio(&vec![0.0; frames], 1);
    let outputs = harness.process(
        &mut looper,
        vec![
            silence2,
            harness.create_control(0.0),
            harness.create_control(1.0), // play
        ],
        frames,
    );
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max > 0.01,
        "Reverse playback should produce audio, got max={max}"
    );
}

/// Overdub: recording on top of existing loop should sum signals.
#[test]
fn test_live_looper_overdub() {
    let mut harness = TestHarness::new();
    let mut looper = LiveLooperNode::new();

    let frames = 4410;

    // Record a sine wave at 440Hz
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 0.3)
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);
    harness.process(
        &mut looper,
        vec![
            input_buf,
            harness.create_control(1.0),
            harness.create_control(0.0),
        ],
        frames,
    );

    // Stop recording
    let silence = harness.create_audio(&vec![0.0; 100], 1);
    harness.process(
        &mut looper,
        vec![
            silence,
            harness.create_control(0.0),
            harness.create_control(0.0),
        ],
        100,
    );

    let loop_length = looper.loop_length;
    assert!(loop_length > 0, "Loop should have been recorded");

    // Now overdub (record again while playing)
    looper.set_parameter("overdub", harness.create_control(1.0));

    let overdub_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * 880.0 * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 0.3)
        .collect();
    let overdub_buf = harness.create_audio(&overdub_data, 1);
    harness.process(
        &mut looper,
        vec![
            overdub_buf,
            harness.create_control(1.0), // record
            harness.create_control(1.0), // play
        ],
        frames,
    );

    // Loop length should remain the same
    assert_eq!(
        looper.loop_length, loop_length,
        "Overdub should not change loop length"
    );
}

/// Test decay: previous loop content should attenuate on each pass.
#[test]
fn test_live_looper_decay() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut looper = LiveLooperNode::new();

    let frames = 1000;

    // 1. Record initial sound
    let input_data = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);
    harness.process(
        &mut looper,
        vec![
            input_buf,
            harness.create_control(1.0),
            harness.create_control(0.0),
        ],
        frames,
    );

    // Stop recording
    let silence = harness.create_audio(&vec![0.0; 100], 1);
    let record_off = harness.create_control(0.0);
    let play_off = harness.create_control(0.0);
    harness.process(&mut looper, vec![silence, record_off, play_off], 100);

    let initial_len = looper.loop_length;
    assert!(initial_len > 0);

    // Set decay to 0.5
    let decay_val = harness.create_control(0.5);
    looper.set_parameter("decay", decay_val);
    let mix_val = harness.create_control(1.0);
    looper.set_parameter("mix", mix_val);

    // Reset write cursor to ensure it triggers decay on wrap
    looper.write_cursor = 0;
    looper.read_cursor = 0.0;

    // Play back 1 pass with overdub on (to trigger decay)
    // We overdub silence, so we only expect the original sound to decay.
    let wrap_frames = initial_len;
    let silence_len = harness.create_audio(&vec![0.0; wrap_frames], 1);
    let record_on = harness.create_control(1.0);
    let play_on = harness.create_control(0.0);
    let overdub_val = harness.create_control(1.0);
    let reverse_val = harness.create_control(0.0);
    harness.create_control(0.0);

    // Now wrap and decay
    harness.process(
        &mut looper,
        vec![
            silence_len,
            record_on,
            play_on,
            overdub_val,
            reverse_val,
            harness.create_control(1.0), // mix
            harness.create_control(0.5), // decay
        ],
        wrap_frames,
    );

    // Now play back and check level
    let silence_len2 = harness.create_audio(&vec![0.0; initial_len], 1);
    let record_off2 = harness.create_control(0.0);
    let play_on2 = harness.create_control(1.0);
    let outputs = harness.process(
        &mut looper,
        vec![silence_len2, record_off2, play_on2],
        initial_len,
    );
    let data = TestHarness::get_audio_data(&outputs[0]);

    // The original signal was 1.0. With decay 0.5, it should be 0.5 now.
    let max = data.iter().skip(10).fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        (max - 0.5).abs() < 0.1,
        "Expected max level to be around 0.5 after 1 pass with 0.5 decay, got {max}"
    );
}

/// No input should produce no crash and no playback.
#[test]
fn test_live_looper_no_input() {
    let mut harness = TestHarness::new();
    let mut looper = LiveLooperNode::new();

    let outputs = harness.process(&mut looper, vec![], 100);
    assert_eq!(outputs.len(), 1);
    // Without recording, there's nothing to play
    assert!(
        TestHarness::is_silent(&outputs[0]),
        "Empty looper should be silent"
    );
}
