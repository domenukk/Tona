//! Session View scene switching, longest-clip `QueueScene` scheduling,
//! allocation-free MIDI Note-Off safety, completed pass capture, and
//! lock-free triple-buffered runtime snapshots (`no_std` + `alloc`).

use alloc::{vec, vec::Vec};

use serde::{Deserialize, Serialize};

use super::state::{ClipLauncherState, TransportMode};
use crate::{
    events::MidiEvent,
    triple_buffer::{TripleBufferConsumer, TripleBufferProducer, triple_buffer},
};

/// Number of MIDI 1.0 channels tracked per session track.
pub const MIDI_CHANNEL_COUNT: usize = 16;

/// Number of MIDI note pitches (`0..=127`) tracked per MIDI channel.
pub const MIDI_NOTE_COUNT: usize = 128;

/// Bitmask clamping MIDI channel numbers into `0..=15`.
const MIDI_CHANNEL_MASK: u8 = 0x0F;

/// Bitmask clamping MIDI note numbers into `0..=127`.
const MIDI_NOTE_MASK: u8 = 0x7F;

/// Release velocity used for automatic session `MidiEvent::NoteOff` cleanup.
pub const SESSION_NOTE_OFF_VELOCITY: f32 = 0.0;

/// Sentinel stored in `ClipLauncherState::queued_clip_index` to represent a quantized stop.
pub const STOP_QUEUE_SENTINEL: usize = usize::MAX;

/// Default power-of-two capacity for the bounded [`SessionCompletedClipPass`] ring buffer.
pub const DEFAULT_COMPLETED_PASS_CAPACITY: usize = if cfg!(any(
    target_os = "none",
    all(feature = "embedded-dsp", not(test))
)) {
    64
} else {
    256
};

/// Default power-of-two capacity for the pre-allocated [`SessionTrackNoteOff`] ring buffer.
pub const DEFAULT_NOTE_OFF_RING_CAPACITY: usize = if cfg!(any(
    target_os = "none",
    all(feature = "embedded-dsp", not(test))
)) {
    64
} else {
    256
};

/// Minimum power-of-two ring capacity (at least 2 slots).
const MIN_RING_CAPACITY: usize = 2;

/// Number of triple-buffer slots (`front`, `middle`, `back`) for pre-warming.
const TRIPLE_BUFFER_SLOT_COUNT: usize = 3;

/// How a single session track transitions when a target scene launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum SceneSwitch {
    /// Launch the clip populated in the target scene slot.
    Play = 0,
    /// Stop playback on this track (empty target slot with stop button enabled,
    /// or inherited from a stop-enabled previous scene slot).
    Stop = 1,
    /// Empty target slot with stop button disabled whose previous scene slot
    /// holds a clip: keep playing uninterrupted if active, or launch that
    /// previous scene's clip if the track is currently silent.
    InheritPlay = 2,
    /// Empty target slot with stop button disabled and no prior clip or stop
    /// marker overriding it: leave the track untouched.
    Continue = 3,
}

/// Resolves the 4-state [`SceneSwitch`] transition for `track_idx` when
/// switching to `target_scene` from `prev_scene`.
#[must_use]
pub fn resolve_scene_switch(
    track_idx: usize,
    target_scene: usize,
    prev_scene: Option<usize>,
    slots: &ClipLauncherState,
) -> SceneSwitch {
    if slots.get_slot(track_idx, target_scene).is_some() {
        return SceneSwitch::Play;
    }
    if slots.slot_stop_button_enabled(track_idx, target_scene) {
        return SceneSwitch::Stop;
    }
    if let Some(prev) = prev_scene {
        if slots.get_slot(track_idx, prev).is_some() {
            return SceneSwitch::InheritPlay;
        }
        if slots.slot_stop_button_enabled(track_idx, prev) {
            return SceneSwitch::Stop;
        }
    }
    SceneSwitch::Continue
}

/// Allocation-free 16-channel × 128-note active MIDI bitset (`256` bytes, `no_std`).
///
/// Tracks sounding notes in O(1) time without `HashSet` or heap allocations,
/// emitting deterministic `MidiEvent::NoteOff` events (ascending channel, then
/// ascending note) on scene switches, quantized stops, clip completion, loop
/// wraps, or return-to-arrangement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActiveSessionMidiTracker {
    channels: [u128; MIDI_CHANNEL_COUNT],
}

const _: () = assert!(core::mem::size_of::<ActiveSessionMidiTracker>() == 256);

