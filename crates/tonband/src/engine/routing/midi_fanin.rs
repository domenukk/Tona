//! Multi-wire MIDI fan-in allocation, zero-allocation real-time merge, and cross-block
//! `timing >= frames` MIDI deferral for [`super::super::AudioThreadState`].

use alloc::{vec, vec::Vec};

use hashbrown::HashMap;

use super::super::{AudioThreadState, BufferRef, DataValue, DenseNodeId};
use crate::{
    dsp::sub_block_slicer::{is_note_release_event, push_vec_clamped_preserving_releases},
    events::TimedMidiEvent,
};

/// Metadata for an input port receiving multiple upstream MIDI wires (`>= 2` sources).
///
/// Allocated cold during `ensure_allocations(_, true)` so real-time `collect_node_inputs`
/// merges all upstream MIDI buffers (plus any direct `InjectMidi` events routed into
/// `dst_midi_idx`) in `O(1)` stack space and `0` heap allocations.
#[derive(Debug, Clone)]
pub struct MultiMidiFanIn {
    /// Target node dense ID.
    pub target_dense: DenseNodeId,
    /// Target input port index on `target_dense`.
    pub target_port: usize,
    /// Dedicated MIDI buffer index assigned to `alloc.inputs[target_port]` (also receives direct `InjectMidi`).
    pub dst_midi_idx: usize,
    /// Upstream wire MIDI buffer indices feeding `(target_dense, target_port)`.
    pub source_midi_indices: Vec<usize>,
}

impl AudioThreadState {
    /// Allocation-free, `O(1)`-stack stable insertion sort by `TimedMidiEvent::timing` without clamping.
    ///
    /// Preserves exact sample offsets (`including >= frames` prior to cross-block partitioning) and
    /// exact relative order of simultaneous events (`NoteOn` before `CC 74`, `NoteOff` before `NoteOn`)
    /// without touching `core::slice::sort::stable::driftsort_main` (`~4.1 KiB` stack on Cortex-M33).
    #[inline]
    pub(crate) fn insertion_sort_midi_unclamped(events: &mut [TimedMidiEvent]) {
        for i in 1..events.len() {
            let key = events[i];
            let mut j = i;
            while j > 0 && events[j - 1].timing > key.timing {
                events[j] = events[j - 1];
                j -= 1;
            }
            events[j] = key;
        }
    }

    /// Pushes `(midi_idx, event)` into `self.deferred_midi_events` without growing capacity on RT,
    /// evicting the newest non-release event if saturated so `NoteOff` / `CC 120` / `CC 123` survive.
    #[inline]
    pub(crate) fn push_deferred_midi_event(&mut self, midi_idx: usize, event: TimedMidiEvent) {
        if self.deferred_midi_events.len() < self.deferred_midi_events.capacity()
            || !self.realtime_safety_checks
        {
            self.deferred_midi_events.push((midi_idx, event));
        } else if is_note_release_event(&event.event)
            && let Some(evict_idx) = self
                .deferred_midi_events
                .iter()
                .rposition(|(_, slot)| !is_note_release_event(&slot.event))
        {
            let last_idx = self.deferred_midi_events.len() - 1;
            self.deferred_midi_events
                .copy_within((evict_idx + 1).., evict_idx);
            self.deferred_midi_events[last_idx] = (midi_idx, event);
        }
    }

    /// Re-injects deferred cross-block MIDI events (`timing` shifted from the previous block)
    /// into `self.midi_buffers` at the start of a new `process()` cycle.
    pub(crate) fn restore_deferred_midi_events(&mut self) {
        if self.deferred_midi_events.is_empty() {
            return;
        }
        let mut deferred = core::mem::take(&mut self.deferred_midi_events);
        for &(midi_idx, ev) in &deferred {
            if midi_idx >= self.midi_buffers.len() {
                continue;
            }
            if self.midi_buffers[midi_idx].is_none() {
                let buf = self.pool.get_midi_buffer();
                self.midi_buffers[midi_idx] = Some(DataValue::Midi(buf));
            }
            if let Some(DataValue::Midi(buf)) = &mut self.midi_buffers[midi_idx] {
                push_vec_clamped_preserving_releases(buf.as_vec_mut(), ev);
            }
        }
        for &(_, _) in deferred.iter().take(1) {
            for slot in self.midi_buffers.iter_mut().flatten() {
                if let DataValue::Midi(buf) = slot
                    && buf.as_vec().len() > 1
                {
                    Self::insertion_sort_midi_unclamped(buf.as_vec_mut());
                }
            }
        }
        deferred.clear();
        self.deferred_midi_events = deferred;
    }

