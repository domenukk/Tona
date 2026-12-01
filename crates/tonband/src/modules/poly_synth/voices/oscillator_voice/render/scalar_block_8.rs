//! Pure-`f32` scalar 8-sample sub-block oscillator & filter rendering (`embedded-dsp` / `not(simd)`).

#![cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]

use super::{
    DETUNE_ACTIVE_EPSILON, DETUNE_FULL_BLEND_RATIO, DETUNE_MAX_TWIN_BLEND, MIX_ACTIVE_THRESHOLD,
    OscMixStep, SubblockCutoffMod,
};
use crate::{
    fast_math::FastMathExt,
    modules::poly_synth::voices::oscillator_voice::{
        OscillatorVoice, SUBBLOCK_SAMPLES, advance_cont_phase_scalar_block_8, cont_phase_frac_f32,
        sub_oscillators, sync_fm,
    },
};

impl OscillatorVoice {
    #[inline]
    fn blend_secondary_scalar_block_8(
        &mut self,
        osc_arr: &mut [f32; SUBBLOCK_SAMPLES],
        step: OscMixStep,
    ) {
        if let Some(wave_b_type) = self.waveform_secondary
            && step.mix > MIX_ACTIVE_THRESHOLD
        {
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let dt_b = (step.eff_inc * sec_ratio).abs();
            let (cont_b, frac_b) = self
                .sub_phases
                .next_secondary_scalar_block_8(step.eff_inc, sec_ratio);
            let dry = 1.0 - step.mix;
            for lane in 0..SUBBLOCK_SAMPLES {
                let osc_b = Self::generate_waveform_scalar_with_frac(
                    wave_b_type,
                    (cont_b[lane], frac_b[lane]),
                    step.eff_timbre,
                    dt_b,
                    step.note_age_sec,
                    step.sample_rate,
                );
                osc_arr[lane] = osc_arr[lane] * dry + osc_b * step.mix;
            }
        } else if step.detune.abs() > DETUNE_ACTIVE_EPSILON {
            let waveform = self.waveform;
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let dt_b = (step.eff_inc * sec_ratio).abs();
            let (cont_b, frac_b) = self
                .sub_phases
                .next_secondary_scalar_block_8(step.eff_inc, sec_ratio);
            let detune_blend = (step.detune.abs() / DETUNE_FULL_BLEND_RATIO).clamp(0.0, 1.0)
                * DETUNE_MAX_TWIN_BLEND;
            let dry = 1.0 - detune_blend;
            for lane in 0..SUBBLOCK_SAMPLES {
                let osc_b = Self::generate_unison_scalar_with_frac(
                    waveform,
                    (cont_b[lane], frac_b[lane]),
                    step.eff_timbre,
                    dt_b,
                    step.note_age_sec,
                    step.sample_rate,
                );
                osc_arr[lane] = osc_arr[lane] * dry + osc_b * detune_blend;
            }
        }
    }

    #[inline]
    pub(super) fn synthesize_center_scalar_block_8(
        &mut self,
        step: OscMixStep,
    ) -> [f32; SUBBLOCK_SAMPLES] {
        let (cont_phases, frac_phases) =
            advance_cont_phase_scalar_block_8(&mut self.cont_phase, step.eff_inc);
        self.phase = cont_phase_frac_f32(self.cont_phase);
        let dt = step.eff_inc.abs();
        let waveform = self.waveform;
        let fm_offsets = if step.fm_amount > 0.0 {
            let mod_ratio = self.fm_modulator_ratio(step.detune);
            let mod_fracs = self
                .sub_phases
                .next_fm_mod_scalar_block_8(step.eff_inc, mod_ratio);
            core::array::from_fn(|lane| {
                sync_fm::compute_fm_phase_offset_scalar(step.fm_amount, mod_fracs[lane], dt)
            })
        } else {
            [0.0; SUBBLOCK_SAMPLES]
        };

        let mut osc_arr = [0.0_f32; SUBBLOCK_SAMPLES];
        if step.osc_sync > 0.0 {
            let env_sweep = if self.filter_env_amount.abs() > 1.0e-4 {
                step.filter_env_level
            } else {
                0.0
            };
            for lane in 0..SUBBLOCK_SAMPLES {
                osc_arr[lane] = self.sync_state.step_sample(
                    waveform,
                    step.eff_inc,
                    step.osc_sync,
                    env_sweep,
                    step.eff_timbre,
                    fm_offsets[lane],
                );
            }
        } else if waveform == super::super::PolySynthPatch::Piano && step.fm_amount <= 0.0 {
            if dt < crate::dsp::blep::BLEP_NYQUIST_PHASE_INC {
                let dt_clamped = dt.max(crate::dsp::blep::BLEP_MIN_PHASE_INC);
                let nom_dt = self.phase_inc.abs();
                for lane in 0..SUBBLOCK_SAMPLES {
                    osc_arr[lane] = super::super::piano_strings::piano_scalar_cached(
                        &mut self.piano_cache,
                        cont_phases[lane],
                        step.eff_timbre,
                        nom_dt,
                        dt_clamped,
                        step.note_age_sec + (lane as f32) * self.sample_rate_inv,
                        step.sample_rate,
                    );
                }
            }
        } else {
            for lane in 0..SUBBLOCK_SAMPLES {
                let eff_phases = if fm_offsets[lane] == 0.0 {
                    (cont_phases[lane], frac_phases[lane])
                } else {
                    (
                        cont_phases[lane] + fm_offsets[lane],
                        sync_fm::wrap_unit_phase(frac_phases[lane] + fm_offsets[lane]),
                    )
                };
                osc_arr[lane] = Self::generate_waveform_scalar_with_frac(
                    waveform,
                    eff_phases,
                    step.eff_timbre,
                    dt,
                    step.note_age_sec,
                    step.sample_rate,
                );
            }
        }

        self.blend_secondary_scalar_block_8(&mut osc_arr, step);
        osc_arr
    }

