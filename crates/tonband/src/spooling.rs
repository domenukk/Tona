use alloc::{string::String, sync::Arc, vec};
#[cfg(target_has_atomic = "64")]
use core::sync::atomic::AtomicU64;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rtrb::{Consumer, PeekError, PopError, Producer, RingBuffer, chunks::ChunkError};

use crate::graph::{
    AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
    ProcessContext,
};

const DEFAULT_SPOOL_DURATION_SECONDS: usize = 2;
const UNINITIALIZED_FRAME: u64 = u64::MAX;
const MONO_CHANNELS: u16 = 1;
const STEREO_CHANNELS: usize = 2;
const STEREO_DOWNMIX_GAIN: f32 = 0.5;
const LOW_WATER_DIVISOR: usize = 2;
const MAX_SEQLOCK_RETRIES: usize = 16;
const NODE_NAME_SPOOLER: &str = "Spooler";
const PORT_NAME_OUT: &str = "Out";
const PORT_DOC_OUT: &str = "Streamed audio output";

/// Lock-free wake hook invoked by [`SeekableStreamConsumer`] on seeks, underruns,
/// or low-water refills to notify a background stream producer pool.
pub trait StreamWaker: Send + Sync + core::fmt::Debug {
    /// Signals the producer that stream work is pending.
    ///
    /// Implementations must be real-time safe: zero heap allocations and no blocking locks.
    fn wake(&self);
}

/// One generation-tagged stereo audio frame queued in a lock-free SPSC ring buffer.
///
/// Storing stereo L/R together in a single ring keeps channels lockstep-aligned
/// without requiring per-channel locks. Mono streams duplicate the sample across
/// `left` and `right`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QueuedStreamFrame {
    /// Zero-based source frame index in the underlying audio stream.
    pub frame: u64,
    /// Seek generation tag matching [`StreamSeekControl::generation`].
    pub generation: u32,
    /// Left channel (or mono) sample value.
    pub left: f32,
    /// Right channel (or duplicated mono) sample value.
    pub right: f32,
}

impl QueuedStreamFrame {
    /// Creates a stereo queued frame.
    #[inline]
    #[must_use]
    pub const fn stereo(frame: u64, generation: u32, left: f32, right: f32) -> Self {
        Self {
            frame,
            generation,
            left,
            right,
        }
    }

    /// Creates a mono queued frame (duplicating `sample` onto both stereo channels).
    #[inline]
    #[must_use]
    pub const fn mono(frame: u64, generation: u32, sample: f32) -> Self {
        Self {
            frame,
            generation,
            left: sample,
            right: sample,
        }
    }
}

/// Static stream geometry metadata shared with a [`SeekableStreamConsumer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamMetadata {
    /// Total number of audio frames in the source, if known up front.
    pub total_frames: Option<u64>,
    /// Native stream sample rate in Hz.
    pub sample_rate: u32,
    /// Number of channels in the source stream (`1` = mono, `2` = stereo, etc.).
    pub channels: u16,
}

/// Result returned by [`SeekableStreamConsumer::read_frames`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamReadOutcome {
    /// Number of frames requested by the caller.
    pub frames_requested: usize,
    /// Number of frames filled from valid generation-matching ring entries.
    pub frames_read: usize,
    /// Whether a non-sequential seek was published to the producer.
    pub seek_requested: bool,
    /// Whether the stream underran before filling all in-bounds frames.
    pub underran: bool,
    /// Whether the read window reached or passed end-of-file.
    pub at_eof: bool,
}

/// Atomic 64-bit frame index portable to 32-bit `no_std` MCUs without `AtomicU64`.
#[derive(Debug)]
struct AtomicFrameIndex {
    #[cfg(target_has_atomic = "64")]
    value: AtomicU64,
    #[cfg(not(target_has_atomic = "64"))]
    lo: AtomicU32,
    #[cfg(not(target_has_atomic = "64"))]
    hi: AtomicU32,
}

impl AtomicFrameIndex {
    #[must_use]
    const fn new(initial: u64) -> Self {
        #[cfg(target_has_atomic = "64")]
        {
            Self {
                value: AtomicU64::new(initial),
            }
        }
        #[cfg(not(target_has_atomic = "64"))]
        {
            Self {
                lo: AtomicU32::new(initial as u32),
                hi: AtomicU32::new((initial >> 32) as u32),
            }
        }
    }

