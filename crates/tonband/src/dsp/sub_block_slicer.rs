use crate::events::{MidiEvent, TimedMidiEvent};

/// Maximum number of MIDI events buffered and sorted on the stack per audio block.
#[cfg(feature = "embedded-dsp")]
pub const MAX_EVENTS_PER_BLOCK: usize = 64;
/// Maximum number of MIDI events buffered and sorted on the stack per audio block.
#[cfg(not(feature = "embedded-dsp"))]
pub const MAX_EVENTS_PER_BLOCK: usize = 128;

/// MIDI CC 120: All Sound Off channel mode message.
pub const MIDI_CC_ALL_SOUND_OFF: u8 = 120;
/// MIDI CC 123: All Notes Off channel mode message.
pub const MIDI_CC_ALL_NOTES_OFF: u8 = 123;

/// Returns `true` if `event` releases sounding notes (`NoteOff`, zero-velocity `NoteOn`,
/// CC `120` All Sound Off, or CC `123` All Notes Off) and must not be dropped on MIDI
/// burst overflow.
#[inline]
#[must_use]
pub const fn is_note_release_event(event: &MidiEvent) -> bool {
    match *event {
        MidiEvent::NoteOff { .. } => true,
        MidiEvent::NoteOn { velocity, .. } => velocity <= 0.0,
        MidiEvent::ControlChange { controller, .. } => {
            matches!(controller, MIDI_CC_ALL_SOUND_OFF | MIDI_CC_ALL_NOTES_OFF)
        }
        _ => false,
    }
}

/// Pushes `ev` into fixed-capacity buffer `buf[..*len]`, preserving note-release events
/// on saturation by evicting the newest non-release event while keeping relative order.
#[inline]
pub fn push_clamped_event_preserving_releases(
    buf: &mut [TimedMidiEvent],
    len: &mut usize,
    ev: TimedMidiEvent,
) {
    if *len < buf.len() {
        buf[*len] = ev;
        *len += 1;
        return;
    }
    if is_note_release_event(&ev.event)
        && let Some(evict_idx) = buf
            .iter()
            .rposition(|slot| !is_note_release_event(&slot.event))
    {
        buf.copy_within((evict_idx + 1).., evict_idx);
        buf[buf.len() - 1] = ev;
    }
}

/// Pushes `ev` into a pre-allocated `Vec<TimedMidiEvent>` without growing its capacity.
///
/// Executes with zero heap allocations. On saturation, note-release events (`NoteOff`,
/// zero-velocity `NoteOn`, CC `120`, CC `123`) evict the newest non-release event while
/// preserving chronological order.
#[inline]
pub fn push_vec_clamped_preserving_releases(
    vec: &mut alloc::vec::Vec<TimedMidiEvent>,
    ev: TimedMidiEvent,
) {
    if vec.len() < vec.capacity() {
        vec.push(ev);
        return;
    }
    if is_note_release_event(&ev.event)
        && let Some(evict_idx) = vec
            .iter()
            .rposition(|slot| !is_note_release_event(&slot.event))
    {
        let last_idx = vec.len() - 1;
        vec.copy_within((evict_idx + 1).., evict_idx);
        vec[last_idx] = ev;
    }
}

/// Default placeholder MIDI event used to initialize fixed stack arrays without heap allocation.
const DEFAULT_TIMED_EVENT: TimedMidiEvent = TimedMidiEvent {
    timing: 0,
    event: MidiEvent::NoteOff {
        channel: 0,
        note: 0,
        velocity: 0.0,
    },
};

/// A contiguous sub-block slice `[start_frame .. end_frame]` within an audio block.
///
/// All MIDI events in `events_at_start` occur at `start_frame` and must be dispatched
/// into the instrument's voice/modulation state immediately before rendering frames
/// `start_frame..end_frame`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubBlockSlice<'a> {
    pub start_frame: usize,
    pub end_frame: usize,
    pub events_at_start: &'a [TimedMidiEvent],
}

impl SubBlockSlice<'_> {
    /// Number of audio frames in this sub-block (`end_frame - start_frame`).
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end_frame.saturating_sub(self.start_frame)
    }

    /// Returns `true` if this sub-block covers zero frames.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.end_frame <= self.start_frame
    }
}

