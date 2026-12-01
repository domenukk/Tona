//! Control, slice-targeting, reverse-mapping, and disk-stream stop helpers for [`SamplerNode`].

use alloc::vec::Vec;

use super::{
    EMBEDDED_PREALLOC_ZONES, LoopMode, MipMapPolicy, NUM_MIDI_NOTES, SampleData, SampleZone,
    SamplerNode,
};
use crate::{
    fast_math::FastMathExt,
    modules::sampler::{
        StreamCommand,
        constants::GM_DRUM_NOTES,
        types::{SyncConsumer, SyncProducer},
    },
};

const SEQUENTIAL_BASE_NOTE: u8 = 36;

impl SamplerNode {
    /// Discards all unread samples buffered in a single `rtrb` voice queue without heap allocation.
    pub(crate) fn discard_voice_rx(rx: &mut rtrb::Consumer<i16>) -> usize {
        let mut drained = 0usize;
        while !rx.is_empty() {
            match rx.pop() {
                Ok(_sample) => drained += 1,
                Err(rtrb::PopError::Empty) => break,
            }
        }
        drained
    }

    /// Emits `StreamCommand::StopVoice` and drains any leftover buffered PCM samples for a
    /// stopped or stolen disk-stream slot without touching the heap.
    pub(crate) fn stop_stream_voice_slot(
        command_tx: &mut Option<SyncProducer<StreamCommand>>,
        voice_rxs: &mut [Option<SyncConsumer<i16>>],
        stream_idx: usize,
    ) {
        if let Some(tx) = command_tx.as_mut()
            && let Err(err) = tx.0.push(StreamCommand::StopVoice {
                voice_idx: stream_idx,
            })
        {
            crate::logging::warn!(
                "SamplerNode: command_tx full, dropping StopVoice({stream_idx}): {err:?}"
            );
        }
        if let Some(Some(rx)) = voice_rxs.get_mut(stream_idx) {
            let drained = Self::discard_voice_rx(&mut rx.0);
            if drained > 0 {
                crate::logging::debug!(
                    "SamplerNode: drained {drained} stale samples from stream slot {stream_idx}"
                );
            }
        }
    }

    /// Stops and clears the disk-streaming slot owned by `voice`, if any.
    pub(crate) fn release_voice_stream(
        command_tx: &mut Option<SyncProducer<StreamCommand>>,
        voice_rxs: &mut [Option<SyncConsumer<i16>>],
        voice: &mut super::SamplerVoice,
    ) {
        if let Some(stream_idx) = voice.stream_idx.take() {
            Self::stop_stream_voice_slot(command_tx, voice_rxs, stream_idx);
        }
        voice.cache_write_pos = 0;
        voice.cache_origin_pos = 0;
    }

    /// Re-seeks an active disk-streamed voice after loop wraparound falls behind `earliest_valid`.
    pub(crate) fn reseek_disk_voice_stream(
        command_tx: &mut Option<SyncProducer<StreamCommand>>,
        voice_rxs: &mut [Option<SyncConsumer<i16>>],
        stream_idx: usize,
        sample_index: usize,
        start_frame: u32,
        channels: u64,
        voice: &mut super::SamplerVoice,
    ) {
        if let Some(Some(rx)) = voice_rxs.get_mut(stream_idx) {
            let drained = Self::discard_voice_rx(&mut rx.0);
            if drained > 0 {
                crate::logging::debug!(
                    "SamplerNode: drained {drained} stale samples on reseek of slot {stream_idx}"
                );
            }
        }
        let origin_sample = u64::from(start_frame).saturating_mul(channels.max(1));
        voice.cache_origin_pos = origin_sample;
        voice.cache_write_pos = origin_sample;
        if let Some(tx) = command_tx.as_mut()
            && let Err(err) = tx.0.push(StreamCommand::PlayVoice {
                voice_idx: stream_idx,
                sample_index,
                start_frame,
            })
        {
            crate::logging::warn!(
                "SamplerNode: command_tx full, dropping PlayVoice reseek({stream_idx}): {err:?}"
            );
        }
    }

