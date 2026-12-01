//! Sample-accurate 8-voice polyphonic MIDI dispatch (`NoteOn`, channel-matched `NoteOff`,
//! `CC 120`/`123`) for [`super::WavetableNode`].

use super::{
    GATE_CLOSED, GATE_OPEN, HALF_SCALE, MAX_XFADE_CHANNELS, OVERSAMPLE_FACTOR,
    OVERSAMPLE_XFADE_FRAMES, WavetableNode,
    poly::{INIT_UNISON_PHASES, WavetablePolyVoice, select_wt_poly_slot},
};
use crate::{
    dsp::sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF},
    events::{MidiEvent, TimedMidiEvent},
};

const PRIMARY_AUDIBLE_EPS: f32 = 1.0e-4;
const POLY_IDLE_LEVEL_EPS: f32 = 1.0e-6;

impl WavetableNode {
    pub(super) fn extend_pending_midi(&mut self, events: &[TimedMidiEvent]) {
        let avail = self.pending_midi.capacity() - self.pending_midi.len();
        let take = events.len().min(avail);
        if let Err(err) = self.pending_midi.extend_from_slice(&events[..take]) {
            crate::logging::warn!("Wavetable: pending_midi overflow: {err:?}");
        } else if take < events.len() {
            crate::logging::warn!("Wavetable: pending_midi truncated overflow events");
        }
    }

    pub(super) fn blend_oversample_on_xfade(
        &mut self,
        work_raw: &[f32],
        down_raw: &mut [f32],
        frames: usize,
        channels: usize,
    ) {
        if self.oversample_xfade_pos < OVERSAMPLE_XFADE_FRAMES {
            for j in 0..frames {
                if self.oversample_xfade_pos >= OVERSAMPLE_XFADE_FRAMES {
                    break;
                }
                let t = (self.oversample_xfade_pos as f32 + GATE_OPEN)
                    / (OVERSAMPLE_XFADE_FRAMES as f32 + GATE_OPEN);
                let w_new = HALF_SCALE
                    * (GATE_OPEN - crate::fast_math::cos_exact_f32(core::f32::consts::PI * t));
                let w_old = GATE_OPEN - w_new;
                let src_base = (j * OVERSAMPLE_FACTOR + 1) * channels;
                let dst_base = j * channels;
                for ch in 0..channels {
                    down_raw[dst_base + ch] =
                        w_old * work_raw[src_base + ch] + w_new * down_raw[dst_base + ch];
                }
                self.oversample_xfade_pos += 1;
            }
        }
        if frames > 0 {
            let last_base = (frames * OVERSAMPLE_FACTOR - 1) * channels;
            let copy_ch = channels.min(MAX_XFADE_CHANNELS);
            self.prev_raw_samples[..copy_ch]
                .copy_from_slice(&work_raw[last_base..last_base + copy_ch]);
        }
    }

    pub(super) fn blend_oversample_off_xfade(
        &mut self,
        out_raw: &mut [f32],
        frames: usize,
        channels: usize,
    ) {
        if self.oversample_xfade_pos < OVERSAMPLE_XFADE_FRAMES {
            for j in 0..frames {
                if self.oversample_xfade_pos >= OVERSAMPLE_XFADE_FRAMES {
                    break;
                }
                let t = (self.oversample_xfade_pos as f32 + GATE_OPEN)
                    / (OVERSAMPLE_XFADE_FRAMES as f32 + GATE_OPEN);
                let w_new = HALF_SCALE
                    * (GATE_OPEN - crate::fast_math::cos_exact_f32(core::f32::consts::PI * t));
                let w_old = GATE_OPEN - w_new;
                let base = j * channels;
                for ch in 0..channels {
                    let cur_1x = out_raw[base + ch];
                    let prev_1x = if ch < MAX_XFADE_CHANNELS {
                        let p = self.prev_raw_samples[ch];
                        self.prev_raw_samples[ch] = cur_1x;
                        p
                    } else {
                        cur_1x
                    };
                    let pair_in = [f32::midpoint(prev_1x, cur_1x), cur_1x];
                    let mut ds_out = [cur_1x];
                    if ch < self.output_downsamplers.len() {
                        self.output_downsamplers[ch].process_block(&pair_in, &mut ds_out);
                    }
                    out_raw[base + ch] = w_old * ds_out[0] + w_new * cur_1x;
                }
                self.oversample_xfade_pos += 1;
                if self.oversample_xfade_pos >= OVERSAMPLE_XFADE_FRAMES {
                    for ds in &mut self.output_downsamplers {
                        ds.reset();
                    }
                }
            }
        }
        if frames > 0 {
            let last_base = (frames - 1) * channels;
            let copy_ch = channels.min(MAX_XFADE_CHANNELS);
            self.prev_raw_samples[..copy_ch]
                .copy_from_slice(&out_raw[last_base..last_base + copy_ch]);
        }
    }

