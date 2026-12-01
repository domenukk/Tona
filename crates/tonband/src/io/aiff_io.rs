use super::{
    AudioIoError, AudioSampleWriter, AudioSeek, AudioWrite, BitDepth, DitherType, PCM16_MAX,
    PCM16_MIN, SeekFrom,
};

/// Size of the COMM chunk data in bytes (channels + frames + `sample_size` + `sample_rate_extended`).
const COMM_CHUNK_DATA_SIZE: u32 = 18;

/// Size of the SSND chunk header fields (offset + `block_size`) in bytes.
const SSND_HEADER_FIELDS_SIZE: u32 = 8;

/// Size of the FORM header preamble: `FORM`(4) + size(4) + `AIFF`(4) = 12,
/// plus COMM chunk: `COMM`(4) + size(4) + data(18) = 26,
/// plus SSND chunk header: `SSND`(4) + size(4) + offset(4) + `block_size(4)` = 16.
/// Total fixed overhead before audio data = 54 bytes.
const AIFF_HEADER_SIZE: u32 = 54;

/// Maximum value for 24-bit signed PCM.
const PCM24_MAX: f32 = 8_388_607.0;

/// Minimum value for 24-bit signed PCM.
const PCM24_MIN: f32 = -8_388_608.0;

/// Divisor for converting a `u32` random value to a `[0, 1)` float range.
const RNG_DIVISOR: f64 = 4_294_967_295.0;

/// A generic AIFF (Audio Interchange File Format) file writer.
///
/// AIFF is a big-endian PCM audio format developed by Apple. This writer
/// supports 16-bit and 24-bit PCM encoding with optional dithering.
#[derive(Debug)]
pub struct AiffWriter<W: AudioWrite + AudioSeek> {
    writer: W,
    data_len: u32,
    sample_rate: u32,
    channels: u16,
    rng_state: u32,
    dither_type: DitherType,
    bit_depth: BitDepth,
    /// Per-channel error history for noise-shaping dither.
    pub(crate) error_history: alloc::vec::Vec<f32>,
}

impl<W: AudioWrite + AudioSeek> AudioSampleWriter for AiffWriter<W> {
    fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        self.write_samples(samples)
    }
    fn finalize(&mut self) -> Result<(), AudioIoError> {
        self.finalize()
    }
}

/// Converts a sample rate to an 80-bit IEEE 754 extended precision float.
///
/// The 80-bit extended format used in AIFF COMM chunks has:
/// - 1 bit sign
/// - 15 bits exponent (bias 16383)
/// - 64 bits mantissa (with explicit integer bit)
fn sample_rate_to_extended(rate: u32) -> [u8; 10] {
    if rate == 0 {
        return [0u8; 10];
    }

    let rate_f64 = f64::from(rate);
    let sign: u16 = 0; // Sample rates are always positive

    let mut mantissa = u64::from(rate);

    // Normalize: shift left until the MSB is in bit 63
    let exponent = if mantissa != 0 {
        let leading_zeros = mantissa.leading_zeros();
        // Exponent bias for 80-bit extended is 16383; unbiased exponent = integer_bits - 1.
        let integer_bits = 64 - leading_zeros;
        mantissa <<= leading_zeros;
        16383 + (integer_bits as u16) - 1
    } else {
        // Fallback: use f64 decomposition for safety
        let bits = rate_f64.to_bits();
        let f64_exp = ((bits >> 52) & 0x7FF) as i32 - 1023;
        let f64_mantissa = (bits & 0x000F_FFFF_FFFF_FFFF) | 0x0010_0000_0000_0000;
        mantissa = f64_mantissa << 11;
        (f64_exp + 16383) as u16
    };

    let exp_with_sign = (sign << 15) | exponent;

    let mut result = [0u8; 10];
    result[0..2].copy_from_slice(&exp_with_sign.to_be_bytes());
    result[2..10].copy_from_slice(&mantissa.to_be_bytes());
    result
}