    /// Explicitly assigns (or clears with `None`) the target zone `root_note` used by `SlicePlayer`
    /// slicing (`SetSlices` / slice-pad triggering).
    pub const fn set_slice_root_note(&mut self, root_note: Option<u8>) {
        self.state.slice_root_note = root_note;
    }

    /// Returns the index and reference to the active zone targeted by `SlicePlayer` slices:
    /// honors `state.slice_root_note` first when set, otherwise falls back to the first zone
    /// containing audio frames.
    #[must_use]
    pub(crate) fn find_slice_target_zone(&self) -> Option<(usize, &SampleZone)> {
        if let Some(target_root) = self.state.slice_root_note {
            self.zones
                .iter()
                .enumerate()
                .find(|(_, z)| z.root_note == target_root && Self::zone_has_audio_frames(z))
        } else {
            self.zones
                .iter()
                .enumerate()
                .find(|(_, z)| Self::zone_has_audio_frames(z))
        }
    }

    /// Toggles `LoopMode::Reverse` on every zone whose `root_note` matches `note`.
    /// Returns `true` if at least one matching zone was toggled.
    pub fn toggle_reverse_for_note(&mut self, root_note: u8) -> bool {
        let mut toggled = false;
        for zone in &mut self.zones {
            if zone.root_note == root_note {
                zone.loop_mode = if zone.loop_mode == LoopMode::Reverse {
                    LoopMode::Off
                } else {
                    LoopMode::Reverse
                };
                toggled = true;
            }
        }
        toggled
    }

