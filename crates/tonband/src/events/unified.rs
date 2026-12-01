use core::mem::MaybeUninit;

use super::midi::MidiEvent;

/// Maximum number of events that can be queued per processing block.
pub const MAX_EVENTS_PER_BLOCK: usize = 256;
/// Sentinel value indicating "match any" for note-id, key, or channel filters.
pub const WILDCARD: i16 = -1;

/// A sample-accurate event in the unified event queue.
///
/// Carries a timestamp (sample offset within the current block), a target
/// node, note metadata, and the payload (`EventKind`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnifiedEvent {
    /// Sample offset within the current audio block.
    pub timestamp: u32,
    /// Dense ID of the graph node this event targets.
    pub target_node: crate::graph::DenseNodeId,
    /// Note identifier (or [`WILDCARD`]).
    pub note_id: i16,
    /// MIDI key number (or [`WILDCARD`]).
    pub key: i16,
    /// MIDI channel (or [`WILDCARD`]).
    pub channel: i16,
    /// The event payload.
    pub kind: EventKind,
}

/// Compile-time assertion: `UnifiedEvent` must not implement `Drop`.
/// This is critical because `UnifiedEventQueue` stores events in `MaybeUninit`
/// and never calls drop on them. If `UnifiedEvent` gained a `Drop` impl,
/// that would silently leak resources.
const _: () = assert!(!core::mem::needs_drop::<UnifiedEvent>());

/// Payload of a [`UnifiedEvent`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventKind {
    /// A standard MIDI message.
    Midi(MidiEvent),
    /// A continuous parameter change.
    ParamChange { param_idx: u32, value: f32 },
    /// Marks the start of a parameter-editing gesture.
    BeginGesture { param_idx: u32 },
    /// Marks the end of a parameter-editing gesture.
    EndGesture { param_idx: u32 },
    /// Transport play/stop change.
    TransportChange { playing: bool },
    /// Per-note expression event (MPE / CLAP note expression).
    NoteExpression(crate::graph::NoteExpression),
}

/// Fixed-capacity, sample-sorted event queue for one processing block.
///
/// Events are pushed in roughly chronological order; the queue lazily
/// sorts them before iteration when out-of-order pushes are detected.
#[derive(Debug)]
pub struct UnifiedEventQueue {
    events: [MaybeUninit<UnifiedEvent>; MAX_EVENTS_PER_BLOCK],
    len: usize,
    cursor: usize,
    sorted: bool,
}