impl ActiveSessionMidiTracker {
    /// Creates an empty tracker with zero active notes.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            channels: [0_u128; MIDI_CHANNEL_COUNT],
        }
    }

    /// Marks `(channel, note)` as actively sounding (`channel` masked to `0..=15`, `note` to `0..=127`).
    #[inline]
    pub const fn note_on(&mut self, channel: u8, note: u8) {
        let ch = (channel & MIDI_CHANNEL_MASK) as usize;
        let bit = 1_u128 << (note & MIDI_NOTE_MASK);
        self.channels[ch] |= bit;
    }

    /// Clears `(channel, note)` from the active sounding set.
    #[inline]
    pub const fn note_off(&mut self, channel: u8, note: u8) {
        let ch = (channel & MIDI_CHANNEL_MASK) as usize;
        let bit = 1_u128 << (note & MIDI_NOTE_MASK);
        self.channels[ch] &= !bit;
    }

    /// Updates active note state from a [`MidiEvent`] (`NoteOn` with velocity `0.0` counts as `NoteOff`).
    #[inline]
    pub fn track_event(&mut self, event: &MidiEvent) {
        match *event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                if velocity > 0.0 {
                    self.note_on(channel, note);
                } else {
                    self.note_off(channel, note);
                }
            }
            MidiEvent::NoteOff { channel, note, .. } => {
                self.note_off(channel, note);
            }
            _ => {}
        }
    }

    /// Returns `true` if `(channel, note)` is currently marked active.
    #[inline]
    #[must_use]
    pub const fn is_active(&self, channel: u8, note: u8) -> bool {
        let ch = (channel & MIDI_CHANNEL_MASK) as usize;
        let bit = 1_u128 << (note & MIDI_NOTE_MASK);
        (self.channels[ch] & bit) != 0
    }

    /// Returns the total number of active notes across all 16 MIDI channels.
    #[must_use]
    pub const fn active_count(&self) -> u32 {
        let mut total = 0_u32;
        let mut ch = 0;
        while ch < MIDI_CHANNEL_COUNT {
            total += self.channels[ch].count_ones();
            ch += 1;
        }
        total
    }

    /// Returns `true` if no notes are currently active.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.active_count() == 0
    }

    /// Clears every channel bitmask without emitting events.
    #[inline]
    pub const fn clear(&mut self) {
        self.channels = [0_u128; MIDI_CHANNEL_COUNT];
    }

    /// Deterministically drains active notes (ascending channel, then ascending note)
    /// into `out` as [`MidiEvent::NoteOff`] without heap allocations.
    ///
    /// Returns the number of events written. If `out` fills before all notes are
    /// drained, remaining notes stay marked active for a subsequent flush.
    pub fn flush_note_offs_into(&mut self, out: &mut [MidiEvent]) -> usize {
        let mut written = 0_usize;
        for (ch_idx, mask) in self.channels.iter_mut().enumerate() {
            while *mask != 0 {
                if written >= out.len() {
                    return written;
                }
                let note = mask.trailing_zeros() as u8;
                *mask &= *mask - 1;
                out[written] = MidiEvent::NoteOff {
                    channel: ch_idx as u8,
                    note,
                    velocity: SESSION_NOTE_OFF_VELOCITY,
                };
                written += 1;
            }
        }
        written
    }

    /// Deterministically drains all active notes (ascending channel, then ascending note),
    /// invoking `emit` for each generated [`MidiEvent::NoteOff`] with zero allocations.
    pub fn flush_note_offs_with<F: FnMut(MidiEvent)>(&mut self, mut emit: F) -> usize {
        let mut emitted = 0_usize;
        for (ch_idx, mask) in self.channels.iter_mut().enumerate() {
            while *mask != 0 {
                let note = mask.trailing_zeros() as u8;
                *mask &= *mask - 1;
                emit(MidiEvent::NoteOff {
                    channel: ch_idx as u8,
                    note,
                    velocity: SESSION_NOTE_OFF_VELOCITY,
                });
                emitted += 1;
            }
        }
        emitted
    }
}

/// Emitted session MIDI Note-Off event tagged with its originating track index.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SessionTrackNoteOff {
    /// Zero-based session track index whose active note was flushed.
    pub track_idx: usize,
    /// Generated [`MidiEvent::NoteOff`] event.
    pub event: MidiEvent,
}

impl Default for SessionTrackNoteOff {
    fn default() -> Self {
        Self {
            track_idx: 0,
            event: MidiEvent::INIT,
        }
    }
}

