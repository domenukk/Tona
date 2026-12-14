#[cfg(not(feature = "ogg"))]
use crate::io::NotImplementedError;
use crate::io::{AudioIoError, AudioSampleWriter, AudioSeek, AudioWrite, DitherType};
#[cfg(all(feature = "ogg", feature = "flacenc"))]
use crate::io::{PCM16_MAX, PCM16_MIN, PCM16_SCALE, StdIoWriteWrapper, crc8, crc16, utf8_encode};

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_MIN_SAMPLE_RATE: u32 = 1;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_MAX_SAMPLE_RATE: u32 = 96_000;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_MIN_CHANNELS: u16 = 1;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_MAX_CHANNELS: u16 = 8;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_BITS_PER_SAMPLE: usize = 16;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_DEFAULT_BLOCK_SIZE: usize = 4096;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_HEADER_PACKET_SIZE: usize = 51;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_STREAMINFO_LEN: usize = 34;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_PACKET_TYPE: u8 = 0x7F;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_MAPPING_MAJOR: u8 = 1;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_MAPPING_MINOR: u8 = 0;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_LAST_STREAMINFO_FLAG: u8 = 0x80;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const OGG_FLAC_SERIAL: u32 = 0xDEAD_BEEF;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const RNG_DIVISOR: f64 = 4_294_967_295.0;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const FLAC_SYNC_BYTE_0: u8 = 0xFF;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const FLAC_SYNC_BYTE_1_MASK: u8 = 0xFE;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const FLAC_SYNC_BYTE_1_EXPECTED: u8 = 0xF8;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const FLAC_MIN_FRAME_BYTES: usize = 8;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
const UTF8_MAX_FRAME_NUMBER: usize = 0x001F_FFFF;

#[cfg(all(feature = "ogg", feature = "flacenc"))]
struct OggFlacStreamState {
    config: flacenc::error::Verified<flacenc::config::Encoder>,
    framebuf: flacenc::source::FrameBuf,
    stream_info: flacenc::component::StreamInfo,
    frame_number: usize,
    absgp: u64,
    pending_packet: Option<(alloc::vec::Vec<u8>, u64)>,
}

/// A constant-memory streaming writer for Ogg-encapsulated compressed FLAC audio streams
/// (Ogg-FLAC mapping v1.0).
///
/// Supports arbitrary standard sample rates (`1..=96_000` Hz) and channel layouts (`1..=8`,
/// including mono and stereo) with real `flacenc` LPC compression muxed incrementally into Ogg
/// pages in `4_096`-frame blocks (keeping RAM bounded to one PCM block plus one pending packet).
#[cfg(all(feature = "ogg", feature = "flacenc"))]
pub struct OggWriter<W: AudioWrite + AudioSeek> {
    packet_writer: ogg::PacketWriter<'static, StdIoWriteWrapper<W>>,
    sample_rate: u32,
    channels: u16,
    serial: u32,
    samples: alloc::vec::Vec<i32>,
    stream_state: Option<OggFlacStreamState>,
    rng_state: u32,
    dither_type: DitherType,
    finalized: bool,
    pub(crate) error_history: alloc::vec::Vec<f32>,
}

#[cfg(all(feature = "ogg", feature = "flacenc"))]
impl<W: AudioWrite + AudioSeek> AudioSampleWriter for OggWriter<W> {
    fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        self.write_samples(samples)
    }
    fn finalize(&mut self) -> Result<(), AudioIoError> {
        self.finalize()
    }
}

#[cfg(all(feature = "ogg", feature = "flacenc"))]
impl<W: AudioWrite + AudioSeek> core::fmt::Debug for OggWriter<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OggWriter")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("buffered_samples", &self.samples.len())
            .field("serial", &self.serial)
            .field("finalized", &self.finalized)
            .finish_non_exhaustive()
    }
}