    #[inline]
    fn store(&self, frame: u64) {
        #[cfg(target_has_atomic = "64")]
        {
            self.value.store(frame, Ordering::Release);
        }
        #[cfg(not(target_has_atomic = "64"))]
        {
            self.lo.store(frame as u32, Ordering::Release);
            self.hi.store((frame >> 32) as u32, Ordering::Release);
        }
    }

    #[inline]
    #[must_use]
    fn load(&self) -> u64 {
        #[cfg(target_has_atomic = "64")]
        {
            self.value.load(Ordering::Acquire)
        }
        #[cfg(not(target_has_atomic = "64"))]
        {
            let lo = u64::from(self.lo.load(Ordering::Acquire));
            let hi = u64::from(self.hi.load(Ordering::Acquire));
            (hi << 32) | lo
        }
    }
}

/// Shared lock-free control block between a [`SeekableStreamConsumer`] on the real-time
/// audio thread and its background producer.
#[derive(Debug)]
pub struct StreamSeekControl {
    seek_target_frame: AtomicFrameIndex,
    generation: AtomicU32,
    producer_generation: AtomicU32,
    eof: AtomicBool,
    closed: AtomicBool,
    waker: Option<Arc<dyn StreamWaker>>,
}

impl StreamSeekControl {
    /// Creates a new stream control block initialized at frame `0`, generation `0`.
    #[must_use]
    pub fn new(waker: Option<Arc<dyn StreamWaker>>) -> Self {
        Self {
            seek_target_frame: AtomicFrameIndex::new(0),
            generation: AtomicU32::new(0),
            producer_generation: AtomicU32::new(0),
            eof: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            waker,
        }
    }

    /// Publishes a seek request to `target_frame`, atomically bumps the generation tag
    /// with `AcqRel` ordering, wakes the producer, and returns the new generation.
    #[inline]
    pub fn request_seek(&self, target_frame: u64) -> u32 {
        self.seek_target_frame.store(target_frame);
        let new_gen = self
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        self.wake();
        new_gen
    }

    /// Returns the latest requested seek generation.
    #[inline]
    #[must_use]
    pub fn generation(&self) -> u32 {
        self.generation.load(Ordering::Acquire)
    }

    /// Returns the latest requested target frame.
    #[inline]
    #[must_use]
    pub fn seek_target(&self) -> u64 {
        self.seek_target_frame.load()
    }

    /// Loads a consistent `(generation, target_frame)` snapshot for the background producer.
    #[inline]
    #[must_use]
    pub fn load_seek_state(&self) -> (u32, u64) {
        let mut last = (
            self.generation.load(Ordering::Acquire),
            self.seek_target_frame.load(),
        );
        for _ in 0..MAX_SEQLOCK_RETRIES {
            let gen_after = self.generation.load(Ordering::Acquire);
            if gen_after == last.0 {
                return last;
            }
            last = (gen_after, self.seek_target_frame.load());
        }
        last
    }

    /// Returns the most recent generation acknowledged by the producer.
    #[inline]
    #[must_use]
    pub fn producer_generation(&self) -> u32 {
        self.producer_generation.load(Ordering::Acquire)
    }

    /// Records that the producer has applied seeks up through `generation`.
    #[inline]
    pub fn set_producer_generation(&self, generation: u32) {
        self.producer_generation
            .store(generation, Ordering::Release);
    }

    /// Returns `true` if the producer reported end-of-file for its active generation.
    #[inline]
    #[must_use]
    pub fn is_eof(&self) -> bool {
        self.eof.load(Ordering::Acquire)
    }

    /// Returns `true` if the producer reached EOF specifically on `generation`.
    #[inline]
    #[must_use]
    pub fn is_eof_for_generation(&self, generation: u32) -> bool {
        self.producer_generation() == generation && self.is_eof()
    }

    /// Updates the producer end-of-file flag.
    #[inline]
    pub fn set_eof(&self, at_eof: bool) {
        self.eof.store(at_eof, Ordering::Release);
    }

    /// Returns `true` once the consumer has been dropped or closed.
    #[inline]
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Marks the stream closed and wakes the producer so resources are reclaimed promptly.
    #[inline]
    pub fn mark_closed(&self) {
        self.closed.store(true, Ordering::Release);
        self.wake();
    }