/// Fixed-capacity power-of-two ring buffer for zero-allocation RT Note-Off queuing.
#[derive(Debug, Clone)]
pub struct SessionNoteOffRing {
    storage: Vec<SessionTrackNoteOff>,
    mask: usize,
    head: usize,
    len: usize,
    dropped_count: u64,
}

impl SessionNoteOffRing {
    /// Pre-allocates a ring with power-of-two capacity (`>= capacity.max(2)`).
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(MIN_RING_CAPACITY).next_power_of_two();
        Self {
            storage: vec![SessionTrackNoteOff::default(); cap],
            mask: cap - 1,
            head: 0,
            len: 0,
            dropped_count: 0,
        }
    }

    /// Pushes an emitted Note-Off without allocating, overwriting the oldest entry if full.
    #[inline]
    pub fn push(&mut self, item: SessionTrackNoteOff) {
        let cap = self.storage.len();
        if self.len == cap {
            self.storage[self.head] = item;
            self.head = (self.head + 1) & self.mask;
            self.dropped_count = self.dropped_count.saturating_add(1);
        } else {
            let tail = (self.head + self.len) & self.mask;
            self.storage[tail] = item;
            self.len += 1;
        }
    }

    /// Returns the number of buffered Note-Off events waiting to be drained.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no Note-Off events are queued.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns cumulative evicted entries caused by ring overflow.
    #[inline]
    #[must_use]
    pub const fn dropped_count(&self) -> u64 {
        self.dropped_count
    }

    /// Clears all queued entries without deallocating storage.
    #[inline]
    pub const fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Drains up to `out.len()` queued Note-Offs in FIFO order without allocating.
    pub fn drain_into(&mut self, out: &mut [SessionTrackNoteOff]) -> usize {
        let count = self.len.min(out.len());
        for slot in out.iter_mut().take(count) {
            *slot = self.storage[self.head];
            self.head = (self.head + 1) & self.mask;
        }
        self.len -= count;
        count
    }

    /// Drains all queued Note-Offs in FIFO order through `emit` without allocating.
    pub fn drain_with<F: FnMut(SessionTrackNoteOff)>(&mut self, mut emit: F) -> usize {
        let count = self.len;
        for _ in 0..count {
            let item = self.storage[self.head];
            self.head = (self.head + 1) & self.mask;
            emit(item);
        }
        self.len = 0;
        count
    }

    /// Drains queued Note-Offs matching `track_idx` into `out` without allocating,
    /// preserving FIFO order for remaining tracks.
    pub fn drain_for_track_into(&mut self, track_idx: usize, out: &mut [MidiEvent]) -> usize {
        let original_len = self.len;
        let mut written = 0_usize;
        let mut kept = 0_usize;
        let start_head = self.head;

        for offset in 0..original_len {
            let idx = (start_head + offset) & self.mask;
            let item = self.storage[idx];
            if item.track_idx == track_idx && written < out.len() {
                out[written] = item.event;
                written += 1;
            } else {
                let dst = (start_head + kept) & self.mask;
                self.storage[dst] = item;
                kept += 1;
            }
        }
        self.len = kept;
        written
    }
}

/// Telemetry record of a completed session clip loop or one-shot pass for
/// session-to-arrangement recording.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct SessionCompletedClipPass {
    /// Zero-based session track index.
    pub track_idx: usize,
    /// Zero-based scene (clip slot) index.
    pub scene_idx: usize,
    /// Clip identifier (`ClipSlot::pattern_index`).
    pub clip_id: usize,
    /// Global timeline beat at which this completed pass started.
    pub start_beat: f64,
    /// Global timeline beat at which this completed pass ended.
    pub end_beat: f64,
    /// 1-based pass number completed since the clip launched.
    pub pass_count: u64,
}

/// Fixed-capacity power-of-two ring buffer for [`SessionCompletedClipPass`] telemetry.
#[derive(Debug, Clone)]
pub struct CompletedPassRing {
    storage: Vec<SessionCompletedClipPass>,
    mask: usize,
    head: usize,
    len: usize,
    total_recorded: u64,
    dropped_count: u64,
}

