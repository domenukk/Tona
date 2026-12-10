// Module is cfg-gated in io.rs

use rusty_mp3::{Error as Mp3Error, Mp3Encoder, Mp3EncoderConfig};

use super::{AudioIoError, AudioSampleWriter, AudioSeek, AudioWrite, SeekFrom};

/// Standard MPEG-1/2/2.5 Layer III sample rates supported by `rusty_mp3`.
const SUPPORTED_MP3_SAMPLE_RATES: [u32; 9] = [
    8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000,
];

/// Default CBR export bitrate in kbps (320 kbps disables deferred reservoir buffering,
/// keeping offline export strictly streaming with constant memory).
const DEFAULT_MP3_BITRATE_KBPS: u32 = 320;

/// Maximum channel count supported by MPEG Layer III frames.
const MAX_MP3_CHANNELS: u16 = 2;

/// Number of audio frames per chunk pushed into the MP3 encoder.
const CHUNK_FRAMES: usize = 4_096;

/// A pure-Rust, zero-`unsafe` MP3 file writer backed by `rusty_mp3` (`Apache-2.0`).
pub struct Mp3Writer<W: AudioWrite + AudioSeek> {
    writer: W,
    encoder: std::boxed::Box<Mp3Encoder>,
    sample_rate: u32,
    channels: u16,
    stream_start: u64,
    wrote_packets: bool,
}

impl<W: AudioWrite + AudioSeek> std::fmt::Debug for Mp3Writer<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mp3Writer")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

impl<W: AudioWrite + AudioSeek> AudioSampleWriter for Mp3Writer<W> {
    fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        self.write_samples(samples)
    }

    fn finalize(&mut self) -> Result<(), AudioIoError> {
        self.finalize()
    }
}

impl<W: AudioWrite + AudioSeek> Mp3Writer<W> {
    /// Creates a new 320 kbps CBR MP3 writer.
    ///
    /// # Errors
    /// Returns `AudioIoError::Custom` if `channels` is not 1 or 2 or if
    /// `sample_rate` is outside the 9 MPEG-1/2/2.5 Layer III sample rates,
    /// or propagates any I/O error from querying the writer offset.
    pub fn new(mut writer: W, sample_rate: u32, channels: u16) -> Result<Self, AudioIoError> {
        if channels == 0 || channels > MAX_MP3_CHANNELS {
            crate::logging::error!(
                "Failed to set mp3 channels: {channels} (expected 1..={MAX_MP3_CHANNELS})"
            );
            return Err(AudioIoError::Custom("Failed to set mp3 channels"));
        }
        if !SUPPORTED_MP3_SAMPLE_RATES.contains(&sample_rate) {
            crate::logging::error!("Failed to set mp3 sample rate: {sample_rate}");
            return Err(AudioIoError::Custom("Failed to set mp3 sample rate"));
        }
        let stream_start = writer.seek(SeekFrom::Current(0))?;
        let encoder = std::boxed::Box::new(Mp3Encoder::new(Mp3EncoderConfig {
            bitrate_kbps: DEFAULT_MP3_BITRATE_KBPS,
            vbr_quality: None,
        }));
        Ok(Self {
            writer,
            encoder,
            sample_rate,
            channels,
            stream_start,
            wrote_packets: false,
        })
    }

    /// Encodes and writes a block of interleaved `f32` PCM samples.
    ///
    /// # Errors
    /// Returns `AudioIoError::Custom` if the MP3 encoder fails to encode the
    /// samples, or an I/O error if writing the encoded bytes fails.
    pub fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        let channels = usize::from(self.channels);
        let chunk_size = CHUNK_FRAMES * channels;

        for chunk in samples.chunks(chunk_size) {
            self.encoder
                .push_pcm_f32(chunk, self.channels, self.sample_rate)
                .map_err(|err| {
                    crate::logging::error!("MP3 encode error: {err}");
                    AudioIoError::Custom("MP3 encode error")
                })?;
            self.drain_ready_packets()?;
        }