    /// Signals the attached producer waker, if any.
    #[inline]
    pub fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker.wake();
        }
    }
}

struct SyncConsumer(Consumer<f32>);
// SAFETY: `SyncConsumer` wraps `rtrb::Consumer<f32>`; only accessed via `&mut self`
// on the audio thread, so shared `&self` references can never race.
unsafe impl Sync for SyncConsumer {}
impl core::fmt::Debug for SyncConsumer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("SyncConsumer").finish()
    }
}

struct SyncStreamConsumer(Consumer<QueuedStreamFrame>);
// SAFETY: `SyncStreamConsumer` wraps `rtrb::Consumer<QueuedStreamFrame>`; all reads
// require `&mut self` (single consumer on the audio thread), preventing shared data races.
unsafe impl Sync for SyncStreamConsumer {}
impl core::fmt::Debug for SyncStreamConsumer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SyncStreamConsumer")
            .field("slots", &self.0.slots())
            .finish()
    }
}

/// Lock-free, zero-allocation, `no_std`-compatible consumer for generation-tagged
/// seekable audio streams.
///
/// Owns an `rtrb::Consumer<QueuedStreamFrame>` directly (zero RT mutexes). On
/// non-sequential reads, loop wraps, or underruns it publishes an atomic seek
/// target with a bumped generation so late disk reads can never leak stale audio
/// or drift the playback timeline.
#[derive(Debug)]
pub struct SeekableStreamConsumer {
    consumer: SyncStreamConsumer,
    control: Arc<StreamSeekControl>,
    expected_next_frame: u64,
    current_generation: u32,
    total_frames: Option<u64>,
    sample_rate: u32,
    channels: u16,
    ring_capacity: usize,
    underrun_count: u64,
    last_read_underran: bool,
}

impl SeekableStreamConsumer {
    /// Constructs a consumer bound to an existing ring buffer and shared control block.
    #[must_use]
    pub fn new(
        consumer: Consumer<QueuedStreamFrame>,
        control: Arc<StreamSeekControl>,
        metadata: StreamMetadata,
    ) -> Self {
        let ring_capacity = consumer.buffer().capacity();
        let current_generation = control.generation();
        Self {
            consumer: SyncStreamConsumer(consumer),
            control,
            expected_next_frame: UNINITIALIZED_FRAME,
            current_generation,
            total_frames: metadata.total_frames,
            sample_rate: metadata.sample_rate,
            channels: metadata.channels.max(MONO_CHANNELS),
            ring_capacity,
            underrun_count: 0,
            last_read_underran: false,
        }
    }

    /// Allocates a matched `(Producer, Arc<StreamSeekControl>, SeekableStreamConsumer)` triple.
    #[must_use]
    pub fn pair(
        ring_frames: usize,
        metadata: StreamMetadata,
        waker: Option<Arc<dyn StreamWaker>>,
    ) -> (Producer<QueuedStreamFrame>, Arc<StreamSeekControl>, Self) {
        let (producer, consumer) = RingBuffer::new(ring_frames.max(1));
        let control = Arc::new(StreamSeekControl::new(waker));
        let stream_consumer = Self::new(consumer, Arc::clone(&control), metadata);
        (producer, control, stream_consumer)
    }

    /// Returns total source frames if known.
    #[inline]
    #[must_use]
    pub const fn total_frames(&self) -> Option<u64> {
        self.total_frames
    }

    /// Returns the stream's native sample rate in Hz.
    #[inline]
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Returns the stream's source channel count.
    #[inline]
    #[must_use]
    pub const fn channels(&self) -> u16 {
        self.channels
    }

    /// Returns the SPSC ring buffer capacity in frames.
    #[inline]
    #[must_use]
    pub const fn ring_capacity(&self) -> usize {
        self.ring_capacity
    }

    /// Returns the active seek generation expected by this consumer.
    #[inline]
    #[must_use]
    pub const fn current_generation(&self) -> u32 {
        self.current_generation
    }

    /// Returns the cumulative number of underrun callbacks observed on this stream.
    #[inline]
    #[must_use]
    pub const fn underrun_count(&self) -> u64 {
        self.underrun_count
    }

    /// Returns the number of frames currently sitting in the SPSC ring buffer.
    #[inline]
    #[must_use]
    pub fn buffered_frames(&self) -> usize {
        self.consumer.0.slots()
    }

