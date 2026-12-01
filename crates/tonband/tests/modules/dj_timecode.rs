use core::f32::consts::PI;

use tonband::modules::dj_timecode::DjTimecodeNode;

use crate::harness::TestHarness;

const FRAMES: usize = 1024;

#[test]
fn test_dj_timecode_stable_playback() {
    let mut harness = TestHarness::new()
        .with_channels(2)
        .with_sample_rate(44_100.0);
    let mut node = DjTimecodeNode {
        carrier_freq: 1000.0,
        ..Default::default()
    };

    // Generate a 1kHz sine/cosine tone (simulating 1.0x speed)
    let expected_delta = 2.0 * PI * 1000.0 / 44_100.0;

    let mut signal = vec![0.0; FRAMES * 2];
    let mut phase = 0.0f32;
    for i in 0..FRAMES {
        signal[i * 2] = phase.sin(); // Left
        signal[i * 2 + 1] = phase.cos(); // Right
        phase += expected_delta;
    }

    let in_audio = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);

    let speed_out = TestHarness::get_audio_data(&outputs[0]);

    // Skip the first sample due to last_phase diff being uninitialized/zero
    for (i, &speed) in speed_out.iter().enumerate().skip(1).take(FRAMES - 1) {
        assert!(
            (speed - 1.0).abs() < 0.05,
            "Expected speed ~1.0, got {speed} at frame {i}"
        );
    }
}

#[test]
fn test_dj_timecode_scratching() {
    let mut harness = TestHarness::new()
        .with_channels(2)
        .with_sample_rate(44_100.0);
    let mut node = DjTimecodeNode {
        carrier_freq: 1000.0,
        ..Default::default()
    };

    let expected_delta = 2.0 * PI * 1000.0 / 44_100.0;

    // Simulate -1.5x speed
    let mut signal = vec![0.0; FRAMES * 2];
    let mut phase = 0.0f32;
    let actual_speed = -1.5;
    for i in 0..FRAMES {
        signal[i * 2] = phase.sin();
        signal[i * 2 + 1] = phase.cos();
        phase += expected_delta * actual_speed;
    }

    let in_audio = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);

    let speed_out = TestHarness::get_audio_data(&outputs[0]);

    for (i, &speed) in speed_out.iter().enumerate().skip(1).take(FRAMES - 1) {
        assert!(
            (speed - actual_speed).abs() < 0.05,
            "Expected speed {actual_speed}, got {speed} at frame {i}"
        );
    }
}
