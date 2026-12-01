//! Dynamic MPE (MIDI Polyphonic Expression) member-channel allocator.
//!
//! Manages MPE Lower Zone member channels `1..=14` (with channel `0` reserved as the
//! MPE master channel) per target audio node. Supports round-robin idle channel
//! allocation, oldest-voice stealing when all 14 member channels are active,
//! per-note channel lookup for polyphonic pitch-bend glides (`<C4 E4->G4>`),
//! and deterministic channel release on `NoteOff`.

use hashbrown::HashMap;

/// MPE Master Channel (0-indexed MIDI channel 1).
pub const MPE_MASTER_CHANNEL: u8 = 0;

/// First MPE Lower Zone member channel (0-indexed MIDI channel 2).
pub const MPE_FIRST_MEMBER_CHANNEL: u8 = 1;

/// Last MPE Lower Zone member channel (0-indexed MIDI channel 15).
pub const MPE_LAST_MEMBER_CHANNEL: u8 = 14;

/// Total number of MPE member channels in the Lower Zone (`1..=14`).
pub const MPE_MEMBER_CHANNEL_COUNT: usize = 14;

/// Standard MPE pitch-bend range in semitones used by `PolySynthNode` and `SynthNode`.
pub const MPE_DEFAULT_BEND_RANGE_SEMITONES: f32 = 48.0;

/// State of a single MPE member channel on a specific target node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveMemberChannel {
    /// Original MIDI note number that triggered the voice (`NoteOn`).
    pub base_midi_note: u8,
    /// Current target MIDI note number (updated across legato/portamento glides).
    pub current_midi_note: u8,
    /// Beat timestamp when this member channel was allocated.
    pub start_beat: f64,
    /// Monotonic sequence counter for deterministic tie-breaking on simultaneous notes.
    pub sequence_order: u64,
    /// Whether the voice on this channel is currently gated on.
    pub active: bool,
}

/// Per-node MPE channel table and round-robin cursor.
#[derive(Debug, Clone)]
struct NodeMpeState {
    channels: [Option<ActiveMemberChannel>; MPE_MEMBER_CHANNEL_COUNT],
    next_cursor: usize,
    alloc_counter: u64,
}

impl Default for NodeMpeState {
    fn default() -> Self {
        Self {
            channels: [None; MPE_MEMBER_CHANNEL_COUNT],
            next_cursor: 0,
            alloc_counter: 0,
        }
    }
}

/// Dynamic per-node MPE member-channel allocator (`1..=14`).
#[derive(Debug, Clone, Default)]
pub struct MpeChannelAllocator {
    nodes: HashMap<usize, NodeMpeState>,
}

impl MpeChannelAllocator {
    /// Creates a new empty MPE member-channel allocator.
    #[must_use]
    pub fn new() -> Self {
        Self {
            nodes: HashMap::new(),
        }
    }

    /// Resets all channel allocations across all nodes.
    pub fn clear(&mut self) {
        self.nodes.clear();
    }

    /// Resets all channel allocations across all nodes.
    pub fn reset(&mut self) {
        self.clear();
    }

    /// Allocates an MPE member channel (`1..=14`) for `(node_id, midi_note)` at `start_beat`.
    ///
    /// Prefers idle member channels in round-robin order starting from the node's cursor.
    /// If all 14 member channels are actively sounding, steals the channel with the oldest
    /// `(start_beat, sequence_order)`.
    pub fn allocate_channel(&mut self, node_id: usize, midi_note: u8, start_beat: f64) -> u8 {
        let mut out_ch = MPE_FIRST_MEMBER_CHANNEL;
        self.allocate_channel_into(node_id, midi_note, start_beat, Some(&mut out_ch));
        out_ch
    }

    /// Advances round-robin MPE allocation state (including oldest-voice stealing) for a skipped note.
    pub fn advance_for_skipped_note(&mut self, node_id: usize, midi_note: u8, start_beat: f64) {
        self.allocate_channel_into(node_id, midi_note, start_beat, None);
    }

