// Module is cfg-gated in io.rs

use std::mem::MaybeUninit;

use mp3lame_encoder::{Builder, Encoder, FlushNoGap, InterleavedPcm, Quality};

use super::{AudioIoError, AudioSampleWriter, AudioSeek, AudioWrite};

/// A generic MP3 file writer.
pub struct Mp3Writer<W: AudioWrite + AudioSeek> {
    writer: W,
    encoder: Encoder,
    channels: u16,
    out_buffer: std::vec::Vec<MaybeUninit<u8>>,
}

impl<W: AudioWrite + AudioSeek> std::fmt::Debug for Mp3Writer<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mp3Writer")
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
    /// Creates a new MP3 writer.
    ///
    /// # Errors
    /// Returns `AudioIoError::Custom` if the underlying LAME encoder cannot be
    /// created or configured with the given number of channels, sample rate,
    /// bitrate, or quality.
    pub fn new(writer: W, sample_rate: u32, channels: u16) -> Result<Self, AudioIoError> {
        let mut builder =
            Builder::new().ok_or(AudioIoError::Custom("Failed to create mp3 builder"))?;
        builder.set_num_channels(channels as u8).map_err(|e| {
            crate::logging::error!("Failed to set mp3 channels: {e:?}");
            AudioIoError::Custom("Failed to set mp3 channels")
        })?;
        builder.set_sample_rate(sample_rate).map_err(|e| {
            crate::logging::error!("Failed to set mp3 sample rate: {e:?}");
            AudioIoError::Custom("Failed to set mp3 sample rate")
        })?;
        builder
            .set_brate(mp3lame_encoder::Bitrate::Kbps320)
            .map_err(|e| {
                crate::logging::error!("Failed to set mp3 bitrate: {e:?}");
                AudioIoError::Custom("Failed to set mp3 bitrate")
            })?;
        builder.set_quality(Quality::Best).map_err(|e| {
            crate::logging::error!("Failed to set mp3 quality: {e:?}");
            AudioIoError::Custom("Failed to set mp3 quality")
        })?;
        let encoder = builder.build().map_err(|e| {
            crate::logging::error!("Failed to build mp3 encoder: {e:?}");
            AudioIoError::Custom("Failed to build mp3 encoder")
        })?;
        Ok(Self {
            writer,
            encoder,
            channels,
            out_buffer: std::vec::Vec::with_capacity(65536),
        })
    }

    /// Number of audio frames per chunk sent to the LAME encoder.
    const CHUNK_FRAMES: usize = 4096;

    /// Encodes and writes a block of interleaved PCM samples.
    ///
    /// # Errors
    /// Returns `AudioIoError::Custom` if the MP3 encoder fails to encode the
    /// samples, or an I/O error if writing the encoded bytes to the underlying
    /// writer fails.
    pub fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        let channels = usize::from(self.channels);
        let chunk_size = if channels > 0 {
            Self::CHUNK_FRAMES * channels
        } else {
            Self::CHUNK_FRAMES
        };

        for chunk in samples.chunks(chunk_size) {
            let input = InterleavedPcm(chunk);
            let required_out_size = 7200 + (chunk.len() as f64 * 1.25).ceil() as usize;
            if self.out_buffer.capacity() < required_out_size {
                self.out_buffer
                    .reserve(required_out_size.saturating_sub(self.out_buffer.len()));
            }
            // SAFETY: `out_buffer` has sufficient capacity for `required_out_size`. Setting the length is safe because `MaybeUninit<u8>` does not require initialization, and the encoder will only write valid bytes up to the returned count.
            unsafe {
                self.out_buffer.set_len(required_out_size);
            }

            let written = match self.encoder.encode(input, &mut self.out_buffer) {
                Ok(bytes) => bytes,
                Err(e) => {
                    crate::logging::error!("MP3 encode error: {e:?}");
                    return Err(AudioIoError::Custom("MP3 encode error"));
                }
            };

            let slice =
                // SAFETY: `self.out_buffer` is valid for `written` bytes as guaranteed by the successful `encoder.encode` call. `MaybeUninit<u8>` has the same memory layout as `u8`.
                unsafe { std::slice::from_raw_parts(self.out_buffer.as_ptr().cast::<u8>(), written) };
            self.writer.write_all(slice)?;
        }

        Ok(())
    }

    /// Flushes the encoder and writes any remaining buffered MP3 data.
    ///
    /// # Errors
    /// Returns `AudioIoError::Custom` if the encoder fails to flush, or an I/O
    /// error if writing or flushing the underlying writer fails.
    pub fn finalize(&mut self) -> Result<(), AudioIoError> {
        let mut out_buffer = [MaybeUninit::<u8>::uninit(); 7200];
        let written = match self.encoder.flush::<FlushNoGap>(&mut out_buffer) {
            Ok(bytes) => bytes,
            Err(e) => {
                crate::logging::error!("MP3 flush error: {e:?}");
                return Err(AudioIoError::Custom("MP3 flush error"));
            }
        };
        let slice =
            // SAFETY: `out_buffer` is valid for `written` bytes as guaranteed by the successful `encoder.flush` call.
            // The memory has proper provenance and alignment. `MaybeUninit<u8>` has the same layout as `u8`, and its lifetime is valid for this block.
            unsafe { std::slice::from_raw_parts(out_buffer.as_ptr().cast::<u8>(), written) };
        self.writer.write_all(slice)?;
        self.writer.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::Cursor;

    #[test]
    fn mp3_writer_creates_successfully() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let writer = Mp3Writer::new(buffer, 44100, 2);
        assert!(writer.is_ok(), "MP3 writer should create for valid params");
    }

    #[test]
    fn mp3_writer_encode_and_finalize() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let mut writer = Mp3Writer::new(buffer, 44100, 2).unwrap();

        // Generate a short stereo sine-like pattern
        let samples: alloc::vec::Vec<f32> =
            (0..4410).map(|i| (i as f32 / 100.0).sin() * 0.5).collect();
        writer.write_samples(&samples).unwrap();
        writer.finalize().unwrap();
    }

    #[test]
    fn mp3_writer_debug_shows_channels() {
        let buffer = Cursor::new(alloc::vec::Vec::new());
        let writer = Mp3Writer::new(buffer, 44100, 2).unwrap();
        let dbg = std::format!("{writer:?}");
        assert!(dbg.contains("Mp3Writer"));
        assert!(dbg.contains('2'), "Debug should show channel count");
    }
}
