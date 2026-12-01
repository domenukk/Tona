use std::{
    borrow::Cow, collections::HashMap, string::String, sync::atomic::AtomicBool, thread::JoinHandle,
};

use audio_engine::{AudioCommand, NodeId, io::WavWriter, queues::CommandQueue};

/// A single active recording session.
#[derive(Debug)]
pub struct RecordingSession {
    /// Join handle for the background writer thread.
    pub thread: Option<JoinHandle<()>>,
}

/// Configuration for a recording session.
#[derive(Debug, Clone)]
pub struct RecordingConfig {
    /// Path to the output WAV file.
    pub path: String,
    /// Sample rate of the recording.
    pub sample_rate: u32,
    /// Number of channels (1 for mono, 2 for stereo).
    pub channels: u16,
    /// Optional target sample rate for internal resampling.
    pub target_rate: Option<f64>,
}

#[derive(Debug)]
pub enum RecordingError {
    AlreadyRecording,
    QueueFull,
}

#[derive(Debug)]
pub enum StopRecordingError {
    NotRecording,
    QueueFull,
}

/// Service that coordinates background recording with the audio engine.
#[derive(Debug, Default)]
pub struct BackgroundRecordingService {
    /// Active sessions indexed by (`NodeId`, `PortName`).
    active_sessions: HashMap<(NodeId, Cow<'static, str>), RecordingSession>,
}

impl BackgroundRecordingService {
    /// Create a new `BackgroundRecordingService`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Start recording a port from a node to a WAV file.
    ///
    /// # Errors
    /// Returns an error if the node/port is already being recorded or if the command queue is full.
    pub fn start_recording(
        &mut self,
        command_sender: &CommandQueue,
        node_id: NodeId,
        port_name: impl Into<Cow<'static, str>>,
        config: RecordingConfig,
    ) -> Result<(), RecordingError> {
        let port_cow = port_name.into();
        let key = (node_id, port_cow.clone());

        if self.active_sessions.contains_key(&key) {
            return Err(RecordingError::AlreadyRecording);
        }

        // 1. Create a ring buffer for the tap (large enough for some buffering, e.g. 1 second)
        let buffer_size = (config.sample_rate as usize * config.channels as usize).max(8192);
        let (producer, consumer) = rtrb::RingBuffer::new(buffer_size);

        // 2. Spawn the disk writer worker
        let thread =
            DiskWriterWorker::spawn(consumer, config.path, config.sample_rate, config.channels);

        // 3. Send the command to the engine to attach the tap
        command_sender
            .send(AudioCommand::AddTrackingTap {
                node_id,
                port_name: port_cow.clone(),
                producer: audio_engine::graph::SendProducer(producer),
                target_rate: config.target_rate,
            })
            .map_err(|e| {
                bevy::log::error!("Failed to send AddTrackingTap command: {e:?}");
                RecordingError::QueueFull
            })?;

        // 4. Store the session
        self.active_sessions.insert(
            key,
            RecordingSession {
                thread: Some(thread),
            },
        );

        Ok(())
    }

    /// Stop an active recording session.
    ///
    /// This will send a command to the engine to remove the tap, which will in turn cause
    /// the background writer thread to flush and finish.
    ///
    /// # Errors
    /// Returns an error if no active session is found for the given node/port.
    pub fn stop_recording(
        &mut self,
        command_sender: &CommandQueue,
        node_id: NodeId,
        port_name: &str,
    ) -> Result<Option<JoinHandle<()>>, StopRecordingError> {
        let port_cow = Cow::Owned(port_name.to_string());
        let key = (node_id, port_cow);

        if let Some(mut session) = self.active_sessions.remove(&key) {
            // 1. Tell engine to remove the tap
            command_sender
                .send(AudioCommand::RemoveTrackingTap {
                    node_id,
                    port_name: Cow::Owned(port_name.to_string()),
                })
                .map_err(|e| {
                    bevy::log::error!("Failed to send RemoveTrackingTap command: {e:?}");
                    StopRecordingError::QueueFull
                })?;

            // 2. Return the JoinHandle to allow the caller to join when ready
            Ok(session.thread.take())
        } else {
            Err(StopRecordingError::NotRecording)
        }
    }