/// Builds the 51-byte Ogg-FLAC v1.0 identification packet wrapping a 34-byte native `STREAMINFO`.
#[cfg(all(feature = "ogg", feature = "flacenc"))]
fn build_ogg_flac_header_packet(
    stream_info_bytes: &[u8],
) -> Result<alloc::vec::Vec<u8>, AudioIoError> {
    if stream_info_bytes.len() != OGG_FLAC_STREAMINFO_LEN {
        crate::logging::error!(
            "Invalid FLAC STREAMINFO length: expected {OGG_FLAC_STREAMINFO_LEN}, got {}",
            stream_info_bytes.len()
        );
        return Err(AudioIoError::Custom("Invalid FLAC STREAMINFO length"));
    }

    let mut header = alloc::vec::Vec::with_capacity(OGG_FLAC_HEADER_PACKET_SIZE);
    header.push(OGG_FLAC_PACKET_TYPE);
    header.extend_from_slice(b"FLAC");
    header.push(OGG_FLAC_MAPPING_MAJOR);
    header.push(OGG_FLAC_MAPPING_MINOR);
    // 0 additional non-audio metadata header packets follow the identification packet.
    header.extend_from_slice(&0u16.to_be_bytes());
    header.extend_from_slice(b"fLaC");
    // Native FLAC metadata block header: last-block flag | STREAMINFO (type 0), 24-bit BE length 34.
    header.push(OGG_FLAC_LAST_STREAMINFO_FLAG);
    header.push(0);
    header.push(0);
    header.push(OGG_FLAC_STREAMINFO_LEN as u8);
    header.extend_from_slice(stream_info_bytes);
    Ok(header)
}

/// Validates sync code, UTF-8 frame sequence encoding, CRC-8 header checksum, and CRC-16 footer
/// checksum on an encoded FLAC frame before muxing it into an Ogg page.
#[cfg(all(feature = "ogg", feature = "flacenc"))]
fn verify_flac_frame_integrity(packet: &[u8], frame_index: usize) -> Result<(), AudioIoError> {
    if packet.len() < FLAC_MIN_FRAME_BYTES {
        return Err(AudioIoError::Custom(
            "Encoded FLAC frame shorter than header",
        ));
    }
    if packet[0] != FLAC_SYNC_BYTE_0
        || (packet[1] & FLAC_SYNC_BYTE_1_MASK) != FLAC_SYNC_BYTE_1_EXPECTED
    {
        return Err(AudioIoError::Custom("Encoded FLAC frame missing sync code"));
    }

    let block_size_code = (packet[2] >> 4) & 0x0F;
    let sample_rate_code = packet[2] & 0x0F;
    let mut pos = 4usize;

    if frame_index <= UTF8_MAX_FRAME_NUMBER {
        let mut expected_utf8 = [0u8; 4];
        let utf8_len = utf8_encode(frame_index as u32, &mut expected_utf8);
        if pos + utf8_len > packet.len() || packet[pos..pos + utf8_len] != expected_utf8[..utf8_len]
        {
            return Err(AudioIoError::Custom(
                "Encoded FLAC frame sequence number mismatch",
            ));
        }
        pos += utf8_len;
    } else {
        let lead_ones = packet[pos].leading_ones().max(1) as usize;
        pos = pos.saturating_add(lead_ones);
    }

    pos += match block_size_code {
        6 => 1,
        7 => 2,
        _ => 0,
    };
    pos += match sample_rate_code {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };

    if pos + 3 > packet.len() {
        return Err(AudioIoError::Custom("Encoded FLAC frame header truncated"));
    }
    if crc8(&packet[..pos]) != packet[pos] {
        return Err(AudioIoError::Custom("Encoded FLAC frame CRC-8 mismatch"));
    }

    let footer_start = packet.len() - 2;
    let expected_crc16 = u16::from_be_bytes([packet[footer_start], packet[footer_start + 1]]);
    if crc16(&packet[..footer_start]) != expected_crc16 {
        return Err(AudioIoError::Custom("Encoded FLAC frame CRC-16 mismatch"));
    }

    Ok(())
}

