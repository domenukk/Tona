//! Sub-block MIDI partitioning, voice/string dispatch, and parameter input sync for [`super::WaveguideNode`].

use alloc::vec::Vec;

use super::{
    DELAY_BUFFER_LEN, MAX_PLUCK_DURATION_S, MAX_PLUCK_FREQ_HZ, MIN_PLUCK_FREQ_HZ, MIN_STRIKE_VEL,
    WaveguideNode, WaveguideNodeInputs,
    poly::{self, MAX_POLY_WAVEGUIDE_VOICES, select_poly_slot},
};
use crate::{
    dsp::sub_block_slicer::{
        MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF, is_note_release_event,
        push_vec_clamped_preserving_releases, sort_midi_events_in_place,
    },
    events::{MidiEvent, TimedMidiEvent},
    fast_math::FastMathExt,
};

impl WaveguideNode {
    pub fn handle_midi_event_impl(&mut self, event: TimedMidiEvent) {
        if self.pending_midi.push(event).is_err() {
            if is_note_release_event(&event.event)
                && let Some(evict_idx) = self
                    .pending_midi
                    .iter()
                    .rposition(|slot| !is_note_release_event(&slot.event))
            {
                let last_idx = self.pending_midi.len() - 1;
                self.pending_midi.copy_within((evict_idx + 1).., evict_idx);
                self.pending_midi[last_idx] = event;
            } else {
                crate::logging::warn!("Waveguide: pending_midi full, dropping event");
            }
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        match message {
            crate::graph::GraphMessage::MidiEvent(events) => {
                for &ev in &events {
                    self.handle_midi_event_impl(ev);
                }
                TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                self.handle_midi_event_impl(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity,
                    },
                });
            }
            crate::graph::GraphMessage::ReleaseNote { note } => {
                self.handle_midi_event_impl(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                });
            }
            crate::graph::GraphMessage::HardStop => {
                self.pending_midi.clear();
                self.silence_state();
            }
            crate::graph::GraphMessage::KillLowestPriorityVoice => {
                if let Some((idx, _)) = self
                    .poly_voices
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.active)
                    .min_by_key(|(_, v)| (!v.released, v.age))
                {
                    self.poly_voices[idx].clear(idx as u32);
                } else {
                    self.pending_midi.clear();
                    self.silence_state();
                }
            }
            crate::graph::GraphMessage::LoadScl { data } => {
                crate::modules::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::LoadKbm { data } => {
                crate::modules::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            _ => {
                crate::logging::debug!("[WaveguideNode] Ignoring unhandled message: {message:?}");
            }
        }
    }

    pub(super) fn silence_state(&mut self) {
        self.excitation_samples = 0;
        self.excitation_total = 0;
        self.onset_delay = 0;
        self.ring_hold_samples = 0;
        self.primary_note = None;
        self.primary_released = false;
        self.primary_steal_rem = 0;
        for channel in &mut self.channels {
            channel.clear_state();
        }
        for (idx, pv) in self.poly_voices.iter_mut().enumerate() {
            pv.clear(idx as u32);
        }
    }

    #[must_use]
    pub(super) fn resolve_midi_note_freq(&self, note: u8) -> f32 {
        if let Some(ref tuning) = self.tuning_table {
            let tuned = tuning.note_to_freq(note);
            if tuned > 0.0 && tuned.is_finite() {
                return tuned;
            }
        }
        crate::fast_math::midi_note_to_freq(note)
    }

    #[must_use]
    fn should_reclaim_released_primary(&self, note: u8, channel: u8) -> bool {
        if !self.primary_released || self.poly_voices.len() < MAX_POLY_WAVEGUIDE_VOICES {
            return false;
        }
        !self
            .poly_voices
            .iter()
            .any(|v| !v.active || v.released || (v.note == note && v.midi_channel == channel))
    }

    fn silence_channel_state(&mut self, channel: u8) {
        if channel == 0 {
            self.silence_state();
            return;
        }
        if self.primary_note.is_some_and(|(_, ch)| ch == channel) {
            self.excitation_samples = 0;
            self.excitation_total = 0;
            self.onset_delay = 0;
            self.ring_hold_samples = 0;
            self.primary_note = None;
            self.primary_released = false;
            self.primary_steal_rem = 0;
            for ch_state in &mut self.channels {
                ch_state.clear_loop_state();
            }
        }
        for (idx, pv) in self.poly_voices.iter_mut().enumerate() {
            if pv.active && pv.midi_channel == channel {
                pv.clear(idx as u32);
            }
        }
    }

    pub(super) fn partition_pending_midi(
        &mut self,
        frames: usize,
        out_events: &mut Vec<TimedMidiEvent>,
    ) {
        out_events.clear();
        let mut write_idx = 0usize;
        for read_idx in 0..self.pending_midi.len() {
            let mut ev = self.pending_midi[read_idx];
            if (ev.timing as usize) < frames {
                push_vec_clamped_preserving_releases(out_events, ev);
            } else {
                ev.timing = ev.timing.saturating_sub(frames as u32);
                self.pending_midi[write_idx] = ev;
                write_idx += 1;
            }
        }
        self.pending_midi.truncate(write_idx);
        sort_midi_events_in_place(out_events, frames);
    }

    pub(super) fn dispatch_slice_midi(&mut self, events: &[TimedMidiEvent], sample_rate: f32) {
        for &ev in events {
            self.dispatch_single_midi_at_slice(ev, sample_rate);
        }
    }

    fn dispatch_single_midi_at_slice(&mut self, ev: TimedMidiEvent, sample_rate: f32) {
        match ev.event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } if velocity.is_finite() && velocity > 0.0 => {
                let vel =
                    crate::dsp::velocity_matrix::VelocityMatrix::normalize_midi_velocity(velocity)
                        .clamp(MIN_STRIKE_VEL, 1.0);
                let note_freq = self.resolve_midi_note_freq(note);
                self.voice_age_counter = self.voice_age_counter.wrapping_add(1);
                let primary_busy = self.excitation_samples > 0 || self.ring_hold_samples > 0;
                let same_as_primary = self.primary_note == Some((note, channel));
                if !primary_busy
                    || same_as_primary
                    || self.poly_voices.is_empty()
                    || self.should_reclaim_released_primary(note, channel)
                {
                    self.trigger_primary_string(
                        (note, channel, note_freq, vel),
                        (0, sample_rate, primary_busy),
                    );
                } else {
                    let slot = select_poly_slot(&self.poly_voices, note, channel);
                    let was_ringing = self.poly_voices[slot].active;
                    let age = self.voice_age_counter;
                    self.poly_voices[slot].trigger(
                        (note, channel, note_freq, vel),
                        (0, age, sample_rate, was_ringing),
                    );
                    if !self.runtime_freq_dirty {
                        self.param_freq = self.freq;
                        self.runtime_freq_dirty = true;
                    }
                    self.midi_freq_override = true;
                }
            }
            MidiEvent::NoteOn { channel, note, .. } | MidiEvent::NoteOff { channel, note, .. } => {
                if self.primary_note == Some((note, channel)) {
                    self.primary_released = true;
                }
                for pv in &mut self.poly_voices {
                    if pv.active && pv.note == note && pv.midi_channel == channel {
                        pv.released = true;
                    }
                }
            }
            MidiEvent::ControlChange {
                channel,
                controller: MIDI_CC_ALL_SOUND_OFF | MIDI_CC_ALL_NOTES_OFF,
                ..
            } => {
                self.silence_channel_state(channel);
            }
            _ => {}
        }
    }

    fn trigger_primary_string(
        &mut self,
        (note, channel, note_freq, vel): (u8, u8, f32, f32),
        (onset, sample_rate, was_ringing): (usize, f32, bool),
    ) {
        if !self.runtime_freq_dirty {
            self.param_freq = self.freq;
            self.runtime_freq_dirty = true;
        }
        self.freq = note_freq;
        self.midi_freq_override = true;
        self.freq_smoother.reset(note_freq);
        self.freq_smoother.set_target(note_freq);
        self.primary_note = Some((note, channel));
        self.primary_released = false;
        self.last_velocity = vel;
        let max_pluck = ((sample_rate * MAX_PLUCK_DURATION_S).fast_round() as usize).max(16);
        let period = (sample_rate / note_freq.clamp(MIN_PLUCK_FREQ_HZ, MAX_PLUCK_FREQ_HZ)) as usize;
        let burst = ((period * 9) / 10).clamp(16, max_pluck);
        self.excitation_samples = burst;
        self.excitation_total = burst.max(1);
        self.onset_delay = onset;
        self.ring_hold_samples = (period + 128).min(DELAY_BUFFER_LEN);
        self.primary_steal_rem = if was_ringing {
            ((sample_rate * poly::VOICE_STEAL_DAMP_SECS).fast_round() as usize).max(16)
        } else {
            0
        };
        for ch in &mut self.channels {
            if !was_ringing {
                ch.clear_loop_state();
            }
            ch.exciter_lp_state = 0.0;
            ch.exciter_lp2_state = 0.0;
        }
    }

    pub(super) fn sync_non_midi_inputs(
        &mut self,
        inputs: &WaveguideNodeInputs,
        sample_rate: f32,
        has_note_on_at_zero: bool,
    ) {
        let cold_start = self.last_sample_rate == 0.0;
        if (sample_rate - self.last_sample_rate).abs() > f32::EPSILON {
            self.last_sample_rate = sample_rate;
            self.freq_smoother.set_sample_rate(sample_rate);
            self.damping_smoother.set_sample_rate(sample_rate);
            self.feedback_smoother.set_sample_rate(sample_rate);
            self.stiffness_smoother.set_sample_rate(sample_rate);
            self.pick_pos_smoother.set_sample_rate(sample_rate);
            self.tension_smoother.set_sample_rate(sample_rate);
            self.mix_smoother.set_sample_rate(sample_rate);
            self.gain_smoother.set_sample_rate(sample_rate);
        }

        let in_freq = inputs.freq.base();
        let explicit_freq_change = inputs.freq.is_constant()
            && in_freq.is_finite()
            && self.last_input_freq.is_finite()
            && (in_freq - self.last_input_freq).abs() > 1e-4;
        if inputs.freq.is_constant() && in_freq.is_finite() {
            self.last_input_freq = in_freq;
        }
        if !has_note_on_at_zero
            && inputs.freq.is_constant()
            && in_freq.is_finite()
            && (explicit_freq_change
                || (!self.midi_freq_override && (in_freq - self.freq).abs() > 1e-4))
        {
            if !self.runtime_freq_dirty {
                self.param_freq = self.freq;
                self.runtime_freq_dirty = true;
            }
            self.midi_freq_override = false;
            self.freq = in_freq;
        }
        if inputs.damping.base().is_finite() {
            self.damping = inputs.damping.base().clamp(0.0, 1.0);
        }
        if inputs.feedback.base().is_finite() {
            self.feedback = inputs.feedback.base().clamp(0.0, 1.0);
        }
        if inputs.stiffness.base().is_finite() {
            self.stiffness = inputs.stiffness.base().clamp(-0.99, 0.99);
        }
        if inputs.pick_pos.base().is_finite() {
            self.pick_pos = inputs.pick_pos.base().clamp(0.01, 0.5);
        }
        if inputs.tension.base().is_finite() {
            self.tension = inputs.tension.base().clamp(0.0, 1.0);
        }
        if inputs.mix.base().is_finite() {
            self.mix = inputs.mix.base().clamp(0.0, 1.0);
        }
        if inputs.exciter.base().is_finite() {
            self.exciter = inputs.exciter.base().clamp(0.0, 1.0);
        }
        if inputs.body_size.base().is_finite() {
            self.body_size = inputs.body_size.base().clamp(0.0, 1.0);
        }
        if inputs.tone.base().is_finite() {
            self.tone = inputs.tone.base().clamp(0.0, 1.0);
        }
        let safe_gain = if self.gain.is_finite() {
            self.gain.clamp(0.0, 16.0)
        } else {
            0.0
        };
        if cold_start {
            self.freq_smoother.reset(self.freq);
            self.damping_smoother.reset(self.damping);
            self.feedback_smoother.reset(self.feedback);
            self.stiffness_smoother.reset(self.stiffness);
            self.pick_pos_smoother.reset(self.pick_pos);
            self.tension_smoother.reset(self.tension);
            self.mix_smoother.reset(self.mix);
            self.gain_smoother.reset(safe_gain);
        } else {
            self.freq_smoother.set_target(self.freq);
            self.damping_smoother.set_target(self.damping);
            self.feedback_smoother.set_target(self.feedback);
            self.stiffness_smoother.set_target(self.stiffness);
            self.pick_pos_smoother.set_target(self.pick_pos);
            self.tension_smoother.set_target(self.tension);
            self.mix_smoother.set_target(self.mix);
            self.gain_smoother.set_target(safe_gain);
        }
    }
}
