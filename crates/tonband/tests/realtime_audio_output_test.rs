//! Integration test suite for native real-time audio output (`cpal`).
//!
//! Verifies:
//! a) Device enumeration produces valid list or graceful headless fallback.
//! b) Starting real-time audio stream renders audio from `AudioThreadState` DSP graph and advances hardware sample counter.
//! c) Transport commands (Play, Stop, `SeekBeat`, `SetLoop`) update transport clock accurately.
//! d) Telemetry reports sample-accurate playhead position and CPU load.
//! e) Driver reconfiguration and lock-free SPSC input capture operate without dropping transport state.

#![cfg(feature = "realtime-cpal")]

use std::time::Duration;

use tonband::{
    AudioCommand, AudioDeviceInfo, RealtimeAudioCommand, RealtimeAudioConfig, RealtimeAudioDriver,
    realtime::list_audio_devices,
};

#[test]
fn test_device_enumeration_or_headless_fallback() {
    let devices: Vec<AudioDeviceInfo> = list_audio_devices();
    assert!(
        !devices.is_empty(),
        "Device enumeration must return at least one valid audio device or graceful headless fallback"
    );
    let dev = &devices[0];
    assert!(!dev.name.is_empty(), "Audio device name must not be empty");
    assert!(
        !dev.supported_sample_rates.is_empty(),
        "Device must declare supported sample rates"
    );
}

#[test]
fn test_realtime_stream_renders_and_advances_sample_counter() {
    let config = RealtimeAudioConfig {
        sample_rate: 44100,
        buffer_size: 256,
        device_name: None,
        ..RealtimeAudioConfig::default()
    };
    let driver = RealtimeAudioDriver::new(config)
        .expect("RealtimeAudioDriver must initialize or fall back to headless");

    let synth_id = driver.default_synth_node_id();
    driver
        .send_graph_command(AudioCommand::UpdateParam(synth_id, "freq".into(), 528.0))
        .expect("Graph command must enqueue");

    let initial_samples = driver.hw_sample_counter();
    driver
        .send_command(RealtimeAudioCommand::Play)
        .expect("Play command must succeed");

    // Allow the real-time or pump thread to process audio frames
    std::thread::sleep(Duration::from_millis(60));

    let advanced_samples = driver.hw_sample_counter();
    assert!(
        advanced_samples > initial_samples,
        "Hardware sample counter must advance when stream is running: initial={initial_samples}, advanced={advanced_samples}"
    );

    // Audio output must be non-silent when playing
    let peak_db = driver.peak_db();
    let rms_db = driver.rms_db();
    assert!(
        peak_db > -90.0,
        "Audio stream must render non-silent audio when playing, got peak_db={peak_db}"
    );
    assert!(
        rms_db > -90.0,
        "Audio stream RMS must be active when playing, got rms_db={rms_db}"
    );
    assert!(
        (0.0..=1.0).contains(&driver.cpu_load()),
        "Measured CPU load ratio must be within [0.0, 1.0], got {}",
        driver.cpu_load()
    );
}

#[test]
fn test_transport_commands_update_clock() {
    let config = RealtimeAudioConfig {
        sample_rate: 44100,
        buffer_size: 256,
        device_name: None,
        ..RealtimeAudioConfig::default()
    };
    let driver = RealtimeAudioDriver::new(config).expect("RealtimeAudioDriver must initialize");

    driver.set_bpm(120.0).expect("Set BPM must succeed");
    assert!((driver.bpm() - 120.0).abs() < 1e-6);

    // Seek to beat 4.0: at 120 BPM, 4 beats = 2.0 seconds = 88,200 samples @ 44.1 kHz
    driver.seek_beat(4.0).expect("Seek beat must succeed");
    // Allow pump / callback to process command
    std::thread::sleep(Duration::from_millis(30));

    let playhead_after_seek = driver.playhead_sample();
    let expected_seek_sample: u64 = 88200;
    assert!(
        playhead_after_seek.abs_diff(expected_seek_sample) <= 256,
        "Playhead sample must reflect seek: expected ~{expected_seek_sample}, got {playhead_after_seek}"
    );

    // Enable loop from beat 4.0 to 8.0
    driver
        .set_loop(4.0, 8.0, true)
        .expect("Set loop must succeed");

    // Play for 30ms then stop
    driver.play().expect("Play must succeed");
    std::thread::sleep(Duration::from_millis(30));
    assert!(driver.is_playing(), "Driver must report is_playing=true");

    driver.stop().expect("Stop must succeed");
    std::thread::sleep(Duration::from_millis(30));
    assert!(
        !driver.is_playing(),
        "Driver must report is_playing=false after stop"
    );
    assert_eq!(
        driver.playhead_sample(),
        0,
        "Stop must reset playhead sample to 0"
    );
}

#[test]
fn test_telemetry_reports_sample_accurate_playhead() {
    let config = RealtimeAudioConfig {
        sample_rate: 48000,
        buffer_size: 256,
        device_name: None,
        ..RealtimeAudioConfig::default()
    };
    let driver = RealtimeAudioDriver::new_headless(config);

    driver.set_bpm(60.0).expect("Set BPM must succeed");
    // At 60 BPM, 1 beat = 1.0 second = 48,000 samples @ 48 kHz
    driver.seek_beat(2.5).expect("Seek beat must succeed");
    std::thread::sleep(Duration::from_millis(20));

    let snapshot = driver.telemetry_snapshot();
    let expected_sample = (2.5 * 48000.0) as u64; // 120,000
    assert!(
        snapshot.playhead_sample.abs_diff(expected_sample) <= 256,
        "Snapshot playhead sample must be accurate: expected ~{expected_sample}, got {}",
        snapshot.playhead_sample
    );

    let current_beat = driver.current_beat();
    assert!(
        (current_beat - 2.5).abs() < 0.05,
        "Derived current_beat must be sample-accurate: expected ~2.5, got {current_beat}"
    );
}

#[test]
fn test_reconfigure_and_lock_free_input_capture() {
    let config = RealtimeAudioConfig {
        sample_rate: 44100,
        buffer_size: 256,
        device_name: None,
        ..RealtimeAudioConfig::default()
    };
    let mut driver = RealtimeAudioDriver::new_headless(config);
    driver.set_bpm(128.0).expect("Set BPM must succeed");
    driver.play().expect("Play must succeed");
    driver.start_input_recording(0.0);

    std::thread::sleep(Duration::from_millis(40));

    let drained = driver.drain_input_capture();
    assert!(
        drained > 0,
        "Lock-free SPSC input capture must drain recorded samples on worker thread"
    );
    let takes = driver.stop_input_recording(1.0, 128.0);
    assert_eq!(takes.len(), 1, "Must finalize 1 recorded take");
    assert_eq!(takes[0].sample_rate, 44100);
    assert_eq!(driver.input_overruns(), 0);

    driver
        .reconfigure(RealtimeAudioConfig {
            sample_rate: 48000,
            buffer_size: 512,
            device_name: None,
            ..RealtimeAudioConfig::default()
        })
        .expect("Reconfigure must succeed");
    assert_eq!(driver.sample_rate(), 48000);
    assert_eq!(driver.buffer_size(), 512);
    assert!((driver.bpm() - 128.0).abs() < 1e-6);
}