    /// Discards any leading ring-buffer frames belonging to an older seek generation,
    /// waking the background producer if stale frames were cleared, and returns how many
    /// stale frames were drained.
    pub fn drain_stale_frames(&mut self) -> usize {
        let generation = self.current_generation;
        let slots = self.consumer.0.slots();
        let mut drained = 0usize;
        for _ in 0..slots {
            let peeked = match self.consumer.0.peek() {
                Ok(frame) => *frame,
                Err(PeekError::Empty) => break,
            };
            if peeked.generation == generation {
                break;
            }
            match self.consumer.0.pop() {
                Ok(_discarded) => {
                    drained += 1;
                }
                Err(PopError::Empty) => break,
            }
        }
        if drained > 0 {
            self.control.wake();
        }
        drained
    }

    /// Drains any stale-generation frames at the head of the ring and returns the number
    /// of ready frames guaranteed to match `current_generation()`.
    #[must_use]
    pub fn ready_frames(&mut self) -> usize {
        let _drained = self.drain_stale_frames();
        let generation = self.current_generation;
        match self.consumer.0.peek() {
            Ok(head) if head.generation == generation => self.consumer.0.slots(),
            Ok(_late_stale) => {
                let _drained_more = self.drain_stale_frames();
                match self.consumer.0.peek() {
                    Ok(head) if head.generation == generation => self.consumer.0.slots(),
                    Ok(_still_stale) => 0,
                    Err(PeekError::Empty) => 0,
                }
            }
            Err(PeekError::Empty) => 0,
        }
    }

    /// Returns `true` when the producer has reached EOF for the current generation.
    #[inline]
    #[must_use]
    pub fn is_eof(&self) -> bool {
        self.control.is_eof_for_generation(self.current_generation)
    }

    /// Returns `true` when the background producer has acknowledged the latest seek generation.
    #[inline]
    #[must_use]
    pub fn is_seek_caught_up(&self) -> bool {
        self.control.producer_generation() == self.current_generation
    }

    /// Returns a reference to the shared lock-free control block.
    #[inline]
    #[must_use]
    pub const fn control(&self) -> &Arc<StreamSeekControl> {
        &self.control
    }

    /// Explicitly posts an O(1) seek request to `target_frame`, drains stale entries
    /// from the ring buffer, and wakes the producer.
    pub fn seek(&mut self, target_frame: u64) -> u32 {
        let new_gen = self.control.request_seek(target_frame);
        self.current_generation = new_gen;
        self.expected_next_frame = target_frame;
        self.last_read_underran = false;
        self.drain_stale_before(new_gen, target_frame);
        new_gen
    }

    /// Reads `[from_frame, from_frame + frames)` into interleaved `out_interleaved`.
    ///
    /// Zero heap allocations and zero locks:
    /// - Detects seeks / loop wraps when `from_frame != expected_next_frame`, bumps
    ///   `generation`, wakes the producer, and discards stale frames.
    /// - Preserves future frames `>= from_frame + frames` in the ring via `peek()`.
    /// - On underrun (unless past EOF or retrying a stationary window), advances the
    ///   producer deadline to `from_frame + frames` with a bumped generation so late
    ///   disk I/O never shifts playback time.
    pub fn read_frames(
        &mut self,
        from_frame: u64,
        out_interleaved: &mut [f32],
        out_channels: usize,
    ) -> StreamReadOutcome {
        if out_channels == 0 {
            return StreamReadOutcome {
                frames_requested: 0,
                frames_read: 0,
                seek_requested: false,
                underran: false,
                at_eof: false,
            };
        }

        let requested_frames = out_interleaved.len() / out_channels;
        let total_out_samples = requested_frames * out_channels;
        out_interleaved[..total_out_samples].fill(0.0);

        if requested_frames == 0 {
            return StreamReadOutcome {
                frames_requested: 0,
                frames_read: 0,
                seek_requested: false,
                underran: false,
                at_eof: false,
            };
        }

        let end_frame = from_frame.saturating_add(requested_frames as u64);
        let repeat_window = self.last_read_underran && self.expected_next_frame == end_frame;
        let seek_needed = if repeat_window {
            self.control.seek_target() != from_frame
        } else {
            (self.expected_next_frame == UNINITIALIZED_FRAME && from_frame != 0)
                || (self.expected_next_frame != UNINITIALIZED_FRAME
                    && self.expected_next_frame != from_frame)
        };

        if seek_needed {
            self.current_generation = self.control.request_seek(from_frame);
        }
        self.expected_next_frame = end_frame;

        let generation = self.current_generation;
        let frames_read = self.consume_window(
            generation,
            from_frame,
            end_frame,
            &mut out_interleaved[..total_out_samples],
            out_channels,
        );

        let (expected_in_bounds, reached_known_eof) = match self.total_frames {
            Some(total) => {
                let avail = total
                    .saturating_sub(from_frame)
                    .min(requested_frames as u64) as usize;
                (avail, end_frame >= total)
            }
            None => (requested_frames, false),
        };
        let producer_at_eof = self.control.is_eof_for_generation(generation);
        let at_eof = reached_known_eof || (producer_at_eof && self.consumer.0.slots() == 0);

        let mut underran = false;
        if frames_read < expected_in_bounds && !(self.total_frames.is_none() && at_eof) {
            underran = true;
            self.underrun_count = self.underrun_count.saturating_add(1);
            if !repeat_window && self.total_frames.is_none_or(|total| end_frame < total) {
                self.current_generation = self.control.request_seek(end_frame);
            }
        }
        self.last_read_underran = underran;

        let low_water = self.ring_capacity / LOW_WATER_DIVISOR;
        if seek_needed || underran || self.consumer.0.slots() <= low_water {
            self.control.wake();
        }

        StreamReadOutcome {
            frames_requested: requested_frames,
            frames_read,
            seek_requested: seek_needed,
            underran,
            at_eof,
        }
    }