    #[inline]
    fn mix_unison_copies_scalar_block_8_n<const N: usize>(
        &mut self,
        osc_arr: &mut [f32; SUBBLOCK_SAMPLES],
        step: OscMixStep,
        u_ratios: &[f32; N],
        mix_fn: fn(f32, [f32; N], f32) -> f32,
    ) {
        let waveform = self.waveform;
        let u_phases = self
            .sub_phases
            .next_unison_scalar_block_8_n(step.eff_inc, u_ratios);
        let sec_unison = self.waveform_secondary.map(|wave_b_type| {
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let phases_b = self.sub_phases.next_unison_secondary_scalar_block_8_n(
                step.eff_inc,
                u_ratios,
                sec_ratio,
            );
            (wave_b_type, sec_ratio, phases_b)
        });
        for (lane, osc_val) in osc_arr.iter_mut().enumerate().take(SUBBLOCK_SAMPLES) {
            let mut copies: [f32; N] = core::array::from_fn(|copy| {
                let dt_u = (step.eff_inc * u_ratios[copy]).abs();
                Self::generate_unison_scalar_with_frac(
                    waveform,
                    (u_phases[copy].0[lane], u_phases[copy].1[lane]),
                    step.eff_timbre,
                    dt_u,
                    step.note_age_sec,
                    step.sample_rate,
                )
            });
            if let Some((wave_b_type, sec_ratio, ref phases_b)) = sec_unison
                && step.mix > super::MIX_ACTIVE_THRESHOLD
            {
                let mix_a = 1.0 - step.mix;
                for copy in 0..N {
                    let dt_u_b = (step.eff_inc * u_ratios[copy] * sec_ratio).abs();
                    let osc_b = Self::generate_unison_scalar_with_frac(
                        wave_b_type,
                        (phases_b[copy].0[lane], phases_b[copy].1[lane]),
                        step.eff_timbre,
                        dt_u_b,
                        step.note_age_sec,
                        step.sample_rate,
                    );
                    copies[copy] = copies[copy] * mix_a + osc_b * step.mix;
                }
            }
            *osc_val = mix_fn(*osc_val, copies, step.unison);
        }
    }

    #[inline]
    fn synthesize_scalar_oscillators_block_8(
        &mut self,
        step: OscMixStep,
    ) -> [f32; SUBBLOCK_SAMPLES] {
        let mut osc_arr = self.synthesize_center_scalar_block_8(step);
        if step.unison > 0.0 {
            match self.effective_unison_mode() {
                sub_oscillators::UnisonMode::VintageEnsemble => {
                    let u_ratios = sub_oscillators::unison_ratios(step.unison);
                    self.mix_unison_copies_scalar_block_8_n(
                        &mut osc_arr,
                        step,
                        &u_ratios,
                        sub_oscillators::mix_unison,
                    );
                }
                sub_oscillators::UnisonMode::FestivalSupersaw => {
                    let u_ratios = sub_oscillators::supersaw_ratios(step.unison);
                    self.mix_unison_copies_scalar_block_8_n(
                        &mut osc_arr,
                        step,
                        &u_ratios,
                        sub_oscillators::mix_supersaw,
                    );
                }
            }
        }
        osc_arr
    }

    #[inline]
    fn step_amp_env_scalar_block_8(&mut self) -> [f32; SUBBLOCK_SAMPLES] {
        if self.has_custom_amp_curve() {
            for _ in 0..SUBBLOCK_SAMPLES {
                self.envelope.process();
            }
            let out = core::array::from_fn(|_| self.amp_curve_envelope.process());
            self.envelope.current_level = self.amp_curve_envelope.current_level;
            if self.amp_curve_envelope.is_idle() {
                self.envelope.state = crate::dsp::envelope::EnvelopeState::Idle;
            }
            out
        } else if self.envelope.state == crate::dsp::envelope::EnvelopeState::Sustain {
            self.envelope.current_level = self.envelope.sustain_level;
            [self.envelope.sustain_level; SUBBLOCK_SAMPLES]
        } else {
            core::array::from_fn(|_| self.envelope.process())
        }
    }

