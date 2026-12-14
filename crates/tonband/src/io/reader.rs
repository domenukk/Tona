#[cfg(feature = "symphonia-web")]
pub(crate) struct VectorSource(pub(crate) std::io::Cursor<alloc::vec::Vec<u8>>);

#[cfg(feature = "symphonia-web")]
impl symphonia::core::io::MediaSource for VectorSource {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.0.get_ref().len() as u64)
    }
}

#[cfg(feature = "symphonia-web")]
impl std::io::Read for VectorSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

#[cfg(feature = "symphonia-web")]
impl std::io::Seek for VectorSource {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.seek(pos)
    }
}

#[cfg(feature = "symphonia-web")]
pub(crate) fn decode_stream(
    mss: symphonia::core::io::MediaSourceStream,
    hint: &symphonia::core::formats::probe::Hint,
) -> std::io::Result<(u32, u16, alloc::vec::Vec<f32>)> {
    use symphonia::core::{
        codecs::{CodecParameters, audio::AudioDecoderOptions},
        formats::{FormatOptions, TrackType},
        meta::MetadataOptions,
    };

    let mut format = symphonia::default::get_probe()
        .probe(
            hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "No default track"))?;
    let audio_track_id = track.id;

    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(CodecParameters::audio)
        .cloned()
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "No audio codec parameters")
        })?;

    let sample_rate = audio_params
        .sample_rate
        .unwrap_or(crate::constants::DEFAULT_SAMPLE_RATE as u32);
    let channels = u16::try_from(
        audio_params
            .channels
            .as_ref()
            .map_or(1, symphonia::core::audio::Channels::count),
    )
    .unwrap_or(1);

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    let mut audio_data = alloc::vec::Vec::new();
    let mut packet_samples = alloc::vec::Vec::<f32>::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(symphonia::core::errors::Error::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(e) => {
                crate::logging::warn!("Audio format next_packet error: {e:?}");
                break;
            }
        };

        if packet.track_id != audio_track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(audio_buf) => {
                audio_buf.copy_to_vec_interleaved(&mut packet_samples);
                audio_data.extend_from_slice(&packet_samples);
            }
            Err(symphonia::core::errors::Error::DecodeError(msg)) => {
                crate::logging::warn!("Skipping undecodable audio packet: {msg}");
            }
            Err(e) => {
                crate::logging::warn!("Audio decode error: {e:?}");
                break;
            }
        }
    }

    Ok((sample_rate, channels, audio_data))
}

/// Reader for audio files using Symphonia.
#[derive(Debug)]
#[cfg(feature = "symphonia-web")]
pub struct AudioFileReader {
    pub sample_rate: u32,
    pub channels: u16,
    pub data: alloc::vec::Vec<f32>,
    pub slices: alloc::vec::Vec<SliceMarker>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceMarker {
    pub start_sample: usize,
    pub length: usize,
}

const CONTAINER_HEADER_BYTES: usize = 12;
const CHUNK_HEADER_BYTES: usize = 8;
const REX2_MIN_FILE_BYTES: u64 = 16;
const REX2_SLICES_OFFSET: u64 = 8;
const REX2_SLICE_ENTRY_BYTES: usize = 4;
const SMPL_HEADER_BYTES: usize = 36;
const SMPL_NUM_LOOPS_OFFSET: usize = 28;
const SMPL_LOOP_ENTRY_BYTES: usize = 24;
const SMPL_LOOP_START_OFFSET: usize = 8;
const SMPL_LOOP_END_OFFSET: usize = 12;
const MAX_SLICE_MARKERS: usize = 65_536;

#[inline]
fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let &[b0, b1, b2, b3] = buf.get(offset..offset.checked_add(4)?)? else {
        return None;
    };
    Some(u32::from_le_bytes([b0, b1, b2, b3]))
}

fn read_up_to<R: std::io::Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

#[inline]
fn is_riff_like_slice_container(header: &[u8; CONTAINER_HEADER_BYTES]) -> bool {
    let form = &header[0..4];
    let kind = &header[8..12];
    ((form == b"RIFF" || form == b"RF64") && kind == b"WAVE")
        || (form == b"CAT " && kind == b"RSLI")
}

