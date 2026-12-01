use alloc::vec::Vec;

use super::constants::MAX_STREAM_VOICES;
use crate::data_model::{MAX_RECORDING_FRAMES, MAX_SAMPLES, SampleInfo, Storage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickResult {
    WorkDone,
    NoWork,
    Shutdown,
}

/// `StreamCommand` enum.
#[derive(Debug, Clone, Copy)]
pub enum StreamCommand {
    PlayVoice {
        voice_idx: usize,
        sample_index: usize,
        start_frame: u32,
    },
    StopVoice {
        voice_idx: usize,
    },
    StartRecording {
        sample_index: usize,
    },
    StopRecording {
        sample_rate: u32,
        trim_frames: u32,
    },
    ReloadHeaders,
    UpdateSample {
        note: u8,
        info: crate::data_model::SampleInfo,
    },
    Shutdown,
}

/// `DiskStreamerBackend` struct.
// SAFETY: DiskStreamerBackend uses `SendConsumer`/`SendProducer` (rtrb) accessed via `&mut self` on the backend thread, and `Arc<Mutex<dyn Storage>>`. No unsynchronized sharing.
unsafe impl Sync for DiskStreamerBackend {}
// SAFETY: DiskStreamerBackend only holds `Send`-safe channel endpoints and an `Arc<Mutex<dyn Storage>>`; ownership is moved to the backend thread with no shared aliasing.
unsafe impl Send for DiskStreamerBackend {}

pub struct DiskStreamerBackend {
    /// The `storage`.
    pub storage: alloc::sync::Arc<spin::Mutex<dyn Storage>>,
    /// The `command_rx`.
    pub command_rx: crate::graph::SendConsumer<StreamCommand>,
    // Data flowing from backend TO audio thread (playback)
    /// The `voice_tx`.
    pub voice_tx: Vec<crate::graph::SendProducer<i16>>,
    // Data flowing from audio thread TO backend (recording)
    /// The `record_rx`.
    pub record_rx: crate::graph::SendConsumer<i16>,

    /// The `samples`.
    pub samples: [SampleInfo; 128],

    // Playback state per voice
    // (playing, sample_index, current_frame, block_start)
    /// The `active_voices`.
    pub active_voices: [(bool, usize, u32, u32); MAX_STREAM_VOICES],

    // Recording
    /// The `recording_active`.
    pub recording_active: bool,
    /// The `recording_sample_index`.
    pub recording_sample_index: usize,
    /// The `recording_pos_samples`.
    pub recording_pos_samples: u32,
}

impl core::fmt::Debug for DiskStreamerBackend {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DiskStreamerBackend")
            .finish_non_exhaustive()
    }
}

impl DiskStreamerBackend {
    /// Allocates and initializes a [`DiskStreamerBackend`] directly on the heap without placing
    /// a `4 KiB` `[SampleInfo; 128]` temporary on the caller's stack.
    #[must_use]
    pub fn new_boxed(
        storage: alloc::sync::Arc<spin::Mutex<dyn Storage>>,
        command_rx: crate::graph::SendConsumer<StreamCommand>,
        voice_tx: Vec<crate::graph::SendProducer<i16>>,
        record_rx: crate::graph::SendConsumer<i16>,
    ) -> alloc::boxed::Box<Self> {
        let mut uninit = alloc::boxed::Box::<Self>::new_uninit();
        let ptr = uninit.as_mut_ptr();
        // SAFETY: `ptr` points to uniquely owned heap storage for `DiskStreamerBackend`; every
        // field (including all 128 `Copy` `SampleInfo` slots and `active_voices`) is written
        // before `assume_init()` converts the allocation to `Box<Self>`.
        unsafe {
            (&raw mut (*ptr).storage).write(storage);
            (&raw mut (*ptr).command_rx).write(command_rx);
            (&raw mut (*ptr).voice_tx).write(voice_tx);
            (&raw mut (*ptr).record_rx).write(record_rx);
            let samples_ptr = (&raw mut (*ptr).samples).cast::<SampleInfo>();
            for idx in 0..128 {
                samples_ptr
                    .add(idx)
                    .write(crate::data_model::EMPTY_SAMPLE_INFO);
            }
            (&raw mut (*ptr).active_voices).write([(false, 0, 0, 0); MAX_STREAM_VOICES]);
            (&raw mut (*ptr).recording_active).write(false);
            (&raw mut (*ptr).recording_sample_index).write(0);
            (&raw mut (*ptr).recording_pos_samples).write(0);
            uninit.assume_init()
        }
    }