    fn drain_stale_before(&mut self, generation: u32, min_frame: u64) {
        let slots = self.consumer.0.slots();
        for _ in 0..slots {
            let peeked = match self.consumer.0.peek() {
                Ok(frame) => *frame,
                Err(PeekError::Empty) => break,
            };
            if peeked.generation == generation && peeked.frame >= min_frame {
                break;
            }
            match self.consumer.0.pop() {
                Ok(_discarded) => {}
                Err(PopError::Empty) => break,
            }
        }
    }

    fn consume_window(
        &mut self,
        generation: u32,
        from_frame: u64,
        end_frame: u64,
        out_interleaved: &mut [f32],
        out_channels: usize,
    ) -> usize {
        let mut frames_read = 0usize;
        let available_at_entry = self.consumer.0.slots();
        for _ in 0..available_at_entry {
            let peeked = match self.consumer.0.peek() {
                Ok(frame) => *frame,
                Err(PeekError::Empty) => break,
            };
            if peeked.generation == generation && peeked.frame >= end_frame {
                break;
            }
            let popped = match self.consumer.0.pop() {
                Ok(frame) => frame,
                Err(PopError::Empty) => break,
            };
            if popped.generation == generation
                && popped.frame >= from_frame
                && popped.frame < end_frame
            {
                let rel_idx = (popped.frame - from_frame) as usize;
                write_stream_frame(
                    popped,
                    self.channels,
                    out_interleaved,
                    rel_idx,
                    out_channels,
                );
                frames_read += 1;
            }
        }
        frames_read
    }
}

impl Drop for SeekableStreamConsumer {
    fn drop(&mut self) {
        self.control.mark_closed();
    }
}

#[inline]
fn write_stream_frame(
    frame: QueuedStreamFrame,
    src_channels: u16,
    out_interleaved: &mut [f32],
    frame_idx: usize,
    out_channels: usize,
) {
    let base = frame_idx * out_channels;
    if base >= out_interleaved.len() {
        return;
    }
    let left = if frame.left.is_finite() {
        frame.left
    } else {
        0.0
    };
    let right = if src_channels <= MONO_CHANNELS {
        left
    } else if frame.right.is_finite() {
        frame.right
    } else {
        0.0
    };

    if out_channels == 1 {
        out_interleaved[base] = if src_channels <= MONO_CHANNELS {
            left
        } else {
            STEREO_DOWNMIX_GAIN * (left + right)
        };
    } else {
        out_interleaved[base] = left;
        if base + 1 < out_interleaved.len() {
            out_interleaved[base + 1] = right;
        }
    }
}