/// Parses slice/loop markers from an already-open file handle using bounded header reads and
/// `SeekFrom::Start` chunk skipping (zero full-file buffering).
pub(crate) fn parse_slice_markers_from_file(
    file: &mut std::fs::File,
) -> std::io::Result<alloc::vec::Vec<SliceMarker>> {
    use std::io::{Seek, SeekFrom};

    let file_len = file.metadata()?.len();
    let mut header = [0u8; CONTAINER_HEADER_BYTES];
    let header_read = read_up_to(file, &mut header)?;
    let mut slices = alloc::vec::Vec::new();

    if header_read < 4 {
        return Ok(slices);
    }

    if &header[0..4] == b"REX2" {
        if file_len >= REX2_MIN_FILE_BYTES
            && header_read >= REX2_SLICES_OFFSET as usize
            && let Some(num_slices) = read_u32_le(&header, 4)
        {
            let available =
                file_len.saturating_sub(REX2_SLICES_OFFSET) / (REX2_SLICE_ENTRY_BYTES as u64);
            let count = u64::from(num_slices)
                .min(available)
                .min(MAX_SLICE_MARKERS as u64) as usize;
            if count > 0 {
                let _pos = file.seek(SeekFrom::Start(REX2_SLICES_OFFSET))?;
                let mut raw = alloc::vec![0u8; count * REX2_SLICE_ENTRY_BYTES];
                let raw_read = read_up_to(file, &mut raw)?;
                slices.reserve(raw_read / REX2_SLICE_ENTRY_BYTES);
                for entry in raw[..raw_read].as_chunks::<REX2_SLICE_ENTRY_BYTES>().0 {
                    let start = u32::from_le_bytes(*entry);
                    slices.push(SliceMarker {
                        start_sample: start as usize,
                        length: 0,
                    });
                }
                for i in 0..slices.len().saturating_sub(1) {
                    slices[i].length = slices[i + 1]
                        .start_sample
                        .saturating_sub(slices[i].start_sample);
                }
            }
        }
        return Ok(slices);
    }

    if header_read < CONTAINER_HEADER_BYTES || !is_riff_like_slice_container(&header) {
        return Ok(slices);
    }

    let mut offset = CONTAINER_HEADER_BYTES as u64;
    let mut chunk_hdr = [0u8; CHUNK_HEADER_BYTES];
    while offset.saturating_add(CHUNK_HEADER_BYTES as u64) <= file_len {
        if read_up_to(file, &mut chunk_hdr)? < CHUNK_HEADER_BYTES {
            break;
        }
        let chunk_id = &chunk_hdr[0..4];
        let chunk_size = u64::from(u32::from_le_bytes([
            chunk_hdr[4],
            chunk_hdr[5],
            chunk_hdr[6],
            chunk_hdr[7],
        ]));
        let payload_start = offset.saturating_add(CHUNK_HEADER_BYTES as u64);

        if chunk_id == b"smpl" {
            let loops_start = payload_start.saturating_add(SMPL_HEADER_BYTES as u64);
            if loops_start <= file_len {
                let mut smpl_hdr = [0u8; SMPL_HEADER_BYTES];
                if read_up_to(file, &mut smpl_hdr)? == SMPL_HEADER_BYTES
                    && let Some(num_loops) = read_u32_le(&smpl_hdr, SMPL_NUM_LOOPS_OFFSET)
                {
                    let available_loops =
                        file_len.saturating_sub(loops_start) / (SMPL_LOOP_ENTRY_BYTES as u64);
                    let loop_count = u64::from(num_loops)
                        .min(available_loops)
                        .min(MAX_SLICE_MARKERS as u64)
                        as usize;
                    if loop_count > 0 {
                        let mut loops_raw = alloc::vec![0u8; loop_count * SMPL_LOOP_ENTRY_BYTES];
                        let loops_read = read_up_to(file, &mut loops_raw)?;
                        slices.reserve(loops_read / SMPL_LOOP_ENTRY_BYTES);
                        for entry in loops_raw[..loops_read]
                            .as_chunks::<SMPL_LOOP_ENTRY_BYTES>()
                            .0
                        {
                            if let (Some(start), Some(end)) = (
                                read_u32_le(entry, SMPL_LOOP_START_OFFSET),
                                read_u32_le(entry, SMPL_LOOP_END_OFFSET),
                            ) {
                                let start = start as usize;
                                let end = end as usize;
                                slices.push(SliceMarker {
                                    start_sample: start,
                                    length: end.saturating_sub(start),
                                });
                            }
                        }
                    }
                }
            }
            break;
        }

        let padded_size = chunk_size.saturating_add(chunk_size & 1);
        let next_offset = payload_start.saturating_add(padded_size);
        if next_offset <= offset || next_offset > file_len {
            break;
        }
        let _pos = file.seek(SeekFrom::Start(next_offset))?;
        offset = next_offset;
    }

    Ok(slices)
}

