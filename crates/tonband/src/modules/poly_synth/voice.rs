use alloc::{boxed::Box, sync::Arc, vec::Vec};

use super::{
    patch::PolySynthPatch,
    voices::{LoadingVoice, OscillatorVoice, SampleVoice},
};
use crate::graph::ProcessContext;

/// Trait for a single polyphonic voice.
pub trait Voice: Send + Sync {
    /// Process audio logic for this voice into the given output buffer (mono/stereo).
    fn process(
        &mut self,
        output: &mut [f32],
        current_abs_sample: i64,
        context: &ProcessContext<'_>,
        frame_offset: usize,
    );
    /// Returns true if the voice has finished playing (e.g. envelope released).
    fn is_finished(&self) -> bool {
        false
    }
    /// Receives a loaded sample for SFX patches.
    fn receive_sample(&mut self, _patch: PolySynthPatch, _data: Arc<Vec<f32>>) {}
    /// Advance time without processing audio (for skipping/degradation).
    fn advance_time(&mut self, _frames: usize) {}
    /// Update real-time modulation parameters (MPE).
    fn set_modulation(
        &mut self,
        pitch_bend: Option<f32>,
        pressure: Option<f32>,
        timbre: Option<f32>,
    );
    /// Trigger note release (Note Off).
    fn trigger_release(&mut self) {}
    /// Trigger fast release (for voice stealing).
    fn trigger_release_fast(&mut self) {
        self.trigger_release();
    }
    /// Returns the priority of this voice (higher is more important).
    fn get_priority(&self) -> f32 {
        1.0
    }
}

/// Polymorphic synthesis voice slot pre-allocated in [`super::PolySynthNode`].
#[derive(Debug)]
pub enum PolyVoice {
    Loading(LoadingVoice),
    Sample(SampleVoice),
    Oscillator(Box<OscillatorVoice>),
}

impl PolyVoice {
    #[inline]
    #[must_use]
    pub fn from_oscillator(voice: OscillatorVoice) -> Self {
        Self::Oscillator(Box::new(voice))
    }

    pub fn process(
        &mut self,
        output: &mut [f32],
        current_abs_sample: i64,
        context: &ProcessContext<'_>,
        frame_offset: usize,
    ) {
        self.process_with_cutoff_mod(output, current_abs_sample, context, frame_offset, None);
    }

    pub fn process_with_cutoff_mod(
        &mut self,
        output: &mut [f32],
        current_abs_sample: i64,
        context: &ProcessContext<'_>,
        frame_offset: usize,
        cutoff_mod_slice: Option<&[f32]>,
    ) {
        match self {
            Self::Loading(v) => v.process(output, current_abs_sample, context, frame_offset),
            Self::Sample(v) => v.process(output, current_abs_sample, context, frame_offset),
            Self::Oscillator(v) => v.process_with_cutoff_mod(
                output,
                current_abs_sample,
                context,
                frame_offset,
                cutoff_mod_slice,
            ),
        }
    }

    #[must_use]
    pub fn is_finished(&self) -> bool {
        match self {
            Self::Loading(v) => v.is_finished(),
            Self::Sample(v) => v.is_finished(),
            Self::Oscillator(v) => v.is_finished(),
        }
    }

    /// Whether the note is still held (attack/decay/sustain), as opposed to releasing or idle.
    #[must_use]
    pub fn is_held(&self) -> bool {
        match self {
            Self::Loading(v) => !v.is_finished(),
            Self::Sample(v) => !v.is_finished(),
            Self::Oscillator(v) => {
                if v.has_custom_amp_curve() {
                    matches!(
                        v.amp_curve_envelope.stage,
                        crate::dsp::envelope_dahdsr::DahdsrStage::Delay
                            | crate::dsp::envelope_dahdsr::DahdsrStage::Attack
                            | crate::dsp::envelope_dahdsr::DahdsrStage::Hold
                            | crate::dsp::envelope_dahdsr::DahdsrStage::Decay
                            | crate::dsp::envelope_dahdsr::DahdsrStage::Sustain
                    )
                } else {
                    matches!(
                        v.envelope.state,
                        crate::dsp::envelope::EnvelopeState::Attack
                            | crate::dsp::envelope::EnvelopeState::Decay
                            | crate::dsp::envelope::EnvelopeState::Sustain
                    )
                }
            }
        }
    }

    pub fn set_modulation(
        &mut self,
        pitch_bend: Option<f32>,
        pressure: Option<f32>,
        timbre: Option<f32>,
    ) {
        match self {
            Self::Loading(_) | Self::Sample(_) => {}
            Self::Oscillator(v) => v.set_modulation(pitch_bend, pressure, timbre),
        }
    }

    pub fn trigger_release(&mut self) {
        match self {
            Self::Loading(_) | Self::Sample(_) => {}
            Self::Oscillator(v) => v.trigger_release(),
        }
    }