impl<W: AudioWrite + AudioSeek> AiffWriter<W> {
    /// Creates a new AIFF writer consuming a generic writer.
    ///
    /// Only `BitDepth::Pcm16` and `BitDepth::Pcm24` are supported.
    /// `BitDepth::Float32` is not supported in standard AIFF format.
    ///
    /// # Errors
    /// Returns an error if the bit depth is unsupported or the header cannot be written.
    pub fn new(
        mut writer: W,
        sample_rate: u32,
        channels: u16,
        dither_type: DitherType,
        bit_depth: BitDepth,
    ) -> Result<Self, AudioIoError> {
        if bit_depth == BitDepth::Float32 {
            return Err(AudioIoError::Custom(
                "AIFF does not support Float32 bit depth; use Pcm16 or Pcm24",
            ));
        }

        // Write placeholder header (will be overwritten in finalize)
        let header = [0u8; AIFF_HEADER_SIZE as usize];
        writer.write_all(&header)?;
        Ok(Self {
            writer,
            data_len: 0,
            sample_rate,
            channels,
            rng_state: 1, // Initialize with non-zero seed
            dither_type,
            bit_depth,
            error_history: alloc::vec![0.0; channels as usize],
        })
    }

    /// Advances the LCG random number generator and returns the next value.
    const fn next_u32(&mut self) -> u32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        self.rng_state
    }

    /// Applies dithering to a base sample value and returns the dithered result.
    fn apply_dither(&mut self, base_val: f32, ch_idx: usize) -> f32 {
        match self.dither_type {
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
        }
    }

    /// Writes raw floating point samples (interleaved) as big-endian PCM.
    ///
    /// Samples are clamped to `[-1.0, 1.0]` and converted to the configured bit depth.
    ///
    /// # Errors
    /// Returns an error if the data cannot be written.
    pub fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        let bytes_per_sample: u32 = match self.bit_depth {
            BitDepth::Pcm16 => 2,
            BitDepth::Pcm24 => 3,
            BitDepth::Float32 => unreachable!("Float32 rejected in constructor"),
        };

        let mut ch = (self.data_len / bytes_per_sample) % u32::from(self.channels);

        for &sample in samples {
            let ch_idx = ch as usize;
            match self.bit_depth {
                BitDepth::Pcm16 => {
                    let s = sample.clamp(-1.0, 1.0);
                    let base_val = s * PCM16_MAX;
                    let s_scaled = self.apply_dither(base_val, ch_idx);

                    let val = s_scaled.clamp(PCM16_MIN, PCM16_MAX).round();
                    if self.dither_type == DitherType::NoiseShaping {
                        self.error_history[ch_idx] = s_scaled - val;
                    }

                    self.writer.write_all(&(val as i16).to_be_bytes())?;
                    self.data_len += 2;
                }
                BitDepth::Pcm24 => {
                    let s = sample.clamp(-1.0, 1.0);
                    let base_val = s * PCM24_MAX;
                    let s_scaled = self.apply_dither(base_val, ch_idx);

                    let val = s_scaled.clamp(PCM24_MIN, PCM24_MAX).round();
                    if self.dither_type == DitherType::NoiseShaping {
                        self.error_history[ch_idx] = s_scaled - val;
                    }

                    let bytes = (val as i32).to_be_bytes();
                    // Write the upper 3 bytes (big-endian: bytes[1..4] of a 4-byte i32)
                    self.writer.write_all(&bytes[1..4])?;
                    self.data_len += 3;
                }
                BitDepth::Float32 => unreachable!("Float32 rejected in constructor"),
            }
            ch = (ch + 1) % u32::from(self.channels);
        }
        Ok(())
    }

    /// Finalizes the AIFF header.
    ///
    /// MUST be called before dropping the writer to ensure a valid file.
    /// Writes the FORM, COMM, and SSND chunk headers.
    ///
    /// # Errors
    /// Returns an error if the header cannot be updated.
    pub fn finalize(&mut self) -> Result<(), AudioIoError> {
        self.writer.seek(SeekFrom::Start(0))?;

        let bits_per_sample: u16 = match self.bit_depth {
            BitDepth::Pcm16 => 16,
            BitDepth::Pcm24 => 24,
            BitDepth::Float32 => unreachable!("Float32 rejected in constructor"),
        };

        let bytes_per_sample = u32::from(bits_per_sample / 8);
        let num_sample_frames = self.data_len / (u32::from(self.channels) * bytes_per_sample);

        // FORM chunk: total file size minus 8 (FORM tag + size field)
        let form_size = AIFF_HEADER_SIZE - 8 + self.data_len;

        // SSND chunk size: audio data + 8 bytes for offset and block_size fields
        let ssnd_chunk_size = self.data_len + SSND_HEADER_FIELDS_SIZE;

        // -- FORM header --
        self.writer.write_all(b"FORM")?;
        self.writer.write_all(&form_size.to_be_bytes())?;
        self.writer.write_all(b"AIFF")?;

        // -- COMM chunk --
        self.writer.write_all(b"COMM")?;
        self.writer.write_all(&COMM_CHUNK_DATA_SIZE.to_be_bytes())?;
        self.writer
            .write_all(&(self.channels as i16).to_be_bytes())?;
        self.writer.write_all(&num_sample_frames.to_be_bytes())?;
        self.writer
            .write_all(&(bits_per_sample as i16).to_be_bytes())?;
        let sr_ext = sample_rate_to_extended(self.sample_rate);
        self.writer.write_all(&sr_ext)?;

        // -- SSND chunk --
        self.writer.write_all(b"SSND")?;
        self.writer.write_all(&ssnd_chunk_size.to_be_bytes())?;
        self.writer.write_all(&0u32.to_be_bytes())?; // offset
        self.writer.write_all(&0u32.to_be_bytes())?; // block_size

        self.writer.flush()?;
        Ok(())
    }

    /// Returns the inner writer, consuming this `AiffWriter`.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::{BitDepth, Cursor, DitherType};

    #[test]
    fn test_aiff_writer_pcm16_header() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer =
            AiffWriter::new(buffer, 44100, 2, DitherType::None, BitDepth::Pcm16).unwrap();

        // Write 100 stereo frames (200 samples)
        let input: alloc::vec::Vec<f32> = (0..200).map(|i| i as f32 / 200.0).collect();
        writer.write_samples(&input).unwrap();
        writer.finalize().unwrap();

        let vec = writer.into_inner().into_inner();

        // Verify FORM header
        assert_eq!(&vec[0..4], b"FORM", "Missing FORM tag");
        assert_eq!(&vec[8..12], b"AIFF", "Missing AIFF tag");

        // Verify COMM chunk
        assert_eq!(&vec[12..16], b"COMM", "Missing COMM tag");
        let comm_size = u32::from_be_bytes(vec[16..20].try_into().unwrap());
        assert_eq!(comm_size, 18, "COMM chunk size should be 18");

        let channels = i16::from_be_bytes(vec[20..22].try_into().unwrap());
        assert_eq!(channels, 2, "Channel count mismatch");

        let num_frames = u32::from_be_bytes(vec[22..26].try_into().unwrap());
        assert_eq!(num_frames, 100, "Frame count mismatch");

        let sample_size = i16::from_be_bytes(vec[26..28].try_into().unwrap());
        assert_eq!(sample_size, 16, "Sample size mismatch");

        // Verify SSND chunk
        assert_eq!(&vec[38..42], b"SSND", "Missing SSND tag");
        let ssnd_size = u32::from_be_bytes(vec[42..46].try_into().unwrap());
        // 200 samples * 2 bytes + 8 bytes (offset + block_size)
        assert_eq!(ssnd_size, 200 * 2 + 8, "SSND chunk size mismatch");

        // Verify total file size
        let form_size = u32::from_be_bytes(vec[4..8].try_into().unwrap());
        assert_eq!(
            form_size as usize + 8,
            vec.len(),
            "FORM size doesn't match actual file size"
        );
    }

    #[test]
    fn test_aiff_writer_pcm24_header() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer =
            AiffWriter::new(buffer, 48000, 1, DitherType::None, BitDepth::Pcm24).unwrap();

        let input: alloc::vec::Vec<f32> = (0..50).map(|i| i as f32 / 50.0).collect();
        writer.write_samples(&input).unwrap();
        writer.finalize().unwrap();

        let vec = writer.into_inner().into_inner();

        assert_eq!(&vec[0..4], b"FORM");
        assert_eq!(&vec[8..12], b"AIFF");
        assert_eq!(&vec[12..16], b"COMM");

        let sample_size = i16::from_be_bytes(vec[26..28].try_into().unwrap());
        assert_eq!(sample_size, 24);

        let num_frames = u32::from_be_bytes(vec[22..26].try_into().unwrap());
        assert_eq!(num_frames, 50);
    }

    #[test]
    fn test_aiff_writer_float32_rejected() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let result = AiffWriter::new(buffer, 44100, 2, DitherType::None, BitDepth::Float32);
        assert!(result.is_err(), "Float32 should be rejected for AIFF");
    }

    #[test]
    fn test_aiff_writer_noise_shaping() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer =
            AiffWriter::new(buffer, 44100, 1, DitherType::NoiseShaping, BitDepth::Pcm16).unwrap();

        let input = alloc::vec![0.0; 100];
        writer.write_samples(&input).unwrap();

        // Error history should be populated due to dither + error feedback
        let err = writer.error_history[0];
        assert!(err != 0.0, "Error history should be populated");

        writer.finalize().unwrap();
    }

    #[test]
    fn test_sample_rate_to_extended_44100() {
        let ext = sample_rate_to_extended(44100);
        // 44100 in 80-bit extended: exp = 0x400E, mantissa = 0xAC44 << 48
        assert_eq!(ext[0], 0x40, "Exponent high byte");
        assert_eq!(ext[1], 0x0E, "Exponent low byte");
        assert_eq!(ext[2], 0xAC, "Mantissa byte 0");
        assert_eq!(ext[3], 0x44, "Mantissa byte 1");
        // Remaining bytes should be zero
        for &b in &ext[4..10] {
            assert_eq!(b, 0, "Trailing mantissa bytes should be zero");
        }
    }

    #[test]
    fn test_sample_rate_to_extended_48000() {
        let ext = sample_rate_to_extended(48000);
        // 48000 = 0xBB80, 16 bits, exponent = 16383 + 15 = 0x400E
        assert_eq!(ext[0], 0x40);
        assert_eq!(ext[1], 0x0E);
        assert_eq!(ext[2], 0xBB);
        assert_eq!(ext[3], 0x80);
    }

    #[test]
    fn test_sample_rate_to_extended_zero() {
        let ext = sample_rate_to_extended(0);
        assert_eq!(ext, [0u8; 10]);
    }

    #[test]
    fn test_aiff_big_endian_sample_data() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer =
            AiffWriter::new(buffer, 44100, 1, DitherType::None, BitDepth::Pcm16).unwrap();

        // Write a single sample at max positive value
        writer.write_samples(&[1.0]).unwrap();
        writer.finalize().unwrap();

        let vec = writer.into_inner().into_inner();
        // Audio data starts after the 54-byte header
        let sample_bytes = &vec[54..56];
        let sample = i16::from_be_bytes(sample_bytes.try_into().unwrap());
        assert_eq!(sample, 32767, "Max positive sample should be 32767");
    }
}
