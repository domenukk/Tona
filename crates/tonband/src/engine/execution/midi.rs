use crate::{
    DataValue,
    data_model::arranger::{ParameterId, StandardParameter},
    engine::{state::AudioThreadState, types::NodeAllocation},
    events::{CC, MidiBinding, MidiEvent, TimedMidiEvent},
    graph::NodeId,
    hw::midi::HardwareMidiIngress,
};

const DEFAULT_RECORDING_BPM: f32 = 120.0;
const MCU_FADER_CHANNEL_COUNT: u8 = 8;
/// Non-zero microsecond epoch offset so tick 0 at sample 0 is never confused with `MidiClockSync`'s
/// uninitialized `last_tick_us == 0` sentinel.
const MIDI_CLOCK_EPOCH_OFFSET_US: u64 = 1_000_000;
const MICROSECONDS_PER_SECOND_U128: u128 = 1_000_000;
const MIDI_CC_MAX_F32: f32 = 127.0;

#[inline]
fn sample_pos_to_clock_us(sample_pos: u64, sample_rate: f64) -> u64 {
    let sr_f32 = crate::fast_math::sample_rate_f32(sample_rate);
    let sr_hz = u128::from((crate::fast_math::round_f32(sr_f32).max(1.0) as u32).max(1));
    let delta_us = u128::from(sample_pos)
        .saturating_mul(MICROSECONDS_PER_SECOND_U128)
        .saturating_add(sr_hz / 2)
        / sr_hz;
    let max_delta = u128::from(u64::MAX - MIDI_CLOCK_EPOCH_OFFSET_US);
    MIDI_CLOCK_EPOCH_OFFSET_US.saturating_add(delta_us.min(max_delta) as u64)
}

#[inline]
fn control_change_value_to_u8(value: f32) -> u8 {
    if value <= 1.0 {
        crate::fast_math::round_f32(value.clamp(0.0, 1.0) * MIDI_CC_MAX_F32) as u8
    } else {
        crate::fast_math::round_f32(value.clamp(0.0, MIDI_CC_MAX_F32)) as u8
    }
}

impl AudioThreadState {
    /// Enables or disables external MIDI Clock (`0xF8`) + Start/Continue/Stop slave synchronization.
    ///
    /// Resets `midi_clock_sync` EMA history when switching state so stale tick deltas never skew BPM.
    pub const fn set_midi_clock_slave_enabled(&mut self, enabled: bool) {
        if self.midi_clock_slave_enabled != enabled {
            self.midi_clock_slave_enabled = enabled;
            self.midi_clock_sync.reset_sync();
        }
    }

    /// Notifies the unified soft-takeover [`crate::midi_learn::MidiLearnState`] that software
    /// updated `(node_id, param_name)` to `value`, unlatching `PickupCross` / `ValueScaling` bindings.
    pub fn notify_midi_learn_software_param_changed(
        &mut self,
        node_id: NodeId,
        param_name: &str,
        value: f32,
    ) {
        self.midi_learn_state
            .notify_software_param_changed(&node_id, param_name, value);
    }

    /// Feeds an external MIDI Clock (`0xF8`) tick occurring at exact audio `sample_pos` into
    /// [`crate::events::MidiClockSync`] and, when `midi_clock_slave_enabled` is active, smoothly
    /// updates `self.transport.bpm` from the tracked EMA BPM.
    pub fn on_external_midi_clock_sample(&mut self, sample_pos: u64) -> Option<f32> {
        let now_us = sample_pos_to_clock_us(sample_pos, self.sample_rate);
        let tracked_bpm = self.midi_clock_sync.process_tick(now_us);
        if let Some(bpm) = tracked_bpm
            && self.midi_clock_slave_enabled
        {
            self.transport.bpm = bpm;
        }
        tracked_bpm
    }