    /// Returns a list of active recording keys.
    #[must_use]
    pub fn active_recordings(&self) -> Vec<(NodeId, String)> {
        self.active_sessions
            .keys()
            .map(|(id, port)| (*id, port.to_string()))
            .collect()
    }
}

/// A background worker that pulls data from an ATRB consumer and writes it to a WAV file.
pub struct DiskWriterWorker {
    pub consumer: rtrb::Consumer<f32>,
    pub writer: WavWriter<std::fs::File>,
    pub running: AtomicBool,
}

impl core::fmt::Debug for DiskWriterWorker {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DiskWriterWorker")
            .field("writer", &self.writer)
            .field("running", &self.running)
            .finish_non_exhaustive()
    }
}

/// Standard chunk size (in samples) pulled from the SPSC ring buffer per disk write.
const DISK_WRITER_CHUNK_SAMPLES: usize = 1024;

impl DiskWriterWorker {
    /// Spawns the worker in a background thread.
    ///
    /// If the output file cannot be created or written to, the error is logged
    /// and the thread terminates cleanly.
    pub fn spawn(
        mut consumer: rtrb::Consumer<f32>,
        path: String,
        sample_rate: u32,
        channels: u16,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            if let Err(e) = Self::run_writer(&mut consumer, &path, sample_rate, channels) {
                bevy::log::error!("DiskWriterWorker error for '{path}': {e}");
            }
        })
    }

    /// Inner recording loop extracted for `?`-based error handling.
    fn run_writer(
        consumer: &mut rtrb::Consumer<f32>,
        path: &str,
        sample_rate: u32,
        channels: u16,
    ) -> Result<(), std::io::Error> {
        use std::path::Path;

        let path_obj = Path::new(path);
        let parent = path_obj.parent().unwrap_or_else(|| Path::new(""));
        let file_stem = path_obj
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("record");
        let extension = path_obj
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("wav");

        let mut part = 1;
        let mut current_path = path.to_string();
        let mut writer = Self::new_writer(&current_path, sample_rate, channels)?;
        bevy::log::info!("CREATED FILE: {current_path}");

        loop {
            let want = if consumer.is_abandoned() {
                consumer.slots().min(DISK_WRITER_CHUNK_SAMPLES)
            } else {
                DISK_WRITER_CHUNK_SAMPLES
            };
            let processed = if want > 0 {
                match consumer.read_chunk(want) {
                    Ok(chunk) => {
                        let (s1, s2) = chunk.as_slices();

                        if let Some(nan_pos) = Self::find_nan_position(s1, s2) {
                            Self::handle_nan_split(
                                &mut writer,
                                s1,
                                s2,
                                nan_pos,
                                channels as usize,
                            )?;
                            part += 1;
                            current_path = parent
                                .join(format!("{file_stem}_{part}.{extension}"))
                                .to_str()
                                .unwrap_or("rotated.wav")
                                .to_string();
                            writer = Self::new_writer(&current_path, sample_rate, channels)?;
                            Self::write_after_nan(&mut writer, s1, s2, nan_pos, channels as usize)?;
                        } else {
                            writer.write_samples(s1).map_err(Self::wav_err)?;
                            writer.write_samples(s2).map_err(Self::wav_err)?;
                        }
                        chunk.commit_all();
                        true
                    }
                    Err(rtrb::chunks::ChunkError::TooFewSlots(_)) => false,
                }
            } else {
                false
            };

            if consumer.is_abandoned() && !processed && consumer.slots() == 0 {
                break;
            }

            if !processed {
                std::thread::sleep(core::time::Duration::from_millis(10));
            }
        }

        writer.finalize().map_err(Self::wav_err)?;
        bevy::log::info!("Recording finished: {path}");
        Ok(())
    }

    fn wav_err<E: core::fmt::Debug>(e: E) -> std::io::Error {
        std::io::Error::other(format!("{e:?}"))
    }

    fn new_writer(
        path: &str,
        sample_rate: u32,
        channels: u16,
    ) -> Result<WavWriter<std::fs::File>, std::io::Error> {
        let file = std::fs::File::create(path)?;
        WavWriter::new(
            file,
            sample_rate,
            channels,
            audio_engine::io::DitherType::Tpdf,
            audio_engine::io::BitDepth::Pcm16,
        )
        .map_err(Self::wav_err)
    }

    fn find_nan_position(s1: &[f32], s2: &[f32]) -> Option<usize> {
        for (i, &sample) in s1.iter().chain(s2.iter()).enumerate() {
            if sample.is_nan() {
                return Some(i);
            }
        }
        None
    }

    /// Writes samples up to the NaN position and finalizes the current writer.
    fn handle_nan_split(
        writer: &mut WavWriter<std::fs::File>,
        s1: &[f32],
        s2: &[f32],
        nan_pos: usize,
        channels: usize,
    ) -> Result<(), std::io::Error> {
        let frame_channels = channels.max(1);
        let aligned_pos = (nan_pos / frame_channels) * frame_channels;
        if aligned_pos < s1.len() {
            writer
                .write_samples(&s1[..aligned_pos])
                .map_err(Self::wav_err)?;
        } else {
            let p2 = aligned_pos - s1.len();
            writer.write_samples(s1).map_err(Self::wav_err)?;
            writer.write_samples(&s2[..p2]).map_err(Self::wav_err)?;
        }
        writer.finalize().map_err(Self::wav_err)?;
        Ok(())
    }

    /// Writes remaining samples after the NaN boundary to a new writer.
    fn write_after_nan(
        writer: &mut WavWriter<std::fs::File>,
        s1: &[f32],
        s2: &[f32],
        nan_pos: usize,
        channels: usize,
    ) -> Result<(), std::io::Error> {
        if nan_pos < s1.len() {
            let skip = nan_pos + channels;
            if skip <= s1.len() {
                writer.write_samples(&s1[skip..]).map_err(Self::wav_err)?;
                writer.write_samples(s2).map_err(Self::wav_err)?;
            } else {
                let s2_skip = skip - s1.len();
                if s2_skip < s2.len() {
                    writer
                        .write_samples(&s2[s2_skip..])
                        .map_err(Self::wav_err)?;
                }
            }
        } else {
            let p2 = nan_pos - s1.len();
            let skip = p2 + channels;
            if skip < s2.len() {
                writer.write_samples(&s2[skip..]).map_err(Self::wav_err)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_writer_drains_final_tail_fewer_than_1024_samples_on_abandon() {
        let dir = tempfile::tempdir().expect("tempdir must succeed");
        let wav_path = dir.path().join("short_tail.wav");
        let wav_path_str = wav_path.to_string_lossy().into_owned();

        let (consumer, tail_samples) = {
            let (mut producer, consumer) = rtrb::RingBuffer::new(4096);
            let tail_samples: usize = 300; // Strictly < 1024 (150 stereo frames)
            let mut write_chunk = producer
                .write_chunk(tail_samples)
                .expect("ring buffer must accept 300 samples");
            let (s1, s2) = write_chunk.as_mut_slices();
            s1.fill(0.25);
            s2.fill(0.25);
            write_chunk.commit_all();
            (consumer, tail_samples)
        };

        let handle = DiskWriterWorker::spawn(consumer, wav_path_str, 48_000, 2);
        assert!(
            handle.join().is_ok(),
            "DiskWriterWorker thread must exit cleanly"
        );

        let meta = std::fs::metadata(&wav_path).expect("WAV file must be created");
        // WAV header (44 bytes) + 300 PCM16 samples (600 bytes) = 644 bytes.
        assert_eq!(
            meta.len(),
            44 + (tail_samples as u64) * 2,
            "All tail samples (< 1024) must be flushed to disk on abandon"
        );
    }
}
