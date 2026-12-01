//! Background streaming WAV recorder consuming lock-free `rtrb::Consumer<f32>` streams (`Wave 4B`).
//!
//! Runs on a dedicated non-RT background I/O thread, writes WAV blocks incrementally via
//! [`crate::io::WavWriter`], rotates cleanly to Take `N + 1` whenever a full-frame `NaN`
//! take-separator arrives, updates [`RecordingPeakStripes`] live via a non-blocking `try_read`
//! snapshot, and deterministically drains, flushes, and joins on [`StreamingDiskRecorder::stop`]
//! and [`Drop`].

use alloc::{
    format,
    string::{String, ToString},
    sync::Arc,
    vec::Vec,
};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::{
    fs::File,
    path::PathBuf,
    thread::{self, JoinHandle},
    time::Duration,
};

use spin::RwLock;

use super::stripes::RecordingPeakStripes;
use crate::io::{AudioIoError, BitDepth, DitherType, WavWriter};

/// Background worker idle sleep interval when the ring buffer is empty (milliseconds).
const WORKER_IDLE_SLEEP_MS: u64 = 1;

/// Maximum samples read per lock-free ring buffer chunk pull.
const MAX_DRAIN_CHUNK_SAMPLES: usize = 8192;

/// Target sample batch size accumulated before writing to [`WavWriter`].
const WRITE_BATCH_SAMPLES: usize = 4096;

/// Fallback file stem used when the caller supplies an empty or non-alphanumeric stem.
const FALLBACK_RECORDING_STEM: &str = "take";

/// First 1-based take number assigned to a streaming recording session.
const FIRST_TAKE_NUMBER: u32 = 1;

/// Configuration for [`StreamingDiskRecorder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamingDiskRecorderConfig {
    /// Directory where recorded take WAV files (`{file_stem}_take{N}.wav`) are written.
    pub output_dir: PathBuf,
    /// Base filename stem for recorded takes.
    pub file_stem: String,
    /// Audio sample rate in Hz (`> 0`).
    pub sample_rate: u32,
    /// Interleaved audio channel count (`>= 1`).
    pub channels: u16,
    /// WAV bit depth (`BitDepth::Float32` by default).
    pub bit_depth: BitDepth,
    /// Dithering algorithm for integer PCM bit depths (`DitherType::None` by default).
    pub dither_type: DitherType,
}

impl StreamingDiskRecorderConfig {
    /// Creates a new configuration defaulting to 32-bit float WAV with no dither.
    #[must_use]
    pub fn new(
        output_dir: PathBuf,
        file_stem: impl Into<String>,
        sample_rate: u32,
        channels: u16,
    ) -> Self {
        Self {
            output_dir,
            file_stem: file_stem.into(),
            sample_rate,
            channels,
            bit_depth: BitDepth::Float32,
            dither_type: DitherType::None,
        }
    }
}

/// Metadata for a finalized take WAV file produced by [`StreamingDiskRecorder`].
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedTakeFile {
    /// 1-based take number (`1`, `2`, ...).
    pub take_number: u32,
    /// Absolute or configured path to the finalized WAV file on disk.
    pub path: PathBuf,
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
    /// Total frames written into this take's WAV file.
    pub frames_written: u64,
    /// Final peak stripes computed incrementally for this take.
    pub peak_stripes: RecordingPeakStripes,
}

/// Non-blocking snapshot of live streaming recording progress and waveform peak stripes.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingPreviewSnapshot {
    /// 1-based index of the currently active (or most recently rotated) take.
    pub active_take_number: u32,
    /// Count of already finalized takes written to disk.
    pub completed_takes: usize,
    /// Frames written so far into the currently active take.
    pub active_take_frames: u64,
    /// Total frames written across all takes in this session.
    pub total_frames_written: u64,
    /// Live incremental peak stripes for the currently active take.
    pub peak_stripes: RecordingPeakStripes,
}

/// Sanitizes a user-provided file stem into filesystem-safe ASCII characters.
#[must_use]
fn sanitize_file_stem(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        FALLBACK_RECORDING_STEM.to_string()
    } else {
        out
    }
}

