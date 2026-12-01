#![cfg(feature = "std")]
extern crate alloc;

use tonband::io::{
    AudioFileReader, BitDepth, Cursor, DitherType, FlacWriter, OggWriter, WavReader, WavWriter,
};

#[test]
fn test_wav_writer_pcm16() {
    let buffer = Cursor::new(alloc::vec::Vec::new());
    let mut writer = WavWriter::new(buffer, 44_100, 1, DitherType::None, BitDepth::Pcm16).unwrap();
    writer.write_samples(&[0.0, 1.0, -1.0]).unwrap();
    writer.finalize().unwrap();

    let vec = writer.into_inner().into_inner();
    assert_eq!(&vec[0..4], b"RIFF");
    assert_eq!(&vec[8..12], b"WAVE");
    assert_eq!(&vec[12..16], b"fmt ");
    assert_eq!(&vec[34..36], &16u16.to_le_bytes()); // bits per sample
    assert_eq!(&vec[36..40], b"data");

    // Samples: 0.0 -> 0, 1.0 -> 32_767, -1.0 -> -32_767 (symmetric scaling)
    assert_eq!(&vec[44..46], &0i16.to_le_bytes());
    assert_eq!(&vec[46..48], &32767i16.to_le_bytes());
    assert_eq!(&vec[48..50], &[1, 128]); // -32_767 in LE
}

#[test]
fn test_wav_reader_pcm16() {
    let buffer = Cursor::new(alloc::vec::Vec::new());
    let mut writer = WavWriter::new(buffer, 44_100, 1, DitherType::None, BitDepth::Pcm16).unwrap();
    writer.write_samples(&[0.0, 0.5, -0.5]).unwrap();
    writer.finalize().unwrap();

    let vec = writer.into_inner().into_inner();
    let reader = WavReader::from_bytes(&vec).unwrap();
    assert_eq!(reader.sample_rate, 44_100);
    assert_eq!(reader.channels, 1);

    let samples = reader.read_samples();
    assert_eq!(samples.len(), 3);
    assert!((samples[0] - 0.0).abs() < 1e-4);
    assert!((samples[1] - 0.5).abs() < 1e-4);
    assert!((samples[2] - (-0.5)).abs() < 1e-4);
}

#[test]
#[cfg(feature = "symphonia")]
fn test_flac_writer_reader() {
    use tonband::io::AudioFileReader;

    // Must be exact multiple of flacenc block size (4096) to avoid symphonia probe failure
    const NUM_FRAMES: usize = 8192;

    let buffer = Cursor::new(alloc::vec::Vec::new());
    let mut writer = FlacWriter::new(buffer, 44_100, 2, DitherType::None).unwrap();

    let mut input_samples = alloc::vec::Vec::new();
    for i in 0..NUM_FRAMES {
        input_samples.push(i as f32 / NUM_FRAMES as f32); // Left
        input_samples.push(-(i as f32 / NUM_FRAMES as f32)); // Right
    }

    writer.write_samples(&input_samples).unwrap();
    writer.finalize().unwrap();

    let vec = writer.into_inner().unwrap().into_inner();
    assert_eq!(&vec[0..4], b"fLaC");

    // Write to a temp file for AudioFileReader to decode
    let path = alloc::format!(
        "{}/test_flac_roundtrip_{}.flac",
        std::env::temp_dir().display(),
        std::process::id()
    );
    std::fs::write(&path, &vec).unwrap();

    let reader =
        AudioFileReader::open(&path).expect("Failed to open FLAC file with AudioFileReader");
    assert_eq!(reader.sample_rate, 44_100);
    assert_eq!(reader.channels, 2);

    let output_samples = reader.data;
    assert_eq!(output_samples.len(), NUM_FRAMES * 2);

    for i in 0..NUM_FRAMES * 2 {
        assert!(
            (output_samples[i] - input_samples[i]).abs() < 1.0 / 32_767.0 + 1e-4,
            "Sample {i} mismatch: expected {}, got {}",
            input_samples[i],
            output_samples[i]
        );
    }

    // Clean up
    std::fs::remove_file(&path).unwrap();
}

