#[cfg(feature = "std")]
use std::io::{Error, ErrorKind};

use fast_rands::{Rand, StdRand};

use super::{
    AudioIoError, AudioSampleReader, AudioSampleWriter, AudioSeek, AudioWrite, BitDepth,
    DitherType, PCM16_MAX, PCM16_MIN, PCM16_SCALE, SeekFrom,
};
#[cfg(feature = "symphonia-web")]
use super::{VectorSource, decode_stream};

/// RIFF WAV format code for uncompressed integer PCM.
const WAV_FORMAT_PCM: u16 = 1;

/// RIFF WAV format code for IEEE 754 floating-point PCM.
const WAV_FORMAT_IEEE_FLOAT: u16 = 3;

/// RIFF WAV format code for `WAVE_FORMAT_EXTENSIBLE` (GUID subformat in 40-byte `fmt ` chunk).
#[cfg(all(feature = "std", feature = "symphonia-web"))]
const WAV_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// Size of the `fmt ` chunk payload for standard PCM/IEEE-float WAV files.
const FMT_CHUNK_BODY_SIZE: u32 = 16;

/// Size of the `fact` chunk payload (`dwSampleLength: u32`).
const FACT_CHUNK_BODY_SIZE: u32 = 4;

/// Total byte size of a standard integer PCM WAV header (`RIFF` + `fmt ` + `data`).
const PCM_HEADER_SIZE: usize = 44;

/// Total byte size of an IEEE float WAV header (`RIFF` + `fmt ` + `fact` + `data`).
const FLOAT_HEADER_SIZE: usize = 56;

/// RIFF size field offset (`header_size - 8`) for integer PCM WAVs.
const PCM_RIFF_BASE_SIZE: u32 = (PCM_HEADER_SIZE as u32) - 8;

/// RIFF size field offset (`header_size - 8`) for IEEE float WAVs (includes 12-byte `fact` chunk).
const FLOAT_RIFF_BASE_SIZE: u32 = (FLOAT_HEADER_SIZE as u32) - 8;

/// Maximum positive value for 24-bit signed PCM.
const PCM24_MAX: f32 = 8_388_607.0;

/// Minimum negative value for 24-bit signed PCM.
const PCM24_MIN: f32 = -8_388_608.0;

/// Divisor normalizing a `u32` RNG output into `[0.0, 1.0]`.
const RNG_DIVISOR: f64 = 4_294_967_295.0;

/// Deterministic initial seed for TPDF / noise-shaping dither generation.
const DEFAULT_WAV_DITHER_SEED: u64 = 0x5741_565F_4454_4852;

/// Flush threshold in bytes for batched writes inside [`WavWriter::write_samples`].
const WRITE_FLUSH_THRESHOLD_BYTES: usize = 65_536;

#[inline]
const fn sanitize_wav_unit_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// A generic WAV file writer.
#[derive(Debug)]
pub struct WavWriter<W: AudioWrite + AudioSeek> {
    writer: W,
    data_len: u32,
    sample_rate: u32,
    channels: u16,
    rng: StdRand,
    dither_type: DitherType,
    bit_depth: BitDepth,
    pub(crate) error_history: alloc::vec::Vec<f32>,
    scratch: alloc::vec::Vec<u8>,
}

impl<W: AudioWrite + AudioSeek> AudioSampleWriter for WavWriter<W> {
    fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        self.write_samples(samples)
    }
    fn finalize(&mut self) -> Result<(), AudioIoError> {
        self.finalize()
    }
}

