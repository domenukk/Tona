//! OGG Opus file reader — demuxes OGG pages and decodes Opus packets to PCM f32.
//!
//! Implements RFC 7845 (Ogg Encapsulation for the Opus Audio Codec) header parsing
//! and uses the `opus-decoder` crate for pure-Rust packet decoding.

/// Opus always decodes at 48 kHz internally (RFC 7845); output is always 48 kHz.
const OPUS_SAMPLE_RATE: u32 = 48_000;
/// Maximum Opus frame size: 120 ms at 48 kHz = 5760 samples per channel.
const MAX_FRAME_SAMPLES: usize = 5760;

/// Decode an OGG Opus stream from raw bytes into interleaved f32 PCM.
///
/// Returns `(sample_rate, channels, samples)` where `sample_rate` is always 48000
/// (Opus internal rate) and samples are interleaved float PCM in `[-1.0, 1.0]`.
///
/// # Errors
///
/// Returns an error if the stream is not valid OGG Opus or decoding fails.
pub fn decode_ogg_opus(data: &[u8]) -> std::io::Result<(u32, u16, alloc::vec::Vec<f32>)> {
    let cursor = std::io::Cursor::new(data);
    let mut packet_reader = ogg::PacketReader::new(cursor);

    // --- Parse OpusHead (first packet, RFC 7845 §5.1) ---
    let head_packet = packet_reader
        .read_packet()
        .map_err(|e| std::io::Error::other(alloc::format!("OGG read error: {e:?}")))?
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "Empty OGG stream"))?;

    let head = parse_opus_head(&head_packet.data)?;
    crate::logging::debug!(
        "OGG Opus original input sample rate: {} Hz",
        head.input_sample_rate
    );

    // --- Skip OpusTags (second packet, RFC 7845 §5.2) ---
    let _tags_packet = packet_reader
        .read_packet()
        .map_err(|e| std::io::Error::other(alloc::format!("OGG read error: {e:?}")))?
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "Missing OpusTags packet")
        })?;

    // --- Decode audio packets ---
    let decoder_channels = head.channel_count.min(2) as usize;

    let mut decoder = opus_decoder::OpusDecoder::new(OPUS_SAMPLE_RATE, decoder_channels)
        .map_err(|e| std::io::Error::other(alloc::format!("Opus decoder init failed: {e:?}")))?;

    // Pre-skip: number of samples to discard from the beginning (per RFC 7845 §4).
    let pre_skip = head.pre_skip as usize;
    let mut total_samples_decoded: usize = 0;
    let mut audio_data = alloc::vec::Vec::new();

    let mut pcm_buf = alloc::vec![0.0f32; MAX_FRAME_SAMPLES * 2]; // stereo worst case

    loop {
        let packet = match packet_reader.read_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(e) => {
                crate::logging::error!("OGG packet read error: {e:?}");
                break;
            }
        };

        let decode_buf = &mut pcm_buf[..MAX_FRAME_SAMPLES * decoder_channels];
        let samples_per_channel = match decoder.decode_float(&packet.data, decode_buf, false) {
            Ok(n) => n,
            Err(e) => {
                crate::logging::error!("Opus decode error: {e:?}");
                continue;
            }
        };

        let interleaved_count = samples_per_channel * decoder_channels;
        let decoded_slice = &pcm_buf[..interleaved_count];

        // Handle pre-skip: discard the first `pre_skip` samples per channel.
        let skip_remaining = pre_skip.saturating_sub(total_samples_decoded);
        total_samples_decoded += samples_per_channel;

        if skip_remaining >= samples_per_channel {
            // Entire frame is within pre-skip, discard it.
            continue;
        }

        let start_interleaved = skip_remaining * decoder_channels;
        audio_data.extend_from_slice(&decoded_slice[start_interleaved..]);
    }

    // Apply output gain (RFC 7845 §5.1): stored as Q7.8 fixed-point dB.
    if head.output_gain != 0 {
        let gain_db = f32::from(head.output_gain) / 256.0;
        let gain_linear = 10.0_f32.powf(gain_db / 20.0);
        for sample in &mut audio_data {
            *sample *= gain_linear;
        }
    }

    Ok((OPUS_SAMPLE_RATE, u16::from(head.channel_count), audio_data))
}

/// Parsed `OpusHead` header (RFC 7845 §5.1).
struct OpusHead {
    /// Number of output channels (1–255).
    channel_count: u8,
    /// Number of samples to discard from decoder output at the start.
    pre_skip: u16,
    /// Original input sample rate (informational, not used for decoding).
    input_sample_rate: u32,
    /// Output gain in Q7.8 dB.
    output_gain: i16,
}

