#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

mod lockstep;
#[cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]
mod scalar_block_8;
mod stereo_unison;

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
pub use lockstep::LockstepVoiceSubblock;
pub use stereo_unison::StereoBusSliceSpec;

use super::{
    super::super::voice::Voice, OscillatorVoice, SUBBLOCK_SAMPLES, advance_cont_phase_q53,
    cont_phase_frac_f32, sub_oscillators, sync_fm,
};
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use super::{SIMD_BLOCK_SAMPLES, advance_cont_phase_block_q53};
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use crate::fast_math::FastMathExt;
use crate::graph::ProcessContext;

pub(super) const DETUNE_ACTIVE_EPSILON: f32 = 1.0e-4;
pub(super) const DETUNE_FULL_BLEND_RATIO: f32 = 0.05;
pub(super) const DETUNE_MAX_TWIN_BLEND: f32 = 0.5;
pub(super) const MIX_ACTIVE_THRESHOLD: f32 = 0.001;

#[derive(Clone, Copy)]
pub(super) struct OscMixStep {
    pub eff_inc: f32,
    pub eff_timbre: f32,
    pub mix: f32,
    pub detune: f32,
    pub unison: f32,
    pub spread: f32,
    pub osc_sync: f32,
    pub fm_amount: f32,
    pub filter_env_level: f32,
    pub note_age_sec: f32,
    pub sample_rate: f32,
}

#[derive(Clone, Copy)]
pub(super) struct SubblockCutoffMod<'a> {
    pub pressure: f32,
    pub timbre: f32,
    pub note_age_sec: f32,
    pub cutoff_slice: Option<&'a [f32]>,
    pub cutoff_mod_slice: Option<&'a [f32]>,
    pub frame_offset: usize,
    pub i: usize,
}

impl OscillatorVoice {
    /// Returns whether this voice has active stereo unison (`unison > 0.0 && stereo_spread > 0.0`).
    #[inline]
    #[must_use]
    pub(crate) fn uses_true_stereo_unison(&self) -> bool {
        self.unison > 0.0 && self.stereo_spread > 0.0
    }

    #[inline]
    #[must_use]
    pub(super) fn fm_modulator_ratio(&self, detune: f32) -> f32 {
        if self.waveform_secondary.is_some() || detune.abs() > DETUNE_ACTIVE_EPSILON {
            sub_oscillators::secondary_ratio(detune)
        } else {
            sync_fm::DEFAULT_FM_MOD_RATIO
        }
    }

    /// Applies sample-rate-invariant portamento glide to the phase increment.
    #[inline]
    pub(super) fn apply_glide(&mut self) {
        const GLIDE_TIME_SCALE_SEC: f32 = 2000.0 / 44_100.0;
        const STOLEN_VOICE_DECLICK_SEC: f32 = 0.0008;
        if self.glide > 0.001 {
            let tau_samples = (self.glide * GLIDE_TIME_SCALE_SEC) / self.sample_rate_inv.max(1e-7);
            let rate = 1.0 / (tau_samples + 1.0);
            self.phase_inc += (self.target_phase_inc - self.phase_inc) * rate;
        } else if (self.target_phase_inc - self.phase_inc).abs() > 1e-9 {
            let tau_samples = STOLEN_VOICE_DECLICK_SEC / self.sample_rate_inv.max(1e-7);
            let rate = 1.0 / (tau_samples + 1.0);
            self.phase_inc += (self.target_phase_inc - self.phase_inc) * rate;
        } else {
            self.phase_inc = self.target_phase_inc;
        }
    }

    #[cfg(test)]
    pub(crate) fn process_scalar_sample(
        &mut self,
        output: &mut [f32],
        i: usize,
        current_abs_sample: i64,
        cutoff_slice: Option<&[f32]>,
        frame_offset: usize,
    ) {
        self.process_scalar_sample_with_mod(
            output,
            i,
            current_abs_sample,
            cutoff_slice,
            None,
            frame_offset,
        );
    }