impl<W: AudioWrite + AudioSeek> WavWriter<W> {
    /// Creates a new WAV writer consuming a generic writer.
    ///
    /// Reserves a 56-byte header (including the mandatory RIFF `fact` chunk) for
    /// [`BitDepth::Float32`] and a 44-byte header for integer PCM bit depths.
    ///
    /// # Errors
    /// Returns an error if `channels` is zero or the placeholder header cannot be written.
    pub fn new(
        mut writer: W,
        sample_rate: u32,
        channels: u16,
        dither_type: DitherType,
        bit_depth: BitDepth,
    ) -> Result<Self, AudioIoError> {
        if channels == 0 {
            return Err(AudioIoError::Custom("WAV channel count must be non-zero"));
        }
        // Write placeholder header sized for the target format (patched once in `finalize`).
        match bit_depth {
            BitDepth::Float32 => writer.write_all(&[0u8; FLOAT_HEADER_SIZE])?,
            BitDepth::Pcm16 | BitDepth::Pcm24 => writer.write_all(&[0u8; PCM_HEADER_SIZE])?,
        }
        Ok(Self {
            writer,
            data_len: 0,
            sample_rate,
            channels,
            rng: StdRand::with_seed(DEFAULT_WAV_DITHER_SEED),
            dither_type,
            bit_depth,
            error_history: alloc::vec![0.0; channels as usize],
            scratch: alloc::vec::Vec::new(),
        })
    }

    fn next_u32(&mut self) -> u32 {
        self.rng.next() as u32
    }

    /// Writes raw floating point samples (interleaved) without seeking or rewriting the header.
    ///
    /// Call [`Self::finalize`] after all sample blocks are written to patch the RIFF/`fact`/`data`
    /// sizes in the file header.
    ///
    /// # Errors
    /// Returns an error if the data cannot be written.
    pub fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        let bytes_per_sample = match self.bit_depth {
            BitDepth::Pcm16 => 2u32,
            BitDepth::Pcm24 => 3u32,
            BitDepth::Float32 => 4u32,
        };
        let mut ch = (self.data_len / bytes_per_sample) % u32::from(self.channels);

        let reserve_bytes = samples
            .len()
            .min(WRITE_FLUSH_THRESHOLD_BYTES / 4)
            .saturating_mul(bytes_per_sample as usize);
        self.scratch.clear();
        if self.scratch.capacity() < reserve_bytes {
            self.scratch
                .reserve(reserve_bytes.saturating_sub(self.scratch.len()));
        }