    pub(super) fn handle_hard_stop(&mut self) {
        for v in &mut self.voices {
            v.playing = false;
            v.dying = false;
            v.release_delay = None;
            v.env.state = crate::dsp::EnvelopeState::Idle;
            v.env.current_level = 0.0;
            Self::release_voice_stream(&mut self.command_tx, &mut self.voice_rxs, v);
            if let Some(z) = v.zone.take() {
                Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, z.data);
            }
            if let Some(old_mm) = v.mip_map.take() {
                Self::retire_mip_map_into(&mut self.scratch.retired_mip_maps, old_mm);
            }
            #[cfg(feature = "time-stretch")]
            {
                for vocoder in &mut v.vocoders {
                    vocoder.reset();
                }
            }
        }
        for slot in &mut *self.stolen_fadeout_voices {
            if let Some(v) = slot.as_mut() {
                v.playing = false;
                v.dying = false;
                v.release_delay = None;
                v.env.state = crate::dsp::EnvelopeState::Idle;
                v.env.current_level = 0.0;
                if let Some(z) = v.zone.take() {
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, z.data);
                }
                if let Some(old_mm) = v.mip_map.take() {
                    Self::retire_mip_map_into(&mut self.scratch.retired_mip_maps, old_mm);
                }
            }
        }
        if let Some(backend) = &mut self.backend {
            let tick_res = backend.tick();
            if tick_res == crate::modules::sampler::backend::TickResult::Shutdown {
                crate::logging::debug!("SamplerNode: backend reported shutdown on HardStop");
            }
        }
    }

    /// Updates `self.state.slices` in-place from a borrowed `(start, end)` slice without
    /// reallocating or dropping when capacity is already `>= slices.len()`.
    pub fn set_slices_from_slice(&mut self, slices: &[(f32, f32)]) {
        let total_frames = self
            .find_slice_target_zone()
            .map_or(0, |(_, z)| Self::zone_total_frames(z));
        let is_normalized = total_frames > 1
            && !slices.is_empty()
            && slices
                .iter()
                .all(|&(s, e)| (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&e))
            && slices
                .iter()
                .any(|&(_, e)| (e > 0.0 && e < 1.0) || (e == 1.0 && slices.len() > 1));
        self.state.slices.clear();
        if self.state.slices.capacity() < slices.len() {
            self.state
                .slices
                .reserve(slices.len() - self.state.slices.len());
        }
        if is_normalized {
            let len_f = total_frames as f32;
            for &(s, e) in slices {
                self.state.slices.push((
                    (s * len_f).fast_round() as u32,
                    (e * len_f).fast_round() as u32,
                ));
            }
        } else {
            for &(s, e) in slices {
                self.state.slices.push((s as u32, e as u32));
            }
        }
    }

    /// Updates an inline sub-range `[offset .. offset + regions.len())` of `self.state.slices`
    /// within `total_len` (`<= 64`) with zero heap allocations on the audio thread.
    pub fn set_slices_batch_inline(
        &mut self,
        offset: usize,
        total_len: usize,
        regions: &[(f32, f32)],
    ) {
        if total_len == 0 {
            self.state.slices.clear();
            return;
        }
        if offset == 0 {
            self.state.slices.clear();
        }
        if self.state.slices.capacity() < total_len {
            self.state
                .slices
                .reserve(total_len - self.state.slices.len());
        }
        let total_frames = self
            .find_slice_target_zone()
            .map_or(0, |(_, z)| Self::zone_total_frames(z));
        let is_normalized = total_frames > 1
            && !regions.is_empty()
            && regions
                .iter()
                .all(|&(s, e)| (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&e))
            && (total_len > 1 || regions.iter().any(|&(_, e)| e > 0.0 && e < 1.0));
        let len_f = total_frames as f32;
        for (i, &(s, e)) in regions.iter().enumerate() {
            let idx = offset + i;
            if idx >= total_len {
                break;
            }
            let pair = if is_normalized {
                (
                    (s * len_f).fast_round() as u32,
                    (e * len_f).fast_round() as u32,
                )
            } else {
                (s as u32, e as u32)
            };
            if idx < self.state.slices.len() {
                self.state.slices[idx] = pair;
            } else {
                while self.state.slices.len() < idx {
                    self.state.slices.push((0, 0));
                }
                self.state.slices.push(pair);
            }
        }
        if self.state.slices.len() > total_len {
            self.state.slices.truncate(total_len);
        }
    }

    /// Updates `self.state.slice_gains` in-place from a borrowed slice without reallocating
    /// when pre-reserved capacity (`64`) is sufficient.
    pub fn set_slice_gains_from_slice(&mut self, gains: &[f32]) {
        self.state.slice_gains.clear();
        self.state.slice_gains.extend_from_slice(gains);
    }

    pub(super) fn handle_set_slices(&mut self, slices: Vec<(f32, f32)>) {
        self.set_slices_from_slice(&slices);
    }

    pub(super) fn handle_set_slice_gains(&mut self, gains: Vec<f32>) {
        self.set_slice_gains_from_slice(&gains);
    }

    pub(super) fn handle_clear_slices(&mut self) {
        self.state.slices.clear();
        self.state.slice_gains.clear();
        for i in 0..crate::status::MAX_SLICES {
            self.status_updates
                .push_back(crate::status::StatusUpdate::SlicesUpdated {
                    node_id: crate::graph::NodeId(uuid::Uuid::nil()),
                    slice_idx: i as u32,
                    bounds: None,
                });
        }
    }

    fn toggle_reverse_sequential(&mut self, pad: usize, mode_label: &str) {
        match u8::try_from(pad) {
            Ok(pad_u8) => {
                if let Some(seq_note) = SEQUENTIAL_BASE_NOTE.checked_add(pad_u8)
                    && self.toggle_reverse_for_note(seq_note)
                {
                    crate::logging::debug!(
                        "SamplerNode: toggled reverse via {mode_label} note {seq_note} for pad {pad}"
                    );
                }
            }
            Err(overflow_err) => {
                crate::logging::debug!(
                    "SamplerNode: ignoring out-of-range ToggleReverse pad {pad}: {overflow_err}"
                );
            }
        }
    }

    /// Returns `true` when loaded zones form a contiguous chromatic pad layout starting at
    /// `SEQUENTIAL_BASE_NOTE` (`36..36 + count`, `count >= 2`) with no notes outside that run.
    #[must_use]
    fn is_chromatic_pad_layout(&self) -> bool {
        let mut count = 0usize;
        let mut seen_mask = 0u32;
        for zone in &self.zones {
            let Some(offset) = zone.root_note.checked_sub(SEQUENTIAL_BASE_NOTE) else {
                return false;
            };
            let offset_usize = usize::from(offset);
            if offset_usize >= GM_DRUM_NOTES.len() {
                return false;
            }
            let bit = 1u32 << offset;
            if (seen_mask & bit) == 0 {
                seen_mask |= bit;
                count += 1;
            }
        }
        if count < 2 {
            return false;
        }
        let contiguous_mask = (1u32 << count) - 1;
        seen_mask == contiguous_mask
    }

    pub(super) fn handle_toggle_reverse(&mut self, pad: usize) {
        if self.is_chromatic_pad_layout() {
            self.toggle_reverse_sequential(pad, "chromatic pad");
            return;
        }
        if let Some(&gm_note) = GM_DRUM_NOTES.get(pad) {
            if self.toggle_reverse_for_note(gm_note) {
                return;
            }
            let seq_note = SEQUENTIAL_BASE_NOTE.saturating_add(pad as u8);
            // Fall back to sequential `36 + pad` only when `seq_note` cannot alias another pad's
            // GM drum note.
            if !GM_DRUM_NOTES.contains(&seq_note) && self.toggle_reverse_for_note(seq_note) {
                crate::logging::debug!(
                    "SamplerNode: toggled reverse via sequential fallback note {seq_note} for pad {pad}"
                );
            }
            return;
        }
        self.toggle_reverse_sequential(pad, "extended pad");
    }

    pub(super) fn handle_set_layer_b_pitch(&mut self, note: u8, pitch: i8) {
        self.layer_b_pitch[note as usize] = f32::from(pitch);
    }

    pub(super) fn handle_set_layer_b_start(&mut self, note: u8, start: f32) {
        self.layer_b_start[note as usize] = start.clamp(0.0, 1.0);
    }

    pub(super) fn handle_set_layer_b_cutoff(&mut self, note: u8, cutoff: f32) {
        self.layer_b_cutoff[note as usize] = cutoff;
    }

    pub(super) fn handle_set_layer_b_resonance(&mut self, note: u8, resonance: f32) {
        self.layer_b_resonance[note as usize] = resonance.clamp(0.0, 1.0);
    }

    pub(super) fn handle_set_layer_mix(&mut self, note: u8, mix: f32) {
        self.layer_mix[note as usize] = mix.clamp(0.0, 1.0);
    }

    /// Computes total complete interleaved audio frames in `zone` without panicking on `channels == 0`.
    #[inline]
    #[must_use]
    pub(crate) fn zone_total_frames(zone: &SampleZone) -> usize {
        let Some(channels) = core::num::NonZeroUsize::new(zone.channels as usize) else {
            return 0;
        };
        match &zone.data {
            SampleData::Ram(arc) => arc.len() / channels,
            SampleData::Disk(info) => {
                if info.channels == 0 {
                    0
                } else {
                    info.num_samples as usize
                }
            }
        }
    }

    /// Returns `true` iff `zone` contains at least one complete audio frame (`Ram` or `Disk`).
    #[inline]
    #[must_use]
    pub(crate) fn zone_has_audio_frames(zone: &SampleZone) -> bool {
        Self::zone_total_frames(zone) > 0
    }

    pub(super) fn handle_set_loop_mode(&mut self, mode: LoopMode) {
        self.state.loop_mode = mode;
        for zone in &mut self.zones {
            zone.loop_mode = mode;
        }
    }

    /// Explicitly configures playback trim `[start_norm, end_norm]` for `note`, keeping any
    /// explicit sustain loop region decoupled while clamping unconfigured loops inside `[start, end]`.
    pub fn set_zone_trim_bounds(&mut self, note: u8, start_norm: f32, end_norm: f32) {
        let s = start_norm.clamp(0.0, 1.0);
        let e = end_norm.clamp(0.0, 1.0);
        if s >= e {
            return;
        }
        let note_idx = usize::from(note).min(NUM_MIDI_NOTES - 1);
        let has_explicit_loop = self.scratch.note_has_explicit_loop[note_idx];
        for zone in &mut self.zones {
            if zone.root_note == note {
                let zone_had_distinct_loop = has_explicit_loop
                    || (zone.loop_start - zone.offset).abs() > 1.0e-5
                    || (zone.loop_end - zone.end).abs() > 1.0e-5;
                zone.offset = s;
                zone.end = e;
                if !zone_had_distinct_loop {
                    zone.loop_start = s;
                    zone.loop_end = e;
                }
            }
        }
    }

    /// Explicitly configures sustain loop bounds `[loop_start, loop_end]` for `note` without
    /// altering playback trim (`zone.offset` / `zone.end`).
    pub fn set_zone_loop_bounds(&mut self, note: u8, loop_start: f32, loop_end: f32) {
        let s = loop_start.clamp(0.0, 1.0);
        let e = loop_end.clamp(0.0, 1.0);
        if s >= e {
            return;
        }
        let note_idx = usize::from(note).min(NUM_MIDI_NOTES - 1);
        let is_full_span = s <= 1.0e-6 && (1.0 - e) <= 1.0e-6;
        self.scratch.note_has_explicit_loop[note_idx] = !is_full_span;
        for zone in &mut self.zones {
            if zone.root_note == note {
                if is_full_span {
                    zone.loop_start = zone.offset.clamp(0.0, 1.0);
                    zone.loop_end = zone.end.clamp(zone.loop_start, 1.0);
                } else {
                    zone.loop_start = s;
                    zone.loop_end = e;
                }
            }
        }
    }

    pub(super) fn on_loop_bound_param_updated(&mut self, idx: u32, v: f32) {
        let clamped = v.clamp(0.0, 1.0);
        let new_ls = if idx == Self::PARAM_IDX_LOOP_START {
            clamped
        } else {
            self.loop_start.clamp(0.0, 1.0)
        };
        let new_le = if idx == Self::PARAM_IDX_LOOP_END {
            clamped
        } else {
            self.loop_end.clamp(0.0, 1.0)
        };
        self.scratch.explicit_loop_configured = new_ls > 1.0e-6 || (1.0 - new_le) > 1.0e-6;
    }

    pub(super) fn on_sample_trim_param_updated(&mut self, idx: u32, v: f32) {
        let clamped = v.clamp(0.0, 1.0);
        let old_ss = self.sample_start.clamp(0.0, 1.0);
        let old_se = self.sample_end.clamp(0.0, 1.0);
        let new_ss = if idx == Self::PARAM_IDX_SAMPLE_START {
            clamped
        } else {
            old_ss
        };
        let new_se = if idx == Self::PARAM_IDX_SAMPLE_END {
            clamped
        } else {
            old_se
        };
        if new_ss < new_se && self.zones.len() == 1 {
            let zone = &self.zones[0];
            let root = zone.root_note;
            let is_pad_zone = zone.note_range.0 == zone.note_range.1;
            if is_pad_zone {
                self.set_zone_trim_bounds(root, new_ss, new_se);
            } else {
                // Keep chromatic/clip `zone.offset`/`zone.end` decoupled from runtime `from:`
                // offsets so one-shot `reverse` with `sample_start > 0` plays `[end - from -> offset]`,
                // while still relaxing any initial load-time bounds derived from `old_ss`/`old_se`.
                let next_offset = if new_ss < zone.offset && (zone.offset - old_ss).abs() <= 1.0e-5
                {
                    new_ss
                } else {
                    zone.offset
                };
                let next_end = if new_se > zone.end && (zone.end - old_se).abs() <= 1.0e-5 {
                    new_se
                } else {
                    zone.end
                };
                if next_offset < zone.offset || next_end > zone.end {
                    self.set_zone_trim_bounds(root, next_offset, next_end);
                }
            }
        }
    }

    pub(super) fn handle_set_sample_bounds(&mut self, note: u8, loop_start: f32, loop_end: f32) {
        let s = loop_start.clamp(0.0, 1.0);
        let e = loop_end.clamp(0.0, 1.0);
        if s >= e {
            return;
        }
        let note_idx = usize::from(note).min(NUM_MIDI_NOTES - 1);
        let is_full_reset =
            s <= 1.0e-6 && (1.0 - e) <= 1.0e-6 && !self.scratch.explicit_loop_configured;
        if is_full_reset {
            self.scratch.note_has_explicit_loop[note_idx] = false;
            for zone in &mut self.zones {
                if zone.root_note == note {
                    zone.offset = 0.0;
                    zone.end = 1.0;
                    zone.loop_start = 0.0;
                    zone.loop_end = 1.0;
                }
            }
            return;
        }
        let cur_ls = self.loop_start.clamp(0.0, 1.0);
        let cur_le = self.loop_end.clamp(0.0, 1.0);
        let cur_ss = self.sample_start.clamp(0.0, 1.0);
        let cur_se = self.sample_end.clamp(0.0, 1.0);
        let is_loop_only_update = self.scratch.explicit_loop_configured
            && (s - cur_ls).abs() <= 1.0e-5
            && (e - cur_le).abs() <= 1.0e-5
            && ((s - cur_ss).abs() > 1.0e-5 || (e - cur_se).abs() > 1.0e-5);
        if is_loop_only_update {
            self.set_zone_loop_bounds(note, s, e);
            return;
        }
        self.set_zone_trim_bounds(note, s, e);
    }

    pub(super) fn handle_clear_sample(&mut self, note: u8) {
        crate::logging::debug!("GraphMessage::ClearSample received for note={note}");
        let note_idx = usize::from(note).min(NUM_MIDI_NOTES - 1);
        self.scratch.note_has_explicit_loop[note_idx] = false;
        if let Some(pos) = self.zones.iter().position(|z| z.root_note == note) {
            let old_zone = self.remove_zone(pos);
            Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, old_zone.data);
        }
        for v in &mut self.voices {
            if v.playing && v.note == note {
                v.playing = false;
                Self::release_voice_stream(&mut self.command_tx, &mut self.voice_rxs, v);
                if let Some(z) = v.zone.take() {
                    Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, z.data);
                }
            }
        }
    }

    #[cfg(feature = "super-nodes")]
    pub(super) fn handle_load_sample_zones(&mut self, zones: Vec<SampleZone>) {
        self.handle_load_sample_zones_with_articulations(zones, Vec::new());
    }

    #[cfg(feature = "super-nodes")]
    pub(super) fn handle_load_sample_zones_with_articulations(
        &mut self,
        mut zones: Vec<SampleZone>,
        articulations: Vec<crate::modules::sampler::types::SampleZoneArticulation>,
    ) {
        self.scratch.note_has_explicit_loop = [false; NUM_MIDI_NOTES];
        for zone in &mut zones {
            if zone.loop_mode == LoopMode::Off && self.state.loop_mode != LoopMode::Off {
                zone.loop_mode = self.state.loop_mode;
            }
            if (zone.loop_start - zone.offset).abs() > 1.0e-5
                || (zone.loop_end - zone.end).abs() > 1.0e-5
            {
                let ni = usize::from(zone.root_note).min(NUM_MIDI_NOTES - 1);
                self.scratch.note_has_explicit_loop[ni] = true;
            }
        }
        let old_zones = core::mem::replace(&mut self.zones, zones);
        for old_zone in old_zones {
            Self::retire_sample_data(&mut self.garbage_tx, &mut self.garbage_rx, old_zone.data);
        }
        let old_arts = core::mem::replace(&mut self.zone_articulations, articulations);
        for mut old_art in old_arts {
            if let Some(old_mm) = old_art.mip_map.take() {
                Self::retire_mip_map_into(&mut self.scratch.retired_mip_maps, old_mm);
            }
        }
        self.zone_articulations.truncate(self.zones.len());
        let min_cap = if self.mip_map_policy == MipMapPolicy::ZeroAllocDirect {
            EMBEDDED_PREALLOC_ZONES
        } else {
            Self::default_zone_capacity()
        };
        self.ensure_zone_capacity(min_cap);
        self.build_mip_maps();
    }

    pub(super) fn handle_set_zone_range(&mut self, note: u8, note_range: (u8, u8)) {
        if let Some(pos) = self.zones.iter().position(|z| z.root_note == note) {
            self.zones[pos].note_range = note_range;
            crate::logging::debug!("SetZoneRange for note {note} to {note_range:?}");
        } else {
            crate::logging::debug!("SetZoneRange failed to find zone for note {note}");
        }
    }

    pub(super) fn handle_trigger_note(&mut self, note: u8, velocity: f32) {
        self.trigger_voice(note, velocity, 0);
    }

    pub(super) fn handle_release_note(&mut self, note: u8) {
        self.release_voice(note);
    }
}

