#![cfg(feature = "std")]
use std::io::Write;

use tempfile::NamedTempFile;
use tonband::io::{
    AudioFileReader, DitherType, FlacWriter, OggWriter, utils::Cursor as EngineCursor,
};

#[test]
fn test_flac_export() {
    let buffer = EngineCursor::new(Vec::new());
    let mut writer = FlacWriter::new(buffer, 44_100, 2, DitherType::None).unwrap();
    let samples: Vec<f32> = (0..1152 * 2)
        .map(|i| (i as f32 / 2304.0) * 2.0 - 1.0)
        .collect();
    writer.write_samples(&samples).unwrap();
    writer.finalize().unwrap();
    let vec = writer
        .into_inner()
        .expect("failed to unwrap cursor")
        .into_inner();

    assert!(
        vec.len() > 50,
        "FLAC output should contain at least header + data, got {} bytes",
        vec.len()
    );
    assert_eq!(&vec[0..4], b"fLaC");
}

#[test]
fn test_ogg_export() {
    let buffer = EngineCursor::new(Vec::new());
    let mut writer = OggWriter::new(buffer, 44_100, 2, DitherType::None).unwrap();
    let samples = vec![0.0; 1152 * 2];
    writer.write_samples(&samples).unwrap();
    writer.finalize().unwrap();
    let vec = writer.into_inner().into_inner();

    assert!(vec.len() > 50);
    assert_eq!(&vec[0..4], b"OggS");
}

#[test]
fn test_apple_loops_slice_parsing() {
    let mut temp_file = NamedTempFile::new().unwrap();
    // Write a dummy WAV with a 'smpl' chunk
    let mut wav_data = Vec::new();
    wav_data.extend_from_slice(b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x44\xAC\x00\x00\x88\x58\x01\x00\x02\x00\x10\x00data\x00\x00\x00\x00");

    // Add smpl chunk
    wav_data.extend_from_slice(b"smpl");
    let smpl_size: u32 = 36 + 24 * 2; // 2 loops
    wav_data.extend_from_slice(&smpl_size.to_le_bytes());
    wav_data.extend_from_slice(&[0u8; 28]); // header
    wav_data.extend_from_slice(&2u32.to_le_bytes()); // num loops
    wav_data.extend_from_slice(&0u32.to_le_bytes()); // sampler data

    // Loop 1
    wav_data.extend_from_slice(&[0u8; 8]); // dwIdentifier, dwType
    wav_data.extend_from_slice(&100u32.to_le_bytes()); // dwStart
    wav_data.extend_from_slice(&200u32.to_le_bytes()); // dwEnd
    wav_data.extend_from_slice(&[0u8; 8]); // dwFraction, dwPlayCount

    // Loop 2
    wav_data.extend_from_slice(&[0u8; 8]); // dwIdentifier, dwType
    wav_data.extend_from_slice(&300u32.to_le_bytes()); // dwStart
    wav_data.extend_from_slice(&400u32.to_le_bytes()); // dwEnd
    wav_data.extend_from_slice(&[0u8; 8]); // dwFraction, dwPlayCount

    temp_file.write_all(&wav_data).unwrap();

    let reader = AudioFileReader::open(temp_file.path().to_str().unwrap()).unwrap();
    let slices = reader.slices;

    assert_eq!(slices.len(), 2);
    assert_eq!(slices[0].start_sample, 100);
    assert_eq!(slices[0].length, 100);
    assert_eq!(slices[1].start_sample, 300);
    assert_eq!(slices[1].length, 100);
}

#[test]
fn test_rex2_slice_parsing() {
    let mut temp_file = NamedTempFile::new().unwrap();
    // Write a dummy REX2 header
    let mut rx2_data = Vec::new();
    rx2_data.extend_from_slice(b"REX2");
    // Add dummy slice markers
    rx2_data.extend_from_slice(&2u32.to_le_bytes()); // num slices
    rx2_data.extend_from_slice(&500u32.to_le_bytes()); // slice 1 start
    rx2_data.extend_from_slice(&600u32.to_le_bytes()); // slice 2 start

    temp_file.write_all(&rx2_data).unwrap();

    // REX2 might not decode via Symphonia, but we should be able to get slices
    let slices =
        tonband::io::reader::parse_slice_markers(temp_file.path().to_str().unwrap()).unwrap();

    assert_eq!(slices.len(), 2);
    assert_eq!(slices[0].start_sample, 500);
    // second slice length might be inferred or just till next slice
}
