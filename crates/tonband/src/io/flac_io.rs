use alloc::vec::Vec;

use fast_rands::{Rand, StdRand};
use flacenc::{component::BitRepr, error::Verify};

use super::{
    AudioIoError, AudioSampleWriter, AudioSeek, AudioWrite, BitDepth, DitherType, PCM16_MAX,
    PCM16_MIN, PCM16_SCALE, SeekFrom,
};

/// Minimum supported FLAC sample rate in Hz (`flacenc` `STREAMINFO` verification lower bound).
pub const MIN_FLAC_SAMPLE_RATE_HZ: u32 = 1;
/// Maximum supported FLAC sample rate in Hz (`flacenc` `STREAMINFO` verification upper bound).
pub const MAX_FLAC_SAMPLE_RATE_HZ: u32 = 96_000;
/// Minimum supported FLAC channel count (`1` = mono).
pub const MIN_FLAC_CHANNELS: usize = 1;
/// Maximum supported FLAC channel count (`8` = 7.1 surround per RFC 9639).
pub const MAX_FLAC_CHANNELS: usize = 8;
/// Supported integer bits-per-sample values for lossless FLAC encoding.
pub const VALID_FLAC_BITS_PER_SAMPLE: [usize; 3] = [8, 16, 24];
/// Minimum FLAC specification block size in samples per channel (RFC 9639 §8.2).
pub const MIN_FLAC_SPEC_BLOCK_SIZE: usize = 16;
/// Maximum `flacenc` fixed block size in samples per channel.
pub const MAX_FLAC_SPEC_BLOCK_SIZE: usize = 32_767;
/// Upper bound on pre-allocated sample capacity in [`FlacWriter`] to prevent OOM on large inputs.
pub const MAX_INITIAL_FLAC_BUFFER_SAMPLES: usize = 65_536;

/// Maximum positive value for 24-bit signed PCM in FLAC encoding.
const PCM24_MAX: f32 = 8_388_607.0;
/// Minimum negative value for 24-bit signed PCM in FLAC encoding.
const PCM24_MIN: f32 = -8_388_608.0;
/// Divisor normalizing a `u32` RNG output into `[0.0, 1.0]`.
const RNG_DIVISOR: f64 = 4_294_967_295.0;
/// Deterministic initial seed for FLAC TPDF / noise-shaping dither generation.
const DEFAULT_FLAC_DITHER_SEED: u64 = 0x464C_4143_4454_4852;
const FLAC_BITS_PER_SAMPLE_8: usize = VALID_FLAC_BITS_PER_SAMPLE[0];
const FLAC_BITS_PER_SAMPLE_16: usize = VALID_FLAC_BITS_PER_SAMPLE[1];
const FLAC_BITS_PER_SAMPLE_24: usize = VALID_FLAC_BITS_PER_SAMPLE[2];
const FLAC_MIN_BLOCK_SIZE: usize = 32;
const FLAC_MIN_LPC_BLOCK_SIZE: usize = 64;
const FLAC_DEFAULT_BLOCK_SIZE: usize = 4_096;
/// Maximum fixed-LPC order for 24-bit stereo streams (25-bit side channel) so 16 consecutive
/// zigzagged differences (`<= 16 * 2^26 = 2^30`) never overflow `flacenc`'s `u32x16` Rice table.
const FLAC_SAFE_24BIT_FIXED_ORDER: usize = 1;
const FLAC_MAGIC: &[u8; 4] = b"fLaC";
const FLAC_STREAMINFO_BYTES: usize = 34;
const FLAC_HEADER_PREFIX_BYTES: u64 = 8;
const FLAC_LAST_STREAMINFO_BLOCK_HEADER: [u8; 4] = [0x80, 0x00, 0x00, FLAC_STREAMINFO_BYTES as u8];

#[inline]
const fn sanitize_flac_unit_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

pub(crate) fn build_verified_flac_encoder_config(
    block_size: usize,
    bits_per_sample: usize,
) -> Result<flacenc::error::Verified<flacenc::config::Encoder>, AudioIoError> {
    let mut config = flacenc::config::Encoder::default();
    config.block_size = block_size;
    config.subframe_coding.use_lpc = block_size >= FLAC_MIN_LPC_BLOCK_SIZE;
    // Use exact Rice bit counting rather than Laplacian `ApproxEnt` so discontinuous 24-bit
    // waveforms fall back to `Verbatim` instead of emitting multi-hundred-MiB unary quotients
    // that wrap the 24-bit `STREAMINFO.max_frame_size` header field.
    config.subframe_coding.fixed.order_sel = flacenc::config::OrderSel::BitCount;
    if bits_per_sample >= FLAC_BITS_PER_SAMPLE_24 {
        config.subframe_coding.fixed.max_order = FLAC_SAFE_24BIT_FIXED_ORDER;
    }
    config.into_verified().map_err(|(_cfg, err)| {
        crate::logging::error!("FLAC encoder config rejected: {err:?}");
        AudioIoError::Custom("FLAC config error")
    })
}

