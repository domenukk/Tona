use alloc::{sync::Arc, vec, vec::Vec};

use audio_engine_macros::audio_node;

mod slot;
use slot::{DEFAULT_SAMPLE_RATE_F32, SlotBlockParams, UNITY, rate_smoother_alpha};
#[cfg(test)]
use slot::{MIN_REGION_FRAMES, SLOT_CHANNELS};
pub use slot::{
    REMIX_DECK_SLOTS, RemixSlotParam, RemixSlotState, SLOT_DECAY_HOLD, SLOT_PARAM_PREFIX,
    SLOT_PITCH_RANGE_SEMITONES, SlotChannelLayout, SlotRegion, SlotTriggerMode,
};

use crate::{
    dsp::ParameterSmoother,
    engine::dj_quantize::{DjQuantizer, QuantizeBoundary},
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

/// `sync_quantize` below this triggers immediately.
const QUANTIZE_IMMEDIATE_BELOW: f32 = 0.25;
/// `sync_quantize` below this (and above the immediate range) waits for the next beat.
const QUANTIZE_BEAT_BELOW: f32 = 0.75;

/// A DJ Remix Deck node hosting a grid of sample slots (4x4 matrix) with synced looping, one-shot, and choke groups.
///
/// Each slot has its own pitch, decay, start and length, set by name as
/// `slot{index}_{pitch|decay|start|length}` (see [`RemixSlotParam`]).
#[audio_node]
#[node(name = "DJ Remix Deck", doc = "docs/modules/dj_remix_deck.md", source)]
#[inputs(
    midi(Midi, required, doc = "MIDI Input"),
    speed(
        Control,
        Audio,
        min = 0.1,
        max = 4.0,
        default = 1.0,
        doc = "Global speed multiplier"
    ),
    sync_quantize(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Quantize triggers to next beat/bar"
    ),
    start(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Deck-wide start offset, added to each slot's start"
    ),
    length(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "Deck-wide length scale, multiplied with each slot's length"
    )
)]
#[outputs(out(Audio, required, doc = "Stereo Output"))]
#[derive(Debug, Clone)]
pub struct DjRemixDeckNode {
    #[parameter(label = "Global Speed", min = 0.1, max = 4.0, default = 1.0)]
    pub speed: f32,
    #[parameter(label = "Quantize Triggers", min = 0.0, max = 1.0, default = 0.0)]
    pub sync_quantize: f32,
    #[parameter(label = "Sample Start", min = 0.0, max = 1.0, default = 0.0)]
    pub start: f32,
    #[parameter(label = "Sample Length", min = 0.0, max = 1.0, default = 1.0)]
    pub length: f32,

    pub slots: Vec<RemixSlotState>,
    pub pending_midi: Vec<TimedMidiEvent>,
    pub quantizer: DjQuantizer,
    pub triggers_scratch: Vec<(usize, usize)>,
    /// Deferred MIDI trigger velocities indexed by slot (`0..16`) for quantized launches.
    pub pending_velocities: [f32; REMIX_DECK_SLOTS],
    /// Sample rate (`Hz`) the slot pitch smoothers are tuned for.
    pub smoothing_sample_rate: f32,
    /// Bitmask of currently active, unmuted, loaded sample slots (`0..16`).
    pub active_mask: u16,
}

impl Default for DjRemixDeckNode {
    fn default() -> Self {
        Self {
            speed: 1.0,
            sync_quantize: 0.0,
            start: 0.0,
            length: 1.0,
            slots: vec![RemixSlotState::default(); REMIX_DECK_SLOTS],
            pending_midi: Vec::with_capacity(64),
            quantizer: DjQuantizer::default(),
            triggers_scratch: Vec::with_capacity(REMIX_DECK_SLOTS),
            pending_velocities: [UNITY; REMIX_DECK_SLOTS],
            smoothing_sample_rate: DEFAULT_SAMPLE_RATE_F32,
            active_mask: 0,
        }
    }
}

impl DjRemixDeckNode {
    #[inline]
    fn refresh_active_mask(&mut self) -> u16 {
        let mut mask = 0_u16;
        for (idx, slot) in self.slots.iter().enumerate().take(REMIX_DECK_SLOTS) {
            if slot.is_audible() {
                mask |= 1_u16 << idx;
            }
        }
        self.active_mask = mask;
        mask
    }

    /// Triggers a slot directly at unity velocity (`1.0`).
    pub fn trigger_slot(&mut self, slot_idx: usize) {
        self.trigger_slot_internal(slot_idx, None);
    }

    /// Triggers a slot directly with MIDI `NoteOn` velocity sensitivity.
    pub fn trigger_slot_with_velocity(&mut self, slot_idx: usize, velocity: f32) {
        self.trigger_slot_internal(slot_idx, Some(velocity));
    }