        Ok(())
    }

    /// Flushes the encoder, patches the leading gapless Info tag frame in place,
    /// and flushes the underlying writer.
    ///
    /// # Errors
    /// Returns `AudioIoError::Custom` if flushing the encoder fails, or an I/O
    /// error if seeking, writing, or flushing the underlying writer fails.
    pub fn finalize(&mut self) -> Result<(), AudioIoError> {
        self.encoder.finish();
        self.drain_ready_packets()?;
        if self.wrote_packets
            && let Some(tag_frame) = self.encoder.lame_tag_frame()
        {
            self.writer.seek(SeekFrom::Start(self.stream_start))?;
            self.writer.write_all(tag_frame)?;
            self.writer.seek(SeekFrom::End(0))?;
        }
        self.writer.flush()?;
        Ok(())
    }

    fn drain_ready_packets(&mut self) -> Result<(), AudioIoError> {
        loop {
            match self.encoder.next_packet() {
                Ok(packet) => {
                    self.writer.write_all(&packet)?;
                    self.wrote_packets = true;
                }
                Err(Mp3Error::Again | Mp3Error::Eof) => break,
                Err(err) => {
                    crate::logging::error!("MP3 packet drain error: {err}");
                    return Err(AudioIoError::Custom("MP3 encode error"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rusty_mp3::Mp3Decoder;

    use super::*;
    use crate::io::Cursor;

    #[test]
    fn mp3_writer_creates_successfully() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let writer = Mp3Writer::new(buffer, 44_100, 2);
        assert!(writer.is_ok(), "MP3 writer should create for valid params");
    }

    #[test]
    fn mp3_writer_rejects_invalid_channels_and_sample_rate() {
        let bad_ch = Mp3Writer::new(Cursor::new(alloc::vec::Vec::new()), 44_100, 0);
        assert!(bad_ch.is_err());
        let bad_sr = Mp3Writer::new(Cursor::new(alloc::vec::Vec::new()), 96_000, 2);
        assert!(bad_sr.is_err());
    }

    #[test]
    fn mp3_writer_encode_finalize_and_decode_roundtrip() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer = Mp3Writer::new(buffer, 44_100, 2).expect("valid MP3 writer");

        // Stereo 440 Hz sine wave (0.2 s)
        let frames = 8_820usize;
        let mut samples = alloc::vec::Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let phase = (i as f32 * 440.0 * core::f32::consts::TAU) / 44_100.0;
            let val = phase.sin() * 0.5;
            samples.push(val);
            samples.push(val);
        }
        writer.write_samples(&samples).expect("write MP3 samples");
        writer.finalize().expect("finalize MP3 stream");

        let encoded = writer.writer.into_inner();
        assert!(encoded.len() > 256, "encoded MP3 must be non-trivial");
        assert_eq!(encoded[0], 0xFF, "MPEG frame sync byte 0");
        assert_eq!(encoded[1] & 0xE0, 0xE0, "MPEG frame sync upper bits");

        let mut decoder = Mp3Decoder::default();
        decoder.push(&encoded);
        decoder.flush();
        let mut decoded_samples = 0usize;
        let mut peak = 0.0_f32;
        while let Ok(frame) = decoder.next_frame() {
            assert_eq!(frame.sample_rate, 44_100);
            assert_eq!(frame.channels, 2);
            for &s in &frame.samples {
                assert!(s.is_finite());
                peak = peak.max(s.abs());
            }
            decoded_samples += frame.samples.len();
        }
        assert!(decoded_samples >= samples.len());
        assert!(peak > 0.25, "decoded sine peak too low: {peak}");
    }

    #[test]
    fn mp3_writer_debug_shows_channels() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let writer = Mp3Writer::new(buffer, 44_100, 2).expect("valid MP3 writer");
        let dbg = std::format!("{writer:?}");
        assert!(dbg.contains("Mp3Writer"));
        assert!(dbg.contains('2'), "Debug should show channel count");
    }

    #[test]
    fn mp3_writer_mono_48khz_and_mpeg2_24khz_roundtrip() {
        for &(sample_rate, channels) in &[(48_000_u32, 1_u16), (24_000_u32, 2_u16)] {
            let buffer = Cursor::new(alloc::vec::Vec::new());
            let mut writer =
                Mp3Writer::new(buffer, sample_rate, channels).expect("valid MP3 writer");
            let frames = (sample_rate as usize) / 5; // 0.2 s
            let mut samples = alloc::vec::Vec::with_capacity(frames * usize::from(channels));
            for i in 0..frames {
                let phase = (i as f32 * 440.0 * core::f32::consts::TAU) / sample_rate as f32;
                let s = phase.sin() * 0.45;
                for _ in 0..channels {
                    samples.push(s);
                }
            }
            writer.write_samples(&samples).expect("write MP3 samples");
            writer.finalize().expect("finalize MP3 stream");

            let encoded = writer.writer.into_inner();
            assert!(
                encoded.len() > 128,
                "{sample_rate}Hz/{channels}ch too small"
            );
            let mut decoder = Mp3Decoder::default();
            decoder.push(&encoded);
            decoder.flush();
            let mut peak = 0.0_f32;
            let mut total = 0usize;
            while let Ok(frame) = decoder.next_frame() {
                assert_eq!(frame.sample_rate, sample_rate);
                assert_eq!(frame.channels, channels);
                for &s in &frame.samples {
                    assert!(s.is_finite());
                    peak = peak.max(s.abs());
                }
                total += frame.samples.len();
            }
            assert!(total >= samples.len());
            assert!(peak > 0.2, "{sample_rate}Hz/{channels}ch peak={peak}");
        }
    }

    #[cfg(feature = "symphonia")]
    #[test]
    fn mp3_writer_decodes_cleanly_via_independent_symphonia_decoder() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer = Mp3Writer::new(buffer, 44_100, 2).expect("valid MP3 writer");
        let frames = 11_025usize; // 0.25 s
        let mut samples = alloc::vec::Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let phase = (i as f32 * 440.0 * core::f32::consts::TAU) / 44_100.0;
            let s = phase.sin() * 0.5;
            samples.push(s);
            samples.push(s);
        }
        writer.write_samples(&samples).expect("write MP3 samples");
        writer.finalize().expect("finalize MP3 stream");

        let encoded = writer.writer.into_inner();
        let reader = crate::io::reader::AudioFileReader::from_bytes(&encoded, Some("mp3"))
            .expect("independent symphonia MP3 decode must succeed");
        assert_eq!(reader.sample_rate, 44_100);
        assert_eq!(reader.channels, 2);
        let decoded = reader.into_samples();
        assert!(
            decoded.len() >= samples.len() / 2,
            "symphonia decoded unexpectedly few samples: {}",
            decoded.len()
        );
        let peak = decoded
            .iter()
            .inspect(|s| assert!(s.is_finite()))
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(peak > 0.25, "symphonia decoded peak too low: {peak}");
    }

    #[test]
    fn mp3_writer_empty_subframe_and_nonzero_offset_preserve_prefix() {
        const PREFIX: &[u8; 16] = b"ID3PREFIX_123456";

        // 1. Empty stream (0 samples written) must finalize cleanly with 0 bytes.
        let mut empty = Mp3Writer::new(Cursor::new(alloc::vec::Vec::new()), 44_100, 2)
            .expect("valid MP3 writer");
        empty.finalize().expect("finalize empty MP3 stream");
        assert!(
            empty.writer.into_inner().is_empty(),
            "empty MP3 must emit 0 bytes"
        );

        // 2. Short sub-frame (< 1,152 frames) must finalize to a decodable MP3.
        let mut sub = Mp3Writer::new(Cursor::new(alloc::vec::Vec::new()), 44_100, 2)
            .expect("valid MP3 writer");
        let short_samples: alloc::vec::Vec<f32> = (0..128 * 2)
            .map(|i| ((i / 2) as f32 * 440.0 * core::f32::consts::TAU / 44_100.0).sin() * 0.4)
            .collect();
        sub.write_samples(&short_samples).expect("write short PCM");
        sub.finalize().expect("finalize short MP3");
        let short_bytes = sub.writer.into_inner();
        assert!(short_bytes.len() > 128);
        assert_eq!(short_bytes[0], 0xFF);
        assert_eq!(short_bytes[1] & 0xE0, 0xE0);

        // 3. Non-zero initial stream offset (simulated 16-byte ID3 prefix) must stay untouched
        //    when finalize() seeks back to stream_start to patch the Info tag frame.
        let mut cursor = Cursor::new(alloc::vec::Vec::new());
        cursor.write_all(PREFIX).expect("write sentinel prefix");
        let mut prefixed = Mp3Writer::new(cursor, 48_000, 2).expect("valid prefixed writer");
        let frames = 4_800usize;
        let mut pcm = alloc::vec::Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (i as f32 * 440.0 * core::f32::consts::TAU / 48_000.0).sin() * 0.5;
            pcm.push(s);
            pcm.push(s);
        }
        prefixed.write_samples(&pcm).expect("write prefixed PCM");
        prefixed.finalize().expect("finalize prefixed MP3");

        let out = prefixed.writer.into_inner();
        assert_eq!(
            &out[..PREFIX.len()],
            PREFIX,
            "finalize() Info-tag seek must preserve bytes before stream_start"
        );
        let mp3_slice = &out[PREFIX.len()..];
        assert_eq!(mp3_slice[0], 0xFF);
        assert_eq!(mp3_slice[1] & 0xE0, 0xE0);
        let mut decoder = Mp3Decoder::default();
        decoder.push(mp3_slice);
        decoder.flush();
        let mut decoded_frames = 0usize;
        while let Ok(frame) = decoder.next_frame() {
            assert_eq!(frame.sample_rate, 48_000);
            decoded_frames += frame.samples.len() / usize::from(frame.channels);
        }
        assert!(decoded_frames >= frames);
    }
}