        for &sample in samples {
            let ch_idx = ch as usize;
            match self.bit_depth {
                BitDepth::Pcm16 => {
                    let s = sanitize_wav_unit_sample(sample);
                    let base_val = s * PCM16_SCALE;

                    let s_scaled = match self.dither_type {
                        DitherType::None => base_val,
                        DitherType::Tpdf => {
                            let r1 = ((f64::from(self.next_u32()) / RNG_DIVISOR) as f32) - 0.5;
                            let r2 = ((f64::from(self.next_u32()) / RNG_DIVISOR) as f32) - 0.5;
                            base_val + r1 + r2
                        }
                        DitherType::NoiseShaping => {
                            let r1 = ((f64::from(self.next_u32()) / RNG_DIVISOR) as f32) - 0.5;
                            let r2 = ((f64::from(self.next_u32()) / RNG_DIVISOR) as f32) - 0.5;
                            let dither = r1 + r2;
                            base_val + dither + self.error_history[ch_idx]
                        }
                    };

                    let val = s_scaled.clamp(PCM16_MIN, PCM16_MAX).round();
                    if self.dither_type == DitherType::NoiseShaping {
                        self.error_history[ch_idx] = s_scaled - val;
                    }

                    self.scratch.extend_from_slice(&(val as i16).to_le_bytes());
                }
                BitDepth::Pcm24 => {
                    let s = sanitize_wav_unit_sample(sample);
                    let base_val = s * PCM24_MAX;

                    let s_scaled = match self.dither_type {
                        DitherType::None => base_val,
                        DitherType::Tpdf => {
                            let r1 = ((f64::from(self.next_u32()) / RNG_DIVISOR) as f32) - 0.5;
                            let r2 = ((f64::from(self.next_u32()) / RNG_DIVISOR) as f32) - 0.5;
                            base_val + r1 + r2
                        }
                        DitherType::NoiseShaping => {
                            let r1 = ((f64::from(self.next_u32()) / RNG_DIVISOR) as f32) - 0.5;
                            let r2 = ((f64::from(self.next_u32()) / RNG_DIVISOR) as f32) - 0.5;
                            let dither = r1 + r2;
                            base_val + dither + self.error_history[ch_idx]
                        }
                    };

                    let val = s_scaled.clamp(PCM24_MIN, PCM24_MAX).round();
                    if self.dither_type == DitherType::NoiseShaping {
                        self.error_history[ch_idx] = s_scaled - val;
                    }

                    let bytes = (val as i32).to_le_bytes();
                    self.scratch.extend_from_slice(&bytes[0..3]);
                }
                BitDepth::Float32 => {
                    let clean = if sample.is_finite() { sample } else { 0.0 };
                    self.scratch.extend_from_slice(&clean.to_le_bytes());
                }
            }
            ch = (ch + 1) % u32::from(self.channels);

            if self.scratch.len() >= WRITE_FLUSH_THRESHOLD_BYTES {
                self.writer.write_all(&self.scratch)?;
                self.data_len = self.data_len.wrapping_add(self.scratch.len() as u32);
                self.scratch.clear();
            }
        }
        if !self.scratch.is_empty() {
            self.writer.write_all(&self.scratch)?;
            self.data_len = self.data_len.wrapping_add(self.scratch.len() as u32);
            self.scratch.clear();
        }
        Ok(())
    }

    /// Finalizes the WAV header (including the `fact` chunk for IEEE Float32) and flushes.
    ///
    /// Idempotent: seeking back to EOF after patching allows repeated calls cleanly.
    /// MUST be called before dropping the writer to ensure a valid file.
    ///
    /// # Errors
    /// Returns an error if the header cannot be updated.
    pub fn finalize(&mut self) -> Result<(), AudioIoError> {
        self.writer.seek(SeekFrom::Start(0))?;

        let (audio_format, bits_per_sample) = match self.bit_depth {
            BitDepth::Pcm16 => (WAV_FORMAT_PCM, 16u16),
            BitDepth::Pcm24 => (WAV_FORMAT_PCM, 24u16),
            BitDepth::Float32 => (WAV_FORMAT_IEEE_FLOAT, 32u16),
        };

        let is_float = self.bit_depth == BitDepth::Float32;
        let file_len = if is_float {
            FLOAT_RIFF_BASE_SIZE.wrapping_add(self.data_len)
        } else {
            PCM_RIFF_BASE_SIZE.wrapping_add(self.data_len)
        };

        let block_align = self.channels * (bits_per_sample / 8);
        let byte_rate = self.sample_rate * u32::from(block_align);

        self.writer.write_all(b"RIFF")?;
        self.writer.write_all(&file_len.to_le_bytes())?;
        self.writer.write_all(b"WAVE")?;
        self.writer.write_all(b"fmt ")?;
        self.writer.write_all(&FMT_CHUNK_BODY_SIZE.to_le_bytes())?;
        self.writer.write_all(&audio_format.to_le_bytes())?;
        self.writer.write_all(&self.channels.to_le_bytes())?;
        self.writer.write_all(&self.sample_rate.to_le_bytes())?;
        self.writer.write_all(&byte_rate.to_le_bytes())?;
        self.writer.write_all(&block_align.to_le_bytes())?;
        self.writer.write_all(&bits_per_sample.to_le_bytes())?;

        if is_float {
            let total_frames = self.data_len / u32::from(block_align);
            self.writer.write_all(b"fact")?;
            self.writer.write_all(&FACT_CHUNK_BODY_SIZE.to_le_bytes())?;
            self.writer.write_all(&total_frames.to_le_bytes())?;
        }

        self.writer.write_all(b"data")?;
        self.writer.write_all(&self.data_len.to_le_bytes())?;

        self.writer.seek(SeekFrom::End(0))?;
        self.writer.flush()?;
        Ok(())
    }

    /// Returns the inner writer
    pub fn into_inner(self) -> W {
        self.writer
    }
}
/// A simple WAV file reader (16-bit PCM only).
#[derive(Debug)]
#[cfg(feature = "std")]
pub struct WavReader {
    pub sample_rate: u32,
    pub channels: u16,
    data: alloc::vec::Vec<f32>,
    pub position: usize,
}

#[cfg(feature = "std")]
/// Parsed WAV format chunk information.
#[derive(Debug, Default)]
struct WavFmtInfo {
    audio_format: u16,
    channels: u16,
    sample_rate: u32,
    byte_rate: u32,
    block_align: u16,
    bits_per_sample: u16,
}