    #[inline]
    fn blend_secondary_scalar(&mut self, osc_a: f32, step: OscMixStep) -> f32 {
        if let Some(wave_b_type) = self.waveform_secondary
            && step.mix > MIX_ACTIVE_THRESHOLD
        {
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let dt_b = (step.eff_inc * sec_ratio).abs();
            let (cont_phase_b, frac_phase_b) = self
                .sub_phases
                .next_secondary_precise(step.eff_inc, sec_ratio);
            let osc_b = Self::generate_waveform_scalar_with_frac(
                wave_b_type,
                (cont_phase_b, frac_phase_b),
                step.eff_timbre,
                dt_b,
                step.note_age_sec,
                step.sample_rate,
            );
            osc_a * (1.0 - step.mix) + osc_b * step.mix
        } else if step.detune.abs() > DETUNE_ACTIVE_EPSILON {
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let dt_b = (step.eff_inc * sec_ratio).abs();
            let (cont_phase_b, frac_phase_b) = self
                .sub_phases
                .next_secondary_precise(step.eff_inc, sec_ratio);
            let osc_b = Self::generate_unison_scalar_with_frac(
                self.waveform,
                (cont_phase_b, frac_phase_b),
                step.eff_timbre,
                dt_b,
                step.note_age_sec,
                step.sample_rate,
            );
            let detune_blend = (step.detune.abs() / DETUNE_FULL_BLEND_RATIO).clamp(0.0, 1.0)
                * DETUNE_MAX_TWIN_BLEND;
            osc_a * (1.0 - detune_blend) + osc_b * detune_blend
        } else {
            osc_a
        }
    }

    #[inline]
    pub(super) fn synthesize_center_scalar(&mut self, step: OscMixStep) -> f32 {
        let (cont_phase, frac_phase) = advance_cont_phase_q53(&mut self.cont_phase, step.eff_inc);
        let dt = step.eff_inc.abs();
        let fm_offset = if step.fm_amount > 0.0 {
            let mod_ratio = self.fm_modulator_ratio(step.detune);
            let mod_frac = self.sub_phases.next_fm_mod_frac(step.eff_inc, mod_ratio);
            sync_fm::compute_fm_phase_offset_scalar(step.fm_amount, mod_frac, dt)
        } else {
            0.0
        };

        let osc_a = if step.osc_sync > 0.0 {
            let env_sweep = if self.filter_env_amount.abs() > 1.0e-4 {
                step.filter_env_level
            } else {
                0.0
            };
            self.sync_state.step_sample(
                self.waveform,
                step.eff_inc,
                step.osc_sync,
                env_sweep,
                step.eff_timbre,
                fm_offset,
            )
        } else if self.waveform == super::PolySynthPatch::Piano && fm_offset == 0.0 {
            if dt >= crate::dsp::blep::BLEP_NYQUIST_PHASE_INC {
                0.0
            } else {
                super::piano_strings::piano_scalar_cached(
                    &mut self.piano_cache,
                    cont_phase,
                    step.eff_timbre,
                    self.phase_inc.abs(),
                    dt.max(crate::dsp::blep::BLEP_MIN_PHASE_INC),
                    step.note_age_sec,
                    step.sample_rate,
                )
            }
        } else {
            let eff_phases = if fm_offset == 0.0 {
                (cont_phase, frac_phase)
            } else {
                (
                    cont_phase + fm_offset,
                    sync_fm::wrap_unit_phase(frac_phase + fm_offset),
                )
            };
            Self::generate_waveform_scalar_with_frac(
                self.waveform,
                eff_phases,
                step.eff_timbre,
                dt,
                step.note_age_sec,
                step.sample_rate,
            )
        };
        self.blend_secondary_scalar(osc_a, step)
    }

    #[inline]
    pub(super) fn synthesize_unison_copies_scalar_n<const N: usize>(
        &mut self,
        step: OscMixStep,
        u_ratios: &[f32; N],
    ) -> [f32; N] {
        let waveform = self.waveform;
        let u_phases = self
            .sub_phases
            .next_unison_precise_n(step.eff_inc, u_ratios);
        let mut copies = core::array::from_fn(|copy| {
            let dt_u = (step.eff_inc * u_ratios[copy]).abs();
            Self::generate_unison_scalar_with_frac(
                waveform,
                u_phases[copy],
                step.eff_timbre,
                dt_u,
                step.note_age_sec,
                step.sample_rate,
            )
        });
        if let Some(wave_b_type) = self.waveform_secondary {
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let u_sec_phases =
                self.sub_phases
                    .next_unison_secondary_precise_n(step.eff_inc, u_ratios, sec_ratio);
            if step.mix > MIX_ACTIVE_THRESHOLD {
                let mix_a = 1.0 - step.mix;
                for copy in 0..N {
                    let dt_u_b = (step.eff_inc * u_ratios[copy] * sec_ratio).abs();
                    let osc_b = Self::generate_unison_scalar_with_frac(
                        wave_b_type,
                        u_sec_phases[copy],
                        step.eff_timbre,
                        dt_u_b,
                        step.note_age_sec,
                        step.sample_rate,
                    );
                    copies[copy] = copies[copy] * mix_a + osc_b * step.mix;
                }
            }
        }
        copies
    }