/// Internal state owned exclusively by the background I/O worker thread.
struct StreamingWorkerState {
    consumer: rtrb::Consumer<f32>,
    output_dir: PathBuf,
    sanitized_stem: String,
    sample_rate: u32,
    channels: u16,
    bit_depth: BitDepth,
    dither_type: DitherType,
    next_take_number: u32,
    active_writer: Option<(PathBuf, WavWriter<File>)>,
    active_take_frames: u64,
    active_stripes: RecordingPeakStripes,
    drain_scratch: Vec<f32>,
    frame_carry: Vec<f32>,
    write_batch: Vec<f32>,
    completed: Vec<RecordedTakeFile>,
    completed_count_atomic: Arc<AtomicUsize>,
    total_frames_atomic: Arc<AtomicU64>,
    shared_preview: Arc<RwLock<RecordingPreviewSnapshot>>,
}

impl StreamingWorkerState {
    fn drain_available(&mut self) -> Result<usize, AudioIoError> {
        let avail = self.consumer.slots();
        if avail == 0 {
            return Ok(0);
        }
        let to_read = avail.min(MAX_DRAIN_CHUNK_SAMPLES);
        self.drain_scratch.clear();
        {
            let chunk = match self.consumer.read_chunk(to_read) {
                Ok(c) => c,
                Err(err) => {
                    crate::logging::debug!("StreamingDiskRecorder read_chunk raced: {err:?}");
                    return Ok(0);
                }
            };
            let (first, second) = chunk.as_slices();
            self.drain_scratch.extend_from_slice(first);
            self.drain_scratch.extend_from_slice(second);
            chunk.commit_all();
        }

        let samples_read = self.drain_scratch.len();
        let channels = usize::from(self.channels);
        let drained = core::mem::take(&mut self.drain_scratch);
        let mut frame_buf = Vec::with_capacity(channels);
        let mut process_error: Option<AudioIoError> = None;

        for &sample in &drained {
            self.frame_carry.push(sample);
            if self.frame_carry.len() < channels {
                continue;
            }
            frame_buf.clear();
            frame_buf.extend_from_slice(&self.frame_carry);
            self.frame_carry.clear();

            if let Err(err) = self.ingest_complete_frame(&frame_buf) {
                process_error = Some(err);
                break;
            }
        }
        self.drain_scratch = drained;
        self.drain_scratch.clear();

        if let Some(err) = process_error {
            return Err(err);
        }

        self.flush_write_batch()?;
        Ok(samples_read)
    }

    fn ingest_complete_frame(&mut self, frame: &[f32]) -> Result<(), AudioIoError> {
        let is_take_separator = frame.iter().all(|s| s.is_nan());
        if is_take_separator {
            self.flush_write_batch()?;
            self.rotate_take_if_non_empty()?;
            return Ok(());
        }

        for &sample in frame {
            let finite = if sample.is_finite() { sample } else { 0.0 };
            self.write_batch.push(finite);
        }
        if self.write_batch.len() >= WRITE_BATCH_SAMPLES {
            self.flush_write_batch()?;
        }
        Ok(())
    }

    fn ensure_active_writer(&mut self) -> Result<&mut WavWriter<File>, AudioIoError> {
        if self.active_writer.is_none() {
            let file_name = format!("{}_take{}.wav", self.sanitized_stem, self.next_take_number);
            let path = self.output_dir.join(file_name);
            let file = File::create(&path)?;
            let writer = WavWriter::new(
                file,
                self.sample_rate,
                self.channels,
                self.dither_type,
                self.bit_depth,
            )?;
            self.active_writer = Some((path, writer));
        }
        match self.active_writer.as_mut() {
            Some((_, writer)) => Ok(writer),
            None => Err(AudioIoError::Custom("Active WAV writer missing after init")),
        }
    }

    fn flush_write_batch(&mut self) -> Result<(), AudioIoError> {
        if self.write_batch.is_empty() {
            return Ok(());
        }
        let channels = usize::from(self.channels);
        let frames_in_batch = (self.write_batch.len() / channels) as u64;
        let batch = core::mem::take(&mut self.write_batch);

        let write_res = {
            let writer = self.ensure_active_writer()?;
            writer.write_samples(&batch)
        };
        self.write_batch = batch;
        self.active_stripes.push_interleaved(&self.write_batch);
        self.write_batch.clear();
        write_res?;

        self.active_take_frames = self.active_take_frames.saturating_add(frames_in_batch);
        self.total_frames_atomic
            .fetch_add(frames_in_batch, Ordering::Release);
        self.publish_preview_snapshot();
        Ok(())
    }