    fn allocate_channel_into(
        &mut self,
        node_id: usize,
        midi_note: u8,
        start_beat: f64,
        out_channel: Option<&mut u8>,
    ) {
        let state = self.nodes.entry(node_id).or_default();
        state.alloc_counter = state.alloc_counter.wrapping_add(1);
        let seq = state.alloc_counter;

        for offset in 0..MPE_MEMBER_CHANNEL_COUNT {
            let idx = (state.next_cursor + offset) % MPE_MEMBER_CHANNEL_COUNT;
            let is_idle = state.channels[idx].is_none_or(|ch| !ch.active);
            if is_idle {
                state.channels[idx] = Some(ActiveMemberChannel {
                    base_midi_note: midi_note,
                    current_midi_note: midi_note,
                    start_beat,
                    sequence_order: seq,
                    active: true,
                });
                state.next_cursor = (idx + 1) % MPE_MEMBER_CHANNEL_COUNT;
                if let Some(dst) = out_channel {
                    *dst = (idx as u8) + MPE_FIRST_MEMBER_CHANNEL;
                }
                return;
            }
        }

        // All 14 member channels are active: steal the oldest voice.
        let mut oldest_idx = state.next_cursor;
        let mut oldest_key = (f64::INFINITY, u64::MAX);
        for (idx, slot) in state.channels.iter().enumerate() {
            if let Some(ch) = slot {
                let key = (ch.start_beat, ch.sequence_order);
                if key.0 < oldest_key.0 || (key.0 == oldest_key.0 && key.1 < oldest_key.1) {
                    oldest_key = key;
                    oldest_idx = idx;
                }
            }
        }

        state.channels[oldest_idx] = Some(ActiveMemberChannel {
            base_midi_note: midi_note,
            current_midi_note: midi_note,
            start_beat,
            sequence_order: seq,
            active: true,
        });
        state.next_cursor = (oldest_idx + 1) % MPE_MEMBER_CHANNEL_COUNT;
        if let Some(dst) = out_channel {
            *dst = (oldest_idx as u8) + MPE_FIRST_MEMBER_CHANNEL;
        }
    }

    /// Releases MPE channel state for a note-off skipped prior to a warm-seek window.
    pub fn release_for_skipped_note(&mut self, node_id: usize, midi_note: u8) {
        self.release_channel_into(node_id, midi_note, None);
    }

    /// Looks up the active MPE member channel (`1..=14`) currently assigned to `(node_id, midi_note)`.
    #[must_use]
    pub fn lookup_channel(&self, node_id: usize, midi_note: u8) -> Option<u8> {
        self.lookup_channel_with_base(node_id, midi_note)
            .map(|(ch, _)| ch)
    }

    /// Looks up the active MPE member channel (`1..=14`) currently assigned to `(node_id, midi_note)`.
    #[must_use]
    pub fn find_channel(&self, node_id: usize, midi_note: u8) -> Option<u8> {
        self.lookup_channel(node_id, midi_note)
    }

    /// Looks up `(channel, base_midi_note)` for an active voice matching `midi_note` on `node_id`.
    #[must_use]
    pub fn lookup_channel_with_base(&self, node_id: usize, midi_note: u8) -> Option<(u8, u8)> {
        let state = self.nodes.get(&node_id)?;
        let mut best: Option<(usize, ActiveMemberChannel)> = None;
        for (idx, slot) in state.channels.iter().enumerate() {
            if let Some(ch) = slot
                && ch.active
                && (ch.current_midi_note == midi_note || ch.base_midi_note == midi_note)
            {
                let is_newer = best.is_none_or(|(_, b)| ch.sequence_order > b.sequence_order);
                if is_newer {
                    best = Some((idx, *ch));
                }
            }
        }
        best.map(|(idx, ch)| ((idx as u8) + MPE_FIRST_MEMBER_CHANNEL, ch.base_midi_note))
    }

