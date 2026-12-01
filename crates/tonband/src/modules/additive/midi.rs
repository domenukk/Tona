//! Voice allocation and MIDI dispatch (`NoteOn`, channel-matched `NoteOff`, `CC 120`/`123`)
//! for [`super::AdditiveNode`].

use super::{AdditiveNode, MAX_POLY_PARTIALS};
use crate::{
    dsp::sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF},
    events::MidiEvent,
    fast_math::FastMathExt,
};

const MAX_UNIT_VELOCITY: f32 = 1.5;
const MIN_VOICE_VELOCITY: f32 = 0.01;
const INV_MIDI_MAX_VELOCITY: f32 = 1.0 / 127.0;
const MIN_ENV_RATE: f32 = 0.1;
const DEFAULT_ENV_RATE: f32 = 1.0;
const MIN_ATTACK_S: f32 = 0.0005;
const MIN_DECAY_RELEASE_S: f32 = 0.001;
const DEFAULT_SUSTAIN: f32 = 0.8;
const VOICE_STEAL_FADE_S: f32 = 0.0025;
const MIN_STEAL_FADE_SAMPLES: u16 = 16;
const MAX_STEAL_FADE_SAMPLES: u16 = 512;
pub(super) const PERC_ATTACK_S: f32 = 0.0015;
pub(super) const MIN_PERC_ATTACK_SAMPLES: u16 = 8;
pub(super) const MAX_PERC_ATTACK_SAMPLES: u16 = 256;
const SILENT_STEAL_LEVEL: f32 = 1.0e-5;
const GOLDEN_PHASE_FRAC: f32 = 0.618_033_95;

/// Deterministic low-crest Schroeder/tonewheel phase table (`0.0` on partial 1 of slot 0).
#[must_use]
pub(super) fn tonewheel_initial_phases(slot_idx: usize) -> [f32; MAX_POLY_PARTIALS + 1] {
    let mut phases = [0.0_f32; MAX_POLY_PARTIALS + 1];
    for (bin, ph) in phases.iter_mut().enumerate().skip(1) {
        if slot_idx == 0 && bin == 1 {
            continue;
        }
        let seed = ((slot_idx * 17) + (bin * (bin + 1) / 2)) as f32 * GOLDEN_PHASE_FRAC;
        let frac = seed - libm::floorf(seed);
        *ph = core::f32::consts::TAU * frac;
    }
    phases
}

impl AdditiveNode {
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

