use serde::{Deserialize, Serialize};

/// Maximum number of slices a sampler node can report in a single status update.
pub const MAX_SLICES: usize = 64;

/// Number of downsampled waveform points the looper sends to the UI.
/// Must stay in sync with `sampler-core`'s `LOOPER_WAVEFORM_CACHE_LEN`.
pub const LOOPER_WAVEFORM_CACHE_LEN: usize = 120;
/// Overdub layers of the Live Looper.
pub const LOOPER_MAX_LAYERS: usize = 8;
/// Peak bins per layer in [`StatusUpdate::LooperLayers`].
pub const LOOPER_LAYER_PEAK_BINS: usize = 64;
/// Pre-allocated recycled waveform status slice slots on [`crate::modules::live_looper::LiveLooperNode`].
pub const LOOPER_WAVEFORM_POOL_SLOTS: usize = 6;
/// Pre-allocated recycled layer-peak status slice slots on [`crate::modules::live_looper::LiveLooperNode`].
pub const LOOPER_LAYERS_POOL_SLOTS: usize = 4;

struct RecycledSliceInner {
    data: alloc::boxed::Box<[f32]>,
    pool: alloc::sync::Arc<RecycledSliceQueue>,
}

struct RecycledSliceQueue {
    alive: core::sync::atomic::AtomicBool,
    queue: crossbeam_queue::ArrayQueue<RecycledSliceInner>,
}

impl core::fmt::Debug for RecycledSliceQueue {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RecycledSliceQueue")
            .field("alive", &self.alive)
            .field("queue_len", &self.queue.len())
            .finish()
    }
}

/// Lock-free pre-allocated pool of fixed-length `f32` slices for RT status updates.
#[derive(Debug)]
pub struct StatusSlicePool {
    shared: alloc::sync::Arc<RecycledSliceQueue>,
}

impl StatusSlicePool {
    /// Pre-allocates `slots` boxed slices of `slice_len` zeros with pre-cloned `Arc` handles.
    ///
    /// Popping on the RT thread and recycling on `Drop` execute zero allocations,
    /// zero deallocations, and zero atomic `Arc::clone` reference-count updates.
    #[must_use]
    pub fn new(slots: usize, slice_len: usize) -> Self {
        let cap = slots.max(1);
        let shared = alloc::sync::Arc::new(RecycledSliceQueue {
            alive: core::sync::atomic::AtomicBool::new(true),
            queue: crossbeam_queue::ArrayQueue::new(cap),
        });
        for _ in 0..slots {
            let entry = RecycledSliceInner {
                data: alloc::vec![0.0_f32; slice_len].into_boxed_slice(),
                pool: alloc::sync::Arc::clone(&shared),
            };
            if shared.queue.push(entry).is_err() {
                break;
            }
        }
        Self { shared }
    }

    /// Pops a pre-allocated slice on the RT audio thread without allocating or cloning an `Arc`.
    #[inline]
    #[must_use]
    pub fn try_checkout(&self) -> Option<PooledStatusF32Slice> {
        let entry = self.shared.queue.pop()?;
        Some(PooledStatusF32Slice {
            data: Some(entry.data),
            pool: Some(entry.pool),
        })
    }
}

impl Drop for StatusSlicePool {
    fn drop(&mut self) {
        self.shared
            .alive
            .store(false, core::sync::atomic::Ordering::Release);
        while self.shared.queue.pop().is_some() {}
    }
}

/// Paired pre-allocated status slice pools owned by `LiveLooperNode`.
#[derive(Debug)]
pub struct LooperStatusPools {
    /// Pool of `LOOPER_WAVEFORM_CACHE_LEN` (`120`) `f32` slices.
    pub waveform: StatusSlicePool,
    /// Pool of `LOOPER_MAX_LAYERS * LOOPER_LAYER_PEAK_BINS` (`480`) `f32` slices.
    pub layers: StatusSlicePool,
}

impl LooperStatusPools {
    /// Creates pre-allocated waveform and layer-peak status pools.
    #[must_use]
    pub fn new() -> Self {
        Self {
            waveform: StatusSlicePool::new(LOOPER_WAVEFORM_POOL_SLOTS, LOOPER_WAVEFORM_CACHE_LEN),
            layers: StatusSlicePool::new(
                LOOPER_LAYERS_POOL_SLOTS,
                LOOPER_MAX_LAYERS * LOOPER_LAYER_PEAK_BINS,
            ),
        }
    }
}

impl Default for LooperStatusPools {
    fn default() -> Self {
        Self::new()
    }
}