    /// Strips events with `timing >= sub_frames` out of `self.midi_buffers` on the final sub-block
    /// and defers them (`timing - sub_frames`) into `self.deferred_midi_events` for the next block.
    pub(crate) fn partition_cross_block_midi_buffers(&mut self, sub_frames: usize) {
        let sub_frames_u32 = sub_frames as u32;
        let num_midi_bufs = self.midi_buffers.len();
        for idx in 0..num_midi_bufs {
            let has_future = matches!(
                self.midi_buffers[idx].as_ref(),
                Some(DataValue::Midi(buf)) if buf.as_vec().iter().any(|e| e.timing >= sub_frames_u32)
            );
            if !has_future {
                continue;
            }
            let Some(DataValue::Midi(mut buf)) = self.midi_buffers[idx].take() else {
                continue;
            };
            {
                let vec = buf.as_vec_mut();
                let mut write_idx = 0usize;
                for read_idx in 0..vec.len() {
                    let ev = vec[read_idx];
                    if ev.timing < sub_frames_u32 {
                        vec[write_idx] = ev;
                        write_idx += 1;
                    } else {
                        self.push_deferred_midi_event(
                            idx,
                            TimedMidiEvent {
                                timing: ev.timing - sub_frames_u32,
                                event: ev.event,
                            },
                        );
                    }
                }
                vec.truncate(write_idx);
            }
            if buf.as_vec().is_empty() {
                self.pool.return_midi_buffer(buf);
            } else {
                self.midi_buffers[idx] = Some(DataValue::Midi(buf));
            }
        }
    }

    /// Assigns `target_ref` onto `(target_dense_id, target_port)` during `ensure_allocations`,
    /// automatically promoting multi-wire MIDI collisions into a [`MultiMidiFanIn`] merge route.
    pub(crate) fn assign_wire_to_target_port(
        &mut self,
        target_dense_id: DenseNodeId,
        target_port: usize,
        target_ref: BufferRef,
        midi_counter: &mut usize,
    ) {
        if target_dense_id >= self.pin_buffer_map_scratch.len() {
            self.pin_buffer_map_scratch
                .resize(target_dense_id + 1, None);
        }
        let port_map = self.pin_buffer_map_scratch[target_dense_id]
            .get_or_insert_with(|| HashMap::with_capacity(4));

        if let (Some(&BufferRef::Midi(existing_idx)), BufferRef::Midi(new_src_idx)) =
            (port_map.get(&(false, target_port)), target_ref)
        {
            if let Some(route) = self
                .midi_fanin_routes
                .iter_mut()
                .find(|r| r.target_dense == target_dense_id && r.target_port == target_port)
            {
                if !route.source_midi_indices.contains(&new_src_idx) {
                    route.source_midi_indices.push(new_src_idx);
                }
            } else if existing_idx != new_src_idx {
                let dst_midi_idx = *midi_counter;
                *midi_counter += 1;
                port_map.insert((false, target_port), BufferRef::Midi(dst_midi_idx));
                self.midi_fanin_routes.push(MultiMidiFanIn {
                    target_dense: target_dense_id,
                    target_port,
                    dst_midi_idx,
                    source_midi_indices: vec![existing_idx, new_src_idx],
                });
            }
            return;
        }

        port_map.insert((false, target_port), target_ref);
    }

    /// Resolves a `BufferRef::Midi(idx)` for `(dense_id, port_idx)`, merging all upstream sources
    /// in non-decreasing `timing` order when `(dense_id, port_idx)` is a [`MultiMidiFanIn`] target.
    pub(crate) fn resolve_midi_input_for_port(
        &mut self,
        dense_id: DenseNodeId,
        port_idx: usize,
        midi_idx: usize,
    ) -> DataValue {
        if !self.midi_fanin_routes.is_empty()
            && let Some(route_pos) = self
                .midi_fanin_routes
                .iter()
                .position(|r| r.target_dense == dense_id && r.target_port == port_idx)
        {
            let dst_idx = self.midi_fanin_routes[route_pos].dst_midi_idx;
            let mut any_events = self
                .midi_buffers
                .get(dst_idx)
                .and_then(|o| o.as_ref())
                .is_some_and(|v| matches!(v, DataValue::Midi(b) if !b.as_vec().is_empty()));
            if !any_events {
                for &src_idx in &self.midi_fanin_routes[route_pos].source_midi_indices {
                    if self
                        .midi_buffers
                        .get(src_idx)
                        .and_then(|o| o.as_ref())
                        .is_some_and(|v| matches!(v, DataValue::Midi(b) if !b.as_vec().is_empty()))
                    {
                        any_events = true;
                        break;
                    }
                }
            }
            if !any_events {
                return DataValue::None;
            }

            let mut merged = self.pool.get_midi_buffer();
            if let Some(Some(DataValue::Midi(dst_buf))) = self.midi_buffers.get(dst_idx) {
                for &ev in dst_buf.as_vec() {
                    push_vec_clamped_preserving_releases(merged.as_vec_mut(), ev);
                }
            }
            let src_len = self.midi_fanin_routes[route_pos].source_midi_indices.len();
            for s_pos in 0..src_len {
                let src_idx = self.midi_fanin_routes[route_pos].source_midi_indices[s_pos];
                if let Some(Some(DataValue::Midi(src_buf))) = self.midi_buffers.get(src_idx) {
                    for &ev in src_buf.as_vec() {
                        push_vec_clamped_preserving_releases(merged.as_vec_mut(), ev);
                    }
                }
            }
            Self::insertion_sort_midi_unclamped(merged.as_vec_mut());
            return DataValue::Midi(merged);
        }

        if let Some(DataValue::Midi(buf)) =
            self.midi_buffers.get_mut(midi_idx).and_then(|o| o.as_mut())
        {
            DataValue::Midi(buf.clone_midi_with_pool(&mut self.pool))
        } else {
            DataValue::None
        }
    }
}