#[cfg(feature = "std")]
impl WavReader {
    /// Opens and parses a WAV file.
    ///
    /// # Errors
    /// Returns an error if the file cannot be opened or the format is invalid.
    /// Parses a WAV file from a byte slice.
    pub fn from_bytes(buffer: &[u8]) -> std::io::Result<Self> {
        if buffer.len() < 12 {
            return Err(Error::new(ErrorKind::InvalidData, "File too short"));
        }

        // If not a valid RIFF/WAVE header, try alternative decoders with magic-byte hint
        if &buffer[0..4] != b"RIFF" || &buffer[8..12] != b"WAVE" {
            let ext_hint = if buffer.starts_with(b"fLaC") {
                Some("flac")
            } else if buffer.starts_with(b"OggS") {
                Some("ogg")
            } else {
                None
            };
            return Self::decode_via_symphonia(buffer, ext_hint);
        }

        let (fmt_info, actual_data_start, data_len) = Self::scan_wav_chunks(buffer)?;
        #[cfg(feature = "symphonia-web")]
        if Self::should_delegate_to_symphonia(&fmt_info) {
            return Self::decode_via_symphonia(buffer, Some("wav"));
        }
        Self::validate_wav_format(&fmt_info)?;

        let data_end = actual_data_start
            .checked_add(data_len)
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "Data chunk size too large"))?;
        if data_end > buffer.len() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "Data chunk size exceeds file length",
            ));
        }

        let raw_data = &buffer[actual_data_start..actual_data_start + data_len];
        let samples =
            Self::decode_wav_samples(fmt_info.audio_format, fmt_info.bits_per_sample, raw_data);

        Ok(Self {
            sample_rate: fmt_info.sample_rate,
            channels: fmt_info.channels,
            data: samples,
            position: 0,
        })
    }

    /// Returns `true` when a valid RIFF/WAVE `fmt ` chunk uses a subformat outside the fast path
    /// (`WAVE_FORMAT_EXTENSIBLE` `0xFFFE`, 8-bit PCM, 32-bit integer PCM, 64-bit float, ADPCM, etc.)
    /// that Symphonia can decode cleanly.
    #[cfg(feature = "symphonia-web")]
    #[must_use]
    const fn should_delegate_to_symphonia(fmt: &WavFmtInfo) -> bool {
        let valid_basic_geometry = fmt.channels > 0
            && fmt.channels <= 64
            && fmt.sample_rate > 0
            && fmt.sample_rate <= 384_000;
        if !valid_basic_geometry {
            return false;
        }
        let is_fast_path = matches!(
            (fmt.audio_format, fmt.bits_per_sample),
            (WAV_FORMAT_PCM, 16 | 24) | (WAV_FORMAT_IEEE_FLOAT, 32)
        );
        if is_fast_path {
            return false;
        }
        fmt.audio_format == WAV_FORMAT_EXTENSIBLE
            || (fmt.audio_format == WAV_FORMAT_PCM && matches!(fmt.bits_per_sample, 8 | 32))
            || (fmt.audio_format == WAV_FORMAT_IEEE_FLOAT && fmt.bits_per_sample == 64)
            || fmt.audio_format > WAV_FORMAT_IEEE_FLOAT
    }

    /// Decodes an audio buffer via Symphonia with an optional container extension hint.
    fn decode_via_symphonia(buffer: &[u8], ext_hint: Option<&str>) -> std::io::Result<Self> {
        #[cfg(feature = "symphonia-web")]
        {
            use symphonia::core::io::MediaSourceStreamOptions;
            let source = Box::new(VectorSource(std::io::Cursor::new(buffer.to_vec())));
            let mss = symphonia::core::io::MediaSourceStream::new(
                source,
                MediaSourceStreamOptions::default(),
            );
            let mut hint = symphonia::core::formats::probe::Hint::new();
            if let Some(ext) = ext_hint {
                hint.with_extension(ext);
            }

            match decode_stream(mss, &hint) {
                Ok((sample_rate, channels, data)) => Ok(Self {
                    sample_rate,
                    channels,
                    data,
                    position: 0,
                }),
                Err(e) => Err(Error::new(
                    ErrorKind::InvalidData,
                    alloc::format!("Symphonia failed to decode audio buffer: {e}"),
                )),
            }
        }
        #[cfg(not(feature = "symphonia-web"))]
        {
            Err(Error::new(
                ErrorKind::InvalidData,
                alloc::format!(
                    "Invalid WAV header ({} bytes, hint: {})",
                    buffer.len(),
                    ext_hint.unwrap_or("none")
                ),
            ))
        }
    }

    /// Scans RIFF/WAV chunks and returns format info, data start offset, and data length.
    fn scan_wav_chunks(buffer: &[u8]) -> std::io::Result<(WavFmtInfo, usize, usize)> {
        let mut pos = 12;
        let mut fmt_info = WavFmtInfo::default();
        let mut found_fmt = false;
        let mut found_data = false;
        let mut actual_data_start = 0;
        let mut data_len = 0;

        while pos < buffer.len().saturating_sub(8) {
            let chunk_id = &buffer[pos..pos + 4];
            let chunk_size = u32::from_le_bytes(
                buffer[pos + 4..pos + 8]
                    .try_into()
                    // NOLINT: try_into on a fixed 4-byte subslice; length is guaranteed by the loop bound, and the message already describes the corruption case.
                    .map_err(|_| Error::new(ErrorKind::InvalidData, "corrupt chunk size length"))?,
            ) as usize;

            if chunk_id == b"fmt " {
                found_fmt = true;
                fmt_info = Self::parse_fmt_chunk(buffer, pos, chunk_size)?;
            } else if chunk_id == b"data" {
                found_data = true;
                data_len = chunk_size;
                actual_data_start = pos + 8;
            }

            let chunk_total_size = chunk_size
                .checked_add(8)
                .and_then(|x| x.checked_add(chunk_size % 2))
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "Chunk size too large"))?;
            pos = pos
                .checked_add(chunk_total_size)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "File offset overflow"))?;
        }

        if !found_fmt {
            return Err(Error::new(ErrorKind::InvalidData, "No fmt chunk found"));
        }
        if !found_data {
            return Err(Error::new(ErrorKind::InvalidData, "No data chunk found"));
        }

        Ok((fmt_info, actual_data_start, data_len))
    }

    /// Parses the fmt chunk at the given position.
    fn parse_fmt_chunk(
        buffer: &[u8],
        pos: usize,
        chunk_size: usize,
    ) -> std::io::Result<WavFmtInfo> {
        if chunk_size < 16 {
            return Err(Error::new(ErrorKind::InvalidData, "fmt chunk too short"));
        }
        if pos + 8 + chunk_size > buffer.len() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "fmt chunk size exceeds file length",
            ));
        }
        let fmt = &buffer[pos + 8..pos + 8 + chunk_size];
        Ok(WavFmtInfo {
            audio_format: u16::from_le_bytes(
                // NOLINT: try_into on a fixed 2-byte subslice; length is guaranteed by the chunk_size check above.
                fmt[0..2].try_into().map_err(|_| {
                    Error::new(ErrorKind::InvalidData, "invalid format struct length")
                })?,
            ),
            channels: u16::from_le_bytes(
                // NOLINT: try_into on a fixed 2-byte subslice; length is guaranteed by the chunk_size check above.
                fmt[2..4].try_into().map_err(|_| {
                    Error::new(ErrorKind::InvalidData, "invalid channel count length")
                })?,
            ),
            sample_rate: u32::from_le_bytes(
                // NOLINT: try_into on a fixed 4-byte subslice; length is guaranteed by the chunk_size check above.
                fmt[4..8].try_into().map_err(|_| {
                    Error::new(ErrorKind::InvalidData, "invalid sample rate length")
                })?,
            ),
            byte_rate: u32::from_le_bytes(
                fmt[8..12]
                    .try_into()
                    // NOLINT: try_into on a fixed 4-byte subslice; length is guaranteed by the chunk_size check above.
                    .map_err(|_| Error::new(ErrorKind::InvalidData, "invalid byte rate length"))?,
            ),
            block_align: u16::from_le_bytes(
                // NOLINT: try_into on a fixed 2-byte subslice; length is guaranteed by the chunk_size check above.
                fmt[12..14].try_into().map_err(|_| {
                    Error::new(ErrorKind::InvalidData, "invalid block align length")
                })?,
            ),
            // NOLINT: try_into on a fixed 2-byte subslice; length is guaranteed by the chunk_size check above.
            bits_per_sample: u16::from_le_bytes(fmt[14..16].try_into().map_err(|_| {
                Error::new(ErrorKind::InvalidData, "invalid bits per sample length")
            })?),
        })
    }

    /// Validates WAV format parameters (format, channels, sample rate, block align, byte rate).
    fn validate_wav_format(fmt: &WavFmtInfo) -> std::io::Result<()> {
        match (fmt.audio_format, fmt.bits_per_sample) {
            (1, 16 | 24) | (3, 32) => {}
            _ => {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    alloc::format!(
                        "Unsupported WAV format: audio_format={}, bits_per_sample={}",
                        fmt.audio_format,
                        fmt.bits_per_sample
                    ),
                ));
            }
        }

        if fmt.channels == 0 || fmt.channels > 64 {
            return Err(Error::new(ErrorKind::InvalidData, "Invalid channel count"));
        }
        if fmt.sample_rate == 0 || fmt.sample_rate > 384_000 {
            return Err(Error::new(ErrorKind::InvalidData, "Invalid sample rate"));
        }

        let expected_block_align = fmt.channels * (fmt.bits_per_sample / 8);
        let expected_byte_rate = fmt.sample_rate * u32::from(expected_block_align);

        if fmt.block_align != expected_block_align {
            return Err(Error::new(
                ErrorKind::InvalidData,
                alloc::format!(
                    "Invalid block_align: expected {expected_block_align}, got {}",
                    fmt.block_align
                ),
            ));
        }

        if fmt.byte_rate != expected_byte_rate {
            return Err(Error::new(
                ErrorKind::InvalidData,
                alloc::format!(
                    "Invalid byte_rate: expected {expected_byte_rate}, got {}",
                    fmt.byte_rate
                ),
            ));
        }

        Ok(())
    }

    /// Decodes raw WAV sample data into f32 samples.
    fn decode_wav_samples(
        audio_format: u16,
        bits_per_sample: u16,
        raw_data: &[u8],
    ) -> alloc::vec::Vec<f32> {
        const PCM_24_MAX: f32 = 8_388_607.0;

        let bytes_per_sample = (bits_per_sample / 8) as usize;
        let sample_count = raw_data.len() / bytes_per_sample;
        let mut samples = alloc::vec::Vec::with_capacity(sample_count);

        match (audio_format, bits_per_sample) {
            (1, 16) => {
                for chunk in raw_data.as_chunks::<2>().0 {
                    let sample = i16::from_le_bytes(*chunk);
                    samples.push(f32::from(sample) / PCM16_SCALE);
                }
            }
            (1, 24) => {
                for chunk in raw_data.as_chunks::<3>().0 {
                    let mut bytes = [0u8; 4];
                    bytes[0..3].copy_from_slice(chunk);
                    if chunk[2] & 0x80 != 0 {
                        bytes[3] = 0xFF;
                    }
                    let val = i32::from_le_bytes(bytes);
                    samples.push(val as f32 / PCM_24_MAX);
                }
            }
            (3, 32) => {
                for chunk in raw_data.as_chunks::<4>().0 {
                    let val = f32::from_le_bytes(*chunk);
                    samples.push(val);
                }
            }
            _ => unreachable!(), // Checked above
        }

        samples
    }

    /// Opens and parses a WAV file.
    ///
    /// Uses `BufReader` to reduce system call overhead when reading from disk.
    ///
    /// # Errors
    /// Returns an error if the file cannot be opened or the format is invalid.
    pub fn open(path: &str) -> std::io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let mut reader = std::io::BufReader::new(file);
        let mut buffer = alloc::vec::Vec::new();
        std::io::Read::read_to_end(&mut reader, &mut buffer)?;
        Self::from_bytes(&buffer)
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
}