#[cfg(all(feature = "ogg", feature = "flacenc"))]
impl<W: AudioWrite + AudioSeek> OggWriter<W> {
    /// Creates a new Ogg-FLAC writer supporting standard sample rates (`1..=96_000` Hz)
    /// and channels (`1..=8`).
    ///
    /// # Errors
    /// Returns an error if `sample_rate` or `channels` is outside supported Ogg-FLAC bounds.
    pub fn new(
        writer: W,
        sample_rate: u32,
        channels: u16,
        dither_type: DitherType,
    ) -> Result<Self, AudioIoError> {
        if !(OGG_FLAC_MIN_SAMPLE_RATE..=OGG_FLAC_MAX_SAMPLE_RATE).contains(&sample_rate) {
            return Err(AudioIoError::Custom("Unsupported Ogg-FLAC sample rate"));
        }
        if !(OGG_FLAC_MIN_CHANNELS..=OGG_FLAC_MAX_CHANNELS).contains(&channels) {
            return Err(AudioIoError::Custom("Unsupported Ogg-FLAC channel count"));
        }

        let packet_writer = ogg::PacketWriter::new(StdIoWriteWrapper(writer));
        let block_samples = OGG_FLAC_DEFAULT_BLOCK_SIZE.saturating_mul(usize::from(channels));
        Ok(Self {
            packet_writer,
            sample_rate,
            channels,
            serial: OGG_FLAC_SERIAL,
            samples: alloc::vec::Vec::with_capacity(block_samples),
            stream_state: None,
            rng_state: 1,
            dither_type,
            finalized: false,
            error_history: alloc::vec![0.0; usize::from(channels)],
        })
    }