impl CompletedPassRing {
    /// Pre-allocates a bounded ring with power-of-two capacity (`>= capacity.max(2)`).
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(MIN_RING_CAPACITY).next_power_of_two();
        Self {
            storage: vec![SessionCompletedClipPass::default(); cap],
            mask: cap - 1,
            head: 0,
            len: 0,
            total_recorded: 0,
            dropped_count: 0,
        }
    }

    /// Pushes a completed clip pass without allocating, dropping the oldest entry on overflow.
    #[inline]
    pub fn push(&mut self, pass: SessionCompletedClipPass) {
        let cap = self.storage.len();
        self.total_recorded = self.total_recorded.saturating_add(1);
        if self.len == cap {
            self.storage[self.head] = pass;
            self.head = (self.head + 1) & self.mask;
            self.dropped_count = self.dropped_count.saturating_add(1);
        } else {
            let tail = (self.head + self.len) & self.mask;
            self.storage[tail] = pass;
            self.len += 1;
        }
    }

    /// Returns the number of unread completed passes in the ring.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no unread completed passes are buffered.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns cumulative completed passes recorded since construction or reset.
    #[inline]
    #[must_use]
    pub const fn total_recorded(&self) -> u64 {
        self.total_recorded
    }

    /// Returns cumulative passes evicted due to ring overflow.
    #[inline]
    #[must_use]
    pub const fn dropped_count(&self) -> u64 {
        self.dropped_count
    }

    /// Clears all buffered entries and counters without deallocating storage.
    #[inline]
    pub const fn reset(&mut self) {
        self.head = 0;
        self.len = 0;
        self.total_recorded = 0;
        self.dropped_count = 0;
    }

    /// Drains up to `out.len()` completed passes in FIFO order without allocating.
    pub fn drain_into(&mut self, out: &mut [SessionCompletedClipPass]) -> usize {
        let count = self.len.min(out.len());
        for slot in out.iter_mut().take(count) {
            *slot = self.storage[self.head];
            self.head = (self.head + 1) & self.mask;
        }
        self.len -= count;
        count
    }

    /// Drains all buffered completed passes into a `Vec` for non-RT callers.
    #[must_use]
    pub fn drain_vec(&mut self) -> Vec<SessionCompletedClipPass> {
        let mut out = Vec::with_capacity(self.len);
        for _ in 0..self.len {
            out.push(self.storage[self.head]);
            self.head = (self.head + 1) & self.mask;
        }
        self.len = 0;
        out
    }
}

/// Pending beat-scheduled scene transition for a single track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingTrackLaunch {
    /// Target clip slot to activate (`Some(slot)`), or `None` to stop.
    pub target_slot: Option<usize>,
    /// Scene index that created this pending transition.
    pub scene_idx: usize,
    /// Exact global timeline beat (Q64 fixed-point) at which this transition fires.
    pub launch_at_beat_q64: i128,
}

/// Queued scene waiting to fire at a computed longest-clip / quantization boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueuedSceneState {
    /// Target scene index waiting to launch.
    pub scene_idx: usize,
    /// Exact global timeline beat (Q64 fixed-point) at which the scene launches.
    pub launch_at_beat_q64: i128,
    /// Cycle length (Q64 beats) of the target scene once active.
    pub scene_length_q64: i128,
}

/// High-level playback state of one session track in [`SessionRuntimeSnapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum SessionTrackPlaybackState {
    /// Track is idle / following arrangement without session override.
    #[default]
    Idle = 0,
    /// Track is actively playing a session clip.
    Playing = 1,
    /// Track is silent with a clip queued to launch.
    Queued = 2,
    /// Track is explicitly stopped under session control (`CLIP_STOPPED_CV`).
    Stopped = 3,
}

/// Live per-track runtime state exported inside [`SessionRuntimeSnapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SessionTrackRuntimeState {
    /// Zero-based track index.
    pub track_idx: usize,
    /// High-level playback state for UI rendering.
    pub playback_state: SessionTrackPlaybackState,
    /// Currently playing clip slot index, if any.
    pub playing_slot: Option<usize>,
    /// Currently queued clip slot index (`Some(STOP_QUEUE_SENTINEL)` for stop), if any.
    pub queued_slot: Option<usize>,
    /// Pending beat-scheduled stop beat, if any.
    pub stop_at_beat: Option<f64>,
    /// Clip-local elapsed play time in beats.
    pub play_time_beats: f64,
    /// Number of currently active MIDI notes tracked on this track.
    pub active_midi_notes: u32,
    /// Whether session view currently owns/overrides this track over arrangement.
    pub track_controlled: bool,
    /// Completed loop/one-shot passes recorded on the currently playing clip.
    pub completed_passes: u64,
}

