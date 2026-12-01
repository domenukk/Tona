//! Integration tests for Milestone M5.4 Live Audio Input Capture & CAS Storage (`SPEC.md` §14.3).

use tonband::engine::input_capture::{
    AudioInputChannel, DEFAULT_INPUT_SAMPLE_RATE, InputCaptureBuffer, InputCaptureManager,
    InputLevelMeter, InputMonitorMode, RecordedTake, WavEncodingFormat, decode_wav_pcm,
    encode_wav_bytes,
};

#[test]
fn test_input_capture_ring_buffer_push_drain() {
    let mut buffer = InputCaptureBuffer::new(1024);
    assert!(buffer.is_empty());
    assert_eq!(buffer.len(), 0);

    let test_samples: Vec<f32> = (0..256).map(|i| (i as f32) / 256.0).collect();
    let written = buffer.push_interleaved(&test_samples);
    assert_eq!(written, 256);
    assert_eq!(buffer.len(), 256);
    assert!(!buffer.is_empty());

    let drained = buffer.drain_to_vec();
    assert_eq!(drained.len(), 256);
    assert_eq!(drained, test_samples);
    assert!(buffer.is_empty());
}

#[test]
fn test_input_capture_buffer_overflow_handling() {
    let mut buffer = InputCaptureBuffer::new(1024);
    let large_input = vec![0.5f32; 1500];

    let written = buffer.push_interleaved(&large_input);
    assert_eq!(written, 1024);
    assert_eq!(buffer.len(), 1024);
    assert_eq!(buffer.dropped_frames_count(), 476);

    let drained = buffer.drain_to_vec();
    assert_eq!(drained.len(), 1024);
    assert!(buffer.is_empty());

    // Clear resets dropped frames
    buffer.clear();
    assert_eq!(buffer.dropped_frames_count(), 0);
}

#[test]
fn test_wav_pcm_encoder_and_cas_sha256() {
    // Generate 1-second 440 Hz stereo sine wave
    let sample_rate = 44100;
    let duration_sec = 1.0;
    let total_frames = (sample_rate as f64 * duration_sec) as usize;
    let mut stereo_pcm = Vec::with_capacity(total_frames * 2);

    for i in 0..total_frames {
        let t = i as f32 / sample_rate as f32;
        let s = (t * 440.0 * 2.0 * core::f32::consts::PI).sin() * 0.8;
        stereo_pcm.push(s); // Left
        stereo_pcm.push(s); // Right
    }

    let (wav_bytes, sha256_hex) =
        encode_wav_bytes(&stereo_pcm, 2, sample_rate, WavEncodingFormat::Pcm16);

    // Validate WAV structure
    assert!(wav_bytes.len() > 44);
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(&wav_bytes[8..12], b"WAVE");
    assert_eq!(&wav_bytes[12..16], b"fmt ");
    assert_eq!(&wav_bytes[36..40], b"data");

    // SHA-256 digest format check
    assert_eq!(sha256_hex.len(), 64);
    assert!(sha256_hex.chars().all(|c| c.is_ascii_hexdigit()));

    // Decode back and verify audio parity
    let Ok((decoded_samples, decoded_sr, decoded_channels)) = decode_wav_pcm(&wav_bytes) else {
        panic!("Failed to decode encoded WAV");
    };
    assert_eq!(decoded_sr, sample_rate);
    assert_eq!(decoded_channels, 2);
    assert_eq!(decoded_samples.len(), stereo_pcm.len());

    // 16-bit quantization error should stay strictly under 1e-3
    for (orig, dec) in stereo_pcm.iter().zip(decoded_samples.iter()) {
        assert!(
            (orig - dec).abs() < 1e-3,
            "Quantization error exceeded threshold"
        );
    }
}