    const fn next_u32(&mut self) -> u32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        self.rng_state
    }

    fn ensure_stream_state(
        &mut self,
        block_size: usize,
        known_total_samples: Option<usize>,
    ) -> Result<(), AudioIoError> {
        use flacenc::component::BitRepr;

        if self.stream_state.is_some() {
            return Ok(());
        }
        let ch_count = usize::from(self.channels);
        let config = crate::io::flac_io::build_verified_flac_encoder_config(
            block_size,
            OGG_FLAC_BITS_PER_SAMPLE,
        )?;
        let framebuf =
            flacenc::source::FrameBuf::with_size(ch_count, block_size).map_err(|err| {
                crate::logging::error!("Ogg-FLAC FrameBuf init error: {err:?}");
                AudioIoError::Custom("Ogg-FLAC FrameBuf error")
            })?;
        let mut stream_info = flacenc::component::StreamInfo::new(
            self.sample_rate as usize,
            ch_count,
            OGG_FLAC_BITS_PER_SAMPLE,
        )
        .map_err(|err| {
            crate::logging::error!("Ogg-FLAC StreamInfo init error: {err:?}");
            AudioIoError::Custom("Ogg-FLAC StreamInfo error")
        })?;
        stream_info
            .set_block_sizes(block_size, block_size)
            .map_err(|err| {
                crate::logging::error!("Ogg-FLAC block size error: {err:?}");
                AudioIoError::Custom("Ogg-FLAC block size error")
            })?;
        // Per RFC 9639 §8.2, `total_samples = 0` denotes an unbounded streaming Ogg-FLAC source.
        if let Some(total) = known_total_samples {
            stream_info.set_total_samples(total);
        }
        let mut info_sink = flacenc::bitsink::ByteSink::new();
        stream_info.write(&mut info_sink).map_err(|err| {
            crate::logging::error!("Ogg-FLAC STREAMINFO serialize error: {err:?}");
            AudioIoError::Custom("Ogg-FLAC STREAMINFO serialize error")
        })?;
        let header_packet = build_ogg_flac_header_packet(info_sink.as_slice())?;
        self.packet_writer
            .write_packet(
                header_packet,
                self.serial,
                ogg::PacketWriteEndInfo::EndPage,
                0,
            )
            .map_err(|err| {
                crate::logging::error!("Ogg identification packet write error: {err:?}");
                AudioIoError::Custom("Ogg write error")
            })?;
        self.stream_state = Some(OggFlacStreamState {
            config,
            framebuf,
            stream_info,
            frame_number: 0,
            absgp: 0,
            pending_packet: None,
        });
        Ok(())
    }

    fn flush_buffered_block(
        &mut self,
        init_block_size: usize,
        known_total_samples: Option<usize>,
    ) -> Result<(), AudioIoError> {
        use flacenc::{component::BitRepr, source::Fill};

        if self.samples.is_empty() {
            return Ok(());
        }
        self.ensure_stream_state(init_block_size, known_total_samples)?;
        let Some(ref mut state) = self.stream_state else {
            return Err(AudioIoError::Custom("Ogg-FLAC stream state missing"));
        };
        state
            .framebuf
            .fill_interleaved(&self.samples)
            .map_err(|err| {
                crate::logging::error!("Ogg-FLAC framebuf fill error: {err:?}");
                AudioIoError::Custom("FLAC encode failed")
            })?;
        let frame = flacenc::encode_fixed_size_frame(
            &state.config,
            &state.framebuf,
            state.frame_number,
            &state.stream_info,
        )
        .map_err(|err| {
            crate::logging::error!("Ogg-FLAC frame encoding failed: {err:?}");
            AudioIoError::Custom("FLAC encode failed")
        })?;
        let mut frame_sink = flacenc::bitsink::ByteSink::new();
        frame.write(&mut frame_sink).map_err(|err| {
            crate::logging::error!("Ogg-FLAC frame serialize error: {err:?}");
            AudioIoError::Custom("Ogg-FLAC frame serialize error")
        })?;
        let frame_bytes = frame_sink.into_inner();
        verify_flac_frame_integrity(&frame_bytes, state.frame_number)?;

        state.absgp = state.absgp.saturating_add(frame.block_size() as u64);
        state.frame_number = state.frame_number.saturating_add(1);
        let prev_packet = state.pending_packet.replace((frame_bytes, state.absgp));
        self.samples.clear();

        if let Some((prev_bytes, prev_absgp)) = prev_packet {
            self.packet_writer
                .write_packet(
                    prev_bytes,
                    self.serial,
                    ogg::PacketWriteEndInfo::NormalPacket,
                    prev_absgp,
                )
                .map_err(|err| {
                    crate::logging::error!("Ogg audio packet write error: {err:?}");
                    AudioIoError::Custom("Ogg write error")
                })?;
        }
        Ok(())
    }

    /// Quantizes and streams interleaved floating-point samples into Ogg-FLAC pages in bounded
    /// `4_096`-frame blocks.
    ///
    /// # Errors
    /// Returns an error if the writer was already finalized, encoding fails, or writing an Ogg
    /// page fails.
    pub fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        if self.finalized {
            return Err(AudioIoError::Custom(
                "Cannot write samples to finalized OggWriter",
            ));
        }

        let ch_count = usize::from(self.channels);
        let block_samples = OGG_FLAC_DEFAULT_BLOCK_SIZE.saturating_mul(ch_count);
        let mut ch = self.samples.len() % ch_count;

        for &sample in samples {
            let s = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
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
                    base_val + dither + self.error_history[ch]
                }
            };

            let val = s_scaled.clamp(PCM16_MIN, PCM16_MAX).round();
            if self.dither_type == DitherType::NoiseShaping {
                self.error_history[ch] = s_scaled - val;
            }

            self.samples.push(val as i32);
            ch = (ch + 1) % ch_count;
            if self.samples.len() == block_samples {
                self.flush_buffered_block(OGG_FLAC_DEFAULT_BLOCK_SIZE, None)?;
            }
        }
        Ok(())
    }

    /// Flushes any trailing buffered samples into compressed FLAC frames, emits the final Ogg
    /// packet with end-of-stream (`EndStream`), and seals the writer.
    ///
    /// # Errors
    /// Returns an error if FLAC encoding, frame verification, or Ogg page writing fails.
    pub fn finalize(&mut self) -> Result<(), AudioIoError> {
        if self.finalized {
            return Ok(());
        }
        self.finalized = true;

        let ch_count = usize::from(self.channels);
        let rem = self.samples.len() % ch_count;
        if rem != 0 {
            self.samples
                .resize(self.samples.len() + (ch_count - rem), 0);
        }

        if self.stream_state.is_none() && self.samples.is_empty() {
            self.ensure_stream_state(OGG_FLAC_DEFAULT_BLOCK_SIZE, Some(0))?;
            self.packet_writer
                .write_packet(
                    alloc::vec::Vec::new(),
                    self.serial,
                    ogg::PacketWriteEndInfo::EndStream,
                    0,
                )
                .map_err(|err| {
                    crate::logging::error!("Ogg empty EOS write error: {err:?}");
                    AudioIoError::Custom("Ogg write error")
                })?;
            return Ok(());
        }

        if !self.samples.is_empty() {
            let trailing_frames = self.samples.len() / ch_count;
            let (init_block_size, known_total) = if self.stream_state.is_none() {
                (
                    trailing_frames.clamp(
                        flacenc::constant::MIN_BLOCK_SIZE,
                        OGG_FLAC_DEFAULT_BLOCK_SIZE,
                    ),
                    Some(trailing_frames),
                )
            } else {
                (OGG_FLAC_DEFAULT_BLOCK_SIZE, None)
            };
            self.flush_buffered_block(init_block_size, known_total)?;
        }

        if let Some(ref mut state) = self.stream_state
            && let Some((last_bytes, last_absgp)) = state.pending_packet.take()
        {
            self.packet_writer
                .write_packet(
                    last_bytes,
                    self.serial,
                    ogg::PacketWriteEndInfo::EndStream,
                    last_absgp,
                )
                .map_err(|err| {
                    crate::logging::error!("Ogg final audio packet write error: {err:?}");
                    AudioIoError::Custom("Ogg write error")
                })?;
        }

        Ok(())
    }

    /// Returns the inner writer.
    pub fn into_inner(self) -> W {
        self.packet_writer.into_inner().0
    }
}