    #[must_use]
    fn resolve_note_freq(&self, note: u8) -> f32 {
        if let Some(ref tuning) = self.tuning_table {
            let tuned = tuning.note_to_freq(note);
            if tuned.is_finite() && tuned > 0.0 {
                return tuned;
            }
        }
        crate::fast_math::midi_note_to_freq(note)
    }

    #[must_use]
    fn should_reclaim_released_primary(&self, note: u8, channel: u8) -> bool {
        if self.active_note.is_some() {
            return false;
        }
        let poly_has_free_or_same = self.poly_voices.iter().any(|v| {
            !v.active
                || (v.env.is_idle() && v.env.current_level <= POLY_IDLE_LEVEL_EPS)
                || (v.note == note && v.channel == channel)
        });
        if poly_has_free_or_same {
            return false;
        }
        let quietest_released = self
            .poly_voices
            .iter()
            .filter(|v| v.active && (!v.held || v.env.state == crate::dsp::EnvelopeState::Release))
            .map(|v| v.env.current_level)
            .reduce(f32::min);
        quietest_released.is_none_or(|min_rel| self.env.current_level <= min_rel)
    }

    fn dispatch_note_on(&mut self, channel: u8, note: u8, velocity: f32, proc_sr: f32) {
        self.midi_note_driven = true;
        let note_freq = self.resolve_note_freq(note);
        let vel_mod = self.velocity_matrix.evaluate_midi_velocity(velocity);
        self.voice_age_counter = self.voice_age_counter.wrapping_add(1);
        let age = self.voice_age_counter;
        let primary_audible = !self.env.is_idle() && self.env.current_level > PRIMARY_AUDIBLE_EPS;
        let primary_busy = self.active_note.is_some() || primary_audible;
        let same_as_primary =
            self.active_note == Some(note) && self.active_channel.is_none_or(|c| c == channel);
        let reclaim_primary = self.should_reclaim_released_primary(note, channel);
        let adsr = (self.attack, self.decay, self.sustain, self.release, proc_sr);

        if !self.legato && primary_busy && !same_as_primary && !reclaim_primary {
            let slot = select_wt_poly_slot(self.poly_voices.as_slice(), note, channel);
            self.poly_voices[slot].trigger((note, channel, note_freq), vel_mod, adsr, age);
            return;
        }

        self.freq = note_freq;
        self.vel_mod = vel_mod;
        let is_legato_retarget = self.legato && self.active_note.is_some() && !self.env.is_idle();
        self.active_note = Some(note);
        self.active_channel = Some(channel);
        self.env.set_params(
            (self.attack * self.vel_mod.attack_mult).max(0.0005),
            self.decay,
            self.sustain,
            self.release,
            proc_sr,
        );
        if is_legato_retarget {
            self.env.trigger_legato();
        } else if primary_audible {
            self.env.state = crate::dsp::EnvelopeState::Attack;
            self.env.is_fade_out = false;
        } else {
            self.phase = 0.0;
            self.voice_phases = INIT_UNISON_PHASES;
            if self.active_poly_count() == 0 {
                for ds in &mut self.output_downsamplers {
                    ds.reset();
                }
            }
            self.env.trigger();
        }
    }

    fn promote_held_poly_voice_to_primary(&mut self, released_note: u8, released_channel: u8) {
        let best_held = self
            .poly_voices
            .iter()
            .enumerate()
            .filter(|(_, pv)| pv.active && pv.held && !pv.env.is_idle())
            .max_by_key(|(_, pv)| (pv.steal_rem == 0, pv.note == released_note, pv.age))
            .map(|(idx, _)| idx);
        let Some(idx) = best_held else {
            self.active_note = None;
            self.active_channel = None;
            return;
        };
        if self.poly_voices[idx].steal_rem > 0 {
            self.active_note = Some(self.poly_voices[idx].note);
            self.active_channel = Some(self.poly_voices[idx].channel);
            return;
        }
        let promoted_note = self.poly_voices[idx].note;
        let promoted_channel = self.poly_voices[idx].channel;
        core::mem::swap(&mut self.freq, &mut self.poly_voices[idx].freq);
        core::mem::swap(&mut self.phase, &mut self.poly_voices[idx].phase);
        core::mem::swap(
            &mut self.voice_phases,
            &mut self.poly_voices[idx].voice_phases,
        );
        core::mem::swap(&mut self.env, &mut self.poly_voices[idx].env);
        core::mem::swap(&mut self.vel_mod, &mut self.poly_voices[idx].vel_mod);
        self.poly_voices[idx].active = true;
        self.poly_voices[idx].held = false;
        self.poly_voices[idx].note = released_note;
        self.poly_voices[idx].channel = released_channel;
        self.active_note = Some(promoted_note);
        self.active_channel = Some(promoted_channel);
    }