/// Zero-RT-allocation `f32` slice wrapper that recycles its backing `Box<[f32]>` into its
/// originating [`StatusSlicePool`] on `Drop` (even if evicted on the RT thread).
pub struct PooledStatusF32Slice {
    data: Option<alloc::boxed::Box<[f32]>>,
    pool: Option<alloc::sync::Arc<RecycledSliceQueue>>,
}

impl PooledStatusF32Slice {
    /// Wraps an unpooled `Box<[f32]>` (used for non-RT construction, `Clone`, and deserialization).
    #[inline]
    #[must_use]
    pub const fn from_boxed(boxed: alloc::boxed::Box<[f32]>) -> Self {
        Self {
            data: Some(boxed),
            pool: None,
        }
    }
}

impl Drop for PooledStatusF32Slice {
    fn drop(&mut self) {
        let Some(data) = self.data.take() else {
            return;
        };
        let Some(pool) = self.pool.take() else {
            return;
        };
        if !pool.alive.load(core::sync::atomic::Ordering::Acquire) {
            return;
        }
        let queue_ptr = alloc::sync::Arc::as_ptr(&pool);
        // SAFETY: `pool` is an owned strong `Arc<RecycledSliceQueue>` moved by value into
        // `ArrayQueue::push`, which never drops its input (returning `Ok(())` after storing it or
        // `Err(entry)` on capacity overflow), so `*queue_ptr` stays valid throughout `push`.
        let push_res = unsafe { (*queue_ptr).queue.push(RecycledSliceInner { data, pool }) };
        if let Err(rejected) = push_res {
            #[cfg(feature = "std")]
            if crate::safety::is_in_real_time_context() {
                core::mem::forget(rejected);
            }
            #[cfg(not(feature = "std"))]
            core::mem::drop(rejected);
        }
    }
}

impl core::ops::Deref for PooledStatusF32Slice {
    type Target = [f32];

    #[inline]
    fn deref(&self) -> &[f32] {
        self.data.as_deref().unwrap_or(&[])
    }
}

impl core::ops::DerefMut for PooledStatusF32Slice {
    #[inline]
    fn deref_mut(&mut self) -> &mut [f32] {
        self.data.as_deref_mut().unwrap_or(&mut [])
    }
}

impl AsRef<[f32]> for PooledStatusF32Slice {
    #[inline]
    fn as_ref(&self) -> &[f32] {
        self
    }
}

impl core::fmt::Debug for PooledStatusF32Slice {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&**self, f)
    }
}

impl Clone for PooledStatusF32Slice {
    fn clone(&self) -> Self {
        Self::from_boxed(alloc::boxed::Box::from(&**self))
    }
}

impl Default for PooledStatusF32Slice {
    fn default() -> Self {
        Self::from_boxed(alloc::boxed::Box::new([]))
    }
}

impl PartialEq for PooledStatusF32Slice {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl PartialEq<[f32]> for PooledStatusF32Slice {
    fn eq(&self, other: &[f32]) -> bool {
        **self == *other
    }
}

impl PartialEq<&[f32]> for PooledStatusF32Slice {
    fn eq(&self, other: &&[f32]) -> bool {
        **self == **other
    }
}

impl From<alloc::boxed::Box<[f32]>> for PooledStatusF32Slice {
    fn from(value: alloc::boxed::Box<[f32]>) -> Self {
        Self::from_boxed(value)
    }
}

impl From<alloc::vec::Vec<f32>> for PooledStatusF32Slice {
    fn from(value: alloc::vec::Vec<f32>) -> Self {
        Self::from_boxed(value.into_boxed_slice())
    }
}

impl Serialize for PooledStatusF32Slice {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (**self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PooledStatusF32Slice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let boxed = <alloc::boxed::Box<[f32]>>::deserialize(deserializer)?;
        Ok(Self::from_boxed(boxed))
    }
}

/// Delivery priority classification for engine-to-host [`StatusUpdate`] messages.
///
/// Periodic high-frequency telemetry (`BestEffort`) may be coalesced or throttled
/// when triple-buffered snapshot channels are active, whereas lifecycle, MIDI,
/// latency, and completion notifications (`Guaranteed`) are always delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StatusDeliveryPriority {
    /// High-frequency periodic telemetry safe to throttle or supersede.
    BestEffort,
    /// Critical state transitions, completions, MIDI, errors, and GC events.
    Guaranteed,
}

