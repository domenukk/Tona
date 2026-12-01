use tonband::{graph::DataValue, modules::frozen_track::FrozenTrackNode};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_frozen_track_playback() {
    let mut harness = TestHarness::new().with_channels(2);
    harness.transport.playing = true;
    let mut node = FrozenTrackNode::default();

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let audio_buf = harness.create_audio(&signal, 2);

    // Load the frozen audio which sets up the DiskStreamerBackend
    if let DataValue::Audio(buf) = audio_buf {
        node.load_frozen_audio(&buf);
    }

    let outputs = harness.process(&mut node, vec![], FRAMES);

    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Without loaded audio, frozen track should produce silence.
#[test]
fn test_frozen_track_no_audio_silence() {
    let mut harness = TestHarness::new().with_channels(2);
    harness.transport.playing = true;
    let mut node = FrozenTrackNode::default();

    let outputs = harness.process(&mut node, vec![], FRAMES);
    assert!(TestHarness::is_silent(&outputs[0]));
}

/// When transport is stopped, output should be silent even with loaded audio.
#[test]
fn test_frozen_track_stopped_transport_silence() {
    let mut harness = TestHarness::new().with_channels(2);
    harness.transport.playing = false;
    let mut node = FrozenTrackNode::default();

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let audio_buf = harness.create_audio(&signal, 2);
    if let DataValue::Audio(buf) = audio_buf {
        node.load_frozen_audio(&buf);
    }

    let outputs = harness.process(&mut node, vec![], FRAMES);
    assert!(TestHarness::is_silent(&outputs[0]));
}

/// Output should be finite and bounded during playback.
#[test]
fn test_frozen_track_output_finite() {
    let mut harness = TestHarness::new().with_channels(2);
    harness.transport.playing = true;
    let mut node = FrozenTrackNode::default();

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let audio_buf = harness.create_audio(&signal, 2);
    if let DataValue::Audio(buf) = audio_buf {
        node.load_frozen_audio(&buf);
    }

    let outputs = harness.process(&mut node, vec![], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Frozen track output must be finite at {i}, got {s}"
        );
        assert!(
            s.abs() < 10.0,
            "Frozen track output must be bounded at {i}, got {s}"
        );
    }
}

/// Multi-block playback stability.
#[test]
fn test_frozen_track_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    harness.transport.playing = true;
    let mut node = FrozenTrackNode::default();

    // Load a larger buffer for multi-block processing
    let long_signal: Vec<f32> = (0..2048 * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let audio_buf = harness.create_audio(&long_signal, 2);
    if let DataValue::Audio(buf) = audio_buf {
        node.load_frozen_audio(&buf);
    }

    for block in 0..10 {
        let outputs = harness.process(&mut node, vec![], FRAMES);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: frozen track output must be finite, got {s}"
            );
        }
    }
}

/// Playback should produce data matching what was loaded.
#[test]
fn test_frozen_track_playback_produces_loaded_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    harness.transport.playing = true;
    let mut node = FrozenTrackNode::default();

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let audio_buf = harness.create_audio(&signal, 2);
    if let DataValue::Audio(buf) = audio_buf {
        node.load_frozen_audio(&buf);
    }

    let outputs = harness.process(&mut node, vec![], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // The output should have energy matching the loaded signal
    let rms: f32 = (data.iter().map(|s| s * s).sum::<f32>() / data.len() as f32).sqrt();
    assert!(
        rms > 0.01,
        "Frozen track playback should produce meaningful signal, rms={rms}"
    );
}

/// Empty default node should not crash.
#[test]
fn test_frozen_track_default_no_crash() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = FrozenTrackNode::default();

    let outputs = harness.process(&mut node, vec![], FRAMES);
    assert_eq!(outputs.len(), 1);
}

/// NaN audio data should not crash when loaded.
#[test]
fn test_frozen_track_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    harness.transport.playing = true;
    let mut node = FrozenTrackNode::default();

    let nan_data = vec![f32::NAN; FRAMES * 2];
    let audio_buf = harness.create_audio(&nan_data, 2);
    if let DataValue::Audio(buf) = audio_buf {
        node.load_frozen_audio(&buf);
    }

    let outputs = harness.process(&mut node, vec![], FRAMES);
    assert_eq!(outputs.len(), 1);
}