/// Real-time safe disk-streaming audio spooler node.
///
/// Spooling allows disk-streaming massive multitrack arrangements without filling RAM.
/// Streams blocks of audio from either a legacy raw `rtrb::Consumer<f32>` or a
/// generation-tagged [`SeekableStreamConsumer`].
#[derive(Debug)]
pub struct SpoolerNode {
    consumer: Option<SyncConsumer>,
    seekable_consumer: Option<SeekableStreamConsumer>,
    channels: usize,
    sample_rate: u32,
    playhead_frame: u64,
    last_transport_samples: Option<i64>,
    last_read_outcome: Option<StreamReadOutcome>,
    sync_to_transport: bool,
}

impl SpoolerNode {
    /// Creates a legacy raw-sample `SpoolerNode` paired with its `rtrb::Producer<f32>`.
    #[must_use]
    pub fn new(channels: usize, sample_rate: u32) -> (Self, Producer<f32>) {
        // DEFAULT_SPOOL_DURATION_SECONDS seconds of audio buffer at 48kHz stereo is ~192k f32s
        let capacity = (sample_rate as usize) * channels * DEFAULT_SPOOL_DURATION_SECONDS;
        let (producer, consumer) = RingBuffer::new(capacity);
        (
            Self {
                consumer: Some(SyncConsumer(consumer)),
                seekable_consumer: None,
                channels,
                sample_rate,
                playhead_frame: 0,
                last_transport_samples: None,
                last_read_outcome: None,
                sync_to_transport: true,
            },
            producer,
        )
    }

    /// Creates a `SpoolerNode` driven by a generation-tagged [`SeekableStreamConsumer`].
    #[must_use]
    pub const fn from_seekable(consumer: SeekableStreamConsumer, channels: usize) -> Self {
        let sample_rate = consumer.sample_rate();
        Self {
            consumer: None,
            seekable_consumer: Some(consumer),
            channels: if channels == 0 {
                STEREO_CHANNELS
            } else {
                channels
            },
            sample_rate,
            playhead_frame: 0,
            last_transport_samples: None,
            last_read_outcome: None,
            sync_to_transport: true,
        }
    }

    /// Binds a generation-tagged [`SeekableStreamConsumer`] to this spooler node.
    pub fn set_seekable_consumer(&mut self, consumer: SeekableStreamConsumer) {
        self.sample_rate = consumer.sample_rate();
        self.seekable_consumer = Some(consumer);
        self.playhead_frame = 0;
        self.last_transport_samples = None;
        self.last_read_outcome = None;
    }

    /// Returns the most recent read outcome recorded when streaming from a seekable consumer.
    #[must_use]
    pub const fn last_read_outcome(&self) -> Option<StreamReadOutcome> {
        self.last_read_outcome
    }

    /// Returns a reference to the attached [`SeekableStreamConsumer`], if any.
    #[must_use]
    pub const fn seekable_consumer(&self) -> Option<&SeekableStreamConsumer> {
        self.seekable_consumer.as_ref()
    }

    /// Returns a mutable reference to the attached [`SeekableStreamConsumer`], if any.
    #[must_use]
    pub const fn seekable_consumer_mut(&mut self) -> Option<&mut SeekableStreamConsumer> {
        self.seekable_consumer.as_mut()
    }

    /// Configures whether the seekable spooler synchronizes its read frame from
    /// `ctx.transport.position_samples`.
    pub const fn set_sync_to_transport(&mut self, sync: bool) {
        self.sync_to_transport = sync;
    }

    /// Returns the configured spooler sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn resolve_seekable_frame(&mut self, ctx: &ProcessContext<'_>) -> u64 {
        if self.sync_to_transport {
            let transport_samples = ctx.transport.position_samples;
            if self.last_transport_samples != Some(transport_samples) {
                self.playhead_frame = transport_samples.max(0) as u64;
                self.last_transport_samples = Some(transport_samples);
            }
        }
        self.playhead_frame
    }
}