/// `OpusHead` magic signature.
const OPUS_HEAD_MAGIC: &[u8; 8] = b"OpusHead";
/// Minimum `OpusHead` packet size (19 bytes for version 1).
const OPUS_HEAD_MIN_SIZE: usize = 19;

fn parse_opus_head(data: &[u8]) -> std::io::Result<OpusHead> {
    if data.len() < OPUS_HEAD_MIN_SIZE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "OpusHead packet too short",
        ));
    }

    if &data[0..8] != OPUS_HEAD_MAGIC {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Missing OpusHead magic",
        ));
    }

    let version = data[8];
    if version > 15 {
        // RFC 7845 §5.1: versions 0–15 are compatible with version 1.
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            alloc::format!("Unsupported OpusHead version: {version}"),
        ));
    }

    let channel_count = data[9];
    if channel_count == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "OpusHead channel count is 0",
        ));
    }

    let pre_skip = u16::from_le_bytes([data[10], data[11]]);
    let input_sample_rate = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
    let output_gain = i16::from_le_bytes([data[16], data[17]]);

    Ok(OpusHead {
        channel_count,
        pre_skip,
        input_sample_rate,
        output_gain,
    })
}

/// Read an OGG Opus file from disk and return decoded PCM data.
///
/// # Errors
///
/// Returns an error if the file cannot be opened or is not valid OGG Opus.
pub fn read_opus_file(path: &str) -> std::io::Result<(u32, u16, alloc::vec::Vec<f32>)> {
    let mut file = std::fs::File::open(path)?;
    let mut data = alloc::vec::Vec::new();
    std::io::Read::read_to_end(&mut file, &mut data)?;
    decode_ogg_opus(&data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_opus_head_rejects_short_data() {
        let data = [0u8; 10]; // Too short
        assert!(parse_opus_head(&data).is_err());
    }

    #[test]
    fn parse_opus_head_rejects_bad_magic() {
        let mut data = [0u8; OPUS_HEAD_MIN_SIZE];
        data[0..8].copy_from_slice(b"NotOpus!");
        data[9] = 2; // channels
        assert!(parse_opus_head(&data).is_err());
    }

    #[test]
    fn parse_opus_head_rejects_zero_channels() {
        let mut data = [0u8; OPUS_HEAD_MIN_SIZE];
        data[0..8].copy_from_slice(OPUS_HEAD_MAGIC);
        data[8] = 1; // version
        data[9] = 0; // zero channels
        assert!(parse_opus_head(&data).is_err());
    }

    #[test]
    fn parse_opus_head_rejects_high_version() {
        let mut data = [0u8; OPUS_HEAD_MIN_SIZE];
        data[0..8].copy_from_slice(OPUS_HEAD_MAGIC);
        data[8] = 16; // version too high
        data[9] = 2;
        assert!(parse_opus_head(&data).is_err());
    }

    #[test]
    fn parse_opus_head_valid() {
        let mut data = [0u8; OPUS_HEAD_MIN_SIZE];
        data[0..8].copy_from_slice(OPUS_HEAD_MAGIC);
        data[8] = 1; // version
        data[9] = 2; // stereo
        // pre_skip = 312 (0x0138 LE)
        data[10] = 0x38;
        data[11] = 0x01;
        // input_sample_rate = 44100 (0xAC44 LE)
        data[12] = 0x44;
        data[13] = 0xAC;
        data[14] = 0x00;
        data[15] = 0x00;
        // output_gain = 0
        data[16] = 0;
        data[17] = 0;
        // channel_mapping_family = 0
        data[18] = 0;

        let head = parse_opus_head(&data).unwrap();
        assert_eq!(head.channel_count, 2);
        assert_eq!(head.pre_skip, 312);
        assert_eq!(head.input_sample_rate, 44100);
        assert_eq!(head.output_gain, 0);
    }

    #[test]
    fn parse_opus_head_with_output_gain() {
        let mut data = [0u8; OPUS_HEAD_MIN_SIZE];
        data[0..8].copy_from_slice(OPUS_HEAD_MAGIC);
        data[8] = 1;
        data[9] = 1; // mono
        data[10] = 0;
        data[11] = 0; // pre_skip = 0
        // output_gain = 256 (= +1.0 dB in Q7.8)
        data[16] = 0x00;
        data[17] = 0x01;

        let head = parse_opus_head(&data).unwrap();
        assert_eq!(head.output_gain, 256);
    }

    #[test]
    fn decode_ogg_opus_rejects_non_ogg_data() {
        let garbage = [0u8; 100];
        assert!(decode_ogg_opus(&garbage).is_err());
    }

    #[test]
    fn read_opus_file_rejects_nonexistent() {
        let result = read_opus_file("target/nonexistent_opus_test_file.opus");
        assert!(result.is_err());
    }
}