    /// Ticks the backend, processing commands and streaming data.
    ///
    /// # Panics
    ///
    /// Panics if `MAX_RECORDING_FRAMES` does not fit in `u32`.
    pub fn tick(&mut self) -> TickResult {
        let res1 = self.process_commands();
        if res1 == TickResult::Shutdown {
            return TickResult::Shutdown;
        }
        let res2 = self.process_recording();
        let res3 = self.process_playback();

        if res1 == TickResult::WorkDone
            || res2 == TickResult::WorkDone
            || res3 == TickResult::WorkDone
        {
            TickResult::WorkDone
        } else {
            TickResult::NoWork
        }
    }

    fn process_commands(&mut self) -> TickResult {
        let mut work_done = false;
        while let Ok(cmd) = self.command_rx.0.pop() {
            work_done = true;
            match cmd {
                StreamCommand::PlayVoice {
                    voice_idx,
                    sample_index,
                    start_frame,
                } => {
                    if voice_idx < MAX_STREAM_VOICES && sample_index < self.samples.len() {
                        self.active_voices[voice_idx] =
                            (true, sample_index, start_frame, start_frame);
                    }
                }
                StreamCommand::StopVoice { voice_idx } => {
                    if voice_idx < MAX_STREAM_VOICES {
                        self.active_voices[voice_idx].0 = false;
                    }
                }
                StreamCommand::StartRecording { sample_index } => {
                    self.recording_active = true;
                    self.recording_sample_index = sample_index;
                    self.recording_pos_samples = 0;
                }
                StreamCommand::StopRecording {
                    sample_rate,
                    trim_frames,
                } => {
                    self.recording_active = false;
                    let index = self.recording_sample_index;
                    if index < 128 {
                        let info = &mut self.samples[index];
                        let byte_offset = crate::data_model::SAMPLE_DATA_OFFSET
                            + (index * MAX_RECORDING_FRAMES * 4);
                        info.data_offset = match u32::try_from(byte_offset) {
                            Ok(offset) => offset,
                            Err(err) => {
                                crate::logging::warn!(
                                    "Sampler backend: sample data_offset {byte_offset} overflows u32 ({err})"
                                );
                                0
                            }
                        };

                        let final_count = self.recording_pos_samples.saturating_sub(trim_frames);
                        info.num_samples = final_count;
                        info.data_length = final_count * 4; // Stereo i16
                        info.sample_rate = sample_rate;
                        info.channels = 2;
                        info.bit_depth = 16;
                        info.flags = 0;

                        // Write sample table entry back to storage
                        let mut st = self.storage.lock();
                        let entry_offset = crate::data_model::HEADER_SIZE
                            + index * crate::data_model::SAMPLE_ENTRY_SIZE;
                        st.write_u32(entry_offset, info.data_offset);
                        st.write_u32(entry_offset + 4, info.data_length);
                        st.write_u32(entry_offset + 8, info.sample_rate);
                        st.write_u32(entry_offset + 12, info.num_samples);
                        st.write_u8(entry_offset + 16, info.channels);
                        st.write_u8(entry_offset + 17, info.bit_depth);
                        st.write_u16(entry_offset + 18, info.flags);

                        st.write(0, &crate::data_model::MAGIC);
                        st.write_u16(4, crate::data_model::VERSION);
                    }
                }
                StreamCommand::UpdateSample { note, info } => {
                    self.samples[note as usize] = info;
                }
                StreamCommand::ReloadHeaders => {
                    let st = self.storage.lock();
                    for (i, slot) in self.samples.iter_mut().enumerate().take(MAX_SAMPLES) {
                        *slot = SampleInfo::from_storage(&*st, i);
                    }
                }
                StreamCommand::Shutdown => {
                    return TickResult::Shutdown;
                }
            }
        }
        if work_done {
            TickResult::WorkDone
        } else {
            TickResult::NoWork
        }
    }