impl GraphNode for SpoolerNode {
    crate::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from(NODE_NAME_SPOOLER),
            inputs: vec![],
            outputs: vec![PortDefinition {
                name: String::from(PORT_NAME_OUT),
                data_types: vec![DataType::Audio],
                documentation: String::from(PORT_DOC_OUT),
                required: crate::graph::PortType::Mandatory,
                group: None,
                group_index: None,
            }],
        }
    }

    fn reset(&mut self) {
        self.playhead_frame = 0;
        self.last_transport_samples = None;
        self.last_read_outcome = None;
        if let Some(stream) = &mut self.seekable_consumer {
            let new_gen = stream.seek(0);
            crate::logging::debug!("SpoolerNode reset sought stream to frame 0 (gen={new_gen})");
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut out_buffer = pool.get_audio_buffer(frames, self.channels);

        if self.seekable_consumer.is_some() {
            if ctx.transport.playing {
                let from_frame = self.resolve_seekable_frame(ctx);
                if let Some(stream) = &mut self.seekable_consumer {
                    self.last_read_outcome = Some(stream.read_frames(
                        from_frame,
                        out_buffer.as_raw_mut(),
                        self.channels,
                    ));
                }
                self.playhead_frame = from_frame.saturating_add(frames as u64);
            } else {
                self.last_transport_samples = None;
                out_buffer.make_silent();
            }
        } else if let Some(sync_consumer) = &mut self.consumer {
            let needed_samples = frames * self.channels;
            let consumer = &mut sync_consumer.0;
            if consumer.slots() >= needed_samples {
                match consumer.read_chunk(needed_samples) {
                    Ok(chunk) => {
                        let (slice1, slice2) = chunk.as_slices();
                        let out_raw = out_buffer.as_raw_mut();

                        out_raw[..slice1.len()].copy_from_slice(slice1);
                        if !slice2.is_empty() {
                            out_raw[slice1.len()..].copy_from_slice(slice2);
                        }
                        chunk.commit(needed_samples);
                    }
                    Err(ChunkError::TooFewSlots(_available)) => {
                        out_buffer.make_silent();
                    }
                }
            } else {
                out_buffer.make_silent();
            }
        } else {
            out_buffer.make_silent();
        }

        inputs.return_to_pool(pool);

        let mut out = pool.get_data_batch(1);
        out.push(DataValue::Audio(out_buffer));
        out
    }
}

#[cfg(test)]
mod tests {
    use core::sync::atomic::AtomicUsize;

    use super::*;
    use crate::{
        GraphNode,
        graph::{ProcessContext, Transport},
    };

    const TEST_SAMPLE_RATE: u32 = 48_000;
    const TEST_CHANNELS: usize = 2;

    #[derive(Debug, Default)]
    struct CountingWaker {
        wakes: AtomicUsize,
    }

    impl StreamWaker for CountingWaker {
        fn wake(&self) {
            self.wakes.fetch_add(1, Ordering::AcqRel);
        }
    }

    #[test]
    fn test_spooler_construction() {
        let (node, _producer) = SpoolerNode::new(TEST_CHANNELS, TEST_SAMPLE_RATE);
        assert_eq!(node.channels, TEST_CHANNELS);
        assert!(node.consumer.is_some());
    }

    #[test]
    fn test_spooler_definition() {
        let (node, _producer) = SpoolerNode::new(TEST_CHANNELS, TEST_SAMPLE_RATE);
        let def = node.definition();
        assert_eq!(def.name, NODE_NAME_SPOOLER);
        assert_eq!(def.inputs.len(), 0);
        assert_eq!(def.outputs.len(), 1);
        assert_eq!(def.outputs[0].name, PORT_NAME_OUT);
    }