    fn trigger_slot_internal(&mut self, slot_idx: usize, velocity: Option<f32>) {
        crate::logging::debug!("trigger_slot called for slot {slot_idx}");
        if slot_idx < self.slots.len() {
            let group_id = self.slots[slot_idx].group_id;
            if group_id > 0 {
                for (i, slot) in self.slots.iter_mut().enumerate() {
                    if i != slot_idx && slot.group_id == group_id {
                        slot.stop();
                        if i < REMIX_DECK_SLOTS {
                            self.active_mask &= !(1_u16 << i);
                        }
                    }
                }
            }

            if let Some(vel) = velocity {
                self.slots[slot_idx].trigger_with_velocity(vel);
            } else {
                self.slots[slot_idx].trigger();
            }
            if slot_idx < REMIX_DECK_SLOTS && self.slots[slot_idx].is_audible() {
                self.active_mask |= 1_u16 << slot_idx;
            }
        }
    }

    pub fn stop_slot(&mut self, slot_idx: usize) {
        if slot_idx < self.slots.len() {
            self.slots[slot_idx].active = false;
            if slot_idx < REMIX_DECK_SLOTS {
                self.active_mask &= !(1_u16 << slot_idx);
            }
        }
    }

    pub fn reset_impl(&mut self) {
        for slot in &mut self.slots {
            slot.stop();
            slot.velocity_gain = UNITY;
            slot.envelope = UNITY;
        }
        self.pending_velocities = [UNITY; REMIX_DECK_SLOTS];
        self.active_mask = 0;
        self.pending_midi.clear();
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        let active_slots = self
            .slots
            .iter()
            .take(REMIX_DECK_SLOTS)
            .filter(|s| s.is_audible())
            .count() as u32;
        active_slots.max(u32::from(
            !self.pending_midi.is_empty() || !self.quantizer.deferred_launches.is_empty(),
        ))
    }