    /// Drains all timestamped hardware MIDI packets from `ingress` into pre-allocated real-time
    /// scratch storage (`single_midi_scratch`) targeting `target_node` with zero audio-thread
    /// allocations (preserving Clock `0xF8`, Start/Continue/Stop, MTC, SPP, `ProgramChange`,
    /// `ChannelPressure`, and `PolyPressure`).
    pub fn ingest_hardware_midi_block(
        &mut self,
        ingress: &mut HardwareMidiIngress,
        block_start_us: u64,
        block_frames: usize,
        target_node: NodeId,
    ) -> usize {
        let sample_rate = self.sample_rate;
        let mut ingested = 0usize;
        let drained = ingress.drain_parsed_events_with(
            block_start_us,
            sample_rate,
            block_frames,
            |timed_ev, _ts_us| {
                self.inject_midi_event_in_place(target_node, timed_ev);
                ingested += 1;
            },
            |sysex| {
                crate::logging::debug!(
                    "ingest_hardware_midi_block: received SysEx frame ({} bytes) at frame {}",
                    sysex.payload.len(),
                    sysex.timing
                );
            },
        );
        if drained > ingested {
            crate::logging::trace!(
                "ingest_hardware_midi_block: decoded {drained} hardware MIDI messages ({ingested} routed)"
            );
        }
        ingested
    }

    /// Queues a single sample-accurate MIDI event into pre-allocated scratch storage
    /// (`single_midi_scratch`) with zero heap allocations and zero audio-thread deallocations.
    pub fn inject_midi_event_in_place(&mut self, node_id: NodeId, event: TimedMidiEvent) {
        if self.single_midi_scratch.len() < self.single_midi_scratch.capacity()
            || !self.realtime_safety_checks
        {
            self.single_midi_scratch.push((node_id, event));
        } else if crate::dsp::sub_block_slicer::is_note_release_event(&event.event)
            && let Some(evict_idx) = self.single_midi_scratch.iter().rposition(|(_, slot)| {
                !crate::dsp::sub_block_slicer::is_note_release_event(&slot.event)
            })
        {
            let last_idx = self.single_midi_scratch.len() - 1;
            self.single_midi_scratch
                .copy_within((evict_idx + 1).., evict_idx);
            self.single_midi_scratch[last_idx] = (node_id, event);
        } else {
            crate::logging::warn!(
                "single_midi_scratch full ({}), dropping in-place MIDI event for {:?}",
                self.single_midi_scratch.capacity(),
                node_id
            );
        }
    }

    /// Processes a live MIDI event through:
    /// 1. External MIDI Clock (`0xF8`) + `Start`/`Continue`/`Stop` slave synchronization
    /// 2. Unified soft-takeover [`crate::midi_learn::MidiLearnState`] (`Immediate`, `PickupCross`, `ValueScaling`)
    /// 3. Legacy `midi_mappings` parameter bindings and MCU pitch-bend fader telemetry
    pub fn process_midi_learn_and_clock(&mut self, event: TimedMidiEvent, block_start_sample: u64) {
        match event.event {
            MidiEvent::Clock => {
                let sample_pos = block_start_sample.saturating_add(u64::from(event.timing));
                if let Some(tracked_bpm) = self.on_external_midi_clock_sample(sample_pos) {
                    crate::logging::trace!(
                        "process_midi_learn_and_clock: MIDI clock EMA tracked {tracked_bpm:.2} BPM"
                    );
                }
            }
            MidiEvent::Start => {
                if self.midi_clock_slave_enabled {
                    self.transport.playing = true;
                    self.transport.position = 0.0;
                    self.transport.position_samples = 0;
                    self.transport_beat_q64 = 0;
                    self.last_synced_transport_pos_bits = 0.0_f64.to_bits();
                }
            }
            MidiEvent::Continue => {
                if self.midi_clock_slave_enabled {
                    self.transport.playing = true;
                }
            }
            MidiEvent::Stop => {
                if self.midi_clock_slave_enabled {
                    self.transport.playing = false;
                }
            }
            MidiEvent::ControlChange {
                channel,
                controller,
                value,
            } => {
                let cc_byte = control_change_value_to_u8(value);
                let node_id_to_dense = &self.node_id_to_dense;
                let nodes = &mut self.nodes;
                self.midi_learn_state.process_cc_and_apply(
                    channel,
                    controller,
                    cc_byte,
                    |target_node, param_name, effective_val| {
                        if let Some(&dense_id) = node_id_to_dense.get(&target_node)
                            && let Some(node) =
                                nodes.get_mut(dense_id).and_then(|slot| slot.as_mut())
                        {
                            node.set_parameter(param_name, DataValue::Control(effective_val));
                        }
                    },
                );
            }
            _ => {}
        }

        self.apply_single_event_mappings(event);
    }