/// Lock-free triple-buffered snapshot of full Session View state without any
/// 16-track truncation cap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRuntimeSnapshot {
    /// Monotonically increasing snapshot publication counter.
    pub sequence: u64,
    /// Current global transport position in beats.
    pub global_position_beats: f64,
    /// Currently active scene index, if any.
    pub active_scene: Option<usize>,
    /// Queued scene index waiting to launch, if any.
    pub queued_scene: Option<usize>,
    /// Scheduled global beat for `queued_scene`, if any.
    pub queued_scene_launch_beat: Option<f64>,
    /// Active transport mode (`Session` vs `Arrangement`).
    pub transport_mode: TransportMode,
    /// Cumulative completed clip passes recorded since construction or reset.
    pub total_completed_passes: u64,
    /// Uncapped per-track runtime states for all `track_count` tracks.
    pub tracks: Vec<SessionTrackRuntimeState>,
}

impl SessionRuntimeSnapshot {
    /// Constructs a pre-populated snapshot for `track_count` tracks so cloning into
    /// all three triple-buffer slots preserves full capacity for zero-alloc RT writes.
    #[must_use]
    pub fn with_track_count(track_count: usize) -> Self {
        let mut tracks = Vec::with_capacity(track_count);
        for track_idx in 0..track_count {
            tracks.push(SessionTrackRuntimeState {
                track_idx,
                ..SessionTrackRuntimeState::default()
            });
        }
        Self {
            sequence: 0,
            global_position_beats: 0.0,
            active_scene: None,
            queued_scene: None,
            queued_scene_launch_beat: None,
            transport_mode: TransportMode::Session,
            total_completed_passes: 0,
            tracks,
        }
    }
}

/// Pre-allocated real-time Session View scene, MIDI Note-Off, pass-capture, and
/// triple-buffer snapshot runtime owned by [`super::ClipLauncherNode`].
#[derive(Debug)]
pub struct SessionSceneRuntime {
    /// Most recently launched/active scene index.
    pub current_scene: Option<usize>,
    /// Scene index active immediately prior to `current_scene`.
    pub previous_scene: Option<usize>,
    /// Global timeline beat (Q64) at which `current_scene` began.
    pub current_scene_start_beat_q64: i128,
    /// Cycle length (Q64 beats) of `current_scene`.
    pub current_scene_length_q64: i128,
    /// Currently queued scene waiting for its scheduled beat boundary, if any.
    pub queued_scene: Option<QueuedSceneState>,
    /// Per-track pending beat-scheduled scene launch.
    pub pending_track_launches: Vec<Option<PendingTrackLaunch>>,
    /// Per-track pending beat-scheduled stop timestamp (Q64 beats).
    pub stop_at_beat_q64: Vec<Option<i128>>,
    /// Per-track global launch beat (Q64) of the currently playing clip.
    pub clip_launch_beat_q64: Vec<i128>,
    /// Per-track completed pass counter for the currently playing clip.
    pub clip_pass_count: Vec<u64>,
    /// Per-track allocation-free 256-byte MIDI active-note bitset.
    pub midi_trackers: Vec<ActiveSessionMidiTracker>,
    /// Pre-allocated FIFO ring of emitted `MidiEvent::NoteOff` events.
    pub pending_note_offs: SessionNoteOffRing,
    /// Bounded FIFO ring of completed clip loop/one-shot passes.
    pub completed_passes: CompletedPassRing,
    /// Monotonically increasing snapshot sequence number.
    snapshot_sequence: u64,
    /// Optional wait-free producer half of the `TripleBuffer<SessionRuntimeSnapshot>` (`None` on
    /// embedded targets unless `attach_snapshot_channel` is called, avoiding PSRAM atomic RMWs).
    snapshot_producer: Option<TripleBufferProducer<SessionRuntimeSnapshot>>,
    /// Optional consumer half retained until detached by the UI/host.
    snapshot_consumer: Option<TripleBufferConsumer<SessionRuntimeSnapshot>>,
}