    #[inline]
    fn synthesize_scalar_oscillators(&mut self, step: OscMixStep) -> f32 {
        let mut osc = self.synthesize_center_scalar(step);
        if step.unison > 0.0 {
            osc = match self.effective_unison_mode() {
                sub_oscillators::UnisonMode::VintageEnsemble => {
                    let u_ratios = sub_oscillators::unison_ratios(step.unison);
                    let copies = self.synthesize_unison_copies_scalar_n(step, &u_ratios);
                    sub_oscillators::mix_unison(osc, copies, step.unison)
                }
                sub_oscillators::UnisonMode::FestivalSupersaw => {
                    let u_ratios = sub_oscillators::supersaw_ratios(step.unison);
                    let copies = self.synthesize_unison_copies_scalar_n(step, &u_ratios);
                    sub_oscillators::mix_supersaw(osc, copies, step.unison)
                }
            };
        }
        self.phase = cont_phase_frac_f32(self.cont_phase);
        osc
    }

    pub(crate) fn process_scalar_sample_with_mod(
        &mut self,
        output: &mut [f32],
        i: usize,
        current_abs_sample: i64,
        cutoff_slice: Option<&[f32]>,
        cutoff_mod_slice: Option<&[f32]>,
        frame_offset: usize,
    ) {
        let rel_abs_sample = (current_abs_sample + i as i64) - self.trigger_abs_sample;
        let note_age_sec = (rel_abs_sample.max(0) as f32) * self.sample_rate_inv;
        self.apply_glide();

        let pitch_env_level = self.pitch_envelope.process();
        let pitch_env_ratio = if self.pitch_env_amount == 0.0 {
            1.0
        } else {
            crate::fast_math::semitone_ratio(pitch_env_level * self.pitch_env_amount)
        };
        let effective_phase_inc = self.phase_inc
            * pitch_env_ratio
            * self.voice_acoustic_pitch_ratio(note_age_sec)
            * self.vibrato_ratio(note_age_sec);

        let current_timbre = (self.timbre_smoother.next_value() + self.mpe_timbre).clamp(0.0, 1.0);
        let eff_timbre = self.effective_timbre(current_timbre);
        let current_unison = self.unison_smoother.next_value();
        let current_mix = self.osc_mix_smoother.next_value();
        let current_detune = self.osc_detune_smoother.next_value();
        let current_pressure = self.pressure_smoother.next_value();
        let sample_rate = 1.0 / self.sample_rate_inv;

        let amp_level = if self.has_custom_amp_curve() {
            self.envelope.process();
            let lvl = self.amp_curve_envelope.process();
            self.envelope.current_level = lvl;
            if self.amp_curve_envelope.is_idle() {
                self.envelope.state = crate::dsp::envelope::EnvelopeState::Idle;
            }
            lvl
        } else {
            self.envelope.process()
        };
        let f_env_lvl = self.filter_envelope.process();

        let osc = self.synthesize_scalar_oscillators(OscMixStep {
            eff_inc: effective_phase_inc,
            eff_timbre,
            mix: current_mix,
            detune: current_detune,
            unison: current_unison,
            spread: self.stereo_spread,
            osc_sync: self.osc_sync,
            fm_amount: self.fm_amount,
            filter_env_level: f_env_lvl,
            note_age_sec,
            sample_rate,
        });

        let colored_sig = Self::apply_color_scalar(osc, self.color);
        let cutoff_auto = cutoff_slice.map_or(1.0, |slice| slice[frame_offset + i])
            * cutoff_mod_slice.map_or(1.0, |mod_s| mod_s[i]);
        let mpe_cutoff_mod = self.compute_mpe_cutoff_mod(current_pressure, current_timbre);
        let fc = self.effective_cutoff(mpe_cutoff_mod, cutoff_auto, note_age_sec);
        let q = crate::dsp::filter::resonance_to_svf_q(self.resonance);
        let filtered_sig = self.apply_svf_filter_scalar_with_timbre(
            colored_sig,
            fc,
            q,
            current_unison,
            current_timbre,
        );

        let mpe_gain_mod = 1.0 + current_pressure * self.mod_pressure_to_gain;
        output[i] = filtered_sig * amp_level * self.vel_mod.amp_gain * mpe_gain_mod;
    }