    fn dispatch_note_off(&mut self, channel: u8, note: u8, velocity: f32, proc_sr: f32) {
        let rel_u8 = (crate::dsp::velocity_matrix::VelocityMatrix::normalize_midi_velocity(
            velocity,
        ) * 127.0) as u8;
        let rel_s =
            (self.release * self.velocity_matrix.evaluate_release(rel_u8)).clamp(0.001, 20.0);
        if self.active_note == Some(note) && self.active_channel.is_none_or(|c| c == channel) {
            self.midi_note_driven = true;
            self.env.set_params(
                (self.attack * self.vel_mod.attack_mult).max(0.0005),
                self.decay,
                self.sustain,
                rel_s,
                proc_sr,
            );
            self.env.release();
            self.promote_held_poly_voice_to_primary(note, channel);
        }
        let adsr = (self.attack, self.decay, self.sustain, rel_s, proc_sr);
        for pv in &mut *self.poly_voices {
            if pv.active && pv.held && pv.note == note && pv.channel == channel {
                self.midi_note_driven = true;
                pv.release(adsr);
            }
        }
    }

    /// Applies slice MIDI events with polyphonic allocation, channel-matched `NoteOff`, and panic.
    pub(super) fn handle_midi_slice_events(&mut self, events: &[TimedMidiEvent], proc_sr: f32) {
        for ev in events {
            match ev.event {
                MidiEvent::NoteOn {
                    channel,
                    note,
                    velocity,
                } if velocity.is_finite() && velocity > 0.0 => {
                    self.dispatch_note_on(channel, note, velocity, proc_sr);
                }
                MidiEvent::NoteOff {
                    channel,
                    note,
                    velocity,
                }
                | MidiEvent::NoteOn {
                    channel,
                    note,
                    velocity,
                } => self.dispatch_note_off(channel, note, velocity, proc_sr),
                MidiEvent::ControlChange {
                    channel,
                    controller: MIDI_CC_ALL_SOUND_OFF,
                    ..
                } => {
                    self.midi_note_driven = true;
                    if channel == 0 || self.active_channel.is_none_or(|c| c == channel) {
                        self.silence_primary_voice();
                    }
                    for pv in &mut *self.poly_voices {
                        if channel == 0 || pv.channel == channel {
                            pv.silence();
                        }
                    }
                }
                MidiEvent::ControlChange {
                    channel,
                    controller: MIDI_CC_ALL_NOTES_OFF,
                    ..
                } => {
                    self.midi_note_driven = true;
                    let rel_s = self.release.clamp(0.001, 20.0);
                    if channel == 0 || self.active_channel.is_none_or(|c| c == channel) {
                        self.env.set_params(
                            (self.attack * self.vel_mod.attack_mult).max(0.0005),
                            self.decay,
                            self.sustain,
                            rel_s,
                            proc_sr,
                        );
                        self.env.release();
                        self.active_note = None;
                        self.active_channel = None;
                    }
                    let adsr = (self.attack, self.decay, self.sustain, rel_s, proc_sr);
                    for pv in &mut *self.poly_voices {
                        if pv.active && (channel == 0 || pv.channel == channel) {
                            pv.release(adsr);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    const fn silence_primary_voice(&mut self) {
        self.env.state = crate::dsp::EnvelopeState::Idle;
        self.env.current_level = 0.0;
        self.active_note = None;
        self.active_channel = None;
        self.freq_gate_env = GATE_CLOSED;
        self.idle_freq_samples = 0;
    }

    /// Immediately silences all voices and downsampler filter history (CC 120 / `HardStop`).
    pub(super) fn silence_voice_immediately(&mut self) {
        self.silence_primary_voice();
        self.poly_voices.fill_with(WavetablePolyVoice::default);
        self.smoothed_poly_norm = 1.0;
        self.oversample_xfade_pos = OVERSAMPLE_XFADE_FRAMES;
        self.prev_raw_samples = [0.0; MAX_XFADE_CHANNELS];
        for ds in &mut self.output_downsamplers {
            ds.reset();
        }
    }
}