    fn rotate_take_if_non_empty(&mut self) -> Result<(), AudioIoError> {
        if self.active_take_frames == 0 {
            return Ok(());
        }
        if let Some((path, mut writer)) = self.active_writer.take() {
            writer.finalize()?;
            let finalized_stripes = self.active_stripes.clone();
            self.completed.push(RecordedTakeFile {
                take_number: self.next_take_number,
                path,
                sample_rate: self.sample_rate,
                channels: self.channels,
                frames_written: self.active_take_frames,
                peak_stripes: finalized_stripes,
            });
            self.completed_count_atomic
                .store(self.completed.len(), Ordering::Release);
            self.next_take_number = self.next_take_number.saturating_add(1);
            self.active_take_frames = 0;
            self.active_stripes.reset();
            self.publish_preview_snapshot();
        }
        Ok(())
    }

    fn publish_preview_snapshot(&self) {
        let mut guard = self.shared_preview.write();
        guard.active_take_number = self.next_take_number;
        guard.completed_takes = self.completed.len();
        guard.active_take_frames = self.active_take_frames;
        guard.total_frames_written = self.total_frames_atomic.load(Ordering::Acquire);
        guard.peak_stripes = self.active_stripes.clone();
    }

    fn finish(mut self) -> Result<Vec<RecordedTakeFile>, AudioIoError> {
        self.flush_write_batch()?;
        self.rotate_take_if_non_empty()?;
        Ok(self.completed)
    }
}

/// Dedicated background streaming WAV recorder consuming from [`crate::modules::disk_writer::DiskWriterNode`].
pub struct StreamingDiskRecorder {
    stop_flag: Arc<AtomicBool>,
    running_flag: Arc<AtomicBool>,
    completed_count: Arc<AtomicUsize>,
    total_frames: Arc<AtomicU64>,
    shared_preview: Arc<RwLock<RecordingPreviewSnapshot>>,
    worker_handle: Option<JoinHandle<Result<Vec<RecordedTakeFile>, AudioIoError>>>,
}