#[cfg(feature = "std")]
impl AudioSampleReader for WavReader {
    fn read_samples(&mut self, buffer: &mut [f32]) -> Result<usize, AudioIoError> {
        let remaining = self.data.len() - self.position;
        let to_read = remaining.min(buffer.len());
        buffer[..to_read].copy_from_slice(&self.data[self.position..self.position + to_read]);
        self.position += to_read;
        Ok(to_read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::{BitDepth, Cursor, DitherType};

    #[test]
    fn test_wav_writer_noise_shaping() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer =
            WavWriter::new(buffer, 44100, 1, DitherType::NoiseShaping, BitDepth::Pcm16).unwrap();

        let input = alloc::vec![0.0; 100];
        writer.write_samples(&input).unwrap();

        // Error history should be populated due to dither + error feedback
        let err = writer.error_history[0];
        assert!(err != 0.0, "Error history should be populated");

        writer.finalize().unwrap();

        let vec = writer.into_inner().into_inner();
        let reader = WavReader::from_bytes(&vec).unwrap();
        let samples = reader.read_samples();

        let all_zero = samples.iter().all(|&s| s == 0.0);
        assert!(!all_zero, "Noise shaping should have added noise");
    }

    #[test]
    fn test_wav_writer_nan_and_inf_do_not_poison_noise_shaping() {
        for bit_depth in [BitDepth::Pcm16, BitDepth::Pcm24, BitDepth::Float32] {
            let mut writer = WavWriter::new(
                Cursor::new(alloc::vec::Vec::new()),
                48_000,
                2,
                DitherType::NoiseShaping,
                bit_depth,
            )
            .expect("create wav writer");
            let input = [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NAN,
                0.5_f32,
                -0.5_f32,
                0.25_f32,
                -0.25_f32,
            ];
            writer.write_samples(&input).expect("write samples");
            assert!(
                writer.error_history.iter().all(|e| e.is_finite()),
                "error_history poisoned for {bit_depth:?}: {:?}",
                writer.error_history
            );
            writer.finalize().expect("finalize wav");
            let bytes = writer.into_inner().into_inner();
            let decoded = WavReader::from_bytes(&bytes)
                .expect("decode wav")
                .read_samples();
            assert_eq!(decoded.len(), input.len());
            assert!(decoded.iter().all(|s| s.is_finite()));
            assert!(decoded[0].abs() < 1.0e-3 && decoded[1].abs() < 1.0e-3);
            assert!((decoded[4] - 0.5).abs() < 1.0e-3);
            assert!((decoded[5] - (-0.5)).abs() < 1.0e-3);
        }
    }

    #[cfg(all(feature = "std", feature = "symphonia-web"))]
    #[test]
    fn test_wav_reader_decodes_extensible_24bit_pcm8_and_pcm32() {
        // 1. WAVE_FORMAT_EXTENSIBLE (0xFFFE) 24-bit stereo PCM
        let sr: u32 = 44_100;
        let frames: usize = 256;
        let channels: u16 = 2;
        let block_align: u16 = channels * 3;
        let byte_rate: u32 = sr * u32::from(block_align);
        let data_bytes: u32 = (frames as u32) * u32::from(block_align);
        let fmt_size: u32 = 40;
        let riff_size: u32 = 4 + (8 + fmt_size) + (8 + data_bytes);
        let mut ext_wav = alloc::vec::Vec::with_capacity((riff_size + 8) as usize);
        ext_wav.extend_from_slice(b"RIFF");
        ext_wav.extend_from_slice(&riff_size.to_le_bytes());
        ext_wav.extend_from_slice(b"WAVEfmt ");
        ext_wav.extend_from_slice(&fmt_size.to_le_bytes());
        ext_wav.extend_from_slice(&WAV_FORMAT_EXTENSIBLE.to_le_bytes());
        ext_wav.extend_from_slice(&channels.to_le_bytes());
        ext_wav.extend_from_slice(&sr.to_le_bytes());
        ext_wav.extend_from_slice(&byte_rate.to_le_bytes());
        ext_wav.extend_from_slice(&block_align.to_le_bytes());
        ext_wav.extend_from_slice(&24_u16.to_le_bytes());
        ext_wav.extend_from_slice(&22_u16.to_le_bytes());
        ext_wav.extend_from_slice(&24_u16.to_le_bytes());
        ext_wav.extend_from_slice(&3_u32.to_le_bytes());
        ext_wav.extend_from_slice(&[
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38,
            0x9B, 0x71,
        ]);
        ext_wav.extend_from_slice(b"data");
        ext_wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let s = libm::sinf(core::f32::consts::TAU * 440.0 * (i as f32) / (sr as f32)) * 0.5;
            let q = (s * PCM24_MAX).round() as i32;
            let b = q.to_le_bytes();
            ext_wav.extend_from_slice(&b[0..3]);
            ext_wav.extend_from_slice(&b[0..3]);
        }
        let ext_reader = WavReader::from_bytes(&ext_wav).expect("decode WAVE_FORMAT_EXTENSIBLE");
        assert_eq!(ext_reader.sample_rate, sr);
        assert_eq!(ext_reader.channels, 2);
        let ext_samples = ext_reader.read_samples();
        assert_eq!(ext_samples.len(), frames * 2);
        assert!(
            ext_samples.iter().any(|s| s.abs() > 0.3),
            "decoded WAVE_FORMAT_EXTENSIBLE must contain non-zero signal"
        );

        // 2. 8-bit unsigned PCM mono
        let pcm8_data: alloc::vec::Vec<u8> = (0..128)
            .map(|i| if i % 2 == 0 { 200u8 } else { 56u8 })
            .collect();
        let mut wav8 = alloc::vec::Vec::new();
        wav8.extend_from_slice(b"RIFF");
        wav8.extend_from_slice(&(36 + pcm8_data.len() as u32).to_le_bytes());
        wav8.extend_from_slice(b"WAVEfmt ");
        wav8.extend_from_slice(&16_u32.to_le_bytes());
        wav8.extend_from_slice(&WAV_FORMAT_PCM.to_le_bytes());
        wav8.extend_from_slice(&1_u16.to_le_bytes());
        wav8.extend_from_slice(&sr.to_le_bytes());
        wav8.extend_from_slice(&sr.to_le_bytes());
        wav8.extend_from_slice(&1_u16.to_le_bytes());
        wav8.extend_from_slice(&8_u16.to_le_bytes());
        wav8.extend_from_slice(b"data");
        wav8.extend_from_slice(&(pcm8_data.len() as u32).to_le_bytes());
        wav8.extend_from_slice(&pcm8_data);
        let r8 = WavReader::from_bytes(&wav8).expect("decode 8-bit PCM WAV");
        assert_eq!(r8.channels, 1);
        assert_eq!(r8.read_samples().len(), 128);

        // 3. 32-bit signed integer PCM mono
        let mut wav32 = alloc::vec::Vec::new();
        let data32_bytes: u32 = 128 * 4;
        wav32.extend_from_slice(b"RIFF");
        wav32.extend_from_slice(&(36 + data32_bytes).to_le_bytes());
        wav32.extend_from_slice(b"WAVEfmt ");
        wav32.extend_from_slice(&16_u32.to_le_bytes());
        wav32.extend_from_slice(&WAV_FORMAT_PCM.to_le_bytes());
        wav32.extend_from_slice(&1_u16.to_le_bytes());
        wav32.extend_from_slice(&sr.to_le_bytes());
        wav32.extend_from_slice(&(sr * 4).to_le_bytes());
        wav32.extend_from_slice(&4_u16.to_le_bytes());
        wav32.extend_from_slice(&32_u16.to_le_bytes());
        wav32.extend_from_slice(b"data");
        wav32.extend_from_slice(&data32_bytes.to_le_bytes());
        for i in 0..128_i32 {
            let v: i32 = if i % 2 == 0 {
                1_000_000_000
            } else {
                -1_000_000_000
            };
            wav32.extend_from_slice(&v.to_le_bytes());
        }
        let r32 = WavReader::from_bytes(&wav32).expect("decode 32-bit int PCM WAV");
        assert_eq!(r32.channels, 1);
        assert_eq!(r32.read_samples().len(), 128);
        assert!(r32.read_samples().iter().any(|s| s.abs() > 0.3));
    }
}