#[test]
#[cfg(all(feature = "ogg", feature = "symphonia"))]
fn test_ogg_writer_reader() {
    let buffer = Cursor::new(alloc::vec::Vec::new());
    let mut writer = OggWriter::new(buffer, 44_100, 2, DitherType::None).unwrap();

    let mut input_samples = alloc::vec::Vec::new();
    for i in 0..1152 {
        input_samples.push(i as f32 / 1152.0); // Left
        input_samples.push(-(i as f32 / 1152.0)); // Right
    }

    writer.write_samples(&input_samples).unwrap();
    writer.finalize().unwrap();

    let vec = writer.into_inner().into_inner();

    // Write to file to test AudioFileReader
    let path = alloc::format!(
        "{}/test_ogg_writer_{}.ogg",
        std::env::temp_dir().display(),
        std::process::id()
    );
    std::fs::write(&path, &vec).unwrap();

    let reader = AudioFileReader::open(&path).unwrap();
    assert_eq!(reader.sample_rate, 44_100);
    assert_eq!(reader.channels, 2);

    let output_samples = reader.data;
    assert_eq!(output_samples.len(), 1152 * 2);

    for i in 0..1152 * 2 {
        assert!((output_samples[i] - input_samples[i]).abs() < 1.0 / 32_767.0 + 1e-4);
    }

    // Clean up
    std::fs::remove_file(&path).unwrap();
}

#[test]
#[cfg(feature = "symphonia")]
fn test_audio_file_reader_wav() {
    let buffer = Cursor::new(alloc::vec::Vec::new());
    let mut writer = WavWriter::new(buffer, 44_100, 1, DitherType::None, BitDepth::Pcm16).unwrap();
    writer.write_samples(&[0.0, 0.5, -0.5]).unwrap();
    writer.finalize().unwrap();

    let vec = writer.into_inner().into_inner();

    let path = alloc::format!("./test_audio_file_reader_{}.wav", std::process::id());
    std::fs::write(&path, &vec).unwrap();

    let reader = AudioFileReader::open(&path).unwrap();
    assert_eq!(reader.sample_rate, 44_100);
    assert_eq!(reader.channels, 1);

    let samples = reader.read_samples();
    assert_eq!(samples.len(), 3);
    assert!((samples[0] - 0.0).abs() < 1e-4);
    assert!((samples[1] - 0.5).abs() < 1e-4);
    assert!((samples[2] - (-0.5)).abs() < 1e-4);

    std::fs::remove_file(&path).unwrap();
}

#[test]
#[cfg(feature = "symphonia")]
fn test_wav_reader_fallback_mp3() {
    let path = "../../assets/audio/rock_sub_beat_120bpm.mp3";
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(_e) => {
            match std::fs::read("assets/audio/rock_sub_beat_120bpm.mp3") {
                Ok(b) => b,
                Err(_e) => return, // Skip test if file not found
            }
        }
    };

    let reader = WavReader::from_bytes(&bytes).unwrap();
    assert!(reader.sample_rate > 0);
    assert!(reader.channels > 0);

    let samples = reader.read_samples();
    assert_ne!(samples.len(), 0);
}

#[test]
fn test_wav_reader_pcm24() {
    let vec = vec![
        82, 73, 70, 70, 45, 0, 0, 0, 87, 65, 86, 69, 102, 109, 116, 32, 16, 0, 0, 0, 1, 0, 1, 0,
        68, 172, 0, 0, 204, 4, 2, 0, 3, 0, 24, 0, 100, 97, 116, 97, 9, 0, 0, 0, 0, 0, 0, 255, 255,
        127, 1, 0, 128,
    ];
    let reader = WavReader::from_bytes(&vec).unwrap();
    let samples = reader.read_samples();
    assert_eq!(samples.len(), 3);
    assert!((samples[0] - 0.0).abs() < 1e-6);
    assert!((samples[1] - 1.0).abs() < 1e-6);
    assert!((samples[2] - (-1.0)).abs() < 1e-6);
}