/// Fallback when `ogg` is enabled without `flacenc`: reports an explicit feature error
/// rather than emitting raw uncompressed PCM.
#[cfg(all(feature = "ogg", not(feature = "flacenc")))]
#[derive(Debug)]
pub struct OggWriter<W: AudioWrite + AudioSeek> {
    writer: W,
}

#[cfg(all(feature = "ogg", not(feature = "flacenc")))]
impl<W: AudioWrite + AudioSeek> AudioSampleWriter for OggWriter<W> {
    fn write_samples(&mut self, _samples: &[f32]) -> Result<(), AudioIoError> {
        Err(AudioIoError::Custom(
            "OGG-FLAC encoding requires the flacenc feature",
        ))
    }
    fn finalize(&mut self) -> Result<(), AudioIoError> {
        Err(AudioIoError::Custom(
            "OGG-FLAC encoding requires the flacenc feature",
        ))
    }
}

#[cfg(all(feature = "ogg", not(feature = "flacenc")))]
impl<W: AudioWrite + AudioSeek> OggWriter<W> {
    /// Returns an error because compressed Ogg-FLAC encoding requires the `flacenc` feature.
    ///
    /// # Errors
    /// Always returns [`AudioIoError::Custom`].
    pub fn new(
        _writer: W,
        _sample_rate: u32,
        _channels: u16,
        _dither_type: DitherType,
    ) -> Result<Self, AudioIoError> {
        Err(AudioIoError::Custom(
            "OGG-FLAC encoding requires the flacenc feature",
        ))
    }

    /// Returns an error because compressed Ogg-FLAC encoding requires the `flacenc` feature.
    ///
    /// # Errors
    /// Always returns [`AudioIoError::Custom`].
    pub fn write_samples(&mut self, _samples: &[f32]) -> Result<(), AudioIoError> {
        Err(AudioIoError::Custom(
            "OGG-FLAC encoding requires the flacenc feature",
        ))
    }

    /// Returns an error because compressed Ogg-FLAC encoding requires the `flacenc` feature.
    ///
    /// # Errors
    /// Always returns [`AudioIoError::Custom`].
    pub fn finalize(&mut self) -> Result<(), AudioIoError> {
        Err(AudioIoError::Custom(
            "OGG-FLAC encoding requires the flacenc feature",
        ))
    }