const fn validate_flac_stream_params(
    channels: usize,
    bits_per_sample: usize,
    sample_rate: u32,
    block_size: Option<usize>,
) -> Result<(), AudioIoError> {
    if channels < MIN_FLAC_CHANNELS || channels > MAX_FLAC_CHANNELS {
        return Err(AudioIoError::Custom("FLAC channels must be within 1..=8"));
    }
    if bits_per_sample != FLAC_BITS_PER_SAMPLE_8
        && bits_per_sample != FLAC_BITS_PER_SAMPLE_16
        && bits_per_sample != FLAC_BITS_PER_SAMPLE_24
    {
        return Err(AudioIoError::Custom(
            "FLAC bits_per_sample must be 8, 16, or 24",
        ));
    }
    if sample_rate < MIN_FLAC_SAMPLE_RATE_HZ || sample_rate > MAX_FLAC_SAMPLE_RATE_HZ {
        return Err(AudioIoError::Custom(
            "FLAC sample_rate must be within 1..=96000 Hz",
        ));
    }
    if let Some(bs) = block_size
        && (bs < MIN_FLAC_SPEC_BLOCK_SIZE || bs > MAX_FLAC_SPEC_BLOCK_SIZE)
    {
        return Err(AudioIoError::Custom(
            "FLAC block_size must be within 16..=32767",
        ));
    }
    Ok(())
}

/// Encodes interleaved signed integer PCM samples into an RFC 9639 fixed-blocksize `flacenc`
/// [`Stream`](flacenc::component::Stream) with overflow-safe 24-bit Rice bit-counting and
/// compliant `STREAMINFO` `min_block_size == max_block_size`.
///
/// # Errors
///
/// Returns [`AudioIoError::Custom`] if format parameters are out of range (`channels` outside
/// `1..=8`, `bits_per_sample` not in `{8, 16, 24}`, `sample_rate` outside `1..=96_000` Hz,
/// `block_size` outside `16..=32_767`), configuration verification fails, frame encoding fails,
/// or `STREAMINFO` header finalization fails.
pub(crate) fn encode_fixed_flac_stream(
    interleaved_samples: &[i32],
    channels: usize,
    bits_per_sample: usize,
    sample_rate: u32,
    block_size: Option<usize>,
) -> Result<flacenc::component::Stream, AudioIoError> {
    validate_flac_stream_params(channels, bits_per_sample, sample_rate, block_size)?;
    if interleaved_samples.is_empty() || !interleaved_samples.len().is_multiple_of(channels) {
        return Err(AudioIoError::Custom(
            "FLAC requires non-empty channel-aligned PCM",
        ));
    }
    let total_frames = interleaved_samples.len() / channels;
    let effective_block_size = block_size.unwrap_or_else(|| {
        if total_frames >= FLAC_MIN_BLOCK_SIZE * 2 {
            (total_frames / 2).min(FLAC_DEFAULT_BLOCK_SIZE)
        } else {
            FLAC_MIN_BLOCK_SIZE
        }
    });

    let verified = build_verified_flac_encoder_config(effective_block_size, bits_per_sample)?;

    let source = flacenc::source::MemSource::from_samples(
        interleaved_samples,
        channels,
        bits_per_sample,
        sample_rate as usize,
    );
    let mut stream = flacenc::encode_with_fixed_block_size(&verified, source, verified.block_size)
        .map_err(|err| {
            crate::logging::error!("FLAC frame encoding failed: {err:?}");
            AudioIoError::Custom("FLAC encode failed")
        })?;
    // Per RFC 9639 §8.2, fixed-blocksize streams report `min_block_size == max_block_size`
    // (excluding a shorter final frame); `flacenc` lowers `min_block_size` to the final frame.
    stream
        .stream_info_mut()
        .set_block_sizes(verified.block_size, verified.block_size)
        .map_err(|err| {
            crate::logging::error!("FLAC STREAMINFO block size fixup failed: {err:?}");
            AudioIoError::Custom("FLAC STREAMINFO block size error")
        })?;
    Ok(stream)
}