    pub fn trigger_release_fast(&mut self) {
        match self {
            Self::Loading(_) | Self::Sample(_) => {}
            Self::Oscillator(v) => v.trigger_release_fast(),
        }
    }

    #[must_use]
    pub fn is_fast_releasing(&self) -> bool {
        matches!(self, Self::Oscillator(v) if v.is_fast_release)
    }

    #[must_use]
    pub fn get_priority(&self) -> f32 {
        match self {
            Self::Loading(_) | Self::Sample(_) => 0.0,
            Self::Oscillator(v) => v.get_priority(),
        }
    }

    pub fn set_unison(&mut self, unison: f32) {
        if let Self::Oscillator(v) = self {
            v.unison = unison;
            v.unison_smoother.set_target(unison);
        }
    }

    pub fn update_params(&mut self, s: &super::state::PolySynthState) {
        if let Self::Oscillator(v) = self {
            v.waveform_secondary = s.waveform_secondary;
            v.unison = s.unison;
            v.unison_mode = s.unison_mode;
            v.unison_smoother.set_target(s.unison);
            v.timbre = s.timbre;
            v.timbre_smoother.set_target(s.timbre);
            v.color = s.color;
            v.cutoff = s.cutoff;
            v.resonance = s.resonance;
            v.osc_mix = s.osc_mix;
            v.osc_mix_smoother.set_target(s.osc_mix);
            v.osc_detune = s.osc_detune;
            v.osc_detune_smoother.set_target(s.osc_detune);
            v.attack = s.attack;
            v.hold = s.hold;
            v.decay = s.decay;
            v.sustain = s.sustain;
            v.attack_curve = s.attack_curve;
            v.decay_curve = s.decay_curve;
            v.release_curve = s.release_curve;
            if !v.is_fast_release {
                v.release = s.release;
                v.filter_release = s.filter_release;
            }
            v.filter_attack = s.filter_attack;
            v.filter_hold = s.filter_hold;
            v.has_custom_filter_hold = s.has_custom_filter_hold;
            v.filter_decay = s.filter_decay;
            v.filter_sustain = s.filter_sustain;
            v.has_custom_filter_adsr = s.has_custom_filter_adsr;
            v.filter_attack_curve = s.filter_attack_curve;
            v.filter_decay_curve = s.filter_decay_curve;
            v.filter_release_curve = s.filter_release_curve;
            v.filter_env_amount = s.filter_env_amount;
            v.filter_keytrack = s.filter_keytrack;
            v.decay_keytrack = s.decay_keytrack;
            v.filter_type = s.filter_type;
            v.velocity_matrix = s.velocity_matrix;
            v.vel_mod = s.velocity_matrix.evaluate_midi_velocity(v.velocity);
            v.pitch_attack = s.pitch_attack;
            v.pitch_decay = s.pitch_decay;
            v.pitch_sustain = s.pitch_sustain;
            v.pitch_release = s.pitch_release;
            v.pitch_env_amount = s.pitch_env_amount;
            v.mpe_bend_range = s.mpe_bend_range;
            v.mod_pressure_to_gain = s.mod_pressure_to_gain;
            v.mod_pressure_to_cutoff = s.mod_pressure_to_cutoff;
            v.mod_timbre_to_cutoff = s.mod_timbre_to_cutoff;
            v.glide = s.glide;
            v.vibrato_rate = s.vibrato_rate;
            v.vibrato_depth = s.vibrato_depth;
            v.vibrato_delay = s.vibrato_delay;
            v.pitch_drift = s.pitch_drift;
            v.stereo_spread = s.stereo_spread;
            v.slop = s.slop;
            v.osc_sync = s.osc_sync;
            v.fm_amount = s.fm_amount;
            let slop_pitch = v.slop_seeds.pitch_ratio(v.slop);
            let target_inc =
                v.base_phase_inc * s.pitch.max(0.0001) * v.pitch_bend_ratio * slop_pitch;
            v.target_phase_inc = target_inc;
        }
    }

    /// Initializes a newly triggered `PolyVoice` from `PolySynthState`, snapping parameter
    /// smoothers immediately to target values and optionally applying gentle portamento.
    pub fn init_from_state(
        &mut self,
        s: &super::state::PolySynthState,
        prev_phase_inc: Option<f32>,
    ) {
        self.update_params(s);
        if let Self::Oscillator(v) = self {
            v.phase_inc = v.target_phase_inc;
            v.unison_smoother.reset(s.unison);
            v.timbre_smoother.reset(s.timbre);
            v.osc_mix_smoother.reset(s.osc_mix);
            v.osc_detune_smoother.reset(s.osc_detune);
            if s.glide > 0.001
                && let Some(prev_inc) = prev_phase_inc
                && prev_inc > 0.0
                && v.target_phase_inc > 0.0
            {
                let ratio = prev_inc / v.target_phase_inc;
                if (0.70..=1.42).contains(&ratio) {
                    v.phase_inc = v.target_phase_inc + (prev_inc - v.target_phase_inc) * 0.38;
                }
            }
        }
    }