    fn process_recording(&mut self) -> TickResult {
        let mut work_done = false;
        if self.recording_active {
            let num_available = self.record_rx.0.slots();
            let frames_available = num_available / 2;
            if frames_available > 0 {
                work_done = true;
                let mut st = self.storage.lock();
                let data_offset = self.samples[self.recording_sample_index].data_offset as usize;

                match self.record_rx.0.read_chunk(frames_available * 2) {
                    Ok(chunk) => {
                        let slices: [&[i16]; 2] = chunk.as_slices().into();

                        for chunk_slice in slices {
                            for pair in chunk_slice.as_chunks::<2>().0 {
                                if self.recording_pos_samples
                                    >= MAX_RECORDING_FRAMES.min(u32::MAX as usize) as u32
                                {
                                    self.recording_active = false;
                                    break;
                                }
                                let l = pair[0];
                                let r = pair[1];
                                let offset =
                                    data_offset + (self.recording_pos_samples as usize * 4);
                                st.write(offset, &l.to_le_bytes());
                                st.write(offset + 2, &r.to_le_bytes());
                                self.recording_pos_samples += 1;
                            }
                        }
                        chunk.commit_all();
                    }
                    Err(err) => {
                        crate::logging::debug!(
                            "Sampler backend: record_rx read_chunk unavailable ({err:?})"
                        );
                    }
                }
            }
        }
        if work_done {
            TickResult::WorkDone
        } else {
            TickResult::NoWork
        }
    }

    fn process_playback(&mut self) -> TickResult {
        const CHUNK_FRAMES: usize = 32;
        const MAX_CHUNK_SAMPLES: usize = CHUNK_FRAMES * 2;
        let mut work_done = false;
        for i in 0..MAX_STREAM_VOICES {
            if !self.active_voices[i].0 || i >= self.voice_tx.len() {
                continue;
            }
            let (_playing, sample_idx, _current_frame, mut block_start) = self.active_voices[i];
            if sample_idx >= self.samples.len() {
                continue;
            }

            let info = &self.samples[sample_idx];
            let ch = usize::from(info.channels);
            if ch == 0 {
                continue;
            }
            let max_frames_per_chunk = (MAX_CHUNK_SAMPLES / ch).max(1);
            let tx = &mut self.voice_tx[i].0;

            let slots = tx.slots();
            let mut frames_to_read = slots / ch;

            if frames_to_read > 0 && block_start < info.num_samples {
                let st = self.storage.lock();

                while frames_to_read > 0 && block_start < info.num_samples {
                    let remaining = (info.num_samples - block_start) as usize;
                    let local_frames = remaining.min(frames_to_read).min(max_frames_per_chunk);
                    let local_samples = local_frames * ch;
                    if local_samples == 0 || local_samples > MAX_CHUNK_SAMPLES {
                        break;
                    }
                    let mut write_chunk = match tx.write_chunk(local_samples) {
                        Ok(chunk) => chunk,
                        Err(chunk_err) => {
                            crate::logging::debug!(
                                "DiskStreamerBackend write_chunk short on voice {i}: {chunk_err}"
                            );
                            break;
                        }
                    };
                    work_done = true;
                    let mut buf = [0i16; MAX_CHUNK_SAMPLES];
                    read_sample_block(&*st, info, block_start, &mut buf[..local_samples]);

                    let (s1, s2) = write_chunk.as_mut_slices();

                    let mut copied = 0usize;
                    for dest in s1.iter_mut() {
                        *dest = buf[copied];
                        copied += 1;
                    }
                    for dest in s2.iter_mut() {
                        *dest = buf[copied];
                        copied += 1;
                    }

                    write_chunk.commit_all();

                    block_start = block_start.saturating_add(local_frames as u32);
                    frames_to_read = frames_to_read.saturating_sub(local_frames);
                }

                self.active_voices[i].3 = block_start;
            }
        }

        if work_done {
            TickResult::WorkDone
        } else {
            TickResult::NoWork
        }
    }
}