#[cfg(test)]
mod reverse_mapping_tests {
    use alloc::{sync::Arc, vec};

    use super::super::{LoopMode, SampleData, SampleZone, SamplerNode};
    use crate::modules::sampler::constants::GM_DRUM_NOTES;

    fn make_zone(note: u8) -> SampleZone {
        SampleZone {
            data: SampleData::Ram(Arc::new(vec![0.25; 64])),
            channels: 1,
            sample_rate: 44_100.0,
            root_note: note,
            note_range: (note, note),
            ..SampleZone::default()
        }
    }

    #[test]
    fn test_gm_kit_with_sidestick_elec_snare_pedal_hat_keeps_gm_mapping() {
        let mut node = SamplerNode::new(4);
        // Valid GM drum kit containing Side Stick (37), Electric Snare (40), and Pedal Hi-Hat (44)
        // alongside standard GM drum notes.
        for note in [36u8, 37, 38, 40, 42, 44, 46] {
            node.zones.push(make_zone(note));
        }

        // Pad 1 must toggle GM Snare (38), NOT Side Stick (37).
        node.handle_toggle_reverse(1);
        assert_eq!(node.zones[1].loop_mode, LoopMode::Off);
        assert_eq!(node.zones[2].loop_mode, LoopMode::Reverse);

        // Pad 2 must toggle GM Closed Hat (42), NOT Snare (38).
        node.handle_toggle_reverse(2);
        assert_eq!(node.zones[4].loop_mode, LoopMode::Reverse);
    }

    #[test]
    fn test_full_19_note_gm_kit_with_37_40_44_maps_every_gm_pad() {
        let mut node = SamplerNode::new(4);
        for &note in &GM_DRUM_NOTES {
            node.zones.push(make_zone(note));
        }
        for extra_gm_note in [37u8, 40, 44] {
            node.zones.push(make_zone(extra_gm_note));
        }

        for (pad, &gm_note) in GM_DRUM_NOTES.iter().enumerate() {
            node.handle_toggle_reverse(pad);
            for zone in &node.zones {
                let expected = if zone.root_note == gm_note {
                    LoopMode::Reverse
                } else {
                    LoopMode::Off
                };
                assert_eq!(
                    zone.loop_mode, expected,
                    "Full GM kit + [37,40,44] pad {pad} (GM {gm_note}) touched note {}",
                    zone.root_note
                );
            }
            node.handle_toggle_reverse(pad);
        }
    }
}