#[test]
fn test_wav_reader_float32() {
    let vec = vec![
        82, 73, 70, 70, 48, 0, 0, 0, 87, 65, 86, 69, 102, 109, 116, 32, 16, 0, 0, 0, 3, 0, 1, 0,
        68, 172, 0, 0, 16, 177, 2, 0, 4, 0, 32, 0, 100, 97, 116, 97, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        128, 63, 0, 0, 128, 191,
    ];
    let reader = WavReader::from_bytes(&vec).unwrap();
    let samples = reader.read_samples();
    assert_eq!(samples.len(), 3);
    let assert_close = |a: f32, b: f32| {
        assert!((a - b).abs() < f32::EPSILON, "Expected {b}, got {a}");
    };
    assert_close(samples[0], 0.0);
    assert_close(samples[1], 1.0);
    assert_close(samples[2], -1.0);
}

#[test]
fn test_wav_writer_tpdf_dither() {
    let buffer = Cursor::new(alloc::vec::Vec::new());
    let mut writer = WavWriter::new(buffer, 44_100, 1, DitherType::Tpdf, BitDepth::Pcm16).unwrap();
    let input = vec![0.0; 1000];
    writer.write_samples(&input).unwrap();
    writer.finalize().unwrap();

    let vec = writer.into_inner().into_inner();
    let reader = WavReader::from_bytes(&vec).unwrap();
    let samples = reader.read_samples();

    assert_eq!(samples.len(), 1000);

    let all_zero = samples.iter().all(|&s| s == 0.0);
    assert!(!all_zero, "Dithering should have added noise");

    for &s in &samples {
        assert!(s.abs() < 1e-4, "Dither sample too large: {s}");
    }
}

#[test]
fn test_wav_reader_validation() {
    let create_valid_wav = || {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer =
            WavWriter::new(buffer, 44_100, 1, DitherType::None, BitDepth::Pcm16).unwrap();
        writer.write_samples(&[0.0]).unwrap();
        writer.finalize().unwrap();
        writer.into_inner().into_inner()
    };

    assert!(WavReader::from_bytes(&[0; 11]).is_err());

    let mut buf = create_valid_wav();
    buf[0] = b'X';
    assert!(WavReader::from_bytes(&buf).is_err());

    let mut buf = create_valid_wav();
    buf[8] = b'X';
    assert!(WavReader::from_bytes(&buf).is_err());

    let mut buf = create_valid_wav();
    buf[22] = 0;
    buf[23] = 0;
    assert!(WavReader::from_bytes(&buf).is_err());

    let mut buf = create_valid_wav();
    buf[24] = 0;
    buf[25] = 0;
    buf[26] = 0;
    buf[27] = 0;
    assert!(WavReader::from_bytes(&buf).is_err());

    let mut buf = create_valid_wav();
    buf[32] = 0;
    buf[33] = 0;
    assert!(WavReader::from_bytes(&buf).is_err());

    let mut buf = create_valid_wav();
    buf[28] = 0;
    buf[29] = 0;
    buf[30] = 0;
    buf[31] = 0;
    assert!(WavReader::from_bytes(&buf).is_err());

    let mut buf = create_valid_wav();
    if let Some(pos) = buf.windows(4).position(|w| w == b"data") {
        let size_pos = pos + 4;
        buf[size_pos] = 0xFF;
        buf[size_pos + 1] = 0xFF;
        buf[size_pos + 2] = 0xFF;
        buf[size_pos + 3] = 0xFF;
        assert!(WavReader::from_bytes(&buf).is_err());
    } else {
        panic!("data chunk not found");
    }
}
