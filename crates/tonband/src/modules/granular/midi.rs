//! Polyphonic held-note tracking and MIDI dispatch for [`super::GranularNode`].

use alloc::{collections::BTreeMap, sync::Arc, vec::Vec};

use super::{GranularNode, HeldGrainNote, MAX_PITCH_SEMITONES, MIN_GRAIN_VELOCITY};
use crate::{
    dsp::{
        sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF},
        velocity_matrix::VelocityMatrix,
    },
    events::MidiEvent,
};

impl GranularNode {
    pub(super) fn extend_pending_midi(&mut self, events: &[crate::events::TimedMidiEvent]) {
        let avail = self.pending_midi.capacity() - self.pending_midi.len();
        let take = events.len().min(avail);
        if let Err(err) = self.pending_midi.extend_from_slice(&events[..take]) {
            crate::logging::warn!("Granular: pending_midi overflow: {err:?}");
        } else if take < events.len() {
            crate::logging::warn!("Granular: pending_midi truncated overflow events");
        }
    }

    pub(super) fn drain_consumed_block_midi(&mut self, frames: usize) {
        let mut keep = 0usize;
        for idx in 0..self.pending_midi.len() {
            if (self.pending_midi[idx].timing as usize) >= frames {
                let mut ev = self.pending_midi[idx];
                ev.timing -= frames as u32;
                self.pending_midi[keep] = ev;
                keep += 1;
            }
        }
        self.pending_midi.truncate(keep);
    }

    #[must_use]
    pub(super) fn resolve_preview_note(&self, frames: usize) -> u8 {
        let mut preview_note = self.current_note;
        for event in self.pending_midi.iter() {
            if let MidiEvent::NoteOn { note, velocity, .. } = event.event
                && velocity > 0.0
                && (event.timing as usize) < frames
                && (event.timing == 0
                    || self
                        .samples
                        .get(&preview_note)
                        .is_none_or(|buf| buf.is_empty()))
            {
                preview_note = note;
                break;
            }
        }
        preview_note
    }

    /// Returns the exact count of currently active held MIDI note slots.
    #[inline]
    #[must_use]
    pub(super) fn active_held_note_count(&self) -> usize {
        self.held_notes.iter().filter(|h| h.active).count()
    }

    /// Synchronizes `midi_gate_count` directly from `held_notes` and promotes an active remaining
    /// note (with immediate pitch retarget) when a partial-chord release leaves held notes active.
    fn sync_held_state(&mut self, samples: &BTreeMap<u8, Arc<Vec<f32>>>) {
        let count = self.active_held_note_count();
        self.midi_gate_count = count;
        if count == 0 {
            return;
        }
        let current_still_held = self
            .held_notes
            .iter()
            .any(|h| h.active && h.note == self.current_note && h.channel == self.current_channel);
        if (count == 1 || !current_still_held)
            && let Some(promoted) = self
                .held_notes
                .iter()
                .filter(|h| h.active)
                .max_by_key(|h| h.order)
                .copied()
        {
            self.current_note = promoted.note;
            self.current_channel = promoted.channel;
            self.last_midi_velocity = promoted.velocity;
            let ref_note = Self::closest_sample_note_in(samples, promoted.note);
            let offset = Self::note_pitch_offset_semitones(
                self.tuning_table.as_ref(),
                promoted.note,
                ref_note,
            );
            let target_pitch =
                (self.pitch + offset).clamp(-MAX_PITCH_SEMITONES, MAX_PITCH_SEMITONES);
            self.pitch_smoother.set_immediate(target_pitch);
        }
    }

    pub(super) fn upsert_held_note(&mut self, channel: u8, note: u8, norm_vel: f32) {
        self.note_order_seq = self.note_order_seq.wrapping_add(1);
        let order = self.note_order_seq;
        if let Some(slot) = self
            .held_notes
            .iter_mut()
            .find(|h| h.active && h.note == note && h.channel == channel)
        {
            slot.velocity = norm_vel;
            slot.order = order;
            self.midi_gate_count = self.active_held_note_count();
            return;
        }
        let target = if let Some(free) = self.held_notes.iter().position(|h| !h.active) {
            free
        } else {
            self.held_notes
                .iter()
                .enumerate()
                .min_by_key(|(_, h)| h.order)
                .map_or(0, |(idx, _)| idx)
        };
        self.held_notes[target] = HeldGrainNote {
            active: true,
            note,
            channel,
            velocity: norm_vel,
            order,
        };
        self.midi_gate_count = self.active_held_note_count();
    }

    pub(super) fn release_held_note(
        &mut self,
        channel: u8,
        note: u8,
        samples: &BTreeMap<u8, Arc<Vec<f32>>>,
    ) {
        let Some(slot) = self
            .held_notes
            .iter_mut()
            .find(|h| h.active && h.note == note && h.channel == channel)
        else {
            self.midi_gate_count = self.active_held_note_count();
            return;
        };
        slot.active = false;
        self.sync_held_state(samples);
    }