/// Encodes interleaved signed integer PCM samples into a standalone RFC 9639 fixed-blocksize
/// FLAC (`fLaC`) byte vector with overflow-safe 24-bit Rice bit-counting.
///
/// # Errors
///
/// Returns [`AudioIoError::Custom`] if FLAC encoding or bitstream serialization fails.
pub fn encode_fixed_flac_bytes(
    interleaved_samples: &[i32],
    channels: usize,
    bits_per_sample: usize,
    sample_rate: u32,
    block_size: Option<usize>,
) -> Result<Vec<u8>, AudioIoError> {
    let stream = encode_fixed_flac_stream(
        interleaved_samples,
        channels,
        bits_per_sample,
        sample_rate,
        block_size,
    )?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|err| {
        crate::logging::error!("FLAC stream serialization failed: {err:?}");
        AudioIoError::Custom("FLAC stream write failed")
    })?;
    Ok(sink.as_slice().to_vec())
}

struct FlacStreamState {
    config: flacenc::error::Verified<flacenc::config::Encoder>,
    framebuf: flacenc::source::FrameBuf,
    context: flacenc::source::Context,
    stream_info: flacenc::component::StreamInfo,
    stream_info_offset: u64,
    block_size: usize,
    frame_number: usize,
}

impl core::fmt::Debug for FlacStreamState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FlacStreamState")
            .field("stream_info_offset", &self.stream_info_offset)
            .field("block_size", &self.block_size)
            .field("frame_number", &self.frame_number)
            .field("total_samples", &self.context.total_samples())
            .finish_non_exhaustive()
    }
}

/// A constant-memory streaming FLAC file writer using `flacenc` in pure Rust, supporting 16-bit
/// and 24-bit lossless PCM across `1..=8` channels and `1..=96_000` Hz.
///
/// Encodes each `4_096`-frame block directly to the underlying writer as samples arrive (keeping
/// RAM bounded to a single block) and seeks back on [`Self::finalize`] to patch the 34-byte
/// `STREAMINFO` header (`total_samples`, incremental MD5 digest, and `min`/`max` frame sizes).
#[derive(Debug)]
pub struct FlacWriter<W: AudioWrite + AudioSeek> {
    writer: Option<W>,
    sample_rate: u32,
    channels: u16,
    buffer: Vec<i32>,
    stream_state: Option<FlacStreamState>,
    rng: StdRand,
    dither_type: DitherType,
    bit_depth: BitDepth,
    finalized: bool,
    pub(crate) error_history: Vec<f32>,
}

impl<W: AudioWrite + AudioSeek> AudioSampleWriter for FlacWriter<W> {
    fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        self.write_samples(samples)
    }
    fn finalize(&mut self) -> Result<(), AudioIoError> {
        self.finalize()
    }
}

impl<W: AudioWrite + AudioSeek> FlacWriter<W> {
    /// Creates a new 16-bit FLAC writer (legacy convenience constructor).
    ///
    /// # Errors
    ///
    /// Returns an [`AudioIoError`] if `channels` is outside `1..=8` or `sample_rate` is outside
    /// `1..=96_000` Hz.
    pub fn new(
        writer: W,
        sample_rate: u32,
        channels: u16,
        dither_type: DitherType,
    ) -> Result<Self, AudioIoError> {
        Self::new_with_bit_depth(writer, sample_rate, channels, dither_type, BitDepth::Pcm16)
    }

    /// Creates a new FLAC writer with an explicit [`BitDepth`] (`16`-bit for [`BitDepth::Pcm16`],
    /// `24`-bit Hi-Def lossless integer PCM for [`BitDepth::Pcm24`] and [`BitDepth::Float32`]).
    ///
    /// # Errors
    ///
    /// Returns an [`AudioIoError`] if `channels` is outside `1..=8` or `sample_rate` is outside
    /// `1..=96_000` Hz.
    pub fn new_with_bit_depth(
        writer: W,
        sample_rate: u32,
        channels: u16,
        dither_type: DitherType,
        bit_depth: BitDepth,
    ) -> Result<Self, AudioIoError> {
        let ch_usize = usize::from(channels);
        let bits = match bit_depth {
            BitDepth::Pcm16 => FLAC_BITS_PER_SAMPLE_16,
            BitDepth::Pcm24 | BitDepth::Float32 => FLAC_BITS_PER_SAMPLE_24,
        };
        validate_flac_stream_params(ch_usize, bits, sample_rate, None)?;
        let initial_capacity = FLAC_DEFAULT_BLOCK_SIZE
            .saturating_mul(ch_usize)
            .min(MAX_INITIAL_FLAC_BUFFER_SAMPLES);
        Ok(Self {
            writer: Some(writer),
            sample_rate,
            channels,
            buffer: Vec::with_capacity(initial_capacity),
            stream_state: None,
            rng: StdRand::with_seed(DEFAULT_FLAC_DITHER_SEED),
            dither_type,
            bit_depth,
            finalized: false,
            error_history: alloc::vec![0.0; ch_usize],
        })
    }