/// Zero-borrow index bounds for a sub-block slice within [`SortedMidiEvents`].
///
/// Mirrors [`SubBlockSlice`] using index ranges into [`SortedMidiEvents::as_slice`] so callers
/// storing `Box<SortedMidiEvents>` inside a node struct can dispatch MIDI events against `&mut self`
/// without holding a live borrow on the scratch buffer or copying it onto the stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubBlockSliceRange {
    /// First audio frame index (inclusive) of this sub-block slice.
    pub start_frame: usize,
    /// Last audio frame index (exclusive) of this sub-block slice.
    pub end_frame: usize,
    /// Start index (inclusive) in [`SortedMidiEvents::as_slice`] for events at `start_frame`.
    pub event_start: usize,
    /// End index (exclusive) in [`SortedMidiEvents::as_slice`] for events at `start_frame`.
    pub event_end: usize,
}

impl SubBlockSliceRange {
    /// Number of audio frames in this sub-block (`end_frame - start_frame`).
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end_frame.saturating_sub(self.start_frame)
    }

    /// Returns `true` if this sub-block covers zero frames.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.end_frame <= self.start_frame
    }
}

#[inline]
const fn clamped_event_timing(raw_timing: u32, total_frames: usize) -> usize {
    let max_frame = total_frames.saturating_sub(1);
    let t = raw_timing as usize;
    if t > max_frame { max_frame } else { t }
}

#[inline]
const fn next_slice_range_for(
    events: &[TimedMidiEvent],
    total_frames: usize,
    current_frame: &mut usize,
    event_cursor: &mut usize,
) -> Option<SubBlockSliceRange> {
    if *current_frame >= total_frames {
        return None;
    }

    let start_frame = *current_frame;
    if *event_cursor >= events.len() {
        *current_frame = total_frames;
        return Some(SubBlockSliceRange {
            start_frame,
            end_frame: total_frames,
            event_start: 0,
            event_end: 0,
        });
    }

    let next_ev_frame = clamped_event_timing(events[*event_cursor].timing, total_frames);
    if next_ev_frame > start_frame {
        *current_frame = next_ev_frame;
        return Some(SubBlockSliceRange {
            start_frame,
            end_frame: next_ev_frame,
            event_start: 0,
            event_end: 0,
        });
    }

    let event_start = *event_cursor;
    let mut event_end = event_start + 1;
    while event_end < events.len()
        && clamped_event_timing(events[event_end].timing, total_frames) <= start_frame
    {
        event_end += 1;
    }
    *event_cursor = event_end;

    let end_frame = if *event_cursor < events.len() {
        let upcoming = clamped_event_timing(events[*event_cursor].timing, total_frames);
        if upcoming > start_frame {
            upcoming
        } else {
            total_frames
        }
    } else {
        total_frames
    };

    *current_frame = end_frame;
    Some(SubBlockSliceRange {
        start_frame,
        end_frame,
        event_start,
        event_end,
    })
}

/// Fixed-capacity, stably sorted MIDI event buffer for zero-allocation sub-block slicing.
#[derive(Debug, Clone)]
pub struct SortedMidiEvents {
    events: [TimedMidiEvent; MAX_EVENTS_PER_BLOCK],
    len: usize,
}

impl Default for SortedMidiEvents {
    #[inline]
    fn default() -> Self {
        Self {
            events: [DEFAULT_TIMED_EVENT; MAX_EVENTS_PER_BLOCK],
            len: 0,
        }
    }
}

impl SortedMidiEvents {
    /// Clears any buffered events in place without heap allocation.
    #[inline]
    pub const fn clear(&mut self) {
        self.len = 0;
    }

    /// Clears `self` and populates up to `MAX_EVENTS_PER_BLOCK` events in place from
    /// `raw_events` without constructing a temporary `SortedMidiEvents` return value on the stack.
    #[inline]
    pub fn populate_from_slice(&mut self, raw_events: &[TimedMidiEvent], frames: usize) {
        self.len = 0;
        if raw_events.is_empty() || frames == 0 {
            return;
        }
        let max_frame = frames.saturating_sub(1) as u32;
        for &ev in raw_events {
            let mut clamped = ev;
            if clamped.timing > max_frame {
                clamped.timing = max_frame;
            }
            push_clamped_event_preserving_releases(&mut self.events, &mut self.len, clamped);
        }
        sort_midi_events_in_place(&mut self.events[..self.len], frames);
    }