impl SessionSceneRuntime {
    /// Creates a pre-allocated runtime sized for `track_count` tracks with all
    /// three triple-buffer slots pre-warmed to `track_count` on host targets (zero RT allocations).
    #[must_use]
    pub fn new(track_count: usize) -> Self {
        let (snapshot_producer, snapshot_consumer) = if cfg!(any(
            target_os = "none",
            all(feature = "embedded-dsp", not(test))
        )) {
            (None, None)
        } else {
            let initial_snapshot = SessionRuntimeSnapshot::with_track_count(track_count);
            let (prod, cons) = triple_buffer(initial_snapshot);
            (Some(prod), Some(cons))
        };
        Self {
            current_scene: None,
            previous_scene: None,
            current_scene_start_beat_q64: 0,
            current_scene_length_q64: 0,
            queued_scene: None,
            pending_track_launches: vec![None; track_count],
            stop_at_beat_q64: vec![None; track_count],
            clip_launch_beat_q64: vec![0_i128; track_count],
            clip_pass_count: vec![0_u64; track_count],
            midi_trackers: vec![ActiveSessionMidiTracker::new(); track_count],
            pending_note_offs: SessionNoteOffRing::with_capacity(DEFAULT_NOTE_OFF_RING_CAPACITY),
            completed_passes: CompletedPassRing::with_capacity(DEFAULT_COMPLETED_PASS_CAPACITY),
            snapshot_sequence: 0,
            snapshot_producer,
            snapshot_consumer,
        }
    }

    /// Resizes per-track storage (non-RT configuration update) and pre-warms
    /// triple-buffer slots for the updated track count.
    pub fn resize_tracks(&mut self, track_count: usize) {
        self.pending_track_launches.resize(track_count, None);
        self.stop_at_beat_q64.resize(track_count, None);
        self.clip_launch_beat_q64.resize(track_count, 0);
        self.clip_pass_count.resize(track_count, 0);
        self.midi_trackers
            .resize(track_count, ActiveSessionMidiTracker::new());

        if self.snapshot_consumer.is_some() {
            let (producer, consumer) =
                triple_buffer(SessionRuntimeSnapshot::with_track_count(track_count));
            self.snapshot_producer = Some(producer);
            self.snapshot_consumer = Some(consumer);
        } else if let Some(producer) = &mut self.snapshot_producer {
            for _ in 0..TRIPLE_BUFFER_SLOT_COUNT {
                let snap = producer.write_buffer();
                if snap.tracks.len() != track_count {
                    snap.tracks
                        .resize(track_count, SessionTrackRuntimeState::default());
                    for (idx, entry) in snap.tracks.iter_mut().enumerate() {
                        entry.track_idx = idx;
                    }
                }
                producer.publish();
            }
        }
    }

    /// Returns `true` if a queued scene, pending beat launch, or beat stop is active.
    #[inline]
    #[must_use]
    pub fn has_pending_work(&self) -> bool {
        self.queued_scene.is_some()
            || self.pending_track_launches.iter().any(Option::is_some)
            || self.stop_at_beat_q64.iter().any(Option::is_some)
    }

    /// Flushes all active MIDI notes on `track_idx` into [`Self::pending_note_offs`]
    /// without heap allocation, returning the number of Note-Offs emitted.
    pub fn flush_track_midi_notes(&mut self, track_idx: usize) -> usize {
        let Some(tracker) = self.midi_trackers.get_mut(track_idx) else {
            return 0;
        };
        let queue = &mut self.pending_note_offs;
        tracker.flush_note_offs_with(|event| {
            queue.push(SessionTrackNoteOff { track_idx, event });
        })
    }

    /// Flushes all active MIDI notes on `track_idx` into [`Self::pending_note_offs`]
    /// without heap allocation.
    pub fn flush_track_midi_notes_queued(&mut self, track_idx: usize) {
        let emitted = self.flush_track_midi_notes(track_idx);
        if emitted > 0 {
            crate::logging::debug!(
                "[ClipLauncher] Flushed {emitted} active MIDI Note-Offs on track {track_idx}"
            );
        }
    }

    /// Resets transient transport/scene state while preserving pre-allocated capacities.
    pub fn reset(&mut self) {
        self.current_scene = None;
        self.previous_scene = None;
        self.current_scene_start_beat_q64 = 0;
        self.current_scene_length_q64 = 0;
        self.queued_scene = None;
        self.pending_track_launches.fill(None);
        self.stop_at_beat_q64.fill(None);
        self.clip_launch_beat_q64.fill(0);
        self.clip_pass_count.fill(0);
        for tracker in &mut self.midi_trackers {
            tracker.clear();
        }
        self.pending_note_offs.clear();
        self.completed_passes.reset();
    }

    /// Detaches the wait-free [`TripleBufferConsumer`] for lock-free UI/host reads.
    #[must_use]
    pub const fn take_snapshot_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<SessionRuntimeSnapshot>> {
        self.snapshot_consumer.take()
    }