/// Updates sent from the audio engine to the UI
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum StatusUpdate {
    /// Meter levels (T1-T16)
    MeterLevels([f32; 16]),
    /// Oscilloscope waveform sample
    WaveformPoint(f32),
    /// Current transport position/step
    TransportPosition {
        current_step: usize,
        position_samples: i64,
        position_beats: f64,
        bpm: f32,
        playing: bool,
        loop_enabled: bool,
        loop_start: f64,
        loop_end: f64,
    },
    /// Recording finished
    RecordingFinished { target_pad: u8 },
    /// Bounce finished
    BounceFinished {
        target_pad: u8,
        #[serde(skip)]
        buffer: alloc::sync::Arc<alloc::vec::Vec<f32>>,
    },
    /// Performance metrics
    PerformanceMetrics {
        process_duration_us: u32,
        buffer_duration_us: u32,
        active_voice_count: u32,
    },
    /// Outbound MIDI events from the engine
    MidiEvent(crate::events::TimedMidiEvent),
    /// Live-recorded MIDI events timestamped against the transport
    RecordedMidiEvent(crate::graph::NodeId, f64, crate::events::TimedMidiEvent),
    /// Master peak level
    MasterPeak(f32),
    /// Compressor/Limiter gain reduction meters
    CompressorMeters([f32; 4]),
    /// Gain reduction (dB, >= 0) of one compressor node, stamped with its id
    GainReduction(crate::graph::NodeId, f32),
    /// LUFS loudness measurements
    Lufs {
        node_id: crate::graph::NodeId,
        integrated: f32,
        momentary: f32,
        short_term: f32,
    },
    /// True Peak (ISP) measurement
    TruePeak(crate::graph::NodeId, f32),
    /// VU Meter (RMS, Peak)
    VuMeter(crate::graph::NodeId, f32, f32),
    /// Pass large buffers back to UI thread for safe dropping
    GarbageCollection {
        #[serde(skip)]
        buffer: alloc::sync::Arc<alloc::vec::Vec<f32>>,
    },
    /// Slices updated on a sampler node
    SlicesUpdated {
        node_id: crate::NodeId,
        slice_idx: u32,
        bounds: Option<(u32, u32)>,
    },
    /// Status updates from clip launcher node
    ClipLauncherStatus(ClipLauncherStatusData),
    /// Status updates from `DiskWriter` node
    DiskWriterStatus {
        node_id: crate::graph::NodeId,
        bytes_written: u64,
        is_recording: bool,
    },
    /// Frequency spectrum data (32 bands, 0.0-100.0)
    SpectrumData(crate::graph::NodeId, [f32; 32]),
    /// Stereo correlation value (-1.0 to 1.0)
    Correlation(crate::graph::NodeId, f32),
    /// Active wavetable position
    WavetablePosition(crate::graph::NodeId, f32),
    /// Parameter value updated by engine (e.g. when automation stops)
    ParameterUpdate {
        node_id: crate::graph::NodeId,
        param_id: crate::data_model::arranger::ParameterId,
        value: f32,
    },
    /// Real-time animated parameter value for UI display
    ParameterDisplayValue {
        node_id: crate::graph::NodeId,
        param_id: crate::data_model::arranger::ParameterId,
        value: f32,
    },

    /// CPU usage of a specific node in microseconds
    NodeCpuUsage {
        node_id: crate::graph::NodeId,
        duration_us: u64,
    },

    /// Uncompensated latency reported during graph rebuilding
    UncompensatedLatency {
        node_id: crate::graph::NodeId,
        uncompensated_samples: u32,
    },

    /// Hardware latency ping response
    HardwareLatency {
        node_id: crate::graph::NodeId,
        latency_samples: u32,
    },

    /// MCU fader movement (channel 0-7, value 0.0-1.0)
    McuFaderMoved {
        /// MIDI Channel (0-7).
        channel: u8,
        /// Normalized fader value (0.0 to 1.0).
        value: f32,
    },

    /// Detected pitch from audio input (tuner feature).
    /// `frequency_hz` is the detected fundamental frequency, `cents_off` is
    /// the deviation from the nearest semitone (-50..+50).
    DetectedPitch {
        frequency_hz: f32,
        cents_off: f32,
        note_name: [u8; 4],
    },

    /// Downsampled looper waveform for display on the Looper screen.
    /// Contains peak-downsampled mono samples from the live looper buffer.
    LooperWaveform {
        /// Pre-allocated pooled downsampled waveform points (peak per chunk).
        samples: PooledStatusF32Slice,
        /// Number of valid entries (0 = no data).
        len: usize,
        /// Real normalized DSP playback/record cursor (`0.0..=1.0`) when active, or `None` when stopped.
        #[serde(default)]
        playhead: Option<f32>,
    },

    /// The Live Looper loop mixed down for a pad slot (Looper DEST 9-16).
    LooperExport {
        /// Destination pad slot (0-based).
        slot: usize,
        /// Interleaved channels in `data`.
        channels: usize,
        /// Interleaved mixed loop samples.
        data: alloc::vec::Vec<f32>,
    },

    /// Per-layer peaks of the Live Looper for the stacked layer display.
    LooperLayers {
        /// Active overdub layers (0 = no loop recorded).
        active_layers: usize,
        /// Mute state per logical layer (0 = oldest).
        mutes: [bool; LOOPER_MAX_LAYERS],
        /// `LOOPER_MAX_LAYERS` lanes of `LOOPER_LAYER_PEAK_BINS` peaks each.
        peaks: PooledStatusF32Slice,
    },

    /// Tail size reported by a node (reverb/delay tail in samples).
    /// Reported to host DAWs so they can extend offline renders.
    NodeTailSize {
        node_id: crate::graph::NodeId,
        tail_samples: u32,
    },

    /// Runtime error string
    RuntimeError(alloc::string::String),

    /// Disk-streamed sampler voices outran the audio streamed from storage
    /// (`true`, SD read latency stall) or caught up again (`false`). Sent only
    /// on transitions.
    StreamStall(bool),
}