    pub(crate) fn process_recorded_midi(&mut self) {
        if self.transport.recording
            && let Some(status_queue) = &self.status_queue
        {
            self.recorded_scratch.clear();
            let bpm = if self.transport.bpm <= 0.0 {
                DEFAULT_RECORDING_BPM
            } else {
                self.transport.bpm
            };
            let sr_f32 = crate::fast_math::sample_rate_f32(self.sample_rate);
            let pos_q64 = crate::fast_math::f64_to_i128_q64_soft_free(self.transport.position);
            let speed = self.transport.playback_speed;

            for (id, events) in &self.command_scratch {
                for event in events {
                    let offset_q64 = crate::fast_math::beats_delta_q64(
                        u64::from(event.timing),
                        bpm,
                        speed,
                        sr_f32,
                    );
                    let abs_beat = crate::fast_math::i128_q64_to_f64_soft_free(
                        pos_q64.saturating_add(offset_q64),
                    );
                    self.recorded_scratch.push((*id, abs_beat, *event));
                }
            }
            for &(id, event) in &self.single_midi_scratch {
                let offset_q64 =
                    crate::fast_math::beats_delta_q64(u64::from(event.timing), bpm, speed, sr_f32);
                let abs_beat =
                    crate::fast_math::i128_q64_to_f64_soft_free(pos_q64.saturating_add(offset_q64));
                self.recorded_scratch.push((id, abs_beat, event));
            }
            if !self.recorded_scratch.is_empty() {
                for (id, abs_beat, event) in self.recorded_scratch.drain(..) {
                    status_queue.push(crate::status::StatusUpdate::RecordedMidiEvent(
                        id, abs_beat, event,
                    ));
                }
            }
        }
    }

    pub(crate) fn process_midi_mappings(&mut self) {
        let block_start_sample = self.active_midi_clock_block_start_sample();
        let mut command_scratch = core::mem::take(&mut self.command_scratch);
        for (node_id, events) in &mut command_scratch {
            for &event in events.iter() {
                self.process_midi_learn_and_clock(event, block_start_sample);
            }
            let mut injected = false;
            let Some(dense_id) = self.node_id_to_dense.get(node_id).copied() else {
                events.clear();
                continue;
            };
            if let Some(alloc) = self
                .node_allocations
                .get(dense_id)
                .and_then(|o: &Option<NodeAllocation>| o.as_ref())
            {
                for input_ref in &alloc.inputs {
                    if let crate::engine::types::BufferRef::Midi(idx) = *input_ref
                        && idx < self.midi_buffers.len()
                    {
                        if self.midi_buffers[idx].is_none() {
                            let buf = self.pool.get_midi_buffer();
                            self.midi_buffers[idx] = Some(DataValue::Midi(buf));
                        }
                        if let Some(DataValue::Midi(b)) = &mut self.midi_buffers[idx]
                            && !events.is_empty()
                        {
                            b.as_vec_mut().append(events);
                            Self::insertion_sort_midi_unclamped(b.as_vec_mut());
                            injected = true;
                        }
                        break;
                    }
                }
                if !injected
                    && let Some(&dense_id) = self.node_id_to_dense.get(node_id)
                    && let Some(Some(node)) = self.nodes.get_mut(dense_id)
                    && !events.is_empty()
                {
                    let owned_events = core::mem::take(events);
                    node.handle_message(crate::graph::GraphMessage::MidiEvent(owned_events));
                }
            }
        }
        while let Some((_, events)) = command_scratch.pop() {
            self.retire_deferred_drop(events);
        }
        self.command_scratch = command_scratch;

        let mut single_scratch = core::mem::take(&mut self.single_midi_scratch);
        for &(node_id, event) in &single_scratch {
            self.process_midi_learn_and_clock(event, block_start_sample);
            self.route_single_midi_event_in_place(node_id, event);
        }
        single_scratch.clear();
        self.single_midi_scratch = single_scratch;
        self.advance_midi_clock_sample_cursor();
    }

    #[inline]
    const fn active_midi_clock_block_start_sample(&self) -> u64 {
        if self.last_process_frames > 0 {
            self.midi_clock_sample_cursor
        } else if self.transport.position_samples > 0 {
            self.transport.position_samples as u64
        } else {
            0
        }
    }