    #[cfg(all(test, feature = "simd", not(feature = "embedded-dsp")))]
    pub(super) fn process_simd_block(
        &mut self,
        output: &mut [f32],
        i: usize,
        current_abs_sample: i64,
        cutoff_slice: Option<&[f32]>,
        frame_offset: usize,
    ) -> usize {
        self.process_simd_block_with_mod(
            output,
            i,
            current_abs_sample,
            cutoff_slice,
            None,
            frame_offset,
        )
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    fn blend_secondary_simd(&mut self, osc_a: f32x8, step: OscMixStep) -> f32x8 {
        if let Some(wave_b_type) = self.waveform_secondary
            && step.mix > MIX_ACTIVE_THRESHOLD
        {
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let dt_b_simd = f32x8::splat((step.eff_inc * sec_ratio).abs());
            let (cont_phases_b, frac_phases_b) = self
                .sub_phases
                .next_secondary_block_precise(step.eff_inc, sec_ratio);
            let osc_b = Self::generate_waveform_simd_with_frac(
                wave_b_type,
                (&cont_phases_b, &frac_phases_b),
                step.eff_timbre,
                dt_b_simd,
                step.note_age_sec,
                step.sample_rate,
            );
            let mix_vec = f32x8::splat(step.mix);
            osc_a * (f32x8::ONE - mix_vec) + osc_b * mix_vec
        } else if step.detune.abs() > DETUNE_ACTIVE_EPSILON {
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let dt_b_simd = f32x8::splat((step.eff_inc * sec_ratio).abs());
            let (cont_phases_b, frac_phases_b) = self
                .sub_phases
                .next_secondary_block_precise(step.eff_inc, sec_ratio);
            let osc_b = Self::generate_unison_simd_with_frac(
                self.waveform,
                (&cont_phases_b, &frac_phases_b),
                step.eff_timbre,
                dt_b_simd,
                step.note_age_sec,
                step.sample_rate,
            );
            let detune_blend = f32x8::splat(
                (step.detune.abs() / DETUNE_FULL_BLEND_RATIO).clamp(0.0, 1.0)
                    * DETUNE_MAX_TWIN_BLEND,
            );
            osc_a * (f32x8::ONE - detune_blend) + osc_b * detune_blend
        } else {
            osc_a
        }
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    pub(super) fn synthesize_center_simd(
        &mut self,
        step: OscMixStep,
        rel_abs_sample: i64,
    ) -> f32x8 {
        let (cont_phases, frac_phases) =
            advance_cont_phase_block_q53(&mut self.cont_phase, step.eff_inc);
        self.phase = cont_phase_frac_f32(self.cont_phase);

        let dt_scalar = step.eff_inc.abs();
        let dt_simd = f32x8::splat(dt_scalar);
        let fm_offsets = if step.fm_amount > 0.0 {
            let mod_ratio = self.fm_modulator_ratio(step.detune);
            let mod_fracs = self
                .sub_phases
                .next_fm_mod_block_precise(step.eff_inc, mod_ratio);
            sync_fm::compute_fm_phase_offset_simd(step.fm_amount, mod_fracs, dt_scalar)
        } else {
            f32x8::ZERO
        };

        let osc_a = if step.osc_sync > 0.0 {
            let env_sweep = if self.filter_env_amount.abs() > 1.0e-4 {
                step.filter_env_level
            } else {
                0.0
            };
            let fm_arr = fm_offsets.to_array();
            let synced: [f32; 8] = core::array::from_fn(|lane| {
                self.sync_state.step_sample(
                    self.waveform,
                    step.eff_inc,
                    step.osc_sync,
                    env_sweep,
                    step.eff_timbre,
                    fm_arr[lane],
                )
            });
            f32x8::from_array(synced)
        } else if self.waveform == super::PolySynthPatch::Piano && step.fm_amount <= 0.0 {
            if dt_scalar >= crate::dsp::blep::BLEP_NYQUIST_PHASE_INC {
                f32x8::ZERO
            } else {
                super::piano_strings::piano_simd_cached(
                    &mut self.piano_cache,
                    cont_phases,
                    step.eff_timbre,
                    self.phase_inc.abs(),
                    dt_scalar.max(crate::dsp::blep::BLEP_MIN_PHASE_INC),
                    rel_abs_sample,
                    step.sample_rate,
                )
            }
        } else if step.fm_amount > 0.0 {
            let mod_cont = cont_phases + fm_offsets;
            let raw_frac = frac_phases + fm_offsets;
            let mod_frac = raw_frac - crate::fast_math::fast_floor_f32x8(raw_frac);
            Self::generate_waveform_simd_with_frac(
                self.waveform,
                (&mod_cont, &mod_frac),
                step.eff_timbre,
                dt_simd,
                step.note_age_sec,
                step.sample_rate,
            )
        } else {
            Self::generate_waveform_simd_with_frac(
                self.waveform,
                (&cont_phases, &frac_phases),
                step.eff_timbre,
                dt_simd,
                step.note_age_sec,
                step.sample_rate,
            )
        };
        self.blend_secondary_simd(osc_a, step)
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    pub(super) fn synthesize_unison_copies_simd_n<const N: usize>(
        &mut self,
        step: OscMixStep,
        u_ratios: &[f32; N],
    ) -> [f32x8; N] {
        let waveform = self.waveform;
        let u_phases = self
            .sub_phases
            .next_unison_block_precise_n(step.eff_inc, u_ratios);
        let mut copies = core::array::from_fn(|copy| {
            let dt_u_simd = f32x8::splat((step.eff_inc * u_ratios[copy]).abs());
            let (ref c_ph, ref f_ph) = u_phases[copy];
            Self::generate_unison_simd_with_frac(
                waveform,
                (c_ph, f_ph),
                step.eff_timbre,
                dt_u_simd,
                step.note_age_sec,
                step.sample_rate,
            )
        });
        if let Some(wave_b_type) = self.waveform_secondary {
            let sec_ratio = sub_oscillators::secondary_ratio(step.detune);
            let u_sec_phases = self.sub_phases.next_unison_secondary_block_precise_n(
                step.eff_inc,
                u_ratios,
                sec_ratio,
            );
            if step.mix > MIX_ACTIVE_THRESHOLD {
                let mix_a = f32x8::splat(1.0 - step.mix);
                let mix_b = f32x8::splat(step.mix);
                for copy in 0..N {
                    let dt_u_b = f32x8::splat((step.eff_inc * u_ratios[copy] * sec_ratio).abs());
                    let (ref c_ph_b, ref f_ph_b) = u_sec_phases[copy];
                    let osc_b = Self::generate_unison_simd_with_frac(
                        wave_b_type,
                        (c_ph_b, f_ph_b),
                        step.eff_timbre,
                        dt_u_b,
                        step.note_age_sec,
                        step.sample_rate,
                    );
                    copies[copy] = copies[copy] * mix_a + osc_b * mix_b;
                }
            }
        }
        copies
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    fn synthesize_simd_oscillators(&mut self, step: OscMixStep, rel_abs_sample: i64) -> f32x8 {
        let mut osc = self.synthesize_center_simd(step, rel_abs_sample);
        if step.unison > 0.0 {
            osc = match self.effective_unison_mode() {
                sub_oscillators::UnisonMode::VintageEnsemble => {
                    let u_ratios = sub_oscillators::unison_ratios(step.unison);
                    let copies = self.synthesize_unison_copies_simd_n(step, &u_ratios);
                    sub_oscillators::mix_unison_block(osc, copies, step.unison)
                }
                sub_oscillators::UnisonMode::FestivalSupersaw => {
                    let u_ratios = sub_oscillators::supersaw_ratios(step.unison);
                    let copies = self.synthesize_unison_copies_simd_n(step, &u_ratios);
                    sub_oscillators::mix_supersaw_block(osc, copies, step.unison)
                }
            };
        }
        osc
    }

    #[inline]
    pub(super) fn compute_subblock_fc_lanes(
        &self,
        f_env_arr: &[f32; SUBBLOCK_SAMPLES],
        mod_ctx: SubblockCutoffMod<'_>,
    ) -> [f32; SUBBLOCK_SAMPLES] {
        const ENV_STEADY_EPSILON: f32 = 1.0e-5;
        const ENV_MOD_ST_STEADY_EPSILON: f32 = 1.0e-3;
        const MEAN_W0: f32 = 0.25;
        const MEAN_W3: f32 = 0.4375;
        const MEAN_W7: f32 = 0.3125;
        const MID_AGE_SAMPLES: f32 = 3.5;

        let auto_at = |lane: usize| -> f32 {
            mod_ctx
                .cutoff_slice
                .map_or(1.0, |slice| slice[mod_ctx.frame_offset + mod_ctx.i + lane])
                * mod_ctx
                    .cutoff_mod_slice
                    .map_or(1.0, |mod_s| mod_s[mod_ctx.i + lane])
        };
        let (cutoff_auto_0, cutoff_auto_3, cutoff_auto_7) = (auto_at(0), auto_at(3), auto_at(7));
        if matches!(
            self.filter_type,
            super::PolySynthFilterType::Diode
                | super::PolySynthFilterType::Korg35
                | super::PolySynthFilterType::Korg35Hp
        ) {
            let env_mean = MEAN_W0 * f_env_arr[0] + MEAN_W3 * f_env_arr[3] + MEAN_W7 * f_env_arr[7];
            let auto_mean =
                MEAN_W0 * cutoff_auto_0 + MEAN_W3 * cutoff_auto_3 + MEAN_W7 * cutoff_auto_7;
            let mpe_mid =
                self.compute_mpe_cutoff_mod_for_level(env_mean, mod_ctx.pressure, mod_ctx.timbre);
            return [self.effective_cutoff(
                mpe_mid,
                auto_mean,
                mod_ctx.note_age_sec + MID_AGE_SAMPLES * self.sample_rate_inv,
            ); 8];
        }
        let mpe_0 =
            self.compute_mpe_cutoff_mod_for_level(f_env_arr[0], mod_ctx.pressure, mod_ctx.timbre);
        let fc_0 = self.effective_cutoff(mpe_0, cutoff_auto_0, mod_ctx.note_age_sec);
        let env_amt = self.filter_env_amount.abs();
        if (f_env_arr[7] - f_env_arr[0]).abs() * env_amt < ENV_MOD_ST_STEADY_EPSILON
            && (f_env_arr[3] - f_env_arr[0]).abs() * env_amt < ENV_MOD_ST_STEADY_EPSILON
            && (cutoff_auto_7 - cutoff_auto_0).abs() < ENV_STEADY_EPSILON
            && (cutoff_auto_3 - cutoff_auto_0).abs() < ENV_STEADY_EPSILON
        {
            return [fc_0; 8];
        }
        let mpe_3 =
            self.compute_mpe_cutoff_mod_for_level(f_env_arr[3], mod_ctx.pressure, mod_ctx.timbre);
        let mpe_7 =
            self.compute_mpe_cutoff_mod_for_level(f_env_arr[7], mod_ctx.pressure, mod_ctx.timbre);
        let fc_3 = self.effective_cutoff(
            mpe_3,
            cutoff_auto_3,
            mod_ctx.note_age_sec + 3.0 * self.sample_rate_inv,
        );
        let fc_7 = self.effective_cutoff(
            mpe_7,
            cutoff_auto_7,
            mod_ctx.note_age_sec + 7.0 * self.sample_rate_inv,
        );
        let step_0_3 = (fc_3 - fc_0) * (1.0 / 3.0);
        let step_3_7 = (fc_7 - fc_3) * 0.25;
        [
            fc_0,
            fc_0 + step_0_3,
            fc_0 + 2.0 * step_0_3,
            fc_3,
            fc_3 + step_3_7,
            fc_3 + 2.0 * step_3_7,
            fc_3 + 3.0 * step_3_7,
            fc_7,
        ]
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    pub(super) fn step_amp_env_simd(&mut self) -> f32x8 {
        if self.has_custom_amp_curve() {
            let _lite_vec = self.envelope.process_vector();
            let v = self.amp_curve_envelope.process_f32x8();
            self.envelope.current_level = self.amp_curve_envelope.current_level;
            if self.amp_curve_envelope.is_idle() {
                self.envelope.state = crate::dsp::envelope::EnvelopeState::Idle;
            }
            v
        } else {
            self.envelope.process_vector()
        }
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline(always)]
    pub(super) fn synthesize_pre_filter_simd_subblock(
        &mut self,
        i: usize,
        current_abs_sample: i64,
        cutoff_slice: Option<&[f32]>,
        cutoff_mod_slice: Option<&[f32]>,
        frame_offset: usize,
    ) -> (f32x8, [f32; 8], f32, f32x8) {
        const GLIDE_SETTLED_EPSILON: f32 = 1.0e-9;
        if self.glide > 0.001
            || (self.target_phase_inc - self.phase_inc).abs() > GLIDE_SETTLED_EPSILON
        {
            for _ in 0..SIMD_BLOCK_SAMPLES {
                self.apply_glide();
            }
        } else {
            self.phase_inc = self.target_phase_inc;
        }

        let rel_abs_sample = (current_abs_sample + i as i64) - self.trigger_abs_sample;
        let note_age_sec = (rel_abs_sample.max(0) as f32) * self.sample_rate_inv;
        let pitch_env_ratio = if self.pitch_env_amount == 0.0 {
            self.pitch_envelope.advance_n(SIMD_BLOCK_SAMPLES);
            1.0
        } else {
            let sum_level = self.pitch_envelope.process_vector().reduce_add();
            crate::fast_math::semitone_ratio(
                sum_level * (1.0 / (SIMD_BLOCK_SAMPLES as f32)) * self.pitch_env_amount,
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

        let f_env_arr: [f32; 8] = self.filter_envelope.process_f32x8().into();
        let osc = self.synthesize_simd_oscillators(
            OscMixStep {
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
                sample_rate: self.sample_rate_inv.recip(),
            },
            rel_abs_sample,
        );
        let env_vec = self.step_amp_env_simd();
        let colored_sig = if self.color > 0.001 {
            let levels = f32x8::splat((16.0_f32 - self.color * 14.0_f32).max(1.0).fast_exp2());
            (osc * levels).round_int().round_float() / levels
        } else {
            osc
        };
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
        let post_amp_vec = env_vec
            * f32x8::splat(
                self.vel_mod.amp_gain * (1.0 + current_pressure * self.mod_pressure_to_gain),
            );
        (colored_sig, fc_lanes, current_timbre, post_amp_vec)
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline(always)]
    pub(super) fn process_simd_block_with_mod(
        &mut self,
        output: &mut [f32],
        i: usize,
        current_abs_sample: i64,
        cutoff_slice: Option<&[f32]>,
        cutoff_mod_slice: Option<&[f32]>,
        frame_offset: usize,
    ) -> usize {
        let (colored_sig, fc_lanes, current_timbre, post_amp_vec) = self
            .synthesize_pre_filter_simd_subblock(
                i,
                current_abs_sample,
                cutoff_slice,
                cutoff_mod_slice,
                frame_offset,
            );
        let filtered_sig = self.apply_simd_svf_filter(colored_sig, &fc_lanes, current_timbre);
        let arr: [f32; 8] = (filtered_sig * post_amp_vec).into();
        output[i..i + 8].copy_from_slice(&arr);
        SIMD_BLOCK_SAMPLES
    }

    pub(crate) fn process_with_cutoff_mod(
        &mut self,
        output: &mut [f32],
        current_abs_sample: i64,
        context: &ProcessContext<'_>,
        frame_offset: usize,
        cutoff_mod_slice: Option<&[f32]>,
    ) {
        let (active, cutoff_slice) = self.prepare_for_block(context);
        if !active {
            output.fill(0.0);
            return;
        }
        let frames = output.len();
        let mut i = 0;
        while i < frames {
            if self.is_finished() {
                output[i..frames].fill(0.0);
                break;
            }
            let abs_i = current_abs_sample + i as i64;
            if abs_i < self.trigger_abs_sample {
                output[i] = 0.0;
                i += 1;
                continue;
            }
            let left = frames - i;
            if left >= SUBBLOCK_SAMPLES && (abs_i + 7) < self.trigger_abs_sample {
                output[i..i + SUBBLOCK_SAMPLES].fill(0.0);
                i += SUBBLOCK_SAMPLES;
                continue;
            }
            let smoothers_settled = self.unison_smoother.is_settled()
                && self.osc_mix_smoother.is_settled()
                && self.osc_detune_smoother.is_settled()
                && self.timbre_smoother.is_settled()
                && (self.target_phase_inc - self.phase_inc).abs() <= 1e-6;
            if left >= SUBBLOCK_SAMPLES && smoothers_settled {
                #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
                {
                    i += self.process_simd_block_with_mod(
                        output,
                        i,
                        current_abs_sample,
                        cutoff_slice,
                        cutoff_mod_slice,
                        frame_offset,
                    );
                }
                #[cfg(not(all(feature = "simd", not(feature = "embedded-dsp"))))]
                {
                    i += self.process_scalar_block_8_with_mod(
                        output,
                        i,
                        current_abs_sample,
                        cutoff_slice,
                        cutoff_mod_slice,
                        frame_offset,
                    );
                }
                continue;
            }
            self.process_scalar_sample_with_mod(
                output,
                i,
                current_abs_sample,
                cutoff_slice,
                cutoff_mod_slice,
                frame_offset,
            );
            i += 1;
        }
    }
}

impl Voice for OscillatorVoice {
    fn process(
        &mut self,
        output: &mut [f32],
        current_abs_sample: i64,
        context: &ProcessContext<'_>,
        frame_offset: usize,
    ) {
        self.process_with_cutoff_mod(output, current_abs_sample, context, frame_offset, None);
    }
    fn is_finished(&self) -> bool {
        if self.has_custom_amp_curve() {
            self.amp_curve_envelope.is_idle()
        } else {
            self.envelope.is_idle()
        }
    }
    fn advance_time(&mut self, frames: usize) {
        for _ in 0..frames {
            self.envelope.process();
            if self.has_custom_amp_curve() {
                self.amp_curve_envelope.process();
                self.envelope.current_level = self.amp_curve_envelope.current_level;
            }
            self.filter_envelope.process();
            self.pitch_envelope.process();
        }
    }
    fn set_modulation(
        &mut self,
        pitch_bend: Option<f32>,
        pressure: Option<f32>,
        timbre: Option<f32>,
    ) {
        if let Some(bend) = pitch_bend {
            let semitones = bend * self.mpe_bend_range;
            self.pitch_bend_ratio = crate::fast_math::semitone_ratio(semitones);
        }
        if let Some(p) = pressure {
            self.pressure = p;
            self.pressure_smoother.set_target(p);
        }
        if let Some(t) = timbre {
            self.mpe_timbre = t;
        }
    }
    fn trigger_release(&mut self) {
        self.envelope.release();
        self.amp_curve_envelope.release();
        self.filter_envelope.release();
        self.pitch_envelope.release();
    }
    fn trigger_release_fast(&mut self) {
        let sr = 1.0 / self.sample_rate_inv;
        self.envelope.force_release_fast(sr);
        self.amp_curve_envelope.force_release_fast(sr);
        self.filter_envelope.force_release_fast(sr);
        self.pitch_envelope.force_release_fast(sr);
        self.release = crate::constants::FAST_RELEASE_TIME;
        self.filter_release = crate::constants::FAST_RELEASE_TIME;
        self.is_fast_release = true;
    }
    fn get_priority(&self) -> f32 {
        let state_score = match self.envelope.state {
            crate::dsp::envelope::EnvelopeState::Idle => 0.0,
            crate::dsp::envelope::EnvelopeState::Release => 10.0,
            crate::dsp::envelope::EnvelopeState::Sustain => 100.0,
            crate::dsp::envelope::EnvelopeState::Decay => 200.0,
            crate::dsp::envelope::EnvelopeState::Attack => 1000.0,
        };
        state_score + self.envelope.current_level
    }
}