    /// Finds the `phase_inc` of the closest-pitched voice triggered strictly before `before_abs_sample`.
    #[must_use]
    pub fn closest_prior_phase_inc(
        voices: &[Option<Self>],
        target_inc: f32,
        before_abs_sample: i64,
    ) -> Option<f32> {
        let mut best: Option<(f32, f32)> = None;
        for voice in voices.iter().flatten() {
            if let Self::Oscillator(v) = voice
                && !v.is_finished()
                && v.trigger_abs_sample < before_abs_sample
            {
                let diff = (v.phase_inc - target_inc).abs();
                if best.is_none_or(|(b_diff, _)| diff < b_diff) {
                    best = Some((diff, v.phase_inc));
                }
            }
        }
        best.map(|(_, inc)| inc)
    }

    #[must_use]
    pub fn fundamental_hz(&self) -> f32 {
        match self {
            Self::Oscillator(v) => v.base_phase_inc * (1.0 / v.sample_rate_inv.max(1e-6)),
            _ => 220.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{sync::Arc, vec::Vec};

    use super::*;
    use crate::modules::poly_synth::state::PolySynthState;

    fn make_osc_voice() -> PolyVoice {
        PolyVoice::from_oscillator(OscillatorVoice::new(
            PolySynthPatch::Sine,
            440.0,
            1.0,
            44100.0,
        ))
    }

    #[test]
    fn test_oscillator_voice_is_not_finished_initially() {
        let voice = make_osc_voice();
        assert!(!voice.is_finished());
    }

    #[test]
    fn test_oscillator_voice_get_priority() {
        let voice = make_osc_voice();
        let priority = voice.get_priority();
        assert!(
            priority > 0.0,
            "Active oscillator voice should have positive priority"
        );
    }

    #[test]
    fn test_loading_voice_priority_is_zero() {
        let voice = PolyVoice::Loading(LoadingVoice::new(PolySynthPatch::Sine));
        assert_eq!(
            voice.get_priority(),
            0.0,
            "Loading voice should have zero priority"
        );
    }

    #[test]
    fn test_sample_voice_priority_is_zero() {
        let voice = PolyVoice::Sample(SampleVoice::new(Arc::new(Vec::new())));
        assert_eq!(
            voice.get_priority(),
            0.0,
            "Sample voice should have zero priority"
        );
    }

    #[test]
    fn test_trigger_release_on_oscillator() {
        let mut voice = make_osc_voice();
        voice.trigger_release();
        if let PolyVoice::Oscillator(ref osc) = voice {
            assert_eq!(
                osc.envelope.state,
                crate::dsp::envelope::EnvelopeState::Release,
            );
        } else {
            panic!("Expected Oscillator variant");
        }
    }

    #[test]
    fn test_trigger_release_fast_on_oscillator() {
        let mut voice = make_osc_voice();
        voice.trigger_release_fast();
        if let PolyVoice::Oscillator(ref osc) = voice {
            assert!(osc.is_fast_release);
        } else {
            panic!("Expected Oscillator variant");
        }
    }

    #[test]
    fn test_set_unison_on_oscillator() {
        let mut voice = make_osc_voice();
        voice.set_unison(0.75);
        if let PolyVoice::Oscillator(ref osc) = voice {
            assert_eq!(osc.unison, 0.75);
        } else {
            panic!("Expected Oscillator variant");
        }
    }

    #[test]
    fn test_set_unison_no_op_on_loading() {
        let mut voice = PolyVoice::Loading(LoadingVoice::new(PolySynthPatch::Sine));
        voice.set_unison(0.75);
    }

    #[test]
    fn test_update_params_copies_state() {
        let mut voice = make_osc_voice();
        let state = PolySynthState {
            cutoff: 5000.0,
            resonance: 0.8,
            glide: 0.3,
            unison: 0.5,
            ..PolySynthState::default()
        };

        voice.update_params(&state);

        if let PolyVoice::Oscillator(ref osc) = voice {
            assert_eq!(osc.cutoff, 5000.0);
            assert_eq!(osc.resonance, 0.8);
            assert_eq!(osc.glide, 0.3);
            assert_eq!(osc.unison, 0.5);
        } else {
            panic!("Expected Oscillator variant");
        }
    }

    #[test]
    fn test_set_modulation_no_op_on_loading() {
        let mut voice = PolyVoice::Loading(LoadingVoice::new(PolySynthPatch::Sine));
        voice.set_modulation(Some(0.5), Some(0.5), Some(0.5));
    }

    #[test]
    fn test_set_modulation_no_op_on_sample() {
        let mut voice = PolyVoice::Sample(SampleVoice::new(Arc::new(Vec::new())));
        voice.set_modulation(Some(0.5), Some(0.5), Some(0.5));
    }

    #[test]
    fn test_debug_format() {
        let voice = make_osc_voice();
        let debug_str = alloc::format!("{voice:?}");
        assert!(debug_str.contains("Oscillator"));
    }
}