    /// Replaces the triple buffer with a fresh pre-warmed pair for `track_count` tracks
    /// and returns the new wait-free [`TripleBufferConsumer`].
    #[must_use]
    pub fn attach_snapshot_channel(
        &mut self,
        track_count: usize,
    ) -> TripleBufferConsumer<SessionRuntimeSnapshot> {
        let (producer, consumer) =
            triple_buffer(SessionRuntimeSnapshot::with_track_count(track_count));
        self.snapshot_producer = Some(producer);
        self.snapshot_consumer = None;
        consumer
    }

    /// Returns a reference to the internally retained consumer if not yet detached.
    #[must_use]
    pub const fn snapshot_consumer_ref(
        &self,
    ) -> Option<&TripleBufferConsumer<SessionRuntimeSnapshot>> {
        self.snapshot_consumer.as_ref()
    }

    /// Returns a mutable reference to the internally retained consumer if not yet detached.
    #[must_use]
    pub const fn snapshot_consumer_mut(
        &mut self,
    ) -> Option<&mut TripleBufferConsumer<SessionRuntimeSnapshot>> {
        self.snapshot_consumer.as_mut()
    }

    /// Writes the current uncapped Session View state into the triple buffer's back
    /// slot in place and publishes it atomically (zero RT allocations when pre-sized).
    pub fn publish_snapshot(
        &mut self,
        state: &ClipLauncherState,
        track_count: usize,
        global_pos_q64: i128,
        clip_play_time_q64: &[i128],
    ) {
        let total_completed_passes = self.completed_passes.total_recorded();
        let current_scene = self.current_scene;
        let queued_scene = self.queued_scene;
        let Some(producer) = &mut self.snapshot_producer else {
            return;
        };
        self.snapshot_sequence = self.snapshot_sequence.wrapping_add(1);
        let snap = producer.write_buffer();
        snap.sequence = self.snapshot_sequence;
        snap.global_position_beats = crate::fast_math::i128_q64_to_f64_soft_free(global_pos_q64);
        snap.active_scene = current_scene;
        snap.queued_scene = queued_scene.map(|q| q.scene_idx);
        snap.queued_scene_launch_beat =
            queued_scene.map(|q| crate::fast_math::i128_q64_to_f64_soft_free(q.launch_at_beat_q64));
        snap.transport_mode = state.transport_mode;
        snap.total_completed_passes = total_completed_passes;

        if snap.tracks.len() != track_count {
            snap.tracks
                .resize(track_count, SessionTrackRuntimeState::default());
        }

        for (track_idx, entry) in snap.tracks.iter_mut().enumerate().take(track_count) {
            let playing_slot = state.playing_clip_index.get(track_idx).copied().flatten();
            let queued_slot = state.queued_clip_index.get(track_idx).copied().flatten();
            let track_controlled = state.is_track_controlled(track_idx);
            let playback_state = if playing_slot.is_some() {
                SessionTrackPlaybackState::Playing
            } else if queued_slot.is_some() && queued_slot != Some(STOP_QUEUE_SENTINEL) {
                SessionTrackPlaybackState::Queued
            } else if track_controlled && state.transport_mode != TransportMode::Arrangement {
                SessionTrackPlaybackState::Stopped
            } else {
                SessionTrackPlaybackState::Idle
            };
            let stop_at_beat = self
                .stop_at_beat_q64
                .get(track_idx)
                .copied()
                .flatten()
                .map(crate::fast_math::i128_q64_to_f64_soft_free);
            let play_time_beats = clip_play_time_q64
                .get(track_idx)
                .copied()
                .map_or(0.0, crate::fast_math::i128_q64_to_f64_soft_free);
            let active_midi_notes = self
                .midi_trackers
                .get(track_idx)
                .map_or(0, ActiveSessionMidiTracker::active_count);
            let completed_passes = match self.clip_pass_count.get(track_idx) {
                Some(&c) => c,
                None => 0,
            };

            *entry = SessionTrackRuntimeState {
                track_idx,
                playback_state,
                playing_slot,
                queued_slot,
                stop_at_beat,
                play_time_beats,
                active_midi_notes,
                track_controlled,
                completed_passes,
            };
        }

        producer.publish();
    }
}

