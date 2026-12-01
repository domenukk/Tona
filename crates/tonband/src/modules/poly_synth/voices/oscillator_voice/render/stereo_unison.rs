//! True equal-power stereo unison rendering (`unison > 0.0 && stereo_spread > 0.0`) directly
//! into the interleaved stereo output bus with zero scratch heap allocations.

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

use super::OscMixStep;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use super::SubblockCutoffMod;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use crate::fast_math::FastMathExt;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use crate::modules::poly_synth::voices::oscillator_voice::SUBBLOCK_SAMPLES;
use crate::{
    graph::{GraphParameterSmoother, ProcessContext, buffers::audio_buffer::stereo_balance_gains},
    modules::poly_synth::{
        voice::Voice,
        voices::oscillator_voice::{OscillatorVoice, cont_phase_frac_f32, sub_oscillators},
    },
};

const STEREO_CH: usize = 2;

#[derive(Debug, Clone, Copy)]
pub struct StereoBusSliceSpec<'a> {
    pub sub_len: usize,
    pub current_abs_sample: i64,
    pub frame_offset: usize,
    pub cutoff_mod_slice: Option<&'a [f32]>,
    pub headroom_gain: f32,
}

#[inline]
fn accumulate_stereo_frame(
    out_slice: &mut [f32],
    frame_idx: usize,
    (sig_l, sig_r): (f32, f32),
    scatter: &mut GraphParameterSmoother,
    headroom_gain: f32,
) {
    let pan = if scatter.is_settled() {
        scatter.current_value
    } else {
        scatter.next_value()
    };
    let (pan_l, pan_r) = stereo_balance_gains(pan);
    let base = frame_idx * STEREO_CH;
    out_slice[base] += sig_l * pan_l * headroom_gain;
    out_slice[base + 1] += sig_r * pan_r * headroom_gain;
}

impl OscillatorVoice {
    #[inline]
    fn synthesize_stereo_scalar_oscillators(&mut self, step: OscMixStep) -> (f32, f32) {
        let center = self.synthesize_center_scalar(step);
        let out_pair = if step.unison > 0.0 {
            match self.effective_unison_mode() {
                sub_oscillators::UnisonMode::VintageEnsemble => {
                    let u_ratios = sub_oscillators::unison_ratios(step.unison);
                    let copies = self.synthesize_unison_copies_scalar_n(step, &u_ratios);
                    sub_oscillators::mix_unison_stereo(center, copies, step.unison, step.spread)
                }
                sub_oscillators::UnisonMode::FestivalSupersaw => {
                    let u_ratios = sub_oscillators::supersaw_ratios(step.unison);
                    let copies = self.synthesize_unison_copies_scalar_n(step, &u_ratios);
                    sub_oscillators::mix_supersaw_stereo(center, copies, step.unison, step.spread)
                }
            }
        } else {
            (center, center)
        };
        self.phase = cont_phase_frac_f32(self.cont_phase);
        out_pair
    }

