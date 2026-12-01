//! Parameter metadata/accessors, reset lifecycle, and MIDI/portamento dispatch for [`FmSynthNode`].

use alloc::vec::Vec;

use super::{
    CROSS_MOD_ACTIVE_EPSILON, FmSynthNode, FmSynthVoice, MAX_FM_GLIDE_SECONDS, MAX_FM_VOICES,
    MAX_OP_ENVELOPE_SECONDS, MAX_PITCH_OFFSET_SEMITONES, STEAL_HEADROOM_VOICES, operators,
};
use crate::fast_math::FastMathExt;

impl FmSynthNode {
    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        self.voice_mgr.pending_midi.push(event);
        self.woke_by_message = true;
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        match message {
            crate::graph::GraphMessage::HardStop => {
                self.voice_mgr.pending_midi.clear();
                self.channel_timbre = [None; 16];
                for voice in &mut self.voice_mgr.voices {
                    voice.active = false;
                    voice.timbre = 0.0;
                    voice.timbre_active = false;
                    voice.cross_feedback = [0.0; 4];
                    voice.feedback_storage = [0.0; 4];
                    voice.feedback_prev = [0.0; 4];
                    voice.feedback_hist2 = [0.0; 4];
                    voice.feedback_hist3 = [0.0; 4];
                    voice.phase_mod_lp = [0.0; 4];
                    for op in &mut voice.operators {
                        op.env.state = crate::dsp::EnvelopeState::Idle;
                        op.env.current_level = 0.0;
                    }
                }
                self.woke_by_message = false;
                self.stereo_widener.reset();
            }
            crate::graph::GraphMessage::KillLowestPriorityVoice => {
                self.voice_mgr.kill_lowest_priority_voice(self.sample_rate);
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                self.voice_mgr
                    .pending_midi
                    .push(crate::events::TimedMidiEvent {
                        timing: 0,
                        event: crate::events::MidiEvent::NoteOn {
                            channel: 0,
                            note,
                            velocity,
                        },
                    });
                self.woke_by_message = true;
            }
            crate::graph::GraphMessage::ReleaseNote { note } => {
                self.voice_mgr
                    .pending_midi
                    .push(crate::events::TimedMidiEvent {
                        timing: 0,
                        event: crate::events::MidiEvent::NoteOff {
                            channel: 0,
                            note,
                            velocity: 0.0,
                        },
                    });
                self.woke_by_message = true;
            }
            crate::graph::GraphMessage::LoadScl { data } => {
                super::super::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::LoadKbm { data } => {
                super::super::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::MidiEvent(events) => {
                self.voice_mgr.pending_midi.extend_from_slice(&events);
                crate::events::TimedMidiEvent::return_to_global(events);
                self.woke_by_message = true;
            }
            _ => {}
        }
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        if self.woke_by_message {
            return 1;
        }
        self.voice_mgr
            .voices
            .iter()
            .filter(|v| {
                v.active
                    || v.operators
                        .iter()
                        .any(|op| !op.env.is_idle() || op.env.current_level >= 0.001)
            })
            .count() as u32
    }

    #[must_use]
    pub const fn extra_parameters_impl(&self) -> Vec<crate::graph::ParameterDefinition> {
        Vec::new()
    }

    /// Updates polyphony limit (`1..=MAX_FM_VOICES`) in place within pre-reserved voice capacity,
    /// declicking any active voices beyond `count + STEAL_HEADROOM_VOICES` (`0` RT heap allocs).
    pub(crate) fn set_voices_in_place(&mut self, count: usize) {
        use crate::modules::voice_manager::Voice;
        let clamped = count.clamp(1, MAX_FM_VOICES);
        let needed_pool = clamped + STEAL_HEADROOM_VOICES;
        self.voice_mgr.max_voices = clamped;
        while self.voice_mgr.voices.len() < needed_pool
            && self.voice_mgr.voices.len() < self.voice_mgr.voices.capacity()
        {
            self.voice_mgr.voices.push(FmSynthVoice::default());
        }
        for voice in self.voice_mgr.voices.iter_mut().skip(needed_pool) {
            if voice.active {
                voice.prepare_steal(self.sample_rate);
            }
        }
    }

    fn try_set_operator_parameter(&mut self, name: &str, v: f32) -> bool {
        match name {
            "op1_ratio" => self.op1_ratio = v.clamp(0.0, 32.0),
            "op1_level" => self.op1_level = v.clamp(0.0, 1.0),
            "op1_attack" => self.op1_attack = v.clamp(0.001, 2.0),
            "op1_decay" => self.op1_decay = v.clamp(0.001, MAX_OP_ENVELOPE_SECONDS),
            "op1_sustain" => self.op1_sustain = v.clamp(0.0, 1.0),
            "op1_release" => self.op1_release = v.clamp(0.001, MAX_OP_ENVELOPE_SECONDS),
            "op2_ratio" => self.op2_ratio = v.clamp(0.0, 32.0),
            "op2_level" => self.op2_level = v.clamp(0.0, 1.0),
            "op2_attack" => self.op2_attack = v.clamp(0.001, 2.0),
            "op2_decay" => self.op2_decay = v.clamp(0.001, MAX_OP_ENVELOPE_SECONDS),
            "op2_sustain" => self.op2_sustain = v.clamp(0.0, 1.0),
            "op2_release" => self.op2_release = v.clamp(0.001, MAX_OP_ENVELOPE_SECONDS),
            "op3_ratio" => self.op3_ratio = v.clamp(0.0, 32.0),
            "op3_level" => self.op3_level = v.clamp(0.0, 1.0),
            "op3_attack" => self.op3_attack = v.clamp(0.001, 2.0),
            "op3_decay" => self.op3_decay = v.clamp(0.001, MAX_OP_ENVELOPE_SECONDS),
            "op3_sustain" => self.op3_sustain = v.clamp(0.0, 1.0),
            "op3_release" => self.op3_release = v.clamp(0.001, MAX_OP_ENVELOPE_SECONDS),
            "op4_ratio" => self.op4_ratio = v.clamp(0.0, 32.0),
            "op4_level" => self.op4_level = v.clamp(0.0, 1.0),
            "op4_attack" => self.op4_attack = v.clamp(0.001, 2.0),
            "op4_decay" => self.op4_decay = v.clamp(0.001, MAX_OP_ENVELOPE_SECONDS),
            "op4_sustain" => self.op4_sustain = v.clamp(0.0, 1.0),
            "op4_release" => self.op4_release = v.clamp(0.001, MAX_OP_ENVELOPE_SECONDS),
            _ => return false,
        }
        true
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control() else {
            return;
        };
        if !v.is_finite() {
            return;
        }
        if self.try_set_operator_parameter(name, v) {
            return;
        }
        match name {
            "gain" | "vol" | "volume" | "level" => {
                self.gain = v.clamp(0.0, 16.0);
                self.gain_smoother.set_target(self.gain);
            }
            "cutoff" => {
                self.cutoff = v.clamp(20.0, 20000.0);
                self.channel_timbre = [None; 16];
                for voice in &mut self.voice_mgr.voices {
                    voice.timbre = 0.0;
                    voice.timbre_active = false;
                }
                self.cutoff_smoother.set_target(self.cutoff);
            }
            "resonance" | "res" => {
                self.resonance = v.clamp(0.0, 1.0);
                self.resonance_smoother.set_target(self.resonance);
            }
            "feedback" => {
                self.feedback = v.clamp(0.0, 10.0);
                self.feedback_smoother.set_target(self.feedback);
            }
            "algo" => self.algo = v.clamp(0.0, 7.0),
            "lfo_rate" => {
                self.lfo_rate = v.clamp(0.1, 20.0);
                if (self.lfo_rate - 3.0).abs() > 1e-4 {
                    self.lfo_rate_explicit = true;
                }
            }
            "lfo_depth" => {
                self.lfo_depth = v.clamp(0.0, 1.0);
                self.lfo_depth_explicit = true;
            }
            "lfo_shape" => self.lfo_shape = v.clamp(0.0, 3.0),
            "lfo_dest" => self.lfo_dest = v.clamp(0.0, 2.0),
            "lfo_sync" => self.lfo_sync = v.clamp(0.0, 1.0),
            "fm_depth" => {
                self.fm_depth = v.clamp(0.0, 10.0);
                self.fm_depth_smoother.set_target(self.fm_depth);
            }
            "cross_mod_depth" => self.cross_mod_depth = v.clamp(0.0, 10.0),
            "carrier_1" => {
                self.carrier_1 = v.clamp(0.0, 1.0);
                self.carrier_explicit[0] = true;
            }
            "carrier_2" => {
                self.carrier_2 = v.clamp(0.0, 1.0);
                self.carrier_explicit[1] = true;
            }
            "carrier_3" => {
                self.carrier_3 = v.clamp(0.0, 1.0);
                self.carrier_explicit[2] = true;
            }
            "carrier_4" => {
                self.carrier_4 = v.clamp(0.0, 1.0);
                self.carrier_explicit[3] = true;
            }
            "mod_env_amount" => self.mod_env_amount = v.clamp(0.0, 1.0),
            "glide" | "portamento" => self.glide = v.clamp(0.0, MAX_FM_GLIDE_SECONDS),
            "pitch" | "pitch_offset" => {
                self.pitch = v.clamp(-MAX_PITCH_OFFSET_SEMITONES, MAX_PITCH_OFFSET_SEMITONES);
            }
            "stereo_spread" | "spread" => {
                self.stereo_spread = v.clamp(0.0, 1.0);
            }
            "vel_curve" => self.velocity_matrix.vel_curve = v.clamp(-1.0, 1.0),
            "vel_to_amp" => self.velocity_matrix.vel_to_amp = v.clamp(0.0, 1.0),
            "vel_to_cutoff" | "vel_to_cutoff_st" => {
                self.velocity_matrix.vel_to_cutoff_st = v.clamp(-60.0, 60.0);
            }
            "vel_to_filter_env" => self.velocity_matrix.vel_to_filter_env = v.clamp(-1.0, 1.0),
            "vel_to_attack" => self.velocity_matrix.vel_to_attack = v.clamp(-1.0, 1.0),
            "vel_to_sample_offset" => {
                self.velocity_matrix.vel_to_sample_offset = v.clamp(0.0, 0.5);
            }
            "release_vel_to_release" => {
                self.velocity_matrix.release_vel_to_release = v.clamp(-1.0, 1.0);
            }
            "legato" => self.legato = v >= 0.5,
            "voices" | "polyphony" | "max_voices" => {
                let count = (v.max(0.0).fast_round() as usize).clamp(1, MAX_FM_VOICES);
                self.set_voices_in_place(count);
            }
            _ => {}
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        let v = match name {
            "gain" | "vol" | "volume" | "level" => self.gain,
            "cutoff" => self.cutoff,
            "resonance" | "res" => self.resonance,
            "feedback" => self.feedback,
            "op1_ratio" => self.op1_ratio,
            "op1_level" => self.op1_level,
            "op1_attack" => self.op1_attack,
            "op1_decay" => self.op1_decay,
            "op1_sustain" => self.op1_sustain,
            "op1_release" => self.op1_release,
            "op2_ratio" => self.op2_ratio,
            "op2_level" => self.op2_level,
            "op2_attack" => self.op2_attack,
            "op2_decay" => self.op2_decay,
            "op2_sustain" => self.op2_sustain,
            "op2_release" => self.op2_release,
            "op3_ratio" => self.op3_ratio,
            "op3_level" => self.op3_level,
            "op3_attack" => self.op3_attack,
            "op3_decay" => self.op3_decay,
            "op3_sustain" => self.op3_sustain,
            "op3_release" => self.op3_release,
            "op4_ratio" => self.op4_ratio,
            "op4_level" => self.op4_level,
            "op4_attack" => self.op4_attack,
            "op4_decay" => self.op4_decay,
            "op4_sustain" => self.op4_sustain,
            "op4_release" => self.op4_release,
            "algo" => self.algo,
            "lfo_rate" => self.lfo_rate,
            "lfo_depth" => self.lfo_depth,
            "lfo_shape" => self.lfo_shape,
            "lfo_dest" => self.lfo_dest,
            "lfo_sync" => self.lfo_sync,
            "fm_depth" => self.fm_depth,
            "cross_mod_depth" => self.cross_mod_depth,
            "carrier_1" => self.carrier_1,
            "carrier_2" => self.carrier_2,
            "carrier_3" => self.carrier_3,
            "carrier_4" => self.carrier_4,
            "mod_env_amount" => self.mod_env_amount,
            "glide" | "portamento" => self.glide,
            "pitch" | "pitch_offset" => self.pitch,
            "stereo_spread" | "spread" => self.stereo_spread,
            "vel_curve" => self.velocity_matrix.vel_curve,
            "vel_to_amp" => self.velocity_matrix.vel_to_amp,
            "vel_to_cutoff" | "vel_to_cutoff_st" => self.velocity_matrix.vel_to_cutoff_st,
            "vel_to_filter_env" => self.velocity_matrix.vel_to_filter_env,
            "vel_to_attack" => self.velocity_matrix.vel_to_attack,
            "vel_to_sample_offset" => self.velocity_matrix.vel_to_sample_offset,
            "release_vel_to_release" => self.velocity_matrix.release_vel_to_release,
            "legato" => {
                if self.legato {
                    1.0
                } else {
                    0.0
                }
            }
            "voices" | "polyphony" | "max_voices" => self.voice_mgr.max_voices as f32,
            _ => return None,
        };
        Some(crate::graph::DataValue::Control(v))
    }

    pub fn reset_impl(&mut self) {
        for v in &mut self.voice_mgr.voices {
            *v = FmSynthVoice::default();
        }
        self.voice_mgr.pending_midi.clear();
        self.channel_timbre = [None; 16];
        for buf in &mut self.prev_voice_buffers {
            buf.fill([0.0; 4]);
        }
        for buf in &mut self.next_voice_buffers {
            buf.fill([0.0; 4]);
        }
        self.lfo_phase = 0.0;
        self.last_note_freq = 0.0;
        self.cutoff_smoother.set_immediate(self.cutoff);
        self.resonance_smoother.set_immediate(self.resonance);
        self.gain_smoother.set_immediate(self.gain);
        self.fm_depth_smoother.set_immediate(self.fm_depth);
        self.feedback_smoother.set_immediate(self.feedback);
        self.smoothers_initialized = false;
        self.woke_by_message = false;
        self.prev_cross_mod_active = false;
        self.lfo_rate_explicit = false;
        self.lfo_depth_explicit = false;
        self.stereo_widener.reset();
    }

    #[inline]
    #[must_use]
    pub(super) fn effective_lfo_depth(&self) -> f32 {
        const AUTO_TOUCH_LFO_DEPTH: f32 = 0.35;
        if self.lfo_depth_explicit || self.lfo_depth > CROSS_MOD_ACTIVE_EPSILON {
            self.lfo_depth
        } else if self.lfo_rate_explicit {
            ((self.lfo_rate - 0.1) / 0.4).clamp(0.0, 1.0) * AUTO_TOUCH_LFO_DEPTH
        } else {
            0.0
        }
    }

    /// Trigger a voice via the voice manager, then apply operator and portamento params.
    pub(super) fn trigger(&mut self, note: u8, channel: u8, velocity: f32, sample_rate: f32) {
        let any_sounding = self.voice_mgr.voices.iter().any(|v| {
            v.active
                || v.operators
                    .iter()
                    .any(|op| !op.env.is_idle() && op.env.current_level > 1.0e-4)
        });
        let target_note_freq = if let Some(tuning) = self.tuning_table.as_deref() {
            tuning.note_to_freq(note)
        } else {
            crate::fast_math::midi_note_to_freq(note)
        };
        let glide_from_prev = self.glide > operators::FM_GLIDE_ACTIVE_EPSILON
            && self.last_note_freq > 0.0
            && (any_sounding || self.legato || self.voice_mgr.max_voices == 1);
        let prev_freq = self.last_note_freq;

        self.voice_mgr.legato = self.legato;
        self.voice_mgr
            .trigger(note, channel, velocity, sample_rate, 0.0);
        let vel_mod = self.velocity_matrix.evaluate_midi_velocity(velocity);
        let (ratios, levels, adsrs) = self.collect_operator_params();
        let pitch_ratio = if self.pitch.abs() > f32::EPSILON {
            crate::fast_math::semitone_ratio(self.pitch)
        } else {
            1.0
        };
        if let Some(voice) = self
            .voice_mgr
            .voices
            .iter_mut()
            .find(|v| v.note == note && v.channel == channel && v.active)
        {
            voice.vel_mod = vel_mod;
            if let Some(ch_timbre) = self
                .channel_timbre
                .get(usize::from(channel))
                .copied()
                .flatten()
            {
                voice.timbre = ch_timbre;
                voice.timbre_active = true;
            }
            if glide_from_prev {
                voice.current_freq = prev_freq * pitch_ratio;
            }
            Self::update_voice_params_static(voice, sample_rate, &ratios, &levels, &adsrs);
        }
        self.last_note_freq = target_note_freq;
    }

    #[cfg(test)]
    pub(super) fn release(&mut self, note: u8, channel: u8) {
        self.voice_mgr.release(note, channel);
    }

    pub(super) fn process_midi_event(&mut self, event: crate::events::MidiEvent, sample_rate: f32) {
        const CC_TIMBRE_CUTOFF: u8 = 74;
        match event {
            crate::events::MidiEvent::NoteOn {
                note,
                velocity,
                channel,
            } => {
                if velocity > 0.0 {
                    self.trigger(note, channel, velocity, sample_rate);
                } else {
                    self.release_with_velocity(note, channel, 0.0, sample_rate);
                }
            }
            crate::events::MidiEvent::NoteOff {
                note,
                velocity,
                channel,
            } => {
                self.release_with_velocity(note, channel, velocity, sample_rate);
            }
            crate::events::MidiEvent::ControlChange {
                controller: CC_TIMBRE_CUTOFF,
                value,
                channel,
            } => {
                if value.is_finite() {
                    let clamped = value.clamp(0.0, 1.0);
                    if let Some(slot) = self.channel_timbre.get_mut(usize::from(channel)) {
                        *slot = Some(clamped);
                    }
                    self.voice_mgr.process_midi_event(
                        crate::events::MidiEvent::ControlChange {
                            controller: CC_TIMBRE_CUTOFF,
                            value: clamped,
                            channel,
                        },
                        sample_rate,
                        0.0,
                    );
                }
            }
            crate::events::MidiEvent::ControlChange {
                controller, value, ..
            } if controller
                == crate::modules::sequencer::engine::SequencerEngine::CC_PORTAMENTO_TIME =>
            {
                if value.is_finite() {
                    self.glide = value.clamp(0.0, MAX_FM_GLIDE_SECONDS);
                }
            }
            crate::events::MidiEvent::ControlChange {
                controller, value, ..
            } if controller
                == crate::modules::sequencer::engine::SequencerEngine::CC_PORTAMENTO_SWITCH =>
            {
                if value.is_finite() {
                    self.legato = value >= 0.5;
                }
            }
            crate::events::MidiEvent::ControlChange { controller, .. }
                if controller == crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF =>
            {
                self.voice_mgr.process_midi_event(event, sample_rate, 0.0);
                self.stereo_widener.reset();
            }
            other => {
                let is_all_sound_off = matches!(
                    other,
                    crate::events::MidiEvent::ControlChange { controller, .. }
                        if controller == crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF
                );
                self.voice_mgr.process_midi_event(other, sample_rate, 0.0);
                if is_all_sound_off
                    && !self
                        .voice_mgr
                        .voices
                        .iter()
                        .any(|v| v.operators.iter().any(|op| !op.env.is_idle()))
                {
                    self.stereo_widener.reset();
                }
            }
        }
    }

    fn release_with_velocity(
        &mut self,
        note: u8,
        channel: u8,
        release_velocity: f32,
        sample_rate: f32,
    ) {
        let rel_u8 =
            (crate::dsp::velocity_matrix::VelocityMatrix::normalize_midi_velocity(release_velocity)
                * 127.0) as u8;
        let rel_mult = self.velocity_matrix.evaluate_release(rel_u8);
        let (ratios, levels, adsrs) = self.collect_operator_params();
        for voice in &mut self.voice_mgr.voices {
            if voice.active && voice.note == note && (voice.channel == channel || channel == 0) {
                voice.vel_mod.release_mult = rel_mult;
                Self::update_voice_params_static(voice, sample_rate, &ratios, &levels, &adsrs);
            }
        }
        self.voice_mgr.release(note, channel);
    }
}
