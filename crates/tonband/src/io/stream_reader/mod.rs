//! Shared-pool O(1) `pread` WAV + Symphonia `seek()` disk streaming engine.
//!
//! Provides lock-free, generation-tagged audio file streaming multiplexed onto a shared
//! 2-thread background disk-I/O worker pool (`SharedDiskStreamPool`):
//! - Uncompressed RIFF/WAVE files (8/16/24/32-bit integer PCM, IEEE Float32, and
//!   `WAVE_FORMAT_EXTENSIBLE`) bypass Symphonia completely and use O(1) positional I/O
//!   (`pread` / `seek_read`) with SIMD sample conversion (`crate::dsp::simd::convert::*`).
//! - Compressed containers (FLAC, Ogg, MP3, AAC, MP4, AIFF, etc.) use Symphonia's accurate
//!   `FormatReader::seek(SeekMode::Accurate, SeekTo::Timestamp { .. })` instead of O(N)
//!   decode-from-zero discarding.

pub mod pool;
#[cfg(feature = "symphonia-web")]
pub mod symphonia_source;
pub mod wav_parser;

use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use core::fmt;
use std::path::Path;

pub use pool::{
    DECODE_CHUNK_FRAMES, DEFAULT_DISK_IO_THREADS, DEFAULT_STREAM_RING_FRAMES, SharedDiskStreamPool,
    global_disk_stream_pool,
};
use pool::{SeekableAudioSource, SourceReadStatus};
#[cfg(feature = "symphonia-web")]
use symphonia_source::SymphoniaSeekableSource;
use wav_parser::WavSeekableSource;
pub use wav_parser::{WavPcmLayout, WavSampleEncoding, parse_wav_pcm_layout};

use crate::spooling::{QueuedStreamFrame, SeekableStreamConsumer, StreamMetadata};

/// Errors produced when opening a seekable audio stream.
#[derive(Debug)]
#[non_exhaustive]
pub enum StreamOpenError {
    /// Filesystem I/O failure while opening or reading the audio file.
    Io(std::io::Error),
    /// Invalid or unsupported RIFF/WAVE chunk structure or PCM encoding.
    InvalidWav(&'static str),
    /// Container or codec not supported by the active streaming backends.
    UnsupportedFormat(String),
    /// Missing or invalid channel count / sample rate metadata.
    InvalidMetadata(&'static str),
    /// Background disk-I/O worker pool could not be initialized.
    PoolInitFailed(String),
}

impl fmt::Display for StreamOpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "stream I/O error: {err}"),
            Self::InvalidWav(msg) => {
                f.write_str("invalid WAV stream: ")?;
                f.write_str(msg)
            }
            Self::UnsupportedFormat(msg) => write!(f, "unsupported audio stream format: {msg}"),
            Self::InvalidMetadata(msg) => {
                f.write_str("invalid audio stream metadata: ")?;
                f.write_str(msg)
            }
            Self::PoolInitFailed(msg) => write!(f, "disk stream pool initialization failed: {msg}"),
        }
    }
}

impl std::error::Error for StreamOpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::InvalidWav(_)
            | Self::UnsupportedFormat(_)
            | Self::InvalidMetadata(_)
            | Self::PoolInitFailed(_) => None,
        }
    }
}

/// In-memory O(1)-seekable `f32` slice streamer running on a [`SharedDiskStreamPool`].
#[derive(Debug)]
pub struct Float32SliceStreamer {
    samples: Arc<Vec<f32>>,
    channels: u16,
    sample_rate: u32,
    total_frames: u64,
    next_frame: u64,
}

impl Float32SliceStreamer {
    /// Opens an in-memory interleaved `f32` buffer as a [`SeekableStreamConsumer`] on the
    /// global shared stream pool.
    ///
    /// # Errors
    /// Returns [`StreamOpenError::InvalidMetadata`] if `channels == 0` or `sample_rate == 0`,
    /// or [`StreamOpenError::PoolInitFailed`] if the global pool could not be initialized.
    pub fn open(
        samples: Arc<Vec<f32>>,
        channels: u16,
        sample_rate: u32,
        ring_frames: usize,
    ) -> Result<SeekableStreamConsumer, StreamOpenError> {
        let pool = global_disk_stream_pool()?;
        Self::open_with_pool(samples, channels, sample_rate, ring_frames, pool)
    }

    /// Opens an in-memory interleaved `f32` buffer as a [`SeekableStreamConsumer`] on `pool`.
    ///
    /// # Errors
    /// Returns [`StreamOpenError::InvalidMetadata`] if `channels == 0` or `sample_rate == 0`.
    pub fn open_with_pool(
        samples: Arc<Vec<f32>>,
        channels: u16,
        sample_rate: u32,
        ring_frames: usize,
        pool: &SharedDiskStreamPool,
    ) -> Result<SeekableStreamConsumer, StreamOpenError> {
        if channels == 0 {
            return Err(StreamOpenError::InvalidMetadata(
                "slice stream channel count must be non-zero",
            ));
        }
        if sample_rate == 0 {
            return Err(StreamOpenError::InvalidMetadata(
                "slice stream sample rate must be non-zero",
            ));
        }
        let total_frames = (samples.len() / usize::from(channels)) as u64;
        let source = Self {
            samples,
            channels,
            sample_rate,
            total_frames,
            next_frame: 0,
        };
        Ok(pool.spawn_stream(Box::new(source), ring_frames))
    }
}

