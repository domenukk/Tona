//! Block preparation and 8-voice lockstep SIMD sub-block generation for [`OscillatorVoice`].

use super::super::OscillatorVoice;
use crate::{graph::ProcessContext, modules::poly_synth::voice::Voice};

/// Pre-filter 8-sample payload for cross-voice `f32x8` lockstep Diode / Korg-35 / SVF filtering.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[derive(Debug, Clone, Copy)]
pub struct LockstepVoiceSubblock {
    pub raw_osc: [f32; 8],
    pub post_amp_gain: [f32; 8],
    pub sat_in_scale: f32,
    pub sat_out_scale: f32,
    pub filter_out_norm: f32,
    pub fc_sub: f32,
    pub k_param: f32,
    pub in_drive: f32,
    pub eff_sr_inv: f32,
}

impl OscillatorVoice {
    /// Initializes block-rate envelope and smoother rates, returning `(false, None)` if the voice is idle.
    pub(crate) fn prepare_for_block<'a>(
        &mut self,
        context: &'a ProcessContext<'a>,
    ) -> (bool, Option<&'a [f32]>) {
        if self.is_finished() {
            return (false, None);
        }
        if !self.has_custom_amp_curve()
            && self.envelope.current_level < 1e-6
            && self.envelope.state == crate::dsp::envelope::EnvelopeState::Release
        {
            self.envelope.state = crate::dsp::envelope::EnvelopeState::Idle;
            self.envelope.current_level = 0.0;
            return (false, None);
        }
        let sample_rate = 1.0 / self.sample_rate_inv;
        self.setup_envelopes(sample_rate);
        self.timbre_smoother.set_sample_rate(sample_rate);
        self.unison_smoother.set_sample_rate(sample_rate);
        self.pressure_smoother.set_sample_rate(sample_rate);
        self.osc_mix_smoother.set_sample_rate(sample_rate);
        self.osc_detune_smoother.set_sample_rate(sample_rate);
        if !self.cutoff_queried {
            self.cutoff_idx =
                context.get_parameter_index(&crate::data_model::ParameterId::Standard(
                    crate::data_model::StandardParameter::Cutoff,
                ));
            self.cutoff_queried = true;
        }
        (
            true,
            self.cutoff_idx
                .and_then(|idx| context.get_parameter_slice_by_idx(idx)),
        )
    }

    /// Returns whether this voice requires `2×` half-band oversampling on the next lockstep slice.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    #[must_use]
    pub(crate) fn wants_lockstep_oversample_2x(&self) -> bool {
        let eff_timbre = (self.timbre + self.mpe_timbre).clamp(0.0, 1.0);
        super::super::filter::next_oversample_rate(
            self.oversample_gate_state,
            self.filter_type,
            self.waveform,
            eff_timbre,
            self.resonance,
        )
    }

    /// Returns whether this voice can participate in 8-voice lockstep `f32x8` Diode/Korg-35/SVF filtering.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    #[must_use]
    pub(crate) fn is_simd_lockstep_eligible(&self, sub_abs_sample: i64) -> bool {
        if self.uses_true_stereo_unison() {
            return false;
        }
        let wants_2x = self.wants_lockstep_oversample_2x();
        // Mid-note 1× ↔ 2× transitions yield to the per-voice path for DC priming and the
        // 8-sample linear crossfade inside `filter_channel_block_8_with_gate`.
        let transitioning = matches!(
            (self.oversample_gate_state, wants_2x),
            (super::super::filter::OversampleGateState::Rate1x, true)
                | (super::super::filter::OversampleGateState::Rate2x, false)
        );
        if transitioning {
            return false;
        }
        let filter_ok = match self.filter_type {
            super::super::PolySynthFilterType::Diode
            | super::super::PolySynthFilterType::Korg35
            | super::super::PolySynthFilterType::Korg35Hp => true,
            super::super::PolySynthFilterType::SvfLp => self.filter_env_amount.abs() <= 1.0e-4,
            _ => false,
        };
        !self.is_finished()
            && sub_abs_sample >= self.trigger_abs_sample
            && filter_ok
            && self.unison_smoother.is_settled()
            && self.osc_mix_smoother.is_settled()
            && self.osc_detune_smoother.is_settled()
            && self.timbre_smoother.is_settled()
            && (self.target_phase_inc - self.phase_inc).abs() <= 1e-6
    }

    /// Synthesizes 8 pre-filter oscillator samples and refreshes this voice's lockstep filter coefficients.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    pub(crate) fn step_unfiltered_lockstep_subblock_8(
        &mut self,
        i: usize,
        current_abs_sample: i64,
        cutoff_slice: Option<&[f32]>,
        cutoff_mod_slice: Option<&[f32]>,
        frame_offset: usize,
    ) -> LockstepVoiceSubblock {
        if self.is_finished() {
            return LockstepVoiceSubblock {
                raw_osc: [0.0; 8],
                post_amp_gain: [0.0; 8],
                sat_in_scale: 1.0,
                sat_out_scale: 0.0,
                filter_out_norm: 0.0,
                fc_sub: 1_000.0,
                k_param: 0.0,
                in_drive: 1.0,
                eff_sr_inv: self.sample_rate_inv,
            };
        }
        let (colored_sig, fc_lanes, current_timbre, post_amp_vec) = self
            .synthesize_pre_filter_simd_subblock(
                i,
                current_abs_sample,
                cutoff_slice,
                cutoff_mod_slice,
                frame_offset,
            );
        let q = crate::dsp::filter::resonance_to_svf_q(self.resonance);
        let oversample_2x = super::super::filter::next_oversample_rate(
            self.oversample_gate_state,
            self.filter_type,
            self.waveform,
            current_timbre,
            self.resonance,
        );
        let eff_sr_inv = if oversample_2x {
            0.5 * self.sample_rate_inv
        } else {
            self.sample_rate_inv
        };
        let drive_f32 = super::super::filter::geometric_drive(self.waveform, current_timbre);
        let fc_sub = Self::subblock_mean_cutoff(&fc_lanes);
        self.svf_state.sync_topology(self.filter_type);
        let (filter_out_norm, k_param, in_drive) = match self.filter_type {
            super::super::PolySynthFilterType::Diode => {
                self.svf_state.refresh_diode_q_drive_only(q, drive_f32);
                (
                    self.svf_state.diode_cached_out_norm,
                    self.svf_state.diode_cached_k,
                    self.svf_state.diode_cached_in_drive,
                )
            }
            super::super::PolySynthFilterType::SvfLp => {
                self.svf_state.update_coeffs(fc_sub, q, eff_sr_inv);
                (1.0, 0.0, 1.0)
            }
            _ => {
                self.svf_state.refresh_korg35_q_drive_only(q, drive_f32);
                (
                    self.svf_state.korg35_cached_out_norm,
                    self.svf_state.korg35_cached_k,
                    self.svf_state.korg35_cached_in_drive,
                )
            }
        };
        self.svf_state.last_fc = fc_lanes[7];
        self.svf_state.last_q = q;
        self.svf_state.sample_rate_inv = eff_sr_inv;

        let (drive, makeup) = Self::saturation_curve(self.waveform, self.unison, current_timbre);
        let (in_headroom, out_comp) = Self::saturation_headroom_pair(self.waveform);
        LockstepVoiceSubblock {
            raw_osc: colored_sig.to_array(),
            post_amp_gain: post_amp_vec.to_array(),
            sat_in_scale: drive * in_headroom,
            sat_out_scale: out_comp * makeup,
            filter_out_norm,
            fc_sub,
            k_param,
            in_drive,
            eff_sr_inv,
        }
    }
}