/// Parses slice/loop markers from a REX2 or WAV/CAT-RSLI (`smpl` chunk) file without buffering
/// audio payload bytes into memory.
///
/// # Errors
/// Returns an error if the file cannot be opened or read.
pub fn parse_slice_markers(path: &str) -> std::io::Result<alloc::vec::Vec<SliceMarker>> {
    let mut file = std::fs::File::open(path)?;
    parse_slice_markers_from_file(&mut file)
}

#[cfg(feature = "symphonia-web")]
impl AudioFileReader {
    /// Opens and parses an audio file using Symphonia (supports WAV, FLAC, OGG if enabled).
    /// When the `opus` feature is enabled, `.opus` files are decoded via the dedicated
    /// pure-Rust Opus decoder instead of Symphonia.
    ///
    /// # Errors
    /// Returns an error if the file cannot be opened or the format is invalid.
    pub fn open(path: &str) -> std::io::Result<Self> {
        use std::io::{Seek, SeekFrom};

        use symphonia::core::{
            formats::probe::Hint,
            io::{MediaSourceStream, MediaSourceStreamOptions},
        };

        let mut file = std::fs::File::open(path)?;
        let slices = parse_slice_markers_from_file(&mut file)?;

        // Use the dedicated Opus decoder for .opus files when available.
        #[cfg(feature = "opus")]
        {
            if let Some(ext) = std::path::Path::new(path)
                .extension()
                .and_then(|e| e.to_str())
                && ext.eq_ignore_ascii_case("opus")
            {
                drop(file);
                let (sample_rate, channels, data) = crate::io::opus_io::read_opus_file(path)?;
                return Ok(Self {
                    sample_rate,
                    channels,
                    data,
                    slices,
                });
            }
        }

        let _pos = file.seek(SeekFrom::Start(0))?;
        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());

        let mut hint = Hint::new();
        if let Some(ext) = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
        {
            hint.with_extension(ext);
        }