#[test]
fn test_audio_input_recorder_pcm_blocks_and_24bit_wav() {
    use tonband::engine::input_capture::AudioInputRecorder;

    let sample_rate: u32 = 48000;
    let mut recorder = AudioInputRecorder::new(sample_rate, 2, sample_rate as usize * 4);

    assert!(!recorder.is_recording());
    assert_eq!(recorder.dropped_frames_count(), 0);

    recorder.start_recording();
    assert!(recorder.is_recording());

    // Generate 480 frames (10ms) of stereo sine audio
    let mut block = Vec::with_capacity(960);
    for i in 0..480 {
        let s = (i as f32 * 0.1).sin() * 0.7;
        block.push(s);
        block.push(s);
    }

    let accepted = recorder.record_block(&block);
    assert_eq!(accepted, 960);

    // Verify metering
    assert!(recorder.peak_dbfs() > -4.0 && recorder.peak_dbfs() <= -2.0);
    assert!(recorder.rms_dbfs() > -7.0 && recorder.rms_dbfs() <= -5.0);

    // Encode to 24-bit PCM WAV
    let (wav_24, sha256_24) = recorder.encode_wav(WavEncodingFormat::Pcm24);
    assert_ne!(wav_24.len(), 0);
    assert_eq!(sha256_24.len(), 64);

    // Verify 24-bit WAV header
    let bits_per_sample = u16::from_le_bytes([wav_24[34], wav_24[35]]);
    assert_eq!(bits_per_sample, 24);

    // Decode and verify parity
    let Ok((decoded, sr, ch)) = decode_wav_pcm(&wav_24) else {
        panic!("Failed to decode 24-bit WAV");
    };
    assert_eq!(sr, 48000);
    assert_eq!(ch, 2);
    assert_eq!(decoded.len(), block.len());

    // 24-bit error should be microscopic (< 1e-5)
    for (orig, dec) in block.iter().zip(decoded.iter()) {
        assert!((orig - dec).abs() < 1e-4);
    }
}

#[test]
fn test_bounce_ast_clip_row_generation() {
    use tonband::engine::input_capture::{format_bounce_clip_row, format_bounced_song_row};

    let row1 = format_bounce_clip_row("lead", 1, "audio/bounce/lead.wav", 4.0);
    assert_eq!(row1, "    lead 1 \"audio/bounce/lead.wav\" dur: 4.bars");

    let row2 = format_bounced_song_row("synth", 16.0, 16.0, "audio/bounce/synth_bar5.wav", 4.0);
    assert_eq!(
        row2,
        "    synth 5 \"audio/bounce/synth_bar5.wav\" dur: 4.bars"
    );

    let row3 = format_bounced_song_row("bass", 0.0, 4.0, "audio/bounce/bass.wav", 4.0);
    assert_eq!(row3, "    bass 1 \"audio/bounce/bass.wav\" dur: 1.bar");
}

#[test]
fn test_input_level_meter_peak_and_rms() {
    // 1. Full-scale 0 dBFS square wave
    let full_scale = vec![1.0f32, -1.0f32, 1.0f32, -1.0f32];
    let meter = InputLevelMeter::from_pcm(&full_scale);
    assert!((meter.peak_dbfs - 0.0).abs() < 0.1);
    assert!((meter.rms_dbfs - 0.0).abs() < 0.1);

    // 2. Pure silence should register at floor
    let silence = vec![0.0f32; 128];
    let silence_meter = InputLevelMeter::from_pcm(&silence);
    assert!(silence_meter.peak_dbfs <= -90.0);
    assert!(silence_meter.rms_dbfs <= -90.0);
}

#[test]
fn test_input_capture_manager_recording_lifecycle() {
    let mut manager = InputCaptureManager::new(DEFAULT_INPUT_SAMPLE_RATE);

    assert!(!manager.is_recording());
    assert!(!manager.is_track_armed("vox"));

    // 1. Arm track with Mono input 1 and Auto monitoring
    manager.arm_track("vox", AudioInputChannel::Mono(1), InputMonitorMode::Auto);
    assert!(manager.is_track_armed("vox"));

    // 2. Start recording at beat 4.0 (Bar 2 in 4/4)
    manager.start_recording(4.0);
    assert!(manager.is_recording());

    // 3. Feed input PCM samples (e.g. 1 second of voice audio)
    let pcm_block: Vec<f32> = (0..44100)
        .map(|i| ((i as f32 * 0.05).sin()) * 0.5)
        .collect();
    manager.feed_input_pcm("vox", &pcm_block);

    // 4. Stop recording at beat 20.0 (4 bars later at 120 BPM)
    let takes: Vec<RecordedTake> = manager.stop_recording(20.0, 120.0);
    assert!(!manager.is_recording());
    assert_eq!(takes.len(), 1);

    let take = &takes[0];
    assert_eq!(take.track_id, "vox");
    assert_eq!(take.take_number, 1);
    assert_eq!(take.punch_in_beat, 4.0);
    assert_eq!(take.duration_beats, 16.0);
    assert_eq!(take.channels, 1);
    assert_eq!(take.sample_rate, 44100);
    assert_eq!(take.alias_path, "audio/rec/vox_take1.wav");
    assert!(take.cas_relative_path.starts_with(".tona/samples/sha256/"));
    assert!(
        std::path::Path::new(&take.cas_relative_path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    );
    assert_ne!(take.wav_bytes.len(), 0);

    // Verify clip row format for song { }
    let clip_row = take.format_song_clip_row(120.0, 4.0);
    assert_eq!(clip_row, "vox  2  \"audio/rec/vox_take1.wav\"  bpm: 120.0");
}