impl StatusUpdate {
    /// Classifies whether this status update is high-frequency best-effort telemetry
    /// or a guaranteed lifecycle/state notification.
    #[must_use]
    pub const fn delivery_priority(&self) -> StatusDeliveryPriority {
        match self {
            Self::MeterLevels(_)
            | Self::WaveformPoint(_)
            | Self::TransportPosition { .. }
            | Self::PerformanceMetrics { .. }
            | Self::MasterPeak(_)
            | Self::CompressorMeters(_)
            | Self::GainReduction(_, _)
            | Self::Lufs { .. }
            | Self::TruePeak(_, _)
            | Self::VuMeter(_, _, _)
            | Self::SpectrumData(_, _)
            | Self::Correlation(_, _)
            | Self::WavetablePosition(_, _)
            | Self::ParameterDisplayValue { .. }
            | Self::NodeCpuUsage { .. }
            | Self::DetectedPitch { .. }
            | Self::LooperWaveform { .. }
            | Self::LooperLayers { .. } => StatusDeliveryPriority::BestEffort,
            Self::RecordingFinished { .. }
            | Self::BounceFinished { .. }
            | Self::MidiEvent(_)
            | Self::RecordedMidiEvent(_, _, _)
            | Self::GarbageCollection { .. }
            | Self::SlicesUpdated { .. }
            | Self::ClipLauncherStatus(_)
            | Self::DiskWriterStatus { .. }
            | Self::ParameterUpdate { .. }
            | Self::UncompensatedLatency { .. }
            | Self::HardwareLatency { .. }
            | Self::McuFaderMoved { .. }
            | Self::LooperExport { .. }
            | Self::NodeTailSize { .. }
            | Self::RuntimeError(_)
            | Self::StreamStall(_) => StatusDeliveryPriority::Guaranteed,
        }
    }
}

/// Data for clip launcher status update.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipLauncherStatusData {
    pub node_id: crate::graph::NodeId,
    pub playing_clips: [Option<u16>; 16],
    pub queued_clips: [Option<u16>; 16],
    pub track_count: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_max_slices_is_reasonable() {
        assert_eq!(MAX_SLICES, 64);
        const { assert!(MAX_SLICES > 0) };
    }

    #[test]
    fn test_clip_launcher_status_data_default_clips_are_none() {
        let data = ClipLauncherStatusData {
            node_id: crate::graph::NodeId::default(),
            playing_clips: [None; 16],
            queued_clips: [None; 16],
            track_count: 0,
        };
        for clip in &data.playing_clips {
            assert!(clip.is_none());
        }
        for clip in &data.queued_clips {
            assert!(clip.is_none());
        }
        assert_eq!(data.track_count, 0);
    }

    #[test]
    fn test_clip_launcher_status_data_with_some_clips() {
        let mut data = ClipLauncherStatusData {
            node_id: crate::graph::NodeId::default(),
            playing_clips: [None; 16],
            queued_clips: [None; 16],
            track_count: 4,
        };
        data.playing_clips[0] = Some(1);
        data.playing_clips[3] = Some(7);
        data.queued_clips[1] = Some(2);

        assert_eq!(data.playing_clips[0], Some(1));
        assert_eq!(data.playing_clips[3], Some(7));
        assert_eq!(data.playing_clips[1], None);
        assert_eq!(data.queued_clips[1], Some(2));
        assert_eq!(data.track_count, 4);
    }
}