    #[test]
    fn test_spooler_silent_on_underrun() {
        let (mut node, _producer) = SpoolerNode::new(TEST_CHANNELS, TEST_SAMPLE_RATE);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(TEST_SAMPLE_RATE as f32, TEST_CHANNELS, 0);
        let frames = 64;

        let batch = DataBatch::new(alloc::vec::Vec::new());
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            for sample in buf.as_raw() {
                assert_eq!(*sample, 0.0, "Expected silence on underrun");
            }
        } else {
            panic!("Expected audio output");
        }
    }

    #[test]
    fn test_spooler_streams_audio() {
        let (mut node, mut producer) = SpoolerNode::new(TEST_CHANNELS, TEST_SAMPLE_RATE);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(TEST_SAMPLE_RATE as f32, TEST_CHANNELS, 0);
        let frames = 4;
        let needed = frames * TEST_CHANNELS;

        for i in 0..needed {
            producer.push((i + 1) as f32).expect("should push");
        }

        let batch = DataBatch::new(alloc::vec::Vec::new());
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            let raw = buf.as_raw();
            for (i, sample) in raw.iter().enumerate().take(needed) {
                assert!(
                    (*sample - (i + 1) as f32).abs() < f32::EPSILON,
                    "Sample {i} mismatch: expected {}, got {sample}",
                    (i + 1) as f32,
                );
            }
        } else {
            panic!("Expected audio output");
        }
    }

    #[test]
    fn test_seekable_consumer_discards_stale_generation_and_preserves_future() {
        let waker = Arc::new(CountingWaker::default());
        let waker_trait: Arc<dyn StreamWaker> = waker.clone();
        let (mut producer, control, mut consumer) = SeekableStreamConsumer::pair(
            32,
            StreamMetadata {
                total_frames: Some(1_000),
                sample_rate: TEST_SAMPLE_RATE,
                channels: 2,
            },
            Some(waker_trait),
        );

        // Push 8 frames of generation 0 at frames 0..8
        for f in 0..8u64 {
            producer
                .push(QueuedStreamFrame::stereo(f, 0, f as f32, -(f as f32)))
                .expect("push gen0");
        }

        // Read only 4 frames (0..4): frames 4..8 must remain untouched in the ring!
        let mut out = [0.0f32; 8];
        let outcome = consumer.read_frames(0, &mut out, 2);
        assert_eq!(outcome.frames_read, 4);
        assert!(!outcome.seek_requested);
        assert!(!outcome.underran);
        assert_eq!(out, [0.0, 0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0]);
        assert_eq!(consumer.buffered_frames(), 4);

        // Seek explicitly to frame 500 -> bumps generation to 1 and drains stale frames 4..8
        let new_gen = consumer.seek(500);
        assert_eq!(new_gen, 1);
        assert_eq!(control.load_seek_state(), (1, 500));
        assert_eq!(consumer.buffered_frames(), 0);
        assert!(waker.wakes.load(Ordering::Acquire) >= 1);

        // Simulate a late stale gen-0 frame followed by fresh gen-1 frames 500..504
        producer
            .push(QueuedStreamFrame::stereo(500, 0, 999.0, 999.0))
            .expect("push stale");
        for i in 0..4u64 {
            producer
                .push(QueuedStreamFrame::stereo(
                    500 + i,
                    1,
                    10.0 + i as f32,
                    -(10.0 + i as f32),
                ))
                .expect("push gen1");
        }

        let outcome_post_seek = consumer.read_frames(500, &mut out, 2);
        assert_eq!(outcome_post_seek.frames_read, 4);
        assert!(!outcome_post_seek.underran);
        assert_eq!(out, [10.0, -10.0, 11.0, -11.0, 12.0, -12.0, 13.0, -13.0]);
    }

    #[test]
    fn test_spooler_seekable_follows_transport_position() {
        let (mut producer, control, consumer) = SeekableStreamConsumer::pair(
            32,
            StreamMetadata {
                total_frames: Some(1_000),
                sample_rate: TEST_SAMPLE_RATE,
                channels: 2,
            },
            None,
        );
        for f in 0..8u64 {
            producer
                .push(QueuedStreamFrame::stereo(f, 0, 0.25, -0.25))
                .expect("push");
        }
        let mut node = SpoolerNode::from_seekable(consumer, 2);
        let mut pool = AudioBufferPool::new();
        let mut transport = Transport::default();
        transport.playing = true;
        transport.position_samples = 0;

        let mut ctx = ProcessContext::new(TEST_SAMPLE_RATE as f32, 2, 0);
        ctx.transport = &transport;

        let out1 = node.process_buffer(DataBatch::new(vec![]), 4, &mut pool, &ctx);
        let buf1 = out1
            .get(0)
            .and_then(DataValue::as_audio)
            .expect("audio out");
        assert_eq!(
            buf1.as_raw(),
            &[0.25, -0.25, 0.25, -0.25, 0.25, -0.25, 0.25, -0.25]
        );

        // Jump transport to frame 200 -> spooler should post seek & bump generation
        transport.position_samples = 200;
        let mut ctx2 = ProcessContext::new(TEST_SAMPLE_RATE as f32, 2, 0);
        ctx2.transport = &transport;
        let out2 = node.process_buffer(DataBatch::new(vec![]), 4, &mut pool, &ctx2);
        assert_eq!(out2.len(), 1);
        let outcome2 = node.last_read_outcome().expect("recorded outcome");
        assert!(outcome2.seek_requested);
        assert!(control.generation() >= 1);
    }
}