    #[inline]
    fn step_filter_env_scalar_block_8(&mut self) -> [f32; SUBBLOCK_SAMPLES] {
        if self.filter_env_amount.abs() <= 1.0e-7 {
            let mid = self.filter_envelope.process_subblock_8_midpoint();
            [mid; SUBBLOCK_SAMPLES]
        } else {
            match self.filter_envelope.stage {
                crate::dsp::envelope_dahdsr::DahdsrStage::Idle => [0.0; SUBBLOCK_SAMPLES],
                crate::dsp::envelope_dahdsr::DahdsrStage::Sustain => {
                    self.filter_envelope.current_level = self.filter_envelope.sustain_level;
                    [self.filter_envelope.sustain_level; SUBBLOCK_SAMPLES]
                }
                _ => core::array::from_fn(|_| self.filter_envelope.process()),
            }
        }
    }

    #[inline]
    pub(crate) fn process_scalar_block_8_with_mod(
        &mut self,
        output: &mut [f32],
        i: usize,
        current_abs_sample: i64,
        cutoff_slice: Option<&[f32]>,
        cutoff_mod_slice: Option<&[f32]>,
        frame_offset: usize,
    ) -> usize {
        const GLIDE_SETTLED_EPSILON: f32 = 1.0e-9;
        if self.glide > 0.001
            || (self.target_phase_inc - self.phase_inc).abs() > GLIDE_SETTLED_EPSILON
        {
            for _ in 0..SUBBLOCK_SAMPLES {
                self.apply_glide();
            }
        } else {
            self.phase_inc = self.target_phase_inc;
        }

        let rel_abs_sample = (current_abs_sample + i as i64) - self.trigger_abs_sample;
        let note_age_sec = (rel_abs_sample.max(0) as f32) * self.sample_rate_inv;

        let pitch_env_ratio = if self.pitch_env_amount == 0.0 {
            self.pitch_envelope.advance_n(SUBBLOCK_SAMPLES);
            1.0
        } else {
            let mut sum_level = 0.0_f32;
            for _ in 0..SUBBLOCK_SAMPLES {
                sum_level += self.pitch_envelope.process();
            }
            crate::fast_math::semitone_ratio(
                sum_level * (1.0 / (SUBBLOCK_SAMPLES as f32)) * self.pitch_env_amount,
            )
        };
        let eff_inc = self.phase_inc
            * pitch_env_ratio
            * self.voice_acoustic_pitch_ratio(note_age_sec)
            * self.vibrato_ratio(note_age_sec);

        let current_timbre = (self.timbre_smoother.next_value() + self.mpe_timbre).clamp(0.0, 1.0);
        let eff_timbre = self.effective_timbre(current_timbre);
        self.timbre_smoother.advance_by(7);
        let current_unison = self.unison_smoother.next_value();
        self.unison_smoother.advance_by(7);
        let current_mix = self.osc_mix_smoother.next_value();
        self.osc_mix_smoother.advance_by(7);
        let current_detune = self.osc_detune_smoother.next_value();
        self.osc_detune_smoother.advance_by(7);
        let current_pressure = self.pressure_smoother.next_value();
        self.pressure_smoother.advance_by(7);

        let f_env_arr = self.step_filter_env_scalar_block_8();
        let sample_rate = self.sample_rate_inv.recip();
        let mut sig_arr = self.synthesize_scalar_oscillators_block_8(OscMixStep {
            eff_inc,
            eff_timbre,
            mix: current_mix,
            detune: current_detune,
            unison: current_unison,
            spread: self.stereo_spread,
            osc_sync: self.osc_sync,
            fm_amount: self.fm_amount,
            filter_env_level: f_env_arr[3],
            note_age_sec,
            sample_rate,
        });
        let env_arr = self.step_amp_env_scalar_block_8();

        if self.color > 0.001 {
            let levels = (16.0_f32 - self.color * 14.0_f32).max(1.0).fast_exp2();
            let inv_levels = levels.recip();
            for s in &mut sig_arr {
                *s = (*s * levels).fast_round() * inv_levels;
            }
        }

        let fc_lanes = self.compute_subblock_fc_lanes(
            &f_env_arr,
            SubblockCutoffMod {
                pressure: current_pressure,
                timbre: current_timbre,
                note_age_sec,
                cutoff_slice,
                cutoff_mod_slice,
                frame_offset,
                i,
            },
        );
        self.apply_scalar_svf_filter_block_8(&mut sig_arr, &fc_lanes, current_timbre);

        let amp_scale =
            self.vel_mod.amp_gain * (1.0 + current_pressure * self.mod_pressure_to_gain);
        for lane in 0..SUBBLOCK_SAMPLES {
            output[i + lane] = sig_arr[lane] * (env_arr[lane] * amp_scale);
        }
        SUBBLOCK_SAMPLES
    }
}