    fn next_u32(&mut self) -> u32 {
        self.rng.next() as u32
    }

    /// Returns the encoded integer bits-per-sample (`16` or `24`).
    #[must_use]
    pub const fn bits_per_sample(&self) -> usize {
        match self.bit_depth {
            BitDepth::Pcm16 => FLAC_BITS_PER_SAMPLE_16,
            BitDepth::Pcm24 | BitDepth::Float32 => FLAC_BITS_PER_SAMPLE_24,
        }
    }

    fn ensure_stream_state(&mut self, block_size: usize) -> Result<(), AudioIoError> {
        if self.stream_state.is_some() {
            return Ok(());
        }
        let ch_count = usize::from(self.channels);
        let bits = self.bits_per_sample();
        let Some(ref mut writer) = self.writer else {
            return Err(AudioIoError::Custom("FLAC writer sink missing"));
        };
        let config = build_verified_flac_encoder_config(block_size, bits)?;
        let framebuf =
            flacenc::source::FrameBuf::with_size(ch_count, block_size).map_err(|err| {
                crate::logging::error!("FLAC FrameBuf allocation failed: {err:?}");
                AudioIoError::Custom("FLAC FrameBuf error")
            })?;
        let context = flacenc::source::Context::new(bits, ch_count);
        let mut stream_info =
            flacenc::component::StreamInfo::new(self.sample_rate as usize, ch_count, bits)
                .map_err(|err| {
                    crate::logging::error!("FLAC StreamInfo init failed: {err:?}");
                    AudioIoError::Custom("FLAC StreamInfo error")
                })?;
        stream_info
            .set_block_sizes(block_size, block_size)
            .map_err(|err| {
                crate::logging::error!("FLAC StreamInfo block size init failed: {err:?}");
                AudioIoError::Custom("FLAC STREAMINFO block size error")
            })?;

        let start_pos = writer.seek(SeekFrom::Current(0))?;
        writer.write_all(FLAC_MAGIC)?;
        writer.write_all(&FLAC_LAST_STREAMINFO_BLOCK_HEADER)?;
        writer.write_all(&[0u8; FLAC_STREAMINFO_BYTES])?;

        self.stream_state = Some(FlacStreamState {
            config,
            framebuf,
            context,
            stream_info,
            stream_info_offset: start_pos.saturating_add(FLAC_HEADER_PREFIX_BYTES),
            block_size,
            frame_number: 0,
        });
        Ok(())
    }

    fn flush_buffered_block(&mut self, init_block_size: usize) -> Result<(), AudioIoError> {
        use flacenc::source::Fill;

        if self.buffer.is_empty() {
            return Ok(());
        }
        let ch_count = usize::from(self.channels);
        if !self.buffer.len().is_multiple_of(ch_count) {
            return Err(AudioIoError::Custom(
                "FLAC requires non-empty channel-aligned PCM",
            ));
        }
        self.ensure_stream_state(init_block_size)?;
        let Some(ref mut writer) = self.writer else {
            return Err(AudioIoError::Custom("FLAC writer sink missing"));
        };
        let Some(ref mut state) = self.stream_state else {
            return Err(AudioIoError::Custom("FLAC stream state missing"));
        };
        state
            .framebuf
            .fill_interleaved(&self.buffer)
            .map_err(|err| {
                crate::logging::error!("FLAC framebuf fill failed: {err:?}");
                AudioIoError::Custom("FLAC encode failed")
            })?;
        state
            .context
            .fill_interleaved(&self.buffer)
            .map_err(|err| {
                crate::logging::error!("FLAC context MD5 fill failed: {err:?}");
                AudioIoError::Custom("FLAC encode failed")
            })?;
        let frame = flacenc::encode_fixed_size_frame(
            &state.config,
            &state.framebuf,
            state.frame_number,
            &state.stream_info,
        )
        .map_err(|err| {
            crate::logging::error!("FLAC frame encoding failed: {err:?}");
            AudioIoError::Custom("FLAC encode failed")
        })?;
        state.stream_info.update_frame_info(&frame);
        let mut sink = flacenc::bitsink::ByteSink::new();
        frame.write(&mut sink).map_err(|err| {
            crate::logging::error!("FLAC frame serialization failed: {err:?}");
            AudioIoError::Custom("FLAC stream write failed")
        })?;
        writer.write_all(sink.as_slice())?;
        state.frame_number = state.frame_number.saturating_add(1);
        self.buffer.clear();
        Ok(())
    }