    /// Clears `self` and populates up to `MAX_EVENTS_PER_BLOCK` events in place from two event
    /// slices (such as `pending_midi` and `input_midi`) without placing a `SortedMidiEvents`
    /// return value on the caller's stack.
    #[inline]
    pub fn populate_from_two_slices(
        &mut self,
        first_events: &[TimedMidiEvent],
        second_events: &[TimedMidiEvent],
        frames: usize,
    ) {
        self.len = 0;
        if (first_events.is_empty() && second_events.is_empty()) || frames == 0 {
            return;
        }
        let max_frame = frames.saturating_sub(1) as u32;
        for &ev in first_events.iter().chain(second_events.iter()) {
            let mut clamped = ev;
            if clamped.timing > max_frame {
                clamped.timing = max_frame;
            }
            push_clamped_event_preserving_releases(&mut self.events, &mut self.len, clamped);
        }
        sort_midi_events_in_place(&mut self.events[..self.len], frames);
    }

    /// Copies up to `MAX_EVENTS_PER_BLOCK` events onto the stack (preserving note-release
    /// events if a dense burst overflows capacity), clamps each event's `timing` to
    /// `frames.saturating_sub(1)`, and stably sorts them in non-decreasing order of sample
    /// offset using an insertion network.
    #[inline]
    #[must_use]
    pub fn from_slice(raw_events: &[TimedMidiEvent], frames: usize) -> Self {
        let mut sorted = Self::default();
        sorted.populate_from_slice(raw_events, frames);
        sorted
    }

    /// Appends two MIDI event slices (such as `pending_midi` and `input_midi`), preserves
    /// note-release events on overflow, clamps timings to `frames.saturating_sub(1)`, and
    /// stably sorts them on the stack.
    #[inline]
    #[must_use]
    pub fn from_two_slices(
        first_events: &[TimedMidiEvent],
        second_events: &[TimedMidiEvent],
        frames: usize,
    ) -> Self {
        let mut sorted = Self::default();
        sorted.populate_from_two_slices(first_events, second_events, frames);
        sorted
    }

    /// Returns the number of sorted `TimedMidiEvent`s in the buffer.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if there are no events in the buffer.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns the sorted slice of `TimedMidiEvent`s.
    #[inline]
    #[must_use]
    pub fn as_slice(&self) -> &[TimedMidiEvent] {
        &self.events[..self.len]
    }

    /// Advances a zero-borrow sub-block slice cursor over `[0..frames]`, yielding index bounds
    /// into [`Self::as_slice`].
    #[inline]
    #[must_use]
    pub fn next_slice_range(
        &self,
        frames: usize,
        current_frame: &mut usize,
        event_cursor: &mut usize,
    ) -> Option<SubBlockSliceRange> {
        next_slice_range_for(self.as_slice(), frames, current_frame, event_cursor)
    }

    /// Creates a `SubBlockSlicer` over `[0..frames]` partitioned by these sorted events.
    #[inline]
    #[must_use]
    pub fn slicer(&self, frames: usize) -> SubBlockSlicer<'_> {
        SubBlockSlicer::new(self.as_slice(), frames)
    }
}

/// Stably sorts a mutable slice of `TimedMidiEvent` in-place by clamped sample timing.
#[inline]
pub fn sort_midi_events_in_place(events: &mut [TimedMidiEvent], frames: usize) {
    let max_frame = frames.saturating_sub(1) as u32;
    for ev in events.iter_mut() {
        if ev.timing > max_frame {
            ev.timing = max_frame;
        }
    }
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

/// Zero-allocation iterator that partitions `[0..total_frames]` into contiguous
/// `SubBlockSlice` segments at MIDI event sample boundaries.
#[derive(Debug, Clone)]
pub struct SubBlockSlicer<'a> {
    events: &'a [TimedMidiEvent],
    total_frames: usize,
    current_frame: usize,
    event_cursor: usize,
}