        let (sample_rate, channels, data) = decode_stream(mss, &hint)?;
        Ok(Self {
            sample_rate,
            channels,
            data,
            slices,
        })
    }

    /// Returns a cloned vector of the decoded normalized float samples.
    #[must_use]
    pub fn read_samples(&self) -> alloc::vec::Vec<f32> {
        self.data.clone()
    }

    /// Consumes the reader and returns the decoded normalized float samples without cloning.
    #[must_use]
    pub fn into_samples(self) -> alloc::vec::Vec<f32> {
        self.data
    }

    /// Decodes audio from an owned in-memory byte vector using Symphonia without copying input bytes.
    ///
    /// # Errors
    /// Returns an error if the format is invalid or decoding fails.
    pub fn from_owned_bytes(
        bytes: alloc::vec::Vec<u8>,
        format_hint: Option<&str>,
    ) -> std::io::Result<Self> {
        use symphonia::core::{
            formats::probe::Hint,
            io::{MediaSourceStream, MediaSourceStreamOptions},
        };

        let cursor = std::io::Cursor::new(bytes);
        let mss = MediaSourceStream::new(
            Box::new(VectorSource(cursor)),
            MediaSourceStreamOptions::default(),
        );

        let mut hint = Hint::new();
        if let Some(ext) = format_hint {
            hint.with_extension(ext);
        }

        let (sample_rate, channels, data) = decode_stream(mss, &hint)?;
        Ok(Self {
            sample_rate,
            channels,
            data,
            slices: alloc::vec::Vec::new(),
        })
    }

    /// Decodes audio from an in-memory byte slice using Symphonia.
    ///
    /// # Errors
    /// Returns an error if the format is invalid or decoding fails.
    pub fn from_bytes(bytes: &[u8], format_hint: Option<&str>) -> std::io::Result<Self> {
        Self::from_owned_bytes(bytes.to_vec(), format_hint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_marker_debug_and_eq() {
        let a = SliceMarker {
            start_sample: 0,
            length: 100,
        };
        let b = SliceMarker {
            start_sample: 0,
            length: 100,
        };
        assert_eq!(a, b);
        let c = SliceMarker {
            start_sample: 50,
            length: 100,
        };
        assert_ne!(a, c);
    }

    #[test]
    fn slice_marker_clone() {
        let a = SliceMarker {
            start_sample: 42,
            length: 200,
        };
        let b = a.clone();
        assert_eq!(a, b);
    }

    #[test]
    fn parse_slice_markers_nonexistent_file() {
        let result = parse_slice_markers("target/nonexistent_audio_file_for_test.wav");
        assert!(result.is_err());
    }

    #[test]
    fn parse_slice_markers_from_minimal_wav() {
        // Create a minimal valid WAV file with no smpl chunk — should return empty slices
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.wav");

        // Minimal WAV: RIFF header + fmt chunk + data chunk, no smpl chunk
        let mut wav = alloc::vec::Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&44u32.to_le_bytes()); // file size - 8
        wav.extend_from_slice(b"WAVE");
        // fmt chunk
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        // data chunk
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&0u32.to_le_bytes());

        std::fs::write(&path, &wav).unwrap();
        let path_str = path.to_str().unwrap();
        let slices = parse_slice_markers(path_str).unwrap();
        assert!(
            slices.is_empty(),
            "WAV without smpl chunk should have no slices"
        );
    }

    #[test]
    #[cfg(feature = "symphonia-web")]
    fn test_audio_file_reader_from_bytes() {
        let mut wav = alloc::vec::Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&44u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&0u32.to_le_bytes());

        let reader = AudioFileReader::from_bytes(&wav, Some("wav")).expect("decode from bytes");
        assert_eq!(reader.sample_rate, 44100);
        assert_eq!(reader.channels, 1);
        assert_eq!(reader.data.len(), 0);
    }

    #[test]
    fn parse_slice_markers_corrupt_u32_max_counts_returns_fast() {
        const MAX_CORRUPT_HEADER_PARSE_MS: u64 = 250;

        let dir = tempfile::tempdir().unwrap();

        // 1. Corrupt REX2 / CAT-RSLI header claiming num_slices = u32::MAX with only 1 slice payload.
        let rex_path = dir.path().join("corrupt_rex2.rx2");
        let mut rex_bytes = alloc::vec::Vec::new();
        rex_bytes.extend_from_slice(b"REX2");
        rex_bytes.extend_from_slice(&u32::MAX.to_le_bytes()); // num_slices = u32::MAX
        rex_bytes.extend_from_slice(&128u32.to_le_bytes());
        rex_bytes.extend_from_slice(&256u32.to_le_bytes());
        std::fs::write(&rex_path, &rex_bytes).unwrap();

        let t0 = std::time::Instant::now();
        let rex_slices = parse_slice_markers(rex_path.to_str().unwrap()).unwrap();
        let rex_elapsed = t0.elapsed();
        assert!(
            rex_elapsed < std::time::Duration::from_millis(MAX_CORRUPT_HEADER_PARSE_MS),
            "Corrupt REX2 num_slices=u32::MAX took {rex_elapsed:?} (>= {MAX_CORRUPT_HEADER_PARSE_MS} ms)"
        );
        assert_eq!(rex_slices.len(), 2);

        // 2. Corrupt WAV / CAT-RSLI smpl header claiming num_loops = u32::MAX with 1 loop entry.
        let wav_path = dir.path().join("corrupt_smpl.wav");
        let mut wav_bytes = alloc::vec::Vec::new();
        wav_bytes.extend_from_slice(b"CAT ");
        wav_bytes.extend_from_slice(&64u32.to_le_bytes());
        wav_bytes.extend_from_slice(b"RSLI");
        wav_bytes.extend_from_slice(b"smpl");
        wav_bytes.extend_from_slice(&60u32.to_le_bytes()); // chunk_size
        wav_bytes.extend_from_slice(&[0u8; 28]); // smpl header before num_loops
        wav_bytes.extend_from_slice(&u32::MAX.to_le_bytes()); // num_loops = u32::MAX
        wav_bytes.extend_from_slice(&0u32.to_le_bytes()); // sampler_data
        // One 24-byte loop entry (start=100, end=300)
        wav_bytes.extend_from_slice(&[0u8; 8]);
        wav_bytes.extend_from_slice(&100u32.to_le_bytes());
        wav_bytes.extend_from_slice(&300u32.to_le_bytes());
        wav_bytes.extend_from_slice(&[0u8; 8]);
        std::fs::write(&wav_path, &wav_bytes).unwrap();

        let t1 = std::time::Instant::now();
        let wav_slices = parse_slice_markers(wav_path.to_str().unwrap()).unwrap();
        let wav_elapsed = t1.elapsed();
        assert!(
            wav_elapsed < std::time::Duration::from_millis(MAX_CORRUPT_HEADER_PARSE_MS),
            "Corrupt smpl num_loops=u32::MAX took {wav_elapsed:?} (>= {MAX_CORRUPT_HEADER_PARSE_MS} ms)"
        );
        assert_eq!(
            wav_slices,
            alloc::vec![SliceMarker {
                start_sample: 100,
                length: 200,
            }]
        );
    }

    #[test]
    fn parse_slice_markers_seeks_past_large_data_and_odd_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("trailing_smpl.wav");

        let data_bytes = 512 * 1024usize;
        let odd_chunk_bytes = 5usize; // requires 1 pad byte per RIFF spec
        let smpl_payload_bytes = 36 + 24 * 2;
        let riff_size = (4
            + (8 + 16)
            + (8 + odd_chunk_bytes + 1)
            + (8 + data_bytes)
            + (8 + smpl_payload_bytes)) as u32;

        let mut wav = alloc::vec::Vec::with_capacity(riff_size as usize + 8);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&88_200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"JUNK");
        wav.extend_from_slice(&(odd_chunk_bytes as u32).to_le_bytes());
        wav.extend_from_slice(&[0xAAu8; 5]);
        wav.push(0u8); // RIFF even-alignment pad byte
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data_bytes as u32).to_le_bytes());
        wav.resize(wav.len() + data_bytes, 0u8);
        wav.extend_from_slice(b"smpl");
        wav.extend_from_slice(&(smpl_payload_bytes as u32).to_le_bytes());
        wav.extend_from_slice(&[0u8; 28]);
        wav.extend_from_slice(&2u32.to_le_bytes());
        wav.extend_from_slice(&0u32.to_le_bytes());
        for (start, end) in [(64u32, 192u32), (1024u32, 4096u32)] {
            wav.extend_from_slice(&[0u8; 8]);
            wav.extend_from_slice(&start.to_le_bytes());
            wav.extend_from_slice(&end.to_le_bytes());
            wav.extend_from_slice(&[0u8; 8]);
        }
        std::fs::write(&wav_path, &wav).unwrap();

        let slices = parse_slice_markers(wav_path.to_str().unwrap()).unwrap();
        assert_eq!(
            slices,
            alloc::vec![
                SliceMarker {
                    start_sample: 64,
                    length: 128,
                },
                SliceMarker {
                    start_sample: 1024,
                    length: 3072,
                },
            ]
        );

        // Non-RIFF container (FLAC magic) returns empty immediately after probing header.
        let flac_path = dir.path().join("fake.flac");
        let mut fake_flac = alloc::vec![0u8; 64 * 1024];
        fake_flac[..4].copy_from_slice(b"fLaC");
        std::fs::write(&flac_path, &fake_flac).unwrap();
        assert_eq!(
            parse_slice_markers(flac_path.to_str().unwrap()).unwrap(),
            alloc::vec::Vec::new()
        );

        #[cfg(feature = "symphonia-web")]
        {
            let reader = AudioFileReader::open(wav_path.to_str().unwrap()).expect("open wav");
            assert_eq!(reader.slices, slices);
            let samples = reader.into_samples();
            assert_eq!(samples.len(), data_bytes / 2);
        }
    }
}