    /// Returns the inner writer.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

/// A stub for OGG file writer when feature is disabled.
#[cfg(not(feature = "ogg"))]
#[derive(Debug)]
pub struct OggWriter<W: AudioWrite + AudioSeek> {
    writer: W,
}

#[cfg(not(feature = "ogg"))]
impl<W: AudioWrite + AudioSeek> AudioSampleWriter for OggWriter<W> {
    fn write_samples(&mut self, _samples: &[f32]) -> Result<(), AudioIoError> {
        Err(AudioIoError::Custom("OGG feature not enabled"))
    }
    fn finalize(&mut self) -> Result<(), AudioIoError> {
        Err(AudioIoError::Custom("OGG feature not enabled"))
    }
}

#[cfg(not(feature = "ogg"))]
impl<W: AudioWrite + AudioSeek> OggWriter<W> {
    /// Returns an error because the `ogg` feature is disabled.
    ///
    /// # Errors
    /// Always returns [`NotImplementedError`].
    pub fn new(
        _writer: W,
        _sample_rate: u32,
        _channels: u16,
        _dither_type: DitherType,
    ) -> Result<Self, NotImplementedError> {
        Err(NotImplementedError)
    }

    /// Returns an error because the `ogg` feature is disabled.
    ///
    /// # Errors
    /// Always returns [`NotImplementedError`].
    pub const fn write_samples(&mut self, _samples: &[f32]) -> Result<(), NotImplementedError> {
        Err(NotImplementedError)
    }

    /// Returns an error because the `ogg` feature is disabled.
    ///
    /// # Errors
    /// Always returns [`NotImplementedError`].
    pub const fn finalize(&mut self) -> Result<(), NotImplementedError> {
        Err(NotImplementedError)
    }

    /// Returns the inner writer.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

#[cfg(all(test, feature = "ogg", feature = "flacenc"))]
mod tests {
    use super::*;
    use crate::io::{Cursor, DitherType};

    /// Creates an OGG writer with standard CD-quality settings.
    fn make_writer() -> OggWriter<Cursor<alloc::vec::Vec<u8>>> {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        OggWriter::new(buffer, 44_100, 2, DitherType::None).expect("44.1 kHz stereo OggWriter")
    }

    #[test]
    fn rejects_invalid_sample_rate() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        assert!(
            OggWriter::new(buffer, 0, 2, DitherType::None).is_err(),
            "0 Hz should be rejected"
        );
        let buffer_high = Cursor::new(alloc::vec::Vec::new());
        assert!(
            OggWriter::new(buffer_high, 192_000, 2, DitherType::None).is_err(),
            "> 96 kHz should be rejected by flacenc bounds"
        );
    }

    #[test]
    fn rejects_invalid_channel_count() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        assert!(
            OggWriter::new(buffer, 44_100, 0, DitherType::None).is_err(),
            "0 channels should be rejected"
        );
        let buffer_wide = Cursor::new(alloc::vec::Vec::new());
        assert!(
            OggWriter::new(buffer_wide, 44_100, 9, DitherType::None).is_err(),
            "> 8 channels should be rejected"
        );
    }

    #[test]
    fn supports_48khz_stereo_and_44100_mono_compressed_roundtrip() {
        for &(sample_rate, channels) in &[(48_000u32, 2u16), (44_100u32, 1u16)] {
            let frames = 4096usize;
            let mut input = alloc::vec::Vec::with_capacity(frames * usize::from(channels));
            for f in 0..frames {
                let phase = 2.0 * core::f32::consts::PI * 440.0 * (f as f32) / (sample_rate as f32);
                let s = libm::sinf(phase) * 0.7;
                for ch in 0..channels {
                    input.push(if ch == 0 { s } else { -s });
                }
            }

            let buffer = Cursor::new(alloc::vec::Vec::new());
            let mut writer = OggWriter::new(buffer, sample_rate, channels, DitherType::None)
                .expect("valid OggWriter params");
            writer.write_samples(&input).expect("write Ogg samples");
            writer.finalize().expect("finalize Ogg stream");

            let output = writer.into_inner().into_inner();
            assert_eq!(&output[0..4], b"OggS");

            // Compressed FLAC frames for a clean sine wave must be smaller than raw 16-bit PCM.
            let raw_pcm_bytes = input.len() * 2;
            assert!(
                output.len() < raw_pcm_bytes,
                "Expected compressed Ogg-FLAC ({} bytes) < raw PCM ({raw_pcm_bytes} bytes) for {sample_rate} Hz {channels}ch",
                output.len()
            );

            #[cfg(feature = "symphonia-web")]
            {
                let decoded = crate::io::AudioFileReader::from_bytes(&output, Some("ogg"))
                    .expect("symphonia decode of Ogg-FLAC");
                assert_eq!(decoded.sample_rate, sample_rate);
                assert_eq!(decoded.channels, channels);
                assert_eq!(decoded.data.len(), input.len());
                for (i, (&got, &want)) in decoded.data.iter().zip(input.iter()).enumerate() {
                    assert!(
                        (got - want).abs() < 1e-3,
                        "Sample {i} mismatch for {sample_rate}Hz/{channels}ch: got {got}, want {want}"
                    );
                }
            }
        }
    }