    fn release_channel_notes(
        &mut self,
        channel: u8,
        silence_grains: bool,
        samples: &BTreeMap<u8, Arc<Vec<f32>>>,
    ) {
        if silence_grains {
            for g in &mut self.grains {
                if g.active && g.channel == channel {
                    g.active = false;
                }
            }
        }
        for slot in &mut self.held_notes {
            if slot.active && slot.channel == channel {
                slot.active = false;
            }
        }
        self.sync_held_state(samples);
    }

    /// Dispatches block-local MIDI state transitions when no playable sample (`>= 2` frames) is loaded.
    pub(super) fn flush_block_midi_without_sample(
        &mut self,
        frames: usize,
        samples: &BTreeMap<u8, Arc<Vec<f32>>>,
    ) {
        self.pending_midi.sort_unstable_by_key(|e| e.timing);
        for idx in 0..self.pending_midi.len() {
            if (self.pending_midi[idx].timing as usize) < frames {
                let event = self.pending_midi[idx].event;
                self.handle_midi_event_internal(event, samples);
            }
        }
    }

    pub(super) fn handle_midi_event_internal(
        &mut self,
        event: MidiEvent,
        samples: &BTreeMap<u8, Arc<Vec<f32>>>,
    ) {
        match event {
            MidiEvent::NoteOn {
                channel,
                velocity,
                note,
            } => {
                if velocity.is_finite() && velocity > 0.0 {
                    let norm_vel = VelocityMatrix::normalize_midi_velocity(velocity)
                        .clamp(MIN_GRAIN_VELOCITY, 1.0);
                    let was_idle = self.active_held_note_count() == 0;
                    if was_idle {
                        self.next_grain_samples = 0.0;
                    }
                    self.current_note = note;
                    self.current_channel = channel;
                    self.last_midi_velocity = norm_vel;
                    self.upsert_held_note(channel, note, norm_vel);
                    let ref_note = Self::closest_sample_note_in(samples, note);
                    let offset = Self::note_pitch_offset_semitones(
                        self.tuning_table.as_ref(),
                        note,
                        ref_note,
                    );
                    let target_pitch =
                        (self.pitch + offset).clamp(-MAX_PITCH_SEMITONES, MAX_PITCH_SEMITONES);
                    if was_idle {
                        self.pitch_smoother.set_immediate(target_pitch);
                    } else {
                        self.pitch_smoother.set_target(target_pitch);
                    }
                } else {
                    self.release_held_note(channel, note, samples);
                }
            }
            MidiEvent::NoteOff { channel, note, .. } => {
                self.release_held_note(channel, note, samples);
            }
            MidiEvent::ControlChange {
                channel,
                controller: MIDI_CC_ALL_SOUND_OFF,
                ..
            } => self.release_channel_notes(channel, true, samples),
            MidiEvent::ControlChange {
                channel,
                controller: MIDI_CC_ALL_NOTES_OFF,
                ..
            } => self.release_channel_notes(channel, false, samples),
            _ => {}
        }
    }

    /// Selects `(pitch_shift_st, velocity_gain, channel)` across active polyphonic chord notes.
    #[inline]
    pub(super) fn next_poly_grain_pitch_and_vel(
        &mut self,
        fallback_pitch: f32,
        ref_note: u8,
    ) -> (f32, f32, u8) {
        let held_count = self.active_held_note_count();
        self.midi_gate_count = held_count;
        if held_count == 0 {
            return (fallback_pitch, 1.0, 0);
        }
        if held_count == 1 {
            if let Some(sole) = self.held_notes.iter().find(|h| h.active).copied() {
                return (fallback_pitch, sole.velocity, sole.channel);
            }
            return (
                fallback_pitch,
                self.last_midi_velocity,
                self.current_channel,
            );
        }
        let pick = (self.chord_rr_idx as usize) % held_count;
        self.chord_rr_idx = self.chord_rr_idx.wrapping_add(1);
        let chosen = self
            .held_notes
            .iter()
            .filter(|h| h.active)
            .nth(pick)
            .copied()
            .unwrap_or(HeldGrainNote {
                active: true,
                note: self.current_note,
                channel: self.current_channel,
                velocity: self.last_midi_velocity,
                order: 0,
            });
        let offset =
            Self::note_pitch_offset_semitones(self.tuning_table.as_ref(), chosen.note, ref_note);
        let chord_pitch = (self.pitch + offset).clamp(-MAX_PITCH_SEMITONES, MAX_PITCH_SEMITONES);
        (chord_pitch, chosen.velocity, chosen.channel)
    }
}