/// Reads a block of interleaved little-endian `i16` PCM samples from `storage`
/// into `buf` starting at `start_frame`.
///
/// Uses checked `u64` byte offsets so extreme `data_offset` values cannot overflow or panic.
pub fn read_sample_block(
    storage: &dyn Storage,
    info: &SampleInfo,
    start_frame: u32,
    buf: &mut [i16],
) {
    /// Stack read buffer size (bytes): 32 frames × 2 channels × 2 bytes/sample.
    const MAX_READ_BYTES: usize = 128;
    const BYTES_PER_SAMPLE: u64 = 2;

    let ch_usize = usize::from(info.channels);
    if ch_usize == 0 {
        return;
    }
    let ch_u64 = u64::from(info.channels);
    let max_frames_in_buf = buf.len() / ch_usize;
    let remaining_frames = info.num_samples.saturating_sub(start_frame) as usize;
    let total_frames = max_frames_in_buf.min(remaining_frames);
    if total_frames == 0 {
        buf.fill(0);
        return;
    }

    let bytes_per_frame = ch_usize.saturating_mul(BYTES_PER_SAMPLE as usize);
    let max_chunk_frames = (MAX_READ_BYTES / bytes_per_frame).max(1);
    let mut stack_buf = [0u8; MAX_READ_BYTES];
    let mut frame_cursor = 0usize;
    let mut out_cursor = 0usize;

    while frame_cursor < total_frames {
        let chunk_frames = (total_frames - frame_cursor).min(max_chunk_frames);
        let chunk_samples = chunk_frames * ch_usize;
        let bytes_to_read = chunk_samples * (BYTES_PER_SAMPLE as usize);
        let abs_frame = u64::from(start_frame).saturating_add(frame_cursor as u64);
        let byte_offset = abs_frame
            .checked_mul(ch_u64)
            .and_then(|s| s.checked_mul(BYTES_PER_SAMPLE))
            .and_then(|rel| u64::from(info.data_offset).checked_add(rel));

        match byte_offset {
            Some(off) if bytes_to_read <= MAX_READ_BYTES => {
                let byte_buf = &mut stack_buf[..bytes_to_read];
                let bytes_read = storage.read_at(off, byte_buf);
                if bytes_read < bytes_to_read {
                    byte_buf[bytes_read..bytes_to_read].fill(0);
                }
                for (i, pair) in byte_buf.as_chunks::<2>().0.iter().enumerate() {
                    buf[out_cursor + i] = i16::from_le_bytes(*pair);
                }
            }
            Some(_) | None => {
                buf[out_cursor..out_cursor + chunk_samples].fill(0);
            }
        }
        frame_cursor += chunk_frames;
        out_cursor += chunk_samples;
    }
    if out_cursor < buf.len() {
        buf[out_cursor..].fill(0);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    /// Minimal in-memory storage for testing.
    struct MemStorage {
        data: alloc::vec::Vec<u8>,
    }

    impl MemStorage {
        fn new(data: alloc::vec::Vec<u8>) -> Self {
            Self { data }
        }
    }

    impl Storage for MemStorage {
        fn read(&self, offset: usize, buf: &mut [u8]) -> usize {
            if offset >= self.data.len() {
                return 0;
            }
            let available = self.data.len() - offset;
            let to_copy = buf.len().min(available);
            buf[..to_copy].copy_from_slice(&self.data[offset..offset + to_copy]);
            to_copy
        }

        fn write(&mut self, offset: usize, buf: &[u8]) -> usize {
            if offset >= self.data.len() {
                return 0;
            }
            let available = self.data.len() - offset;
            let to_copy = buf.len().min(available);
            self.data[offset..offset + to_copy].copy_from_slice(&buf[..to_copy]);
            to_copy
        }

        fn size(&self) -> usize {
            self.data.len()
        }
    }

    fn make_stereo_storage(samples: &[(i16, i16)]) -> (MemStorage, SampleInfo) {
        let mut data = alloc::vec::Vec::with_capacity(samples.len() * 4);
        for (l, r) in samples {
            data.extend_from_slice(&l.to_le_bytes());
            data.extend_from_slice(&r.to_le_bytes());
        }
        let info = SampleInfo {
            data_offset: 0,
            data_length: data.len() as u32,
            sample_rate: 44100,
            num_samples: samples.len() as u32,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };
        (MemStorage::new(data), info)
    }

    fn make_mono_storage(samples: &[i16]) -> (MemStorage, SampleInfo) {
        let mut data = alloc::vec::Vec::with_capacity(samples.len() * 2);
        for s in samples {
            data.extend_from_slice(&s.to_le_bytes());
        }
        let info = SampleInfo {
            data_offset: 0,
            data_length: data.len() as u32,
            sample_rate: 44100,
            num_samples: samples.len() as u32,
            channels: 1,
            bit_depth: 16,
            flags: 0,
        };
        (MemStorage::new(data), info)
    }

    // --- TickResult tests ---

    #[test]
    fn tick_result_equality() {
        assert_eq!(TickResult::WorkDone, TickResult::WorkDone);
        assert_eq!(TickResult::NoWork, TickResult::NoWork);
        assert_eq!(TickResult::Shutdown, TickResult::Shutdown);
        assert_ne!(TickResult::WorkDone, TickResult::NoWork);
        assert_ne!(TickResult::WorkDone, TickResult::Shutdown);
    }

    // --- read_sample_block tests ---

    #[test]
    fn read_sample_block_mono_reads_correct_values() {
        let samples: [i16; 4] = [1000, 2000, 3000, 4000];
        let (storage, info) = make_mono_storage(&samples);

        let mut buf = [0i16; 4];
        read_sample_block(&storage, &info, 0, &mut buf);

        assert_eq!(buf, [1000, 2000, 3000, 4000]);
    }

    #[test]
    fn read_sample_block_stereo_reads_correct_values() {
        let samples = [(100, 200), (300, 400), (500, 600)];
        let (storage, info) = make_stereo_storage(&samples);

        // 3 frames × 2 channels = 6 samples
        let mut buf = [0i16; 6];
        read_sample_block(&storage, &info, 0, &mut buf);

        assert_eq!(buf, [100, 200, 300, 400, 500, 600]);
    }

    #[test]
    fn read_sample_block_with_start_offset() {
        let samples: [i16; 4] = [1000, 2000, 3000, 4000];
        let (storage, info) = make_mono_storage(&samples);

        let mut buf = [0i16; 2];
        read_sample_block(&storage, &info, 2, &mut buf);

        assert_eq!(buf, [3000, 4000]);
    }

    #[test]
    fn read_sample_block_zero_channels_returns_without_modifying_buf() {
        let storage = MemStorage::new(vec![0u8; 64]);
        let info = SampleInfo {
            data_offset: 0,
            data_length: 64,
            sample_rate: 44100,
            num_samples: 16,
            channels: 0,
            bit_depth: 16,
            flags: 0,
        };

        let mut buf = [42i16; 4];
        read_sample_block(&storage, &info, 0, &mut buf);

        // buf should be untouched since channels==0 returns immediately
        assert_eq!(buf, [42, 42, 42, 42]);
    }

    #[test]
    fn read_sample_block_past_end_fills_zeros() {
        let samples: [i16; 2] = [1000, 2000];
        let (storage, info) = make_mono_storage(&samples);

        let mut buf = [99i16; 4];
        // start_frame == num_samples, so frames_to_read == 0
        read_sample_block(&storage, &info, 2, &mut buf);

        assert_eq!(buf, [0, 0, 0, 0]);
    }

    #[test]
    fn read_sample_block_partial_read_pads_with_zeros() {
        // Storage smaller than what we request (partial read from storage)
        let mut data = alloc::vec::Vec::new();
        // Only one sample (2 bytes), but info claims 4 samples
        data.extend_from_slice(&1000i16.to_le_bytes());

        let info = SampleInfo {
            data_offset: 0,
            data_length: 8, // Claims 4 frames × 1 ch × 2 bytes
            sample_rate: 44100,
            num_samples: 4,
            channels: 1,
            bit_depth: 16,
            flags: 0,
        };
        let storage = MemStorage::new(data);

        let mut buf = [0i16; 4];
        read_sample_block(&storage, &info, 0, &mut buf);

        // First sample should be correct, rest should be zero-padded
        assert_eq!(buf[0], 1000);
        assert_eq!(buf[1], 0);
        assert_eq!(buf[2], 0);
        assert_eq!(buf[3], 0);
    }

    #[test]
    fn read_sample_block_empty_buffer() {
        let samples: [i16; 4] = [1000, 2000, 3000, 4000];
        let (storage, info) = make_mono_storage(&samples);

        let mut buf: [i16; 0] = [];
        // Should not panic with an empty buffer
        read_sample_block(&storage, &info, 0, &mut buf);
    }

    #[test]
    fn read_sample_block_with_data_offset() {
        // Place sample data at a non-zero offset in storage
        const OFFSET: usize = 128;
        let raw_samples: [i16; 3] = [500, -500, 1500];
        let mut data = vec![0u8; OFFSET + raw_samples.len() * 2];
        for (i, s) in raw_samples.iter().enumerate() {
            let bytes = s.to_le_bytes();
            data[OFFSET + i * 2] = bytes[0];
            data[OFFSET + i * 2 + 1] = bytes[1];
        }

        let info = SampleInfo {
            data_offset: OFFSET as u32,
            data_length: (raw_samples.len() * 2) as u32,
            sample_rate: 44100,
            num_samples: raw_samples.len() as u32,
            channels: 1,
            bit_depth: 16,
            flags: 0,
        };
        let storage = MemStorage::new(data);

        let mut buf = [0i16; 3];
        read_sample_block(&storage, &info, 0, &mut buf);

        assert_eq!(buf, [500, -500, 1500]);
    }

    // --- StreamCommand tests ---

    #[test]
    fn stream_command_play_voice_debug() {
        let cmd = StreamCommand::PlayVoice {
            voice_idx: 0,
            sample_index: 42,
            start_frame: 100,
        };
        let debug_str = alloc::format!("{cmd:?}");
        assert!(debug_str.contains("PlayVoice"));
    }

    #[test]
    fn stream_command_variants_are_constructable() {
        // Verify all StreamCommand variants can be constructed and used.
        let commands = [
            StreamCommand::PlayVoice {
                voice_idx: 0,
                sample_index: 0,
                start_frame: 0,
            },
            StreamCommand::StopVoice { voice_idx: 0 },
            StreamCommand::StartRecording { sample_index: 0 },
            StreamCommand::StopRecording {
                sample_rate: 44100,
                trim_frames: 0,
            },
            StreamCommand::ReloadHeaders,
            StreamCommand::UpdateSample {
                note: 60,
                info: crate::data_model::EMPTY_SAMPLE_INFO,
            },
            StreamCommand::Shutdown,
        ];
        assert_eq!(commands.len(), 7);
    }

    #[test]
    fn test_read_sample_block_data_offset_overflow_safe() {
        let storage = MemStorage::new(vec![0u8; 64]);
        let info = SampleInfo {
            data_offset: u32::MAX - 10,
            data_length: 128,
            sample_rate: 44_100,
            num_samples: 64,
            channels: 2,
            bit_depth: 16,
            flags: 0,
        };
        let mut buf = [77i16; 64];
        read_sample_block(&storage, &info, 16, &mut buf);
        assert!(
            buf.iter().all(|&s| s == 0),
            "overflowing data_offset + frame offset must zero-fill without panicking"
        );
    }

    #[test]
    fn test_backend_mono_playback_does_not_repeat_frames() {
        const FRAMES: usize = 96;
        let samples: Vec<i16> = (0..FRAMES).map(|i| (i as i16) + 1).collect();
        let (storage, info) = make_mono_storage(&samples);
        let storage_arc = alloc::sync::Arc::new(spin::Mutex::new(storage));

        let (mut cmd_tx, cmd_rx) = rtrb::RingBuffer::new(16);
        let mut producers = Vec::with_capacity(MAX_STREAM_VOICES);
        let mut consumers = Vec::with_capacity(MAX_STREAM_VOICES);
        for _ in 0..MAX_STREAM_VOICES {
            let (tx, rx) = rtrb::RingBuffer::new(512);
            producers.push(crate::graph::SendProducer(tx));
            consumers.push(rx);
        }
        let (_rec_tx, rec_rx) = rtrb::RingBuffer::new(16);

        let mut backend = DiskStreamerBackend {
            storage: storage_arc,
            command_rx: crate::graph::SendConsumer(cmd_rx),
            voice_tx: producers,
            record_rx: crate::graph::SendConsumer(rec_rx),
            samples: [crate::data_model::EMPTY_SAMPLE_INFO; 128],
            active_voices: [(false, 0, 0, 0); MAX_STREAM_VOICES],
            recording_active: false,
            recording_sample_index: 0,
            recording_pos_samples: 0,
        };
        backend.samples[60] = info;
        cmd_tx
            .push(StreamCommand::PlayVoice {
                voice_idx: 0,
                sample_index: 60,
                start_frame: 0,
            })
            .expect("push PlayVoice");

        backend.tick();
        let mut drained = Vec::new();
        while let Ok(v) = consumers[0].pop() {
            drained.push(v);
        }
        assert_eq!(
            drained, samples,
            "mono disk streamer must emit exact {FRAMES} unique mono samples without repeating 32-frame blocks"
        );
    }
}