    /// Quantizes and streams floating-point samples in bounded `4_096`-frame blocks, sanitizing
    /// non-finite values (`NaN`, `±Infinity`) to `0.0` before clamping and dithering.
    ///
    /// # Errors
    ///
    /// Returns an [`AudioIoError`] if the stream has already been finalized, encoding fails, or
    /// writing to the underlying sink fails.
    pub fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        if self.finalized {
            return Err(AudioIoError::Custom("FLAC writer is already finalized"));
        }
        let ch_count = usize::from(self.channels);
        let block_samples = FLAC_DEFAULT_BLOCK_SIZE.saturating_mul(ch_count);
        let (scale, min_val, max_val) = match self.bit_depth {
            BitDepth::Pcm16 => (PCM16_SCALE, PCM16_MIN, PCM16_MAX),
            BitDepth::Pcm24 | BitDepth::Float32 => (PCM24_MAX, PCM24_MIN, PCM24_MAX),
        };
        let mut ch = self.buffer.len() % ch_count;
        for &sample in samples {
            let s = sanitize_flac_unit_sample(sample);
            let base_val = s * scale;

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
                    base_val + dither + self.error_history[ch]
                }
            };

            let val = s_scaled.clamp(min_val, max_val).round();
            if self.dither_type == DitherType::NoiseShaping {
                self.error_history[ch] = s_scaled - val;
            }

            self.buffer.push(val as i32);
            ch = (ch + 1) % ch_count;
            if self.buffer.len() == block_samples {
                self.flush_buffered_block(FLAC_DEFAULT_BLOCK_SIZE)?;
            }
        }
        Ok(())
    }

    /// Finalizes the FLAC stream by flushing any trailing partial block, seeking back to patch
    /// the 34-byte `STREAMINFO` metadata block, and flushing the underlying writer.
    ///
    /// Idempotent: once a non-empty stream has been finalized, repeated calls succeed as no-ops
    /// without emitting duplicate concatenated `fLaC` streams.
    ///
    /// # Errors
    ///
    /// Returns an [`AudioIoError`] if FLAC encoding fails or the underlying writer returns an
    /// I/O error while seeking or flushing the encoded stream.
    pub fn finalize(&mut self) -> Result<(), AudioIoError> {
        if self.finalized || (self.stream_state.is_none() && self.buffer.is_empty()) {
            return Ok(());
        }
        if !self.buffer.is_empty() {
            let ch_count = usize::from(self.channels);
            if !self.buffer.len().is_multiple_of(ch_count) {
                return Err(AudioIoError::Custom(
                    "FLAC requires non-empty channel-aligned PCM",
                ));
            }
            let total_frames = self.buffer.len() / ch_count;
            let init_block_size = total_frames.clamp(FLAC_MIN_BLOCK_SIZE, FLAC_DEFAULT_BLOCK_SIZE);
            self.flush_buffered_block(init_block_size)?;
        }
        let Some(ref mut state) = self.stream_state else {
            return Ok(());
        };
        let Some(ref mut writer) = self.writer else {
            return Ok(());
        };
        // Per RFC 9639 §8.2, fixed-blocksize streams report `min_block_size == max_block_size`
        // (excluding a shorter final frame); `update_frame_info` lowers `min_block_size` to the
        // trailing partial frame.
        state
            .stream_info
            .set_block_sizes(state.block_size, state.block_size)
            .map_err(|err| {
                crate::logging::error!("FLAC STREAMINFO block size fixup failed: {err:?}");
                AudioIoError::Custom("FLAC STREAMINFO block size error")
            })?;
        state
            .stream_info
            .set_md5_digest(&state.context.md5_digest());
        state
            .stream_info
            .set_total_samples(state.context.total_samples());

        let mut info_sink = flacenc::bitsink::ByteSink::new();
        state.stream_info.write(&mut info_sink).map_err(|err| {
            crate::logging::error!("FLAC STREAMINFO serialization failed: {err:?}");
            AudioIoError::Custom("FLAC stream write failed")
        })?;
        let info_bytes = info_sink.as_slice();
        if info_bytes.len() != FLAC_STREAMINFO_BYTES {
            return Err(AudioIoError::Custom("FLAC STREAMINFO length mismatch"));
        }

        let end_pos = writer.seek(SeekFrom::Current(0))?;
        let _header_pos = writer.seek(SeekFrom::Start(state.stream_info_offset))?;
        writer.write_all(info_bytes)?;
        let _restored_pos = writer.seek(SeekFrom::Start(end_pos))?;
        writer.flush()?;
        self.finalized = true;
        Ok(())
    }

    /// Consumes the `FlacWriter` and returns `Some(writer)` containing the underlying sink
    /// (retained both before and after [`Self::finalize`]).
    pub fn into_inner(self) -> Option<W> {
        self.writer
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::io::{Cursor, WavReader};

    #[test]
    fn test_flac_writer_basic_16bit_and_24bit() {
        let buffer = Cursor::new(Vec::new());
        let mut writer = FlacWriter::new(buffer, 44_100, 2, DitherType::None).unwrap();

        let mut input_samples = Vec::new();
        // Use a frame count not divisible by the block size (10_000 % 4_096 == 1_808) so a
        // trailing partial frame exercises RFC 9639 §8.2 fixed-blocksize STREAMINFO compliance.
        for i in 0..10_000 {
            let phase = (i % 100) as f32 / 100.0;
            input_samples.push(phase);
            input_samples.push(-phase);
        }

        writer.write_samples(&input_samples).unwrap();
        writer.finalize().unwrap();

        let out_bytes = writer.into_inner().unwrap().into_inner();
        assert_eq!(&out_bytes[0..4], b"fLaC");
        assert!(
            out_bytes.len() > 40,
            "Encoded FLAC must be at least headers long"
        );
        let decoded16 = WavReader::from_bytes(&out_bytes).unwrap();
        assert_eq!(decoded16.sample_rate, 44_100);
        assert_eq!(decoded16.read_samples().len(), input_samples.len());

        let buf24 = Cursor::new(Vec::new());
        let mut writer24 =
            FlacWriter::new_with_bit_depth(buf24, 48_000, 2, DitherType::Tpdf, BitDepth::Pcm24)
                .unwrap();
        writer24.write_samples(&input_samples).unwrap();
        writer24.finalize().unwrap();
        let bytes24 = writer24.into_inner().unwrap().into_inner();
        assert_eq!(&bytes24[0..4], b"fLaC");
        // Discontinuous 24-bit sawtooth must stay bounded near verbatim size (60 KB), never
        // exploding via ApproxEnt Rice unary quotients.
        assert!(
            bytes24.len() < 120_000,
            "24-bit sawtooth FLAC bloated to {} bytes",
            bytes24.len()
        );
        let bps = (((bytes24[20] & 0x01) << 4) | (bytes24[21] >> 4)) + 1;
        assert_eq!(bps, 24);
        let decoded24 = WavReader::from_bytes(&bytes24).unwrap();
        assert_eq!(decoded24.sample_rate, 48_000);
        assert_eq!(decoded24.read_samples().len(), input_samples.len());

        // Adversarial 24-bit full-scale anti-phase Nyquist square wave (25-bit side channel).
        let mut nyquist = Vec::with_capacity(8_202);
        for i in 0..4_101 {
            let s = if i % 2 == 0 { 1.0_f32 } else { -1.0_f32 };
            nyquist.push(s);
            nyquist.push(-s);
        }
        let mut nyq_writer = FlacWriter::new_with_bit_depth(
            Cursor::new(Vec::new()),
            48_000,
            2,
            DitherType::None,
            BitDepth::Pcm24,
        )
        .unwrap();
        nyq_writer.write_samples(&nyquist).unwrap();
        nyq_writer.finalize().unwrap();
        let nyq_bytes = nyq_writer.into_inner().unwrap().into_inner();
        assert!(
            nyq_bytes.len() < 60_000,
            "nyquist 24-bit size={}",
            nyq_bytes.len()
        );
        let nyq_dec = WavReader::from_bytes(&nyq_bytes).unwrap();
        assert_eq!(nyq_dec.read_samples().len(), nyquist.len());
    }

    #[test]
    fn test_flac_bounds_validation_no_panic_no_oom_and_96khz_roundtrip() {
        let frames = 256usize;
        let stereo_pcm: Vec<i32> = (0..(frames * 2))
            .map(|i| ((i as i32 % 64) - 32) * 256)
            .collect();

        // Reject unsupported bits_per_sample cleanly without shift panics.
        for bad_bps in [0_usize, 12, 32, 64] {
            assert!(
                encode_fixed_flac_bytes(&stereo_pcm, 2, bad_bps, 48_000, None).is_err(),
                "expected Err for bits_per_sample={bad_bps}"
            );
        }

        // Reject out-of-range channel counts cleanly.
        for bad_ch in [0_usize, 9] {
            let aligned_len = frames * bad_ch.max(1);
            let buf = alloc::vec![0_i32; aligned_len];
            assert!(
                encode_fixed_flac_bytes(&buf, bad_ch, 16, 48_000, None).is_err(),
                "expected Err for channels={bad_ch}"
            );
            assert!(
                FlacWriter::new_with_bit_depth(
                    Cursor::new(Vec::new()),
                    48_000,
                    bad_ch as u16,
                    DitherType::None,
                    BitDepth::Pcm16,
                )
                .is_err(),
                "FlacWriter must reject channels={bad_ch}"
            );
        }

        // Reject out-of-range sample rates cleanly with zero OOM on u32::MAX.
        for bad_sr in [0_u32, 96_001, 192_000, u32::MAX] {
            assert!(
                encode_fixed_flac_bytes(&stereo_pcm, 2, 16, bad_sr, None).is_err(),
                "expected Err for sample_rate={bad_sr}"
            );
            assert!(
                FlacWriter::new_with_bit_depth(
                    Cursor::new(Vec::new()),
                    bad_sr,
                    2,
                    DitherType::None,
                    BitDepth::Pcm24,
                )
                .is_err(),
                "FlacWriter must reject sample_rate={bad_sr} without OOM"
            );
        }

        // Reject out-of-range explicit block sizes.
        for bad_bs in [Some(8_usize), Some(16_usize), Some(65_535_usize)] {
            assert!(
                encode_fixed_flac_bytes(&stereo_pcm, 2, 16, 48_000, bad_bs).is_err(),
                "expected Err for block_size={bad_bs:?}"
            );
        }

        // Cap initial buffer allocation even at maximum valid 96 kHz x 8 ch (= 768_000 > 65_536).
        let max_cfg_writer = FlacWriter::new_with_bit_depth(
            Cursor::new(Vec::new()),
            MAX_FLAC_SAMPLE_RATE_HZ,
            MAX_FLAC_CHANNELS as u16,
            DitherType::None,
            BitDepth::Pcm16,
        )
        .expect("96 kHz 8-ch writer must construct");
        assert!(max_cfg_writer.buffer.capacity() <= MAX_INITIAL_FLAC_BUFFER_SAMPLES);

        // Valid round-trip encode + decode at 96_000 Hz across 8-bit, 16-bit, and 24-bit.
        for &bps in &VALID_FLAC_BITS_PER_SAMPLE {
            let max_amp = ((1_i32 << (bps - 1)) - 1) / 2;
            let samples_96k: Vec<i32> = (0..frames)
                .flat_map(|i| {
                    let phase = core::f32::consts::TAU * 440.0 * (i as f32)
                        / (MAX_FLAC_SAMPLE_RATE_HZ as f32);
                    let l = (libm::sinf(phase) * (max_amp as f32)).round() as i32;
                    let r = (libm::cosf(phase) * (max_amp as f32)).round() as i32;
                    [l, r]
                })
                .collect();
            let encoded =
                encode_fixed_flac_bytes(&samples_96k, 2, bps, MAX_FLAC_SAMPLE_RATE_HZ, None)
                    .unwrap_or_else(|e| panic!("96 kHz {bps}-bit encode failed: {e}"));
            assert_eq!(&encoded[..4], b"fLaC");
            let header_bps = usize::from(((encoded[20] & 0x01) << 4) | (encoded[21] >> 4)) + 1;
            assert_eq!(header_bps, bps);
            let decoded = WavReader::from_bytes(&encoded)
                .unwrap_or_else(|e| panic!("96 kHz {bps}-bit decode failed: {e}"));
            assert_eq!(decoded.sample_rate, MAX_FLAC_SAMPLE_RATE_HZ);
            assert_eq!(decoded.channels, 2);
            let roundtrip = decoded.read_samples();
            assert_eq!(roundtrip.len(), frames * 2);
            let scale = (1_i32 << (bps - 1)) as f32;
            let tol = 1.5 / scale;
            for (idx, (&orig_i, &dec_f)) in samples_96k.iter().zip(roundtrip.iter()).enumerate() {
                let expected_f = (orig_i as f32) / scale;
                assert!(
                    (dec_f - expected_f).abs() <= tol,
                    "96 kHz {bps}-bit sample mismatch at {idx}: got {dec_f}, expected {expected_f}"
                );
            }
        }
    }

    #[test]
    fn test_flac_writer_nan_noise_shaping_guard_and_idempotent_finalize() {
        let mut writer = FlacWriter::new_with_bit_depth(
            Cursor::new(Vec::new()),
            48_000,
            2,
            DitherType::NoiseShaping,
            BitDepth::Pcm16,
        )
        .expect("create noise-shaping FLAC writer");

        // Finalizing an empty buffer is a safe no-op and still accepts samples afterward.
        writer.finalize().expect("empty finalize no-op");

        let mut samples = alloc::vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN,];
        for i in 0..256 {
            let v = if i % 2 == 0 { 0.5_f32 } else { -0.5_f32 };
            samples.push(v);
            samples.push(-v);
        }
        writer
            .write_samples(&samples)
            .expect("write samples with NaN/Inf");
        assert!(
            writer.error_history.iter().all(|e| e.is_finite()),
            "NoiseShaping error_history poisoned by non-finite input: {:?}",
            writer.error_history
        );

        writer.finalize().expect("first finalize");
        writer
            .finalize()
            .expect("second finalize must be idempotent");
        writer
            .finalize()
            .expect("third finalize must be idempotent");
        assert!(
            writer.write_samples(&[0.25, -0.25]).is_err(),
            "write_samples after finalize must fail cleanly"
        );

        let bytes = writer
            .into_inner()
            .expect("into_inner retains writer after finalize")
            .into_inner();
        assert_eq!(&bytes[..4], b"fLaC");
        let magic_hits = bytes.windows(4).filter(|w| *w == b"fLaC").count();
        assert_eq!(
            magic_hits, 1,
            "repeated finalize must not emit duplicate fLaC headers"
        );

        let decoded = WavReader::from_bytes(&bytes).expect("decode finalized FLAC");
        let pcm = decoded.read_samples();
        assert_eq!(pcm.len(), samples.len());
        assert!(pcm[0].abs() < 1.0e-3 && pcm[1].abs() < 1.0e-3);
        assert!(
            (pcm[4] - 0.5).abs() < 1.0e-3,
            "post-NaN sample corrupted: {}",
            pcm[4]
        );
        assert!(
            (pcm[5] - (-0.5)).abs() < 1.0e-3,
            "post-Inf sample corrupted: {}",
            pcm[5]
        );
    }

    #[test]
    fn test_flac_writer_streams_constant_memory_across_multiple_blocks() {
        let channels = 2u16;
        let ch = usize::from(channels);
        let total_frames = 22_000usize; // > 5 blocks of 4_096 frames + trailing partial block
        let mut writer = FlacWriter::new_with_bit_depth(
            Cursor::new(Vec::new()),
            48_000,
            channels,
            DitherType::None,
            BitDepth::Pcm16,
        )
        .expect("create streaming FLAC writer");

        let mut all_samples = Vec::with_capacity(total_frames * ch);
        let chunk_frames = 1_000usize;
        for chunk_start in (0..total_frames).step_by(chunk_frames) {
            let chunk_end = (chunk_start + chunk_frames).min(total_frames);
            let mut chunk = Vec::with_capacity((chunk_end - chunk_start) * ch);
            for f in chunk_start..chunk_end {
                let phase = core::f32::consts::TAU * 330.0 * (f as f32) / 48_000.0;
                let s = libm::sinf(phase) * 0.65;
                chunk.push(s);
                chunk.push(-s);
            }
            all_samples.extend_from_slice(&chunk);
            writer.write_samples(&chunk).expect("write streaming chunk");
            assert!(
                writer.buffer.len() < FLAC_DEFAULT_BLOCK_SIZE * ch,
                "FlacWriter buffered {} samples (>= 1 block {})",
                writer.buffer.len(),
                FLAC_DEFAULT_BLOCK_SIZE * ch
            );
            assert!(
                writer.buffer.capacity() <= FLAC_DEFAULT_BLOCK_SIZE * ch,
                "FlacWriter capacity grew to {} (> 1 block)",
                writer.buffer.capacity()
            );
        }

        // Underlying sink already received encoded frames before finalize().
        let mid_bytes = writer
            .writer
            .as_mut()
            .expect("writer present")
            .seek(SeekFrom::Current(0))
            .expect("seek current");
        assert!(
            mid_bytes > 42,
            "Expected frames streamed before finalize(), got {mid_bytes} bytes"
        );

        writer.finalize().expect("finalize streaming FLAC");
        let out = writer.into_inner().expect("inner writer").into_inner();
        assert_eq!(&out[0..4], b"fLaC");
        let min_bs = u16::from_be_bytes([out[8], out[9]]) as usize;
        let max_bs = u16::from_be_bytes([out[10], out[11]]) as usize;
        assert_eq!(min_bs, FLAC_DEFAULT_BLOCK_SIZE);
        assert_eq!(max_bs, FLAC_DEFAULT_BLOCK_SIZE);
        let header_total_samples = ((u64::from(out[21] & 0x0F)) << 32)
            | u64::from(u32::from_be_bytes([out[22], out[23], out[24], out[25]]));
        assert_eq!(header_total_samples, total_frames as u64);
        assert!(
            out[26..42].iter().any(|&b| b != 0),
            "STREAMINFO MD5 digest must be populated"
        );

        let decoded = WavReader::from_bytes(&out)
            .expect("decode streamed FLAC")
            .into_samples();
        assert_eq!(decoded.len(), all_samples.len());
        for (i, (&got, &want)) in decoded.iter().zip(all_samples.iter()).enumerate() {
            assert!(
                (got - want).abs() < 1.0e-3,
                "Streamed FLAC sample mismatch at {i}: got {got}, want {want}"
            );
        }
    }
}