impl<'a> SubBlockSlicer<'a> {
    /// Creates a new sub-block slicer over `[0..total_frames]`.
    ///
    /// Expects `events` to be sorted in non-decreasing order of `timing` (use
    /// [`SortedMidiEvents::from_slice`] when input order is not guaranteed).
    #[inline]
    #[must_use]
    pub const fn new(events: &'a [TimedMidiEvent], total_frames: usize) -> Self {
        Self {
            events,
            total_frames,
            current_frame: 0,
            event_cursor: 0,
        }
    }
}

impl<'a> Iterator for SubBlockSlicer<'a> {
    type Item = SubBlockSlice<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let range = next_slice_range_for(
            self.events,
            self.total_frames,
            &mut self.current_frame,
            &mut self.event_cursor,
        )?;
        Some(SubBlockSlice {
            start_frame: range.start_frame,
            end_frame: range.end_frame,
            events_at_start: &self.events[range.event_start..range.event_end],
        })
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn test_slicer_empty_events_returns_single_full_block() {
        let sorted = SortedMidiEvents::from_slice(&[], 256);
        let slices: Vec<SubBlockSlice<'_>> = sorted.slicer(256).collect();
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].start_frame, 0);
        assert_eq!(slices[0].end_frame, 256);
        assert_eq!(slices[0].events_at_start.len(), 0);
    }

    #[test]
    fn test_slicer_zero_frames_returns_empty_iterator() {
        let events = [TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        }];
        let sorted = SortedMidiEvents::from_slice(&events, 0);
        assert_eq!(sorted.slicer(0).count(), 0);
    }

    #[test]
    fn test_slicer_intra_block_note_on_and_off_partitioning() {
        let events = [
            TimedMidiEvent {
                timing: 143,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.5,
                },
            },
            TimedMidiEvent {
                timing: 17,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.8,
                },
            },
        ];
        let sorted = SortedMidiEvents::from_slice(&events, 256);
        let slices: Vec<SubBlockSlice<'_>> = sorted.slicer(256).collect();

        assert_eq!(slices.len(), 3);
        assert_eq!(slices[0].start_frame, 0);
        assert_eq!(slices[0].end_frame, 17);
        assert_eq!(slices[0].events_at_start.len(), 0);

        assert_eq!(slices[1].start_frame, 17);
        assert_eq!(slices[1].end_frame, 143);
        assert_eq!(slices[1].events_at_start.len(), 1);
        assert!(matches!(
            slices[1].events_at_start[0].event,
            MidiEvent::NoteOn { note: 60, .. }
        ));

        assert_eq!(slices[2].start_frame, 143);
        assert_eq!(slices[2].end_frame, 256);
        assert_eq!(slices[2].events_at_start.len(), 1);
        assert!(matches!(
            slices[2].events_at_start[0].event,
            MidiEvent::NoteOff { note: 60, .. }
        ));
    }

    #[test]
    fn test_slicer_coalesces_simultaneous_events_and_clamps_out_of_bounds_timing() {
        let events = [
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.8,
                },
            },
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 64,
                    velocity: 0.8,
                },
            },
            TimedMidiEvent {
                timing: 999,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.0,
                },
            },
        ];
        let sorted = SortedMidiEvents::from_slice(&events, 128);
        let slices: Vec<SubBlockSlice<'_>> = sorted.slicer(128).collect();

        assert_eq!(slices.len(), 2);
        assert_eq!(slices[0].start_frame, 0);
        assert_eq!(slices[0].end_frame, 127);
        assert_eq!(slices[0].events_at_start.len(), 2);

        assert_eq!(slices[1].start_frame, 127);
        assert_eq!(slices[1].end_frame, 128);
        assert_eq!(slices[1].events_at_start.len(), 1);
    }

    #[test]
    fn test_sub_block_slicer_intra_block_note_on_then_note_off() {
        use crate::{
            buffer_pool::PooledBuffer,
            graph::{
                AudioBufferPool, DataValue, GraphNode, NodeId, ProcessContext, Transport,
                context::{EMPTY_PARAM_SLICES, ProcessingPrecision, VisualizerConfig},
            },
            modules::{
                fm::FmSynthNode, poly_synth::PolySynthNode, synth::SynthNode,
                wavetable::WavetableNode,
            },
        };

        crate::buffer_pool::set_allow_pool_expansion(true);
        let frames = 256usize;
        let transport = Transport::default();
        let ctx = ProcessContext {
            sample_rate: 48000.0,
            transport: &transport,
            delta_time: frames as f32 / 48000.0,
            channels: 2,
            node_id: NodeId::default(),
            precision: ProcessingPrecision::F32,
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            visualizer_config: VisualizerConfig::default(),
            subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
            budget_start_time: None,
            budget_micros: u64::MAX,
            hardware_input: None,
            realtime_safety_checks: false,
            param_slices: &EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            active_take: None,
        };
        let mut pool = AudioBufferPool::new();

        let make_midi = |note: u8| {
            PooledBuffer::new(alloc::vec![
                TimedMidiEvent {
                    timing: 17,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 0.9,
                    },
                },
                TimedMidiEvent {
                    timing: 143,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.5,
                    },
                },
            ])
        };

        // 1. PolySynthNode
        {
            let mut poly = PolySynthNode::new(8);
            poly.activate_impl(48000.0, frames);
            let mut inputs = poly.create_input_batch(&mut pool);
            inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(make_midi(60))]);
            let out = poly.process_buffer(inputs, frames, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected PolySynth audio output");
            };
            let raw = buf.as_raw();
            for f in 0..17 {
                assert_eq!(
                    raw[f * 2],
                    0.0,
                    "PolySynth pre-NoteOn frame {f} must be 0.0"
                );
            }
            let mid_energy: f32 = (17..143).map(|f| raw[f * 2].abs()).sum();
            assert!(
                mid_energy > 0.01,
                "PolySynth must render audio in [17..143)"
            );
            out.return_to_pool(&mut pool);
        }

        // 2. SynthNode
        {
            let mut synth = SynthNode::new(8);
            let mut inputs = synth.create_input_batch(&mut pool);
            inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(make_midi(60))]);
            let out = synth.process_buffer(inputs, frames, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected SynthNode audio output");
            };
            let raw = buf.as_raw();
            for f in 0..17 {
                assert_eq!(
                    raw[f * 2],
                    0.0,
                    "SynthNode pre-NoteOn frame {f} must be 0.0"
                );
            }
            let mid_energy: f32 = (17..143).map(|f| raw[f * 2].abs()).sum();
            assert!(
                mid_energy > 0.01,
                "SynthNode must render audio in [17..143)"
            );
            out.return_to_pool(&mut pool);
        }

        // 3. FmSynthNode
        {
            let mut fm = FmSynthNode::new(8);
            fm.activate_impl(48000.0, frames);
            let mut inputs = fm.create_input_batch(&mut pool);
            inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(make_midi(60))]);
            let out = fm.process_buffer(inputs, frames, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected FmSynthNode audio output");
            };
            let raw = buf.as_raw();
            for f in 0..17 {
                assert_eq!(
                    raw[f * 2],
                    0.0,
                    "FmSynthNode pre-NoteOn frame {f} must be 0.0"
                );
            }
            let mid_energy: f32 = (17..143).map(|f| raw[f * 2].abs()).sum();
            assert!(
                mid_energy > 0.01,
                "FmSynthNode must render audio in [17..143)"
            );
            out.return_to_pool(&mut pool);
        }

        // 4. WavetableNode
        {
            let mut wt = WavetableNode {
                midi_controlled: 1.0,
                ..Default::default()
            };
            for evt in make_midi(60).as_vec() {
                wt.handle_midi_event_impl(*evt);
            }
            let mut inputs = wt.create_input_batch(&mut pool);
            inputs.0 = PooledBuffer::new(alloc::vec![
                DataValue::Control(220.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::None,
                DataValue::Control(2048.0),
                DataValue::Control(0.0),
                DataValue::Control(1.0),
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::None,
                DataValue::Control(1.0),
            ]);
            let out = wt.process_buffer(inputs, frames, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected WavetableNode audio output");
            };
            let raw = buf.as_raw();
            for f in 0..17 {
                assert_eq!(
                    raw[f * 2],
                    0.0,
                    "WavetableNode pre-NoteOn frame {f} must be 0.0"
                );
            }
            let mid_energy: f32 = (17..143).map(|f| raw[f * 2].abs()).sum();
            assert!(
                mid_energy > 0.01,
                "WavetableNode must render audio in [17..143)"
            );
            out.return_to_pool(&mut pool);
        }

        // 5. SamplerNode
        #[cfg(feature = "super-nodes")]
        {
            use crate::modules::sampler::{
                node::SamplerNode,
                types::{SampleData, SampleZone},
            };
            let mut sampler = SamplerNode::new(4);
            sampler.zones.push(SampleZone {
                data: SampleData::Ram(alloc::sync::Arc::new(alloc::vec![0.8_f32; 1024])),
                channels: 1,
                sample_rate: 48000.0,
                root_note: 60,
                note_range: (0, 127),
                velocity_range: (0.0, 1.0),
                loop_mode: crate::graph::LoopMode::Off,
                loop_start: 0.0,
                loop_end: 1.0,
                offset: 0.0,
                end: 1.0,
                tune_cents: 0,
                attenuation_db: 0.0,
                ampeg_attack: None,
                ampeg_decay: None,
                ampeg_sustain: None,
                ampeg_release: None,
                base_bpm: None,
                pan: 0.0,
                layer: 0,
                loop_crossfade_samples: 0,
            });
            let mut inputs = sampler.create_input_batch(&mut pool);
            inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(make_midi(60))]);
            let out = sampler.process_buffer(inputs, frames, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected SamplerNode audio output");
            };
            let raw = buf.as_raw();
            for f in 0..17 {
                assert_eq!(
                    raw[f * 2],
                    0.0,
                    "SamplerNode pre-NoteOn frame {f} must be 0.0"
                );
            }
            let mid_energy: f32 = (17..143).map(|f| raw[f * 2].abs()).sum();
            assert!(
                mid_energy > 0.01,
                "SamplerNode must render audio in [17..143)"
            );
            out.return_to_pool(&mut pool);
        }

        // 6. DrumMachineNode
        #[cfg(feature = "fundsp-drums")]
        {
            use crate::modules::drum_machine::{DrumMachineNode, NOTE_KICK};
            let mut dm = DrumMachineNode::new();
            let mut inputs = dm.create_input_batch(&mut pool);
            inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(make_midi(NOTE_KICK))]);
            let out = dm.process_buffer(inputs, frames, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected DrumMachineNode audio output");
            };
            let raw = buf.as_raw();
            for f in 0..17 {
                assert_eq!(
                    raw[f * 2],
                    0.0,
                    "DrumMachineNode pre-NoteOn frame {f} must be 0.0"
                );
            }
            let mid_energy: f32 = (17..143).map(|f| raw[f * 2].abs()).sum();
            assert!(
                mid_energy > 0.01,
                "DrumMachineNode must render audio in [17..143)"
            );
            out.return_to_pool(&mut pool);
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_sub_block_slicer_rapid_128th_note_retrigger_in_single_block() {
        let events = [
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.9,
                },
            },
            TimedMidiEvent {
                timing: 64,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.9,
                },
            },
            TimedMidiEvent {
                timing: 128,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.9,
                },
            },
            TimedMidiEvent {
                timing: 192,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.9,
                },
            },
        ];
        let sorted = SortedMidiEvents::from_slice(&events, 256);
        let slices: Vec<SubBlockSlice<'_>> = sorted.slicer(256).collect();
        assert_eq!(slices.len(), 4);
        for (idx, slice) in slices.iter().enumerate() {
            assert_eq!(slice.start_frame, idx * 64);
            assert_eq!(slice.end_frame, (idx + 1) * 64);
            assert_eq!(slice.len(), 64);
            assert_eq!(slice.events_at_start.len(), 1);
        }
    }

    #[test]
    fn test_sub_block_slicer_mpe_pitch_bend_and_cc74_sample_offset() {
        use crate::{
            buffer_pool::PooledBuffer,
            graph::{
                AudioBufferPool, DataValue, GraphNode, NodeId, ProcessContext, Transport,
                context::{EMPTY_PARAM_SLICES, ProcessingPrecision, VisualizerConfig},
            },
            modules::poly_synth::PolySynthNode,
        };

        crate::buffer_pool::set_allow_pool_expansion(true);
        let frames = 256usize;
        let transport = Transport::default();
        let ctx = ProcessContext {
            sample_rate: 48000.0,
            transport: &transport,
            delta_time: frames as f32 / 48000.0,
            channels: 2,
            node_id: NodeId::default(),
            precision: ProcessingPrecision::F32,
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            visualizer_config: VisualizerConfig::default(),
            subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
            budget_start_time: None,
            budget_micros: u64::MAX,
            hardware_input: None,
            realtime_safety_checks: false,
            param_slices: &EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            active_take: None,
        };
        let mut pool = AudioBufferPool::new();
        let mut poly = PolySynthNode::new(4);
        poly.activate_impl(48000.0, frames);
        poly.set_parameter("cutoff", DataValue::Control(1000.0));

        // Render reference without mid-block PitchBend/CC74
        let mut inputs_ref = poly.create_input_batch(&mut pool);
        inputs_ref.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
            alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 1,
                    note: 60,
                    velocity: 0.9,
                },
            }]
        ))]);
        let out_ref = poly.process_buffer(inputs_ref, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(buf_ref)) = out_ref.get(0) else {
            panic!("Expected audio");
        };
        let ref_samples: Vec<f32> = buf_ref.as_raw().to_vec();
        out_ref.return_to_pool(&mut pool);

        // Render with PitchBend at t=64 and CC74 at t=128
        let mut poly_mod = PolySynthNode::new(4);
        poly_mod.activate_impl(48000.0, frames);
        poly_mod.set_parameter("cutoff", DataValue::Control(1000.0));
        let mut inputs_mod = poly_mod.create_input_batch(&mut pool);
        inputs_mod.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
            alloc::vec![
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 1,
                        note: 60,
                        velocity: 0.9,
                    },
                },
                TimedMidiEvent {
                    timing: 64,
                    event: MidiEvent::PitchBend {
                        channel: 1,
                        value: 0.5,
                    },
                },
                TimedMidiEvent {
                    timing: 128,
                    event: MidiEvent::ControlChange {
                        channel: 1,
                        controller: 74,
                        value: 1.0,
                    },
                },
            ]
        ))]);
        let out_mod = poly_mod.process_buffer(inputs_mod, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(buf_mod)) = out_mod.get(0) else {
            panic!("Expected audio");
        };
        let mod_samples = buf_mod.as_raw();

        // Samples [0..64) must match reference identically (before PitchBend@64)
        for f in 0..64 {
            assert!(
                (mod_samples[f * 2] - ref_samples[f * 2]).abs() < 1e-6,
                "Frame {f} before PitchBend@64 must be identical"
            );
        }
        // Samples after frame 64 must diverge due to PitchBend@64 and CC74@128
        let diff_after_64: f32 = (64..256)
            .map(|f| (mod_samples[f * 2] - ref_samples[f * 2]).abs())
            .sum();
        assert!(
            diff_after_64 > 0.1,
            "PitchBend@64 and CC74@128 must take effect mid-block"
        );
        out_mod.return_to_pool(&mut pool);
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_sorted_midi_events_caps_at_max_events_per_block() {
        let total = MAX_EVENTS_PER_BLOCK + 16;
        let events: Vec<TimedMidiEvent> = (0..total)
            .map(|i| TimedMidiEvent {
                timing: (total - i) as u32,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.75,
                },
            })
            .collect();
        let sorted = SortedMidiEvents::from_slice(&events, 256);
        assert_eq!(sorted.len(), MAX_EVENTS_PER_BLOCK);
        assert!(
            sorted
                .as_slice()
                .windows(2)
                .all(|w| w[0].timing <= w[1].timing)
        );

        let split = MAX_EVENTS_PER_BLOCK / 2;
        let merged = SortedMidiEvents::from_two_slices(&events[..split], &events[split..], 256);
        assert_eq!(merged.len(), MAX_EVENTS_PER_BLOCK);
        assert!(
            merged
                .as_slice()
                .windows(2)
                .all(|w| w[0].timing <= w[1].timing)
        );

        #[cfg(feature = "embedded-dsp")]
        assert!(
            core::mem::size_of::<SortedMidiEvents>() <= 2_176,
            "Embedded SortedMidiEvents must stay < 2.1 KiB on Core 1 stack, got {} B",
            core::mem::size_of::<SortedMidiEvents>()
        );
    }

    #[test]
    fn test_sorted_midi_events_overflow_preserves_note_releases() {
        const BLOCK_FRAMES: usize = 256;
        const OVERFLOW_EXTRA: usize = 8;
        const CC_FILTER_CUTOFF: u8 = 74;
        const NOTE_C4: u8 = 60;
        const NOTE_E4: u8 = 64;

        assert!(is_note_release_event(&MidiEvent::NoteOff {
            channel: 0,
            note: NOTE_C4,
            velocity: 0.0,
        }));
        assert!(is_note_release_event(&MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_E4,
            velocity: 0.0,
        }));
        assert!(is_note_release_event(&MidiEvent::ControlChange {
            channel: 0,
            controller: MIDI_CC_ALL_NOTES_OFF,
            value: 0.0,
        }));
        assert!(is_note_release_event(&MidiEvent::ControlChange {
            channel: 0,
            controller: MIDI_CC_ALL_SOUND_OFF,
            value: 0.0,
        }));
        assert!(!is_note_release_event(&MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_C4,
            velocity: 0.5,
        }));
        assert!(!is_note_release_event(&MidiEvent::ControlChange {
            channel: 0,
            controller: CC_FILTER_CUTOFF,
            value: 0.5,
        }));

        let total = MAX_EVENTS_PER_BLOCK + OVERFLOW_EXTRA;
        let flood_count = total - 4;
        let mut events: Vec<TimedMidiEvent> = Vec::with_capacity(total);
        events.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_C4,
                velocity: 0.9,
            },
        });
        events.push(TimedMidiEvent {
            timing: 1,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_E4,
                velocity: 0.85,
            },
        });
        for i in 2..flood_count {
            events.push(TimedMidiEvent {
                timing: (i % 120) as u32,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: CC_FILTER_CUTOFF,
                    value: 0.5,
                },
            });
        }
        let release_note_off = TimedMidiEvent {
            timing: 180,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: NOTE_C4,
                velocity: 0.0,
            },
        };
        let release_zero_vel = TimedMidiEvent {
            timing: 190,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_E4,
                velocity: 0.0,
            },
        };
        let release_all_notes = TimedMidiEvent {
            timing: 200,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: MIDI_CC_ALL_NOTES_OFF,
                value: 0.0,
            },
        };
        let release_all_sound = TimedMidiEvent {
            timing: 210,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: MIDI_CC_ALL_SOUND_OFF,
                value: 0.0,
            },
        };
        events.extend_from_slice(&[
            release_note_off,
            release_zero_vel,
            release_all_notes,
            release_all_sound,
        ]);

        let sorted = SortedMidiEvents::from_slice(&events, BLOCK_FRAMES);
        assert_eq!(sorted.len(), MAX_EVENTS_PER_BLOCK);
        assert!(
            sorted
                .as_slice()
                .windows(2)
                .all(|w| w[0].timing <= w[1].timing),
            "from_slice must return stably sorted timings"
        );
        for expected in [
            release_note_off,
            release_zero_vel,
            release_all_notes,
            release_all_sound,
        ] {
            assert!(
                sorted.as_slice().contains(&expected),
                "from_slice overflow dropped release event: {expected:?}"
            );
        }

        let split = MAX_EVENTS_PER_BLOCK / 2;
        let merged =
            SortedMidiEvents::from_two_slices(&events[..split], &events[split..], BLOCK_FRAMES);
        assert_eq!(merged.len(), MAX_EVENTS_PER_BLOCK);
        assert!(
            merged
                .as_slice()
                .windows(2)
                .all(|w| w[0].timing <= w[1].timing),
            "from_two_slices must return stably sorted timings"
        );
        for expected in [
            release_note_off,
            release_zero_vel,
            release_all_notes,
            release_all_sound,
        ] {
            assert!(
                merged.as_slice().contains(&expected),
                "from_two_slices overflow dropped release event: {expected:?}"
            );
        }
    }
}