    #[inline]
    const fn advance_midi_clock_sample_cursor(&mut self) {
        if self.last_process_frames > 0 {
            self.midi_clock_sample_cursor = self
                .midi_clock_sample_cursor
                .saturating_add(self.last_process_frames as u64);
        }
    }

    fn apply_single_event_mappings(&mut self, event: TimedMidiEvent) {
        let mut matched_mappings = None;
        let mut value_to_map = 0.0;

        if let MidiEvent::ControlChange {
            channel,
            controller,
            value,
        } = event.event
        {
            matched_mappings = self.midi_mappings.get(&MidiBinding::CC(CC {
                channel,
                controller,
            }));
            value_to_map = value;
        } else if let MidiEvent::NoteOn {
            channel,
            note,
            velocity,
        } = event.event
        {
            matched_mappings = self.midi_mappings.get(&MidiBinding::Note { channel, note });
            value_to_map = velocity;
        } else if let MidiEvent::NoteOff { channel, note, .. } = event.event {
            matched_mappings = self.midi_mappings.get(&MidiBinding::Note { channel, note });
            value_to_map = 0.0;
        }

        if let Some(mappings) = matched_mappings {
            for mapping in mappings {
                if let Some(&dense_id) = self.node_id_to_dense.get(&mapping.target_node)
                    && let Some(node) = self.nodes.get_mut(dense_id).and_then(|o| o.as_mut())
                {
                    let val =
                        mapping.min_val + (value_to_map * (mapping.max_val - mapping.min_val));
                    let param_name = match &mapping.target_param {
                        ParameterId::Standard(p) => match p {
                            StandardParameter::Gain => "gain",
                            StandardParameter::Pan => "pan",
                            StandardParameter::Pitch => "pitch",
                            StandardParameter::Cutoff => "cutoff",
                            StandardParameter::Resonance => "resonance",
                            StandardParameter::Bpm => "custom",
                        },
                        ParameterId::Custom(name) => name.as_ref(),
                    };
                    node.set_parameter(param_name, DataValue::Control(val));
                }
            }
        }

        if let MidiEvent::PitchBend { channel, value } = event.event
            && channel < MCU_FADER_CHANNEL_COUNT
        {
            let normalized = f32::midpoint(value, 1.0);
            if let Some(status_queue) = &self.status_queue {
                status_queue.push(crate::status::StatusUpdate::McuFaderMoved {
                    channel,
                    value: normalized,
                });
            }
        }
    }

    fn route_single_midi_event_in_place(&mut self, node_id: NodeId, event: TimedMidiEvent) {
        let Some(dense_id) = self.node_id_to_dense.get(&node_id).copied() else {
            return;
        };
        let mut midi_buf_idx = None;
        if let Some(alloc) = self
            .node_allocations
            .get(dense_id)
            .and_then(|o: &Option<NodeAllocation>| o.as_ref())
        {
            for input_ref in &alloc.inputs {
                if let crate::engine::types::BufferRef::Midi(idx) = *input_ref
                    && idx < self.midi_buffers.len()
                {
                    midi_buf_idx = Some(idx);
                    break;
                }
            }
        }
        if let Some(idx) = midi_buf_idx {
            if self.midi_buffers[idx].is_none() {
                let buf = self.pool.get_midi_buffer();
                self.midi_buffers[idx] = Some(DataValue::Midi(buf));
            }
            if let Some(DataValue::Midi(b)) = &mut self.midi_buffers[idx] {
                let vec = b.as_vec_mut();
                if vec.len() < vec.capacity() || !self.realtime_safety_checks {
                    let pos = vec.partition_point(|existing| existing.timing <= event.timing);
                    vec.insert(pos, event);
                } else if crate::dsp::sub_block_slicer::is_note_release_event(&event.event)
                    && let Some(evict_idx) = vec.iter().rposition(|slot| {
                        !crate::dsp::sub_block_slicer::is_note_release_event(&slot.event)
                    })
                {
                    let len = vec.len();
                    vec.copy_within((evict_idx + 1).., evict_idx);
                    vec.truncate(len - 1);
                    let pos = vec.partition_point(|existing| existing.timing <= event.timing);
                    vec.insert(pos, event);
                }
                return;
            }
        }
        if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
            node.handle_midi_event(event);
        }
    }
}