    fn allocate_voice_index(&self, note: u8, channel: u8) -> usize {
        if let Some(idx) = self.voices.iter().enumerate().position(|(i, v)| {
            v.active && v.note == note && self.voice_channels[i] == channel && !v.env.is_idle()
        }) {
            return idx;
        }
        if let Some(idx) = self.voices.iter().position(|v| {
            !v.active || (v.steal_fade_rem == 0 && v.env.is_idle() && v.env.current_level <= 1e-6)
        }) {
            return idx;
        }
        self.voices
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                v.steal_fade_rem == 0 && v.env.state == crate::dsp::EnvelopeState::Release
            })
            .min_by(|(_, a), (_, b)| {
                a.env
                    .current_level
                    .total_cmp(&b.env.current_level)
                    .then_with(|| a.age.cmp(&b.age))
            })
            .or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.age))
            .map_or(0, |(idx, _)| idx)
    }

    pub(super) fn trigger_voice(&mut self, note: u8, channel: u8, velocity: f32, sample_rate: f32) {
        let note_freq = self.resolve_note_freq(note);
        let safe_vel = if velocity.is_finite() { velocity } else { 0.0 };
        let raw_vel = if safe_vel > MAX_UNIT_VELOCITY {
            safe_vel * INV_MIDI_MAX_VELOCITY
        } else {
            safe_vel
        };
        let clamped_vel = raw_vel.clamp(MIN_VOICE_VELOCITY, MAX_UNIT_VELOCITY);
        let idx = self.allocate_voice_index(note, channel);
        self.voice_age_counter = self.voice_age_counter.wrapping_add(1);
        let safe_sr = if sample_rate.is_finite() {
            sample_rate.max(1.0)
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let steal_samples = ((VOICE_STEAL_FADE_S * safe_sr).fast_round() as u16)
            .clamp(MIN_STEAL_FADE_SAMPLES, MAX_STEAL_FADE_SAMPLES);
        let perc_atk = ((PERC_ATTACK_S * safe_sr).fast_round() as u16)
            .clamp(MIN_PERC_ATTACK_SAMPLES, MAX_PERC_ATTACK_SAMPLES);
        let voice = &mut self.voices[idx];
        let cur_amp = if voice.steal_fade_rem > 0 {
            voice.steal_fade_level
        } else if voice.active && !voice.env.is_idle() {
            voice.env.current_level * voice.velocity
        } else {
            0.0
        };
        voice.note = note;
        voice.active = true;
        voice.age = self.voice_age_counter;
        self.voice_channels[idx] = channel;
        if cur_amp > SILENT_STEAL_LEVEL {
            voice.pending_freq = note_freq;
            voice.pending_velocity = clamped_vel;
            voice.pending_release = false;
            voice.steal_fade_rem = steal_samples;
            voice.steal_fade_level = cur_amp;
            voice.steal_fade_step = cur_amp / f32::from(steal_samples);
        } else {
            (voice.freq, voice.velocity) = (note_freq, clamped_vel);
            (voice.pending_freq, voice.pending_velocity) = (note_freq, clamped_vel);
            voice.pending_release = false;
            voice.steal_fade_rem = 0;
            voice.steal_fade_level = 0.0;
            voice.phases = tonewheel_initial_phases(idx);
            voice.perc_env = 0.0;
            voice.perc_attack_rem = perc_atk;
            voice.perc_attack_step = 1.0 / f32::from(perc_atk);
            voice.env.current_level = 0.0;
            voice.env.trigger();
        }
        (self.latest_voice_idx, self.freq, self.last_velocity) = (idx, note_freq, clamped_vel);
        self.env = voice.env.clone();
    }

    pub(super) fn release_voice(&mut self, note: u8, channel: u8) {
        for (idx, voice) in self.voices.iter_mut().enumerate() {
            if voice.active
                && voice.note == note
                && self.voice_channels[idx] == channel
                && (!voice.env.is_idle() || voice.steal_fade_rem > 0)
            {
                if voice.steal_fade_rem > 0 {
                    voice.pending_release = true;
                } else {
                    voice.env.release();
                }
                if idx == self.latest_voice_idx {
                    self.env = voice.env.clone();
                }
            }
        }
    }

    /// Releases all voices matching `channel` (or all voices when `channel == 0` master panic).
    pub(super) fn release_all_voices(&mut self, channel: u8) {
        for (idx, voice) in self.voices.iter_mut().enumerate() {
            if voice.active
                && (!voice.env.is_idle() || voice.steal_fade_rem > 0)
                && (channel == 0 || self.voice_channels[idx] == channel)
            {
                if voice.steal_fade_rem > 0 {
                    voice.pending_release = true;
                } else {
                    voice.env.release();
                }
            }
        }
        if channel == 0 || self.voice_channels[self.latest_voice_idx] == channel {
            self.env.release();
        }
        self.sync_mirrored_voice_state();
    }

    /// Immediately silences all voices matching `channel` (`channel == 0` silences every voice).
    pub(super) fn silence_all_voices(&mut self, channel: u8) {
        for (idx, voice) in self.voices.iter_mut().enumerate() {
            if channel == 0 || self.voice_channels[idx] == channel {
                voice.active = false;
                voice.steal_fade_rem = 0;
                voice.steal_fade_level = 0.0;
                voice.perc_attack_rem = 0;
                voice.perc_env = 0.0;
                voice.pending_release = false;
                voice.env.state = crate::dsp::EnvelopeState::Idle;
                voice.env.current_level = 0.0;
            }
        }
        if channel == 0 || self.voice_channels[self.latest_voice_idx] == channel {
            self.env.state = crate::dsp::EnvelopeState::Idle;
            self.env.current_level = 0.0;
        }
        self.sync_mirrored_voice_state();
    }

    pub(super) fn kill_lowest_priority_voice(&mut self) {
        if let Some((idx, _)) = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.active && (!v.env.is_idle() || v.steal_fade_rem > 0))
            .min_by(|(_, a), (_, b)| {
                let a_rel = a.env.state == crate::dsp::EnvelopeState::Release;
                let b_rel = b.env.state == crate::dsp::EnvelopeState::Release;
                b_rel.cmp(&a_rel).then_with(|| a.age.cmp(&b.age))
            })
        {
            let v = &mut self.voices[idx];
            v.active = false;
            (
                v.steal_fade_rem,
                v.steal_fade_level,
                v.perc_attack_rem,
                v.perc_env,
            ) = (0, 0.0, 0, 0.0);
            v.pending_release = false;
            (v.env.state, v.env.current_level) = (crate::dsp::EnvelopeState::Idle, 0.0);
            self.sync_mirrored_voice_state();
        } else {
            self.pending_midi.clear();
            (self.env.state, self.env.current_level) = (crate::dsp::EnvelopeState::Idle, 0.0);
        }
    }

    pub(super) fn sync_mirrored_voice_state(&mut self) {
        let latest = &self.voices[self.latest_voice_idx];
        if latest.active && !latest.env.is_idle() {
            (self.freq, self.last_velocity) = (latest.freq, latest.velocity);
            self.env = latest.env.clone();
            return;
        }
        if let Some((idx, v)) = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.active && !v.env.is_idle())
            .max_by_key(|(_, v)| v.age)
        {
            (self.latest_voice_idx, self.freq, self.last_velocity) = (idx, v.freq, v.velocity);
            self.env = v.env.clone();
        } else {
            self.env = self.voices[self.latest_voice_idx].env.clone();
        }
    }

    #[must_use]
    pub(super) fn active_sounding_voice_count(&self) -> usize {
        self.voices
            .iter()
            .filter(|v| {
                v.active && (v.env.state != crate::dsp::EnvelopeState::Idle || v.steal_fade_rem > 0)
            })
            .count()
    }

    pub(super) fn partition_pending_midi(
        &mut self,
        frames: usize,
        out_events: &mut alloc::vec::Vec<crate::events::TimedMidiEvent>,
    ) {
        out_events.clear();
        let mut write_idx = 0usize;
        for read_idx in 0..self.pending_midi.len() {
            let mut ev = self.pending_midi[read_idx];
            if (ev.timing as usize) < frames {
                crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(out_events, ev);
            } else {
                ev.timing = ev.timing.saturating_sub(frames as u32);
                self.pending_midi[write_idx] = ev;
                write_idx += 1;
            }
        }
        self.pending_midi.truncate(write_idx);
        crate::dsp::sub_block_slicer::sort_midi_events_in_place(out_events, frames);
    }

    pub(super) fn sync_legacy_env_and_params(&mut self, has_block_midi: bool, sample_rate: f32) {
        if !has_block_midi
            && self.pending_midi.is_empty()
            && self.voices.iter().all(|v| !v.active)
            && self.env.state != crate::dsp::EnvelopeState::Idle
        {
            self.voice_age_counter = self.voice_age_counter.wrapping_add(1);
            let v = &mut self.voices[0];
            (v.freq, v.velocity, v.active, v.age) =
                (self.freq, self.last_velocity, true, self.voice_age_counter);
            v.env = self.env.clone();
            self.latest_voice_idx = 0;
        }
        self.sync_single_voice_freq_and_env_params(sample_rate);
    }

    pub(super) fn dispatch_midi_slice(
        &mut self,
        slice_events: &[crate::events::TimedMidiEvent],
        sample_rate: f32,
    ) {
        for ev in slice_events {
            match ev.event {
                MidiEvent::NoteOn {
                    channel,
                    note,
                    velocity,
                } if velocity.is_finite() && velocity > 0.0 => {
                    self.trigger_voice(note, channel, velocity, sample_rate);
                }
                MidiEvent::NoteOn { channel, note, .. }
                | MidiEvent::NoteOff { channel, note, .. } => self.release_voice(note, channel),
                MidiEvent::ControlChange {
                    channel,
                    controller: MIDI_CC_ALL_SOUND_OFF,
                    ..
                } => self.silence_all_voices(channel),
                MidiEvent::ControlChange {
                    channel,
                    controller: MIDI_CC_ALL_NOTES_OFF,
                    ..
                } => self.release_all_voices(channel),
                _ => {}
            }
        }
        self.sync_single_voice_freq_and_env_params(sample_rate);
    }

    fn sync_single_voice_freq_and_env_params(&mut self, sample_rate: f32) {
        let active_count = self
            .voices
            .iter()
            .filter(|v| v.active && !v.env.is_idle())
            .count();
        if active_count == 1
            && (self.freq - self.voices[self.latest_voice_idx].freq).abs() > f32::EPSILON
        {
            self.voices[self.latest_voice_idx].freq = self.freq;
        }

        let rate = if self.env_rate.is_finite() {
            self.env_rate.max(MIN_ENV_RATE)
        } else {
            DEFAULT_ENV_RATE
        };
        let inv_rate = 1.0 / rate;
        let atk = if self.attack.is_finite() {
            (self.attack * inv_rate).max(MIN_ATTACK_S)
        } else {
            MIN_ATTACK_S
        };
        let dec = if self.decay.is_finite() {
            (self.decay * inv_rate).max(MIN_DECAY_RELEASE_S)
        } else {
            MIN_DECAY_RELEASE_S
        };
        let sus = if self.sustain.is_finite() {
            self.sustain.clamp(0.0, 1.0)
        } else {
            DEFAULT_SUSTAIN
        };
        let rel = if self.release.is_finite() {
            (self.release * inv_rate).max(MIN_DECAY_RELEASE_S)
        } else {
            MIN_DECAY_RELEASE_S
        };
        self.env.set_params(atk, dec, sus, rel, sample_rate);
        for voice in &mut *self.voices {
            voice.env.set_params(atk, dec, sus, rel, sample_rate);
        }
    }
}