    #[test]
    fn write_and_finalize_produces_ogg_output() {
        let mut writer = make_writer();
        let samples: alloc::vec::Vec<f32> =
            (0..2304).map(|i| (i as f32 / 2304.0) * 2.0 - 1.0).collect();
        writer.write_samples(&samples).expect("write samples");
        writer.finalize().expect("finalize");

        let output = writer.into_inner().into_inner();
        assert!(output.len() > 4, "Output should contain data");
        assert_eq!(
            &output[0..4],
            b"OggS",
            "Output should start with OGG sync pattern"
        );
    }

    #[test]
    fn finalize_empty_produces_valid_stream() {
        let mut writer = make_writer();
        writer.finalize().expect("finalize empty stream");
        let output = writer.into_inner().into_inner();
        assert!(
            !output.is_empty(),
            "Even empty stream should produce output"
        );
        assert_eq!(&output[0..4], b"OggS");
    }

    #[test]
    fn noise_shaping_populates_error_history() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer =
            OggWriter::new(buffer, 44_100, 2, DitherType::NoiseShaping).expect("OggWriter");
        let samples: alloc::vec::Vec<f32> = (0..2304).map(|i| i as f32 / 2304.0).collect();
        writer.write_samples(&samples).expect("write samples");
        let has_error = writer.error_history.iter().any(|e| *e != 0.0);
        assert!(has_error, "NoiseShaping should populate error history");
        writer.finalize().expect("finalize");
    }

    #[test]
    fn streams_constant_memory_across_multiple_blocks() {
        let channels = 2u16;
        let ch = usize::from(channels);
        let total_frames = 22_000usize;
        let mut writer = OggWriter::new(
            Cursor::new(alloc::vec::Vec::new()),
            48_000,
            channels,
            DitherType::None,
        )
        .expect("OggWriter");

        let mut all_samples = alloc::vec::Vec::with_capacity(total_frames * ch);
        for chunk_start in (0..total_frames).step_by(1_000) {
            let chunk_end = (chunk_start + 1_000).min(total_frames);
            let mut chunk = alloc::vec::Vec::with_capacity((chunk_end - chunk_start) * ch);
            for f in chunk_start..chunk_end {
                let phase = core::f32::consts::TAU * 220.0 * (f as f32) / 48_000.0;
                let s = libm::sinf(phase) * 0.6;
                chunk.push(s);
                chunk.push(-s);
            }
            all_samples.extend_from_slice(&chunk);
            writer.write_samples(&chunk).expect("write streaming chunk");
            assert!(
                writer.samples.len() < OGG_FLAC_DEFAULT_BLOCK_SIZE * ch,
                "OggWriter buffered {} samples (>= 1 block)",
                writer.samples.len()
            );
            assert!(
                writer.samples.capacity() <= OGG_FLAC_DEFAULT_BLOCK_SIZE * ch,
                "OggWriter capacity grew to {} (> 1 block)",
                writer.samples.capacity()
            );
        }
        writer.finalize().expect("finalize streaming Ogg-FLAC");
        let output = writer.into_inner().into_inner();
        assert_eq!(&output[0..4], b"OggS");

        #[cfg(feature = "symphonia-web")]
        {
            let decoded = crate::io::AudioFileReader::from_owned_bytes(output, Some("ogg"))
                .expect("decode streamed Ogg-FLAC")
                .into_samples();
            assert_eq!(decoded.len(), all_samples.len());
            for (i, (&got, &want)) in decoded.iter().zip(all_samples.iter()).enumerate() {
                assert!(
                    (got - want).abs() < 1.0e-3,
                    "Streamed Ogg-FLAC sample mismatch at {i}: got {got}, want {want}"
                );
            }
        }
    }
}