impl core::fmt::Debug for StreamingDiskRecorder {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StreamingDiskRecorder")
            .field("is_running", &self.running_flag.load(Ordering::Relaxed))
            .field(
                "completed_takes",
                &self.completed_count.load(Ordering::Relaxed),
            )
            .field("total_frames", &self.total_frames.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl StreamingDiskRecorder {
    /// Spawns the background streaming I/O worker consuming `consumer` and writing takes to disk.
    ///
    /// # Errors
    /// Returns [`AudioIoError`] if `sample_rate == 0`, `channels == 0`, creating `output_dir`
    /// fails, or spawning the background I/O thread fails.
    pub fn start(
        consumer: rtrb::Consumer<f32>,
        config: StreamingDiskRecorderConfig,
    ) -> Result<Self, AudioIoError> {
        if config.sample_rate == 0 {
            return Err(AudioIoError::Custom(
                "StreamingDiskRecorder sample_rate must be non-zero",
            ));
        }
        if config.channels == 0 {
            return Err(AudioIoError::Custom(
                "StreamingDiskRecorder channels must be non-zero",
            ));
        }
        std::fs::create_dir_all(&config.output_dir)?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let running_flag = Arc::new(AtomicBool::new(true));
        let completed_count = Arc::new(AtomicUsize::new(0));
        let total_frames = Arc::new(AtomicU64::new(0));
        let initial_preview = RecordingPreviewSnapshot {
            active_take_number: FIRST_TAKE_NUMBER,
            completed_takes: 0,
            active_take_frames: 0,
            total_frames_written: 0,
            peak_stripes: RecordingPeakStripes::new(usize::from(config.channels)),
        };
        let shared_preview = Arc::new(RwLock::new(initial_preview));

        let worker_stop = stop_flag.clone();
        let worker_running = running_flag.clone();
        let sanitized_stem = sanitize_file_stem(&config.file_stem);
        let channels_usize = usize::from(config.channels);

        let mut state = StreamingWorkerState {
            consumer,
            output_dir: config.output_dir,
            sanitized_stem,
            sample_rate: config.sample_rate,
            channels: config.channels,
            bit_depth: config.bit_depth,
            dither_type: config.dither_type,
            next_take_number: FIRST_TAKE_NUMBER,
            active_writer: None,
            active_take_frames: 0,
            active_stripes: RecordingPeakStripes::new(channels_usize),
            drain_scratch: Vec::with_capacity(MAX_DRAIN_CHUNK_SAMPLES),
            frame_carry: Vec::with_capacity(channels_usize),
            write_batch: Vec::with_capacity(WRITE_BATCH_SAMPLES),
            completed: Vec::new(),
            completed_count_atomic: completed_count.clone(),
            total_frames_atomic: total_frames.clone(),
            shared_preview: shared_preview.clone(),
        };

        let handle = thread::Builder::new()
            .name("audio-streaming-wav-recorder".to_string())
            .spawn(move || {
                let outcome =
                    run_streaming_worker(&mut state, &worker_stop).and_then(|()| state.finish());
                worker_running.store(false, Ordering::Release);
                outcome
            })?;

        Ok(Self {
            stop_flag,
            running_flag,
            completed_count,
            total_frames,
            shared_preview,
            worker_handle: Some(handle),
        })
    }

    /// Attempts a non-blocking read of the latest live preview snapshot and peak stripes.
    #[must_use]
    pub fn try_preview_snapshot(&self) -> Option<RecordingPreviewSnapshot> {
        self.shared_preview.try_read().map(|guard| guard.clone())
    }

    /// Number of takes already finalized and rotated to disk.
    #[must_use]
    pub fn completed_takes_count(&self) -> usize {
        self.completed_count.load(Ordering::Acquire)
    }

    /// Total frames written across all takes so far.
    #[must_use]
    pub fn total_frames_written(&self) -> u64 {
        self.total_frames.load(Ordering::Acquire)
    }

    /// Whether the background I/O thread is still actively running.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running_flag.load(Ordering::Acquire)
    }

    /// Signals the background worker to drain all remaining ring-buffer samples, finalize the
    /// active WAV take, join the worker thread, and return all recorded takes.
    ///
    /// # Errors
    /// Returns [`AudioIoError`] if any WAV I/O operation failed or the worker thread panicked.
    pub fn stop(mut self) -> Result<Vec<RecordedTakeFile>, AudioIoError> {
        self.stop_flag.store(true, Ordering::Release);
        let Some(handle) = self.worker_handle.take() else {
            return Ok(Vec::new());
        };
        match handle.join() {
            Ok(result) => result,
            Err(panic_payload) => {
                crate::logging::error!(
                    "StreamingDiskRecorder worker thread panicked: {panic_payload:?}"
                );
                Err(AudioIoError::Custom(
                    "StreamingDiskRecorder worker thread panicked",
                ))
            }
        }
    }
}

impl Drop for StreamingDiskRecorder {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.worker_handle.take() {
            match handle.join() {
                Ok(Ok(_takes)) => {}
                Ok(Err(err)) => {
                    crate::logging::error!(
                        "StreamingDiskRecorder failed during Drop flush: {err:?}"
                    );
                }
                Err(panic_payload) => {
                    crate::logging::error!(
                        "StreamingDiskRecorder worker panicked during Drop: {panic_payload:?}"
                    );
                }
            }
        }
    }
}

/// Worker loop draining chunks until `stop_flag` is raised and the ring buffer is completely empty.
fn run_streaming_worker(
    state: &mut StreamingWorkerState,
    stop_flag: &AtomicBool,
) -> Result<(), AudioIoError> {
    loop {
        let drained = state.drain_available()?;
        if drained == 0 {
            if stop_flag.load(Ordering::Acquire) {
                while state.drain_available()? > 0 {}
                return Ok(());
            }
            thread::sleep(Duration::from_millis(WORKER_IDLE_SLEEP_MS));
        }
    }
}