impl Default for UnifiedEventQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl UnifiedEventQueue {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            // SAFETY: An array of MaybeUninit<T> does not require initialization.
            events: unsafe { MaybeUninit::uninit().assume_init() },
            len: 0,
            cursor: 0,
            sorted: true,
        }
    }

    #[inline]
    pub const fn push(&mut self, event: UnifiedEvent) -> bool {
        if self.len >= MAX_EVENTS_PER_BLOCK {
            return false;
        }

        if self.len > 0 {
            // SAFETY: Elements at indices [0, self.len) have been initialized by prior push() calls.
            let last_ts = unsafe { self.events[self.len - 1].assume_init_ref().timestamp };
            if event.timestamp < last_ts {
                self.sorted = false;
            }
        }

        self.events[self.len] = MaybeUninit::new(event);
        self.len += 1;
        true
    }

    #[inline]
    pub const fn push_midi(
        &mut self,
        timing: u32,
        node_id: crate::graph::DenseNodeId,
        event: MidiEvent,
    ) -> bool {
        self.push(UnifiedEvent {
            timestamp: timing,
            target_node: node_id,
            note_id: WILDCARD,
            key: WILDCARD,
            channel: WILDCARD,
            kind: EventKind::Midi(event),
        })
    }

    #[inline]
    pub const fn push_param_change(
        &mut self,
        timing: u32,
        node_id: crate::graph::DenseNodeId,
        param_idx: u32,
        value: f32,
    ) -> bool {
        self.push(UnifiedEvent {
            timestamp: timing,
            target_node: node_id,
            note_id: WILDCARD,
            key: WILDCARD,
            channel: WILDCARD,
            kind: EventKind::ParamChange { param_idx, value },
        })
    }

    #[inline]
    pub const fn push_note_expression(
        &mut self,
        timing: u32,
        node_id: crate::graph::DenseNodeId,
        note_id: i16,
        key: i16,
        channel: i16,
        expression: crate::graph::NoteExpression,
    ) -> bool {
        self.push(UnifiedEvent {
            timestamp: timing,
            target_node: node_id,
            note_id,
            key,
            channel,
            kind: EventKind::NoteExpression(expression),
        })
    }

    pub fn sort(&mut self) {
        if self.sorted || self.len <= 1 {
            self.sorted = true;
            return;
        }
        let valid = &mut self.events[..self.len];
        // SAFETY: Elements at indices [0, self.len) have been initialized by prior push() calls.
        valid.sort_unstable_by_key(|e| unsafe { e.assume_init_ref().timestamp });
        self.sorted = true;
        self.cursor = 0;
    }

    #[inline]
    #[must_use]
    pub fn next_event_frame(&self, end_frame: u32) -> u32 {
        if self.cursor < self.len {
            // SAFETY: Elements at indices [0, self.len) have been initialized by prior push() calls.
            let ts = unsafe { self.events[self.cursor].assume_init_ref().timestamp };
            ts.min(end_frame)
        } else {
            end_frame
        }
    }

    #[inline]
    pub const fn pop_at(&mut self, frame: u32) -> Option<UnifiedEvent> {
        if self.cursor < self.len {
            // SAFETY: Elements at indices [0, self.len) have been initialized by prior push() calls.
            let ev = unsafe { self.events[self.cursor].assume_init_ref() };
            if ev.timestamp <= frame {
                let result = *ev;
                self.cursor += 1;
                return Some(result);
            }
        }
        None
    }

    #[inline]
    pub const fn clear(&mut self) {
        self.len = 0;
        self.cursor = 0;
        self.sorted = true;
    }

    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn events_for_node(
        &self,
        target: crate::graph::DenseNodeId,
    ) -> impl Iterator<Item = &UnifiedEvent> {
        let valid = &self.events[..self.len];
        valid
            .iter()
            // SAFETY: Elements at indices [0, self.len) have been initialized by prior push() calls.
            .map(|e| unsafe { e.assume_init_ref() })
            .filter(move |ev| ev.target_node == target)
    }

    #[inline]
    #[must_use]
    pub fn param_changes_for_node<const N: usize>(
        &self,
        target: crate::graph::DenseNodeId,
    ) -> ([(u32, u32, f32); N], usize) {
        let mut out = [(0u32, 0u32, 0.0f32); N];
        let mut count = 0;
        for ev in self.events_for_node(target) {
            if let EventKind::ParamChange { param_idx, value } = ev.kind
                && count < N
            {
                out[count] = (ev.timestamp, param_idx, value);
                count += 1;
            }
        }
        (out, count)
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    fn make_midi_event(timing: u32, node: usize) -> UnifiedEvent {
        UnifiedEvent {
            timestamp: timing,
            target_node: node,
            note_id: WILDCARD,
            key: WILDCARD,
            channel: WILDCARD,
            kind: EventKind::Midi(MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 100.0,
            }),
        }
    }

    #[test]
    fn test_new_queue_is_empty() {
        let q = UnifiedEventQueue::new();
        assert_eq!(q.len(), 0);
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn test_push_and_len() {
        let mut q = UnifiedEventQueue::new();
        assert!(q.push(make_midi_event(0, 0)));
        assert_eq!(q.len(), 1);
        assert_ne!(q.len(), 0);
    }

    #[test]
    fn test_push_overflow_returns_false() {
        let mut q = UnifiedEventQueue::new();
        for i in 0..MAX_EVENTS_PER_BLOCK {
            assert!(q.push(make_midi_event(i as u32, 0)));
        }
        assert_eq!(q.len(), MAX_EVENTS_PER_BLOCK);
        // One more should fail
        assert!(!q.push(make_midi_event(999, 0)));
        assert_eq!(q.len(), MAX_EVENTS_PER_BLOCK);
    }

    #[test]
    fn test_pop_at_returns_events_in_order() {
        let mut q = UnifiedEventQueue::new();
        q.push(make_midi_event(0, 0));
        q.push(make_midi_event(10, 1));
        q.push(make_midi_event(20, 2));
        q.sort();

        let ev = q.pop_at(0).expect("should pop first event");
        assert_eq!(ev.timestamp, 0);
        assert_eq!(ev.target_node, 0);

        // Frame 5 — nothing at that exact frame, but frame 10 hasn't been reached
        assert!(q.pop_at(5).is_none());

        let ev = q.pop_at(10).expect("should pop second event");
        assert_eq!(ev.timestamp, 10);
        assert_eq!(ev.target_node, 1);
    }

    #[test]
    fn test_sort_reorders_out_of_order_events() {
        let mut q = UnifiedEventQueue::new();
        q.push(make_midi_event(20, 2));
        q.push(make_midi_event(5, 0));
        q.push(make_midi_event(10, 1));
        q.sort();

        let ev1 = q.pop_at(5).expect("first after sort");
        assert_eq!(ev1.timestamp, 5);
        let ev2 = q.pop_at(10).expect("second after sort");
        assert_eq!(ev2.timestamp, 10);
        let ev3 = q.pop_at(20).expect("third after sort");
        assert_eq!(ev3.timestamp, 20);
        assert!(q.pop_at(100).is_none());
    }

    #[test]
    fn test_clear_resets_queue() {
        let mut q = UnifiedEventQueue::new();
        q.push(make_midi_event(0, 0));
        q.push(make_midi_event(1, 0));
        assert_eq!(q.len(), 2);
        q.clear();
        assert_eq!(q.len(), 0);
        assert_eq!(q.len(), 0);
    }

    #[test]
    fn test_next_event_frame() {
        let mut q = UnifiedEventQueue::new();
        // Empty queue should return end_frame
        assert_eq!(q.next_event_frame(128), 128);

        q.push(make_midi_event(42, 0));
        q.sort();
        assert_eq!(q.next_event_frame(128), 42);
        assert_eq!(q.next_event_frame(10), 10); // min(42, 10) = 10
    }

    #[test]
    fn test_push_param_change() {
        let mut q = UnifiedEventQueue::new();
        assert!(q.push_param_change(5, 3, 7, 0.75));
        q.sort();
        let ev = q.pop_at(5).expect("should pop param change");
        assert_eq!(ev.target_node, 3);
        match ev.kind {
            EventKind::ParamChange { param_idx, value } => {
                assert_eq!(param_idx, 7);
                assert!((value - 0.75).abs() < f32::EPSILON);
            }
            _ => panic!("Expected ParamChange"),
        }
    }

    #[test]
    fn test_push_note_expression() {
        let mut q = UnifiedEventQueue::new();
        let expr = crate::graph::NoteExpression::Volume(0.5);
        assert!(q.push_note_expression(10, 1, 42, 60, 0, expr));
        q.sort();
        let ev = q.pop_at(10).expect("should pop note expression");
        assert_eq!(ev.note_id, 42);
        assert_eq!(ev.key, 60);
        assert_eq!(ev.channel, 0);
        matches!(ev.kind, EventKind::NoteExpression(_));
    }

    #[test]
    fn test_events_for_node_filters_correctly() {
        let mut q = UnifiedEventQueue::new();
        q.push(make_midi_event(0, 0));
        q.push(make_midi_event(1, 1));
        q.push(make_midi_event(2, 0));
        q.push(make_midi_event(3, 2));
        q.sort();

        let node0_events: Vec<_> = q.events_for_node(0).collect();
        assert_eq!(node0_events.len(), 2);
        assert_eq!(node0_events[0].timestamp, 0);
        assert_eq!(node0_events[1].timestamp, 2);

        assert_eq!(q.events_for_node(1).count(), 1);

        assert_eq!(q.events_for_node(99).count(), 0);
    }

    #[test]
    fn test_param_changes_for_node() {
        let mut q = UnifiedEventQueue::new();
        q.push_param_change(0, 5, 0, 1.0);
        q.push_param_change(10, 5, 1, 0.5);
        q.push_param_change(20, 7, 0, 0.3); // different node
        q.push_param_change(30, 5, 2, 0.8);
        q.sort();

        let (changes, count) = q.param_changes_for_node::<8>(5);
        assert_eq!(count, 3);
        assert_eq!(changes[0], (0, 0, 1.0));
        assert_eq!(changes[1], (10, 1, 0.5));
        assert_eq!(changes[2], (30, 2, 0.8));
    }

    #[test]
    fn test_param_changes_for_node_capacity_limit() {
        let mut q = UnifiedEventQueue::new();
        q.push_param_change(0, 1, 0, 1.0);
        q.push_param_change(1, 1, 1, 2.0);
        q.push_param_change(2, 1, 2, 3.0);
        q.sort();

        // Only request capacity 2
        let (changes, count) = q.param_changes_for_node::<2>(1);
        assert_eq!(count, 2);
        assert_eq!(changes[0], (0, 0, 1.0));
        assert_eq!(changes[1], (1, 1, 2.0));
    }

    /// Verify that `UnifiedEvent` doesn't need drop (exercising the compile-time assertion).
    /// If `UnifiedEvent` ever gained a Drop impl, the const assertion at module scope
    /// would fail compilation, but this test serves as documentation and runtime verification.
    #[test]
    fn test_unified_event_does_not_need_drop() {
        assert!(
            !core::mem::needs_drop::<UnifiedEvent>(),
            "UnifiedEvent must not implement Drop (it's stored in MaybeUninit without drop calls)"
        );
        assert!(
            !core::mem::needs_drop::<EventKind>(),
            "EventKind must not implement Drop"
        );
        // Verify it's Copy (which implies no Drop)
        let ev = make_midi_event(0, 0);
        let ev2 = ev;
        assert_eq!(ev.timestamp, ev2.timestamp, "UnifiedEvent should be Copy");
    }
}