/// Computes the cycle length (Q64 beats) of `scene_idx` across all `track_count` tracks:
/// `max(quantize_grid_beats, longest_active_scene_clip_length_beats)`.
#[must_use]
pub fn compute_scene_length_beats_q64(
    state: &ClipLauncherState,
    track_count: usize,
    scene_idx: usize,
    previous_scene: Option<usize>,
) -> i128 {
    let quant_q64 = crate::fast_math::f64_to_i128_q64_soft_free(state.quantization).max(0);
    let mut longest_clip_q64 = 0_i128;

    for track_idx in 0..track_count {
        let playing_slot = state.playing_clip_index.get(track_idx).copied().flatten();
        let track_prev = playing_slot.or(previous_scene);
        let clip_opt = match resolve_scene_switch(track_idx, scene_idx, track_prev, state) {
            SceneSwitch::Play => state.get_slot(track_idx, scene_idx),
            SceneSwitch::InheritPlay => track_prev.and_then(|prev| state.get_slot(track_idx, prev)),
            SceneSwitch::Continue => playing_slot.and_then(|slot| state.get_slot(track_idx, slot)),
            SceneSwitch::Stop => None,
        };
        if let Some(clip) = clip_opt {
            let loop_len_q32 =
                crate::fast_math::f64_to_i64_q32_32_soft_free(clip.loop_length_beats);
            if loop_len_q32 > 0 {
                let cycle_q32 = match clip.play_mode.cycle_beats_q32(loop_len_q32) {
                    Some(cycle) => cycle,
                    None => loop_len_q32,
                };
                let cycle_q64 = i128::from(cycle_q32) << crate::fast_math::Q32_SHIFT;
                if cycle_q64 > longest_clip_q64 {
                    longest_clip_q64 = cycle_q64;
                }
            }
        }
    }

    quant_q64.max(longest_clip_q64)
}

/// Computes the target global beat (Q64) at which a queued scene should launch.
///
/// Waits for the longest clip in the currently active scene (or currently playing clips)
/// to finish its cycle while respecting the quantization grid.
#[must_use]
pub fn compute_queued_scene_launch_beat_q64(
    state: &ClipLauncherState,
    runtime: &SessionSceneRuntime,
    track_count: usize,
    current_global_q64: i128,
    clip_play_time_q64: &[i128],
) -> i128 {
    if let Some(active_scene) = runtime.current_scene {
        let computed_len = compute_scene_length_beats_q64(
            state,
            track_count,
            active_scene,
            runtime.previous_scene,
        );
        let scene_len = runtime.current_scene_length_q64.max(computed_len);
        if scene_len <= 0 {
            return current_global_q64;
        }
        let elapsed = current_global_q64
            .saturating_sub(runtime.current_scene_start_beat_q64)
            .max(0);
        let boundary_offset = if elapsed == 0 {
            scene_len
        } else {
            let rem = elapsed % scene_len;
            if rem == 0 {
                elapsed.saturating_add(scene_len)
            } else {
                elapsed.saturating_add(scene_len.saturating_sub(rem))
            }
        };
        return runtime
            .current_scene_start_beat_q64
            .saturating_add(boundary_offset);
    }

    let quant_q64 = crate::fast_math::f64_to_i128_q64_soft_free(state.quantization).max(0);
    let mut max_remaining_q64 = 0_i128;

    for track_idx in 0..track_count {
        let Some(playing_slot) = state.playing_clip_index.get(track_idx).copied().flatten() else {
            continue;
        };
        let Some(clip) = state.get_slot(track_idx, playing_slot) else {
            continue;
        };
        let loop_len_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(clip.loop_length_beats);
        if loop_len_q32 <= 0 {
            continue;
        }
        let cycle_q32 = match clip.play_mode.cycle_beats_q32(loop_len_q32) {
            Some(cycle) => cycle,
            None => loop_len_q32,
        };
        let cycle_q64 = i128::from(cycle_q32) << crate::fast_math::Q32_SHIFT;
        let play_time = clip_play_time_q64
            .get(track_idx)
            .copied()
            .map_or(0_i128, |t| t.max(0));
        let pos_in_cycle = play_time % cycle_q64;
        let remaining = cycle_q64.saturating_sub(pos_in_cycle);
        if remaining > max_remaining_q64 {
            max_remaining_q64 = remaining;
        }
    }

    let quant_remaining_q64 = if quant_q64 > 0 {
        let next_grid = (current_global_q64.div_euclid(quant_q64) + 1).saturating_mul(quant_q64);
        next_grid.saturating_sub(current_global_q64).max(0)
    } else {
        0
    };

    current_global_q64.saturating_add(max_remaining_q64.max(quant_remaining_q64))
}