impl SeekableAudioSource for Float32SliceStreamer {
    fn metadata(&self) -> StreamMetadata {
        StreamMetadata {
            total_frames: Some(self.total_frames),
            sample_rate: self.sample_rate,
            channels: self.channels,
        }
    }

    fn seek_to_frame(&mut self, target_frame: u64) -> Result<(), StreamOpenError> {
        self.next_frame = target_frame.min(self.total_frames);
        Ok(())
    }

    fn read_frames(
        &mut self,
        max_frames: usize,
        generation: u32,
        out: &mut Vec<QueuedStreamFrame>,
    ) -> Result<SourceReadStatus, StreamOpenError> {
        if self.next_frame >= self.total_frames || max_frames == 0 {
            return Ok(SourceReadStatus::Eof);
        }
        let remaining = self.total_frames.saturating_sub(self.next_frame);
        let frames_to_read = (max_frames.min(DECODE_CHUNK_FRAMES) as u64).min(remaining) as usize;
        if frames_to_read == 0 {
            return Ok(SourceReadStatus::Eof);
        }

        let channels = usize::from(self.channels);
        let start_frame = self.next_frame;
        let start_sample = (start_frame as usize).saturating_mul(channels);
        let slice = &self.samples[start_sample..start_sample + frames_to_read * channels];
        out.reserve(frames_to_read);

        if channels == 1 {
            for (i, &s) in slice.iter().enumerate() {
                out.push(QueuedStreamFrame::mono(
                    start_frame.saturating_add(i as u64),
                    generation,
                    s,
                ));
            }
        } else {
            for (i, frame) in slice.chunks_exact(channels).enumerate() {
                out.push(QueuedStreamFrame::stereo(
                    start_frame.saturating_add(i as u64),
                    generation,
                    frame[0],
                    frame[1],
                ));
            }
        }

        self.next_frame = self.next_frame.saturating_add(frames_to_read as u64);
        if self.next_frame >= self.total_frames {
            Ok(SourceReadStatus::Eof)
        } else {
            Ok(SourceReadStatus::FramesRead)
        }
    }
}

/// Opens an uncompressed RIFF/WAVE file for O(1) `pread` streaming on the global worker pool.
///
/// # Errors
/// Returns [`StreamOpenError`] if the file cannot be opened, is not uncompressed PCM/Float32
/// RIFF/WAVE, or the worker pool cannot be initialized.
pub fn open_wav_stream(
    path: &Path,
    ring_frames: usize,
) -> Result<SeekableStreamConsumer, StreamOpenError> {
    let pool = global_disk_stream_pool()?;
    open_wav_stream_with_pool(path, ring_frames, pool)
}

/// Opens an uncompressed RIFF/WAVE file for O(1) `pread` streaming on an explicit `pool`.
///
/// # Errors
/// Returns [`StreamOpenError`] if the file cannot be opened or is not uncompressed PCM/Float32 WAV.
pub fn open_wav_stream_with_pool(
    path: &Path,
    ring_frames: usize,
    pool: &SharedDiskStreamPool,
) -> Result<SeekableStreamConsumer, StreamOpenError> {
    let source = WavSeekableSource::open(path)?;
    Ok(pool.spawn_stream(Box::new(source), ring_frames))
}

/// Opens any supported audio file (uncompressed WAV via O(1) `pread`, or compressed
/// FLAC/OGG/MP3/AAC/MP4/AIFF via Symphonia accurate `seek()`) on the global worker pool.
///
/// # Errors
/// Returns [`StreamOpenError`] if the file cannot be opened, is unsupported, or the pool
/// cannot be initialized.
pub fn open_audio_stream(
    path: &Path,
    ring_frames: usize,
) -> Result<SeekableStreamConsumer, StreamOpenError> {
    let pool = global_disk_stream_pool()?;
    open_audio_stream_with_pool(path, ring_frames, pool)
}

/// Opens any supported audio file on an explicit `pool`, preferring the codec-free O(1)
/// WAV streamer and falling back to Symphonia's accurate `FormatReader::seek()` for
/// compressed formats.
///
/// # Errors
/// Returns [`StreamOpenError`] if the file cannot be opened or decoded by either backend.
pub fn open_audio_stream_with_pool(
    path: &Path,
    ring_frames: usize,
    pool: &SharedDiskStreamPool,
) -> Result<SeekableStreamConsumer, StreamOpenError> {
    match WavSeekableSource::open(path) {
        Ok(wav_source) => Ok(pool.spawn_stream(Box::new(wav_source), ring_frames)),
        Err(StreamOpenError::Io(io_err)) => Err(StreamOpenError::Io(io_err)),
        Err(wav_err) => {
            #[cfg(feature = "symphonia-web")]
            {
                crate::logging::debug!(
                    "WAV fast path declined ({wav_err}); falling back to Symphonia seekable source"
                );
                let sym_source = SymphoniaSeekableSource::open(path)?;
                Ok(pool.spawn_stream(Box::new(sym_source), ring_frames))
            }
            #[cfg(not(feature = "symphonia-web"))]
            {
                Err(wav_err)
            }
        }
    }
}