    /// Updates an active voice's target note from `from_note` to `to_note` during a legato glide,
    /// returning `(channel, base_midi_note)` so MPE `PitchBend` can be scaled relative to the
    /// originally triggered note.
    pub fn update_note(
        &mut self,
        node_id: usize,
        from_note: Option<u8>,
        to_note: u8,
    ) -> Option<(u8, u8)> {
        let state = self.nodes.get_mut(&node_id)?;
        let mut target_idx: Option<usize> = None;
        let mut best_seq = 0_u64;

        if let Some(src_note) = from_note {
            for (idx, slot) in state.channels.iter().enumerate() {
                if let Some(ch) = slot
                    && ch.active
                    && (ch.current_midi_note == src_note || ch.base_midi_note == src_note)
                    && (target_idx.is_none() || ch.sequence_order > best_seq)
                {
                    target_idx = Some(idx);
                    best_seq = ch.sequence_order;
                }
            }
        }

        // Fallback: if no specific source note matched, pick the most recently triggered active voice.
        if target_idx.is_none() {
            for (idx, slot) in state.channels.iter().enumerate() {
                if let Some(ch) = slot
                    && ch.active
                    && (target_idx.is_none() || ch.sequence_order > best_seq)
                {
                    target_idx = Some(idx);
                    best_seq = ch.sequence_order;
                }
            }
        }

        let idx = target_idx?;
        let slot = state.channels[idx].as_mut()?;
        slot.current_midi_note = to_note;
        Some(((idx as u8) + MPE_FIRST_MEMBER_CHANNEL, slot.base_midi_note))
    }

    /// Releases the oldest active MPE member channel matching `(node_id, midi_note)`,
    /// returning `(channel, base_midi_note)` for `MidiEvent::NoteOff`.
    pub fn release_channel(&mut self, node_id: usize, midi_note: u8) -> Option<(u8, u8)> {
        let mut out = None;
        self.release_channel_into(node_id, midi_note, Some(&mut out));
        out
    }

    fn release_channel_into(
        &mut self,
        node_id: usize,
        midi_note: u8,
        out_released: Option<&mut Option<(u8, u8)>>,
    ) {
        let Some(state) = self.nodes.get_mut(&node_id) else {
            return;
        };
        let mut best_idx: Option<usize> = None;
        let mut oldest_seq = u64::MAX;

        // First prefer exact base_midi_note match (FIFO).
        for (idx, slot) in state.channels.iter().enumerate() {
            if let Some(ch) = slot
                && ch.active
                && ch.base_midi_note == midi_note
                && ch.sequence_order < oldest_seq
            {
                best_idx = Some(idx);
                oldest_seq = ch.sequence_order;
            }
        }

        // Otherwise match current_midi_note (if glided).
        if best_idx.is_none() {
            for (idx, slot) in state.channels.iter().enumerate() {
                if let Some(ch) = slot
                    && ch.active
                    && ch.current_midi_note == midi_note
                    && ch.sequence_order < oldest_seq
                {
                    best_idx = Some(idx);
                    oldest_seq = ch.sequence_order;
                }
            }
        }

        let Some(idx) = best_idx else {
            return;
        };
        let Some(ch) = state.channels[idx].as_mut() else {
            return;
        };
        ch.active = false;
        if let Some(dst) = out_released {
            *dst = Some(((idx as u8) + MPE_FIRST_MEMBER_CHANNEL, ch.base_midi_note));
        }
    }

    /// Releases all currently active MPE member channels across all nodes, returning
    /// `(node_id_key, channel, base_midi_note)` for each released voice so `NoteOff` events
    /// can be emitted cleanly at loop wrap-around boundaries.
    pub fn drain_active_channels(&mut self) -> alloc::vec::Vec<(usize, u8, u8)> {
        let mut released = alloc::vec::Vec::new();
        for (&node_id, state) in &mut self.nodes {
            for (idx, slot) in state.channels.iter_mut().enumerate() {
                if let Some(ch) = slot
                    && ch.active
                {
                    ch.active = false;
                    released.push((
                        node_id,
                        (idx as u8) + MPE_FIRST_MEMBER_CHANNEL,
                        ch.base_midi_note,
                    ));
                }
            }
        }
        released
    }
}