    #[must_use]
    const fn pad_for_note(note: u8) -> Option<usize> {
        match note {
            36 => Some(0),
            38 => Some(1),
            42 => Some(2),
            46 => Some(3),
            39 => Some(4),
            49 => Some(5),
            51 => Some(6),
            56 => Some(7),
            41 => Some(8),
            43 => Some(9),
            45 => Some(10),
            47 => Some(11),
            48 => Some(12),
            50 => Some(13),
            53 => Some(14),
            55 => Some(15),
            _ => None,
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        match (RemixSlotParam::parse(name), value.as_control()) {
            (Some((slot, param)), Some(v)) => self.slots[slot].set_param(param, v),
            (Some(_), None) => {
                crate::logging::warn!("[DjRemixDeckNode] '{name}' needs a control value");
            }
            (None, _) => {
                crate::logging::warn!("[DjRemixDeckNode] Unknown parameter '{name}'");
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        let (slot, param) = RemixSlotParam::parse(name)?;
        Some(DataValue::Control(self.slots[slot].param(param)))
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        crate::logging::debug!("handle_message_impl received: {message:?}");
        match message {
            crate::graph::GraphMessage::LoadSample {
                note,
                data,
                sample_rate,
                channels,
                ..
            } => {
                if let Some(slot_idx) = Self::pad_for_note(note) {
                    self.load_slot_sample(slot_idx, note, data, sample_rate, channels);
                }
            }
            crate::graph::GraphMessage::MidiEvent(events) => {
                use crate::buffer_pool::Poolable;
                self.pending_midi.extend_from_slice(&events);
                crate::events::TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                if velocity > 0.0 {
                    if let Some(slot_idx) = Self::pad_for_note(note) {
                        self.trigger_slot_with_velocity(slot_idx, velocity);
                    }
                } else if let Some(slot_idx) = Self::pad_for_note(note) {
                    self.stop_slot(slot_idx);
                }
            }
            crate::graph::GraphMessage::HardStop => {
                for slot in &mut self.slots {
                    slot.active = false;
                }
                self.pending_velocities = [UNITY; REMIX_DECK_SLOTS];
                self.active_mask = 0;
                self.pending_midi.clear();
            }
            crate::graph::GraphMessage::KillLowestPriorityVoice => {
                if let Some((idx, slot)) = self.slots.iter_mut().enumerate().find(|(_, s)| s.active)
                {
                    slot.active = false;
                    if idx < REMIX_DECK_SLOTS {
                        self.active_mask &= !(1_u16 << idx);
                    }
                }
            }
            message => {
                crate::logging::error!("[DjRemixDeckNode] Unexpected message: {message:?}");
            }
        }
    }

    /// Retunes the slot pitch smoothers in pure `f32` when the engine sample rate changes.
    fn sync_smoothing_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate.to_bits() == self.smoothing_sample_rate.to_bits() {
            return;
        }
        let alpha = rate_smoother_alpha(sample_rate);
        for slot in &mut self.slots {
            let prev_target = slot.rate.target;
            slot.rate = ParameterSmoother::new(slot.rate.current, alpha);
            slot.rate.set_target(prev_target);
        }
        self.smoothing_sample_rate = sample_rate;
    }

    #[inline(never)]
    fn collect_deferred_launches(
        &mut self,
        context: &ProcessContext<'_>,
        frames: usize,
        triggers: &mut Vec<(usize, usize)>,
    ) {
        self.quantizer.process_block_into(context, frames, triggers);
    }

    #[inline(never)]
    fn schedule_quantized_launch(
        &mut self,
        slot_idx: usize,
        boundary: QuantizeBoundary,
        context: &ProcessContext<'_>,
        frame_offset: usize,
    ) {
        self.quantizer.schedule_launch(
            slot_idx,
            boundary,
            context.transport.position_samples.max(0) as u64 + frame_offset as u64,
        );
    }

    fn load_slot_sample(
        &mut self,
        slot_idx: usize,
        note: u8,
        data: Arc<Vec<f32>>,
        sample_rate: Option<f32>,
        channels: Option<usize>,
    ) {
        self.active_mask &= !(1_u16 << slot_idx);
        if data.is_empty() {
            crate::logging::debug!(
                "[DjRemixDeckNode] Clearing slot {slot_idx} (note {note}): empty sample sentinel"
            );
            self.slots[slot_idx].clear_sample_with(data);
            return;
        }
        let layout = match channels {
            Some(ch) => {
                if let Some(valid) = SlotChannelLayout::from_count(ch) {
                    valid
                } else {
                    crate::logging::error!(
                        "[DjRemixDeckNode] Rejecting LoadSample for note {note} (slot {slot_idx}): invalid channels={ch}"
                    );
                    self.slots[slot_idx].clear_sample();
                    return;
                }
            }
            None => SlotChannelLayout::Stereo,
        };
        if layout.total_frames(data.len()) == 0 {
            crate::logging::warn!(
                "[DjRemixDeckNode] Rejecting LoadSample for note {note} (slot {slot_idx}): {} samples < {} channels",
                data.len(),
                layout.count()
            );
            self.slots[slot_idx].clear_sample();
            return;
        }
        let valid_sr = match sample_rate {
            Some(sr) if sr.is_finite() && sr > 0.0 => Some(sr),
            Some(bad_sr) => {
                crate::logging::warn!(
                    "[DjRemixDeckNode] Invalid sample_rate {bad_sr} for note {note} (slot {slot_idx}); matching engine rate"
                );
                None
            }
            None => None,
        };
        crate::logging::debug!(
            "Loading {} samples ({} ch, sr={:?}) into slot {}",
            data.len(),
            layout.count(),
            valid_sr,
            slot_idx
        );
        let slot = &mut self.slots[slot_idx];
        slot.audio_data = data;
        slot.channels = layout;
        slot.sample_rate = valid_sr;
        slot.stop();
    }

    #[inline]
    fn prepare_slot_block_state(
        &mut self,
        slot_idx: usize,
        deck_start: f32,
        deck_length: f32,
        sample_rate: f32,
        block_params: &mut [SlotBlockParams; REMIX_DECK_SLOTS],
    ) {
        if slot_idx < REMIX_DECK_SLOTS {
            let slot = &mut self.slots[slot_idx];
            let region = slot.region(deck_start, deck_length);
            let decay_coeff = slot.decay_coefficient_cached(sample_rate);
            let sr_ratio = slot.sample_rate_ratio(sample_rate);
            slot.rate.set_target(slot.playback_ratio());
            block_params[slot_idx] = SlotBlockParams {
                region,
                decay_coeff,
                sr_ratio,
            };
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: DjRemixDeckNodeInputs,
        outputs: &mut DjRemixDeckNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let fallback_sr =
            if self.smoothing_sample_rate.is_finite() && self.smoothing_sample_rate > 0.0 {
                self.smoothing_sample_rate
            } else {
                DEFAULT_SAMPLE_RATE_F32
            };
        let sr_f32 = crate::fast_math::sample_rate_f32_or(context.sample_rate, fallback_sr);
        self.sync_smoothing_sample_rate(sr_f32);

        let mut pending = core::mem::take(&mut self.pending_midi);
        if let Some(m) = inputs.midi {
            pending.extend_from_slice(m.as_vec());
            pool.return_midi_buffer(m);
        }

        let mut triggers = core::mem::take(&mut self.triggers_scratch);
        triggers.clear();
        if !self.quantizer.deferred_launches.is_empty() {
            self.collect_deferred_launches(context, frames, &mut triggers);
        }

        let initial_mask = self.refresh_active_mask();
        let frames_u32 = frames as u32;
        let has_block_midi = pending.iter().any(|e| e.timing < frames_u32);
        if initial_mask == 0 && triggers.is_empty() && !has_block_midi {
            for e in &mut pending {
                e.timing -= frames_u32;
            }
            self.pending_midi = pending;
            self.triggers_scratch = triggers;
            let silent_buf = pool.get_audio_buffer_zeroed(frames, context.channels);
            outputs.set_out(silent_buf, pool);
            return;
        }

        let deck_start = inputs.start.at(0);
        let deck_length = inputs.length.at(0);
        let mut block_params = [SlotBlockParams::DEFAULT; REMIX_DECK_SLOTS];
        let mut prepared_mask = initial_mask;
        let mut init_iter = initial_mask;
        while init_iter != 0 {
            let idx = init_iter.trailing_zeros() as usize;
            init_iter &= init_iter - 1;
            self.prepare_slot_block_state(idx, deck_start, deck_length, sr_f32, &mut block_params);
        }

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, context.channels);
        let out_raw = out_buf.as_raw_mut();
        let has_triggers = !triggers.is_empty();

        for i in 0..frames {
            if has_triggers {
                for &(slot_idx, sample_idx) in &triggers {
                    if sample_idx == i {
                        let vel = if slot_idx < REMIX_DECK_SLOTS {
                            self.pending_velocities[slot_idx]
                        } else {
                            UNITY
                        };
                        self.trigger_slot_with_velocity(slot_idx, vel);
                        if slot_idx < REMIX_DECK_SLOTS && (prepared_mask & (1_u16 << slot_idx)) == 0
                        {
                            self.prepare_slot_block_state(
                                slot_idx,
                                deck_start,
                                deck_length,
                                sr_f32,
                                &mut block_params,
                            );
                            prepared_mask |= 1_u16 << slot_idx;
                        }
                    }
                }
            }

            if has_block_midi {
                for event in &pending {
                    if event.timing as usize == i {
                        match event.event {
                            MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
                                if let Some(slot_idx) = Self::pad_for_note(note) {
                                    let sq = inputs.sync_quantize.at(i);
                                    let boundary = if sq < QUANTIZE_IMMEDIATE_BELOW {
                                        QuantizeBoundary::None
                                    } else if sq < QUANTIZE_BEAT_BELOW {
                                        QuantizeBoundary::Beat(1)
                                    } else {
                                        QuantizeBoundary::Bar(1)
                                    };

                                    if boundary == QuantizeBoundary::None
                                        || !context.transport.playing
                                    {
                                        self.trigger_slot_with_velocity(slot_idx, velocity);
                                        if (prepared_mask & (1_u16 << slot_idx)) == 0 {
                                            self.prepare_slot_block_state(
                                                slot_idx,
                                                deck_start,
                                                deck_length,
                                                sr_f32,
                                                &mut block_params,
                                            );
                                            prepared_mask |= 1_u16 << slot_idx;
                                        }
                                    } else {
                                        if slot_idx < REMIX_DECK_SLOTS {
                                            self.pending_velocities[slot_idx] = velocity;
                                        }
                                        self.schedule_quantized_launch(
                                            slot_idx, boundary, context, i,
                                        );
                                    }
                                }
                            }
                            MidiEvent::NoteOff { note, .. } => {
                                if let Some(slot_idx) = Self::pad_for_note(note)
                                    && matches!(self.slots[slot_idx].mode, SlotTriggerMode::Gate)
                                {
                                    self.stop_slot(slot_idx);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            let mut iter_mask = self.active_mask;
            if iter_mask == 0 {
                continue;
            }
            let speed = inputs.speed.at(i);
            let out_idx_l = i * context.channels;
            let out_idx_r = out_idx_l + usize::from(context.channels > 1);

            while iter_mask != 0 {
                let idx = iter_mask.trailing_zeros() as usize;
                iter_mask &= iter_mask - 1;
                let slot = &mut self.slots[idx];
                if !slot.is_audible() {
                    self.active_mask &= !(1_u16 << idx);
                    continue;
                }
                let params = block_params[idx];
                if let Some((left, right)) = slot.render_frame(params.region) {
                    out_raw[out_idx_l] += left;
                    if context.channels > 1 {
                        out_raw[out_idx_r] += right;
                    }
                }
                slot.advance(speed * params.sr_ratio, params.decay_coeff, params.region);
                if !slot.active {
                    self.active_mask &= !(1_u16 << idx);
                }
            }
        }

        pending.retain_mut(|e| {
            if e.timing >= frames_u32 {
                e.timing -= frames_u32;
                true
            } else {
                false
            }
        });
        self.pending_midi = pending;
        triggers.clear();
        self.triggers_scratch = triggers;

        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests;