    fn process_stereo_scalar_sample_into_bus(
        &mut self,
        out_slice: &mut [f32],
        i: usize,
        cutoff_slice: Option<&[f32]>,
        spec: StereoBusSliceSpec<'_>,
        scatter: &mut GraphParameterSmoother,
    ) {
        let rel_abs_sample = (spec.current_abs_sample + i as i64) - self.trigger_abs_sample;
        let note_age_sec = (rel_abs_sample.max(0) as f32) * self.sample_rate_inv;
        self.apply_glide();

        let pitch_env_level = self.pitch_envelope.process();
        let pitch_env_ratio = if self.pitch_env_amount == 0.0 {
            1.0
        } else {
            crate::fast_math::semitone_ratio(pitch_env_level * self.pitch_env_amount)
        };
        let pitch_ratio = pitch_env_ratio
            * self.voice_acoustic_pitch_ratio(note_age_sec)
            * self.vibrato_ratio(note_age_sec);
        let effective_phase_inc = self.phase_inc * pitch_ratio;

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

        let (osc_l, osc_r) = self.synthesize_stereo_scalar_oscillators(OscMixStep {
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
        let col_l = Self::apply_color_scalar(osc_l, self.color);
        let col_r = Self::apply_color_scalar(osc_r, self.color);

        let cutoff_auto = cutoff_slice.map_or(1.0, |slice| slice[spec.frame_offset + i])
            * spec.cutoff_mod_slice.map_or(1.0, |mod_s| mod_s[i]);
        let mpe_cutoff_mod = self.compute_mpe_cutoff_mod(current_pressure, current_timbre);
        let fc = self.effective_cutoff(mpe_cutoff_mod, cutoff_auto, note_age_sec);
        let q = crate::dsp::filter::resonance_to_svf_q(self.resonance);
        let (flt_l, flt_r) = self.apply_svf_filter_stereo_scalar_with_timbre(
            (col_l, col_r),
            fc,
            q,
            current_unison,
            current_timbre,
        );
        let vca = amp_level
            * self.vel_mod.amp_gain
            * (1.0 + current_pressure * self.mod_pressure_to_gain);
        accumulate_stereo_frame(
            out_slice,
            i,
            (flt_l * vca, flt_r * vca),
            scatter,
            spec.headroom_gain,
        );
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    fn synthesize_stereo_simd_osc_pair(
        &mut self,
        step: OscMixStep,
        rel_abs_sample: i64,
    ) -> ([f32; 8], [f32; 8]) {
        let center_vec = self.synthesize_center_simd(step, rel_abs_sample);
        let (mut osc_l_vec, mut osc_r_vec) = if step.unison > 0.0 {
            match self.effective_unison_mode() {
                sub_oscillators::UnisonMode::VintageEnsemble => {
                    let u_ratios = sub_oscillators::unison_ratios(step.unison);
                    let copies = self.synthesize_unison_copies_simd_n(step, &u_ratios);
                    sub_oscillators::mix_unison_stereo_block(
                        center_vec,
                        copies,
                        step.unison,
                        step.spread,
                    )
                }
                sub_oscillators::UnisonMode::FestivalSupersaw => {
                    let u_ratios = sub_oscillators::supersaw_ratios(step.unison);
                    let copies = self.synthesize_unison_copies_simd_n(step, &u_ratios);
                    sub_oscillators::mix_supersaw_stereo_block(
                        center_vec,
                        copies,
                        step.unison,
                        step.spread,
                    )
                }
            }
        } else {
            (center_vec, center_vec)
        };
        if self.color > 0.001 {
            let levels = f32x8::splat((16.0_f32 - self.color * 14.0_f32).max(1.0).fast_exp2());
            osc_l_vec = (osc_l_vec * levels).round_int().round_float() / levels;
            osc_r_vec = (osc_r_vec * levels).round_int().round_float() / levels;
        }
        (osc_l_vec.to_array(), osc_r_vec.to_array())
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    fn process_stereo_simd_block_8_into_bus(
        &mut self,
        out_slice: &mut [f32],
        i: usize,
        cutoff_slice: Option<&[f32]>,
        spec: StereoBusSliceSpec<'_>,
        scatter: &mut GraphParameterSmoother,
    ) {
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
        let rel_abs_sample = (spec.current_abs_sample + i as i64) - self.trigger_abs_sample;
        let note_age_sec = (rel_abs_sample.max(0) as f32) * self.sample_rate_inv;

        let pitch_env_ratio = if self.pitch_env_amount == 0.0 {
            self.pitch_envelope.advance_n(SUBBLOCK_SAMPLES);
            1.0
        } else {
            let sum_level = self.pitch_envelope.process_vector().reduce_add();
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

        let f_env_arr: [f32; 8] = self.filter_envelope.process_f32x8().into();
        let step = OscMixStep {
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
        };
        let (mut left_arr, mut right_arr) =
            self.synthesize_stereo_simd_osc_pair(step, rel_abs_sample);

        let fc_lanes = self.compute_subblock_fc_lanes(
            &f_env_arr,
            SubblockCutoffMod {
                pressure: current_pressure,
                timbre: current_timbre,
                note_age_sec,
                cutoff_slice,
                cutoff_mod_slice: spec.cutoff_mod_slice,
                frame_offset: spec.frame_offset,
                i,
            },
        );
        self.filter_and_saturate_block_8_stereo(
            &mut left_arr,
            &mut right_arr,
            &fc_lanes,
            current_timbre,
        );
        let env_vec = self.step_amp_env_simd();
        let gain_arr = (env_vec
            * f32x8::splat(
                self.vel_mod.amp_gain * (1.0 + current_pressure * self.mod_pressure_to_gain),
            ))
        .to_array();

        for lane in 0..SUBBLOCK_SAMPLES {
            accumulate_stereo_frame(
                out_slice,
                i + lane,
                (
                    left_arr[lane] * gain_arr[lane],
                    right_arr[lane] * gain_arr[lane],
                ),
                scatter,
                spec.headroom_gain,
            );
        }
    }

    pub(crate) fn process_stereo_into_bus(
        &mut self,
        out_slice: &mut [f32],
        spec: StereoBusSliceSpec<'_>,
        context: &ProcessContext<'_>,
        scatter: &mut GraphParameterSmoother,
    ) {
        let (active, cutoff_slice) = self.prepare_for_block(context);
        if !active {
            return;
        }
        let frames = spec.sub_len;
        let mut i = 0;
        while i < frames {
            if self.is_finished() {
                break;
            }
            let abs_i = spec.current_abs_sample + i as i64;
            if abs_i < self.trigger_abs_sample {
                if !scatter.is_settled() {
                    scatter.advance_by(1);
                }
                i += 1;
                continue;
            }
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            {
                let left = frames - i;
                let smoothers_settled = self.unison_smoother.is_settled()
                    && self.osc_mix_smoother.is_settled()
                    && self.osc_detune_smoother.is_settled()
                    && self.timbre_smoother.is_settled()
                    && (self.target_phase_inc - self.phase_inc).abs() <= 1e-6;
                if left >= SUBBLOCK_SAMPLES && smoothers_settled {
                    self.process_stereo_simd_block_8_into_bus(
                        out_slice,
                        i,
                        cutoff_slice,
                        spec,
                        scatter,
                    );
                    i += SUBBLOCK_SAMPLES;
                    continue;
                }
            }
            self.process_stereo_scalar_sample_into_bus(out_slice, i, cutoff_slice, spec, scatter);
            i += 1;
        }
    }
}
