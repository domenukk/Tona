//! Analytical 2-sample `PolyBLEP` hard oscillator sync (`osc_sync: 0.0..=1.0`) and zero-mean
//! linear sinusoidal phase modulation (`fm_amount: 0.0..=1.0`) for [`super::OscillatorVoice`].

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

use super::PolySynthPatch;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use crate::fast_math::fast_sin_norm_f32x8;
use crate::fast_math::{FastMathExt, fast_sin_norm};

/// Maximum phase modulation peak deviation in cycles at `fm_amount = 1.0` (`~3.9 rad` PM index).
pub const MAX_FM_INDEX_CYCLES: f32 = 0.62;
/// Maximum slave-to-master hard-sync frequency offset at `osc_sync = 1.0` (`slave = master * (1 + 3 * sync)`).
pub const MAX_OSC_SYNC_RATIO_SPAN: f32 = 3.0;
/// Additional smooth slave sweep from active filter envelope when `filter_env_amount != 0`.
const SYNC_FILTER_ENV_SWEEP: f32 = 0.75;
/// Default modulator-to-carrier harmonic ratio when `osc_detune == 0` and no secondary patch is set.
pub const DEFAULT_FM_MOD_RATIO: f32 = 2.0;

const MAX_SYNC_SLAVE_DT: f32 = 0.47;
const MIN_SYNC_MASTER_DT: f32 = 1.0e-7;
const FM_NYQUIST_START_DT: f32 = 0.22;
const FM_NYQUIST_ROLLOFF_SLOPE: f32 = 6.0;
const HALF: f32 = 0.5;

#[inline]
#[must_use]
pub fn wrap_unit_phase(phase: f32) -> f32 {
    phase - phase.fast_floor()
}

/// Computes the zero-mean sinusoidal linear PM phase offset (in cycles) for `fm_amount` (`0.0..=1.0`).
#[inline]
#[must_use]
pub fn compute_fm_phase_offset_scalar(fm_amount: f32, mod_frac_phase: f32, dt: f32) -> f32 {
    if !fm_amount.is_finite() || fm_amount <= 0.0 {
        return 0.0;
    }
    let nyq_scale = if dt <= FM_NYQUIST_START_DT {
        1.0
    } else {
        (1.0 - (dt - FM_NYQUIST_START_DT) * FM_NYQUIST_ROLLOFF_SLOPE).clamp(0.0, 1.0)
    };
    let index_cycles = fm_amount.clamp(0.0, 1.0) * MAX_FM_INDEX_CYCLES * nyq_scale;
    index_cycles * fast_sin_norm(mod_frac_phase)
}

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
#[must_use]
pub fn compute_fm_phase_offset_simd(
    fm_amount: f32,
    mod_frac_phases: f32x8,
    dt_scalar: f32,
) -> f32x8 {
    if !fm_amount.is_finite() || fm_amount <= 0.0 {
        return f32x8::ZERO;
    }
    let nyq_scale = if dt_scalar <= FM_NYQUIST_START_DT {
        1.0
    } else {
        (1.0 - (dt_scalar - FM_NYQUIST_START_DT) * FM_NYQUIST_ROLLOFF_SLOPE).clamp(0.0, 1.0)
    };
    let index_cycles = fm_amount.clamp(0.0, 1.0) * MAX_FM_INDEX_CYCLES * nyq_scale;
    fast_sin_norm_f32x8(mod_frac_phases) * f32x8::splat(index_cycles)
}

#[inline]
#[must_use]
fn eval_naive_sync_wave(patch: PolySynthPatch, phase_raw: f32, timbre: f32) -> f32 {
    let p = wrap_unit_phase(phase_raw);
    match patch {
        PolySynthPatch::Sine => fast_sin_norm(p),
        PolySynthPatch::Triangle => {
            if p < HALF {
                4.0 * p - 1.0
            } else {
                3.0 - 4.0 * p
            }
        }
        PolySynthPatch::Pulse => {
            let duty = (0.5 + timbre * 0.4).clamp(0.05, 0.95);
            let raw = if p < duty { 1.0 } else { -1.0 };
            raw - (2.0 * duty - 1.0)
        }
        _ => 2.0 * p - 1.0,
    }
}

#[inline]
fn add_two_sample_blep(step_amp: f32, t_frac: f32, cur_out: &mut f32, next_corr: &mut f32) {
    let tf = t_frac.clamp(0.0, 1.0);
    let one_minus_tf = 1.0 - tf;
    *cur_out += HALF * step_amp * tf * tf;
    *next_corr -= HALF * step_amp * one_minus_tf * one_minus_tf;
}

/// Per-voice master/slave phase & 2-sample `PolyBLEP` delay cell for click-free hard `osc_sync`.
#[derive(Debug, Clone, Copy, Default)]
pub struct HardSyncState {
    pub master_phase: f32,
    pub slave_phase: f32,
    pub z0: f32,
    pub initialized: bool,
}

impl HardSyncState {
    #[inline]
    pub fn reset(&mut self, start_phase: f32) {
        let p = wrap_unit_phase(start_phase);
        self.master_phase = p;
        self.slave_phase = p;
        self.z0 = 0.0;
        self.initialized = false;
    }

    #[inline]
    fn step_slave_internal_wraps(
        patch: PolySynthPatch,
        s_start: f32,
        s_end: f32,
        slave_dt: f32,
        timbre: f32,
        span_offset_from_end: f32,
        (cur_out, next_corr): (&mut f32, &mut f32),
    ) {
        if slave_dt <= MIN_SYNC_MASTER_DT {
            return;
        }
        if matches!(patch, PolySynthPatch::Pulse) {
            let duty = (0.5 + timbre * 0.4).clamp(0.05, 0.95);
            if s_start < duty && s_end >= duty {
                let t_after_fall = (s_end - duty) / slave_dt + span_offset_from_end;
                add_two_sample_blep(-2.0, t_after_fall, cur_out, next_corr);
            }
            if s_end >= 1.0 {
                let t_after_rise = (s_end - 1.0) / slave_dt + span_offset_from_end;
                add_two_sample_blep(2.0, t_after_rise, cur_out, next_corr);
                let wrapped = s_end - 1.0;
                if wrapped >= duty {
                    let t_after_fall2 = (wrapped - duty) / slave_dt + span_offset_from_end;
                    add_two_sample_blep(-2.0, t_after_fall2, cur_out, next_corr);
                }
            }
        } else if !matches!(patch, PolySynthPatch::Sine | PolySynthPatch::Triangle) && s_end >= 1.0
        {
            let max_wraps = (crate::fast_math::floor_f32(s_end) as u32).min(4);
            for wrap_idx in 1..=max_wraps {
                let t_after = (s_end - (wrap_idx as f32)) / slave_dt + span_offset_from_end;
                add_two_sample_blep(-2.0, t_after, cur_out, next_corr);
            }
        }
    }

    /// Advances the master (`master_dt`) and synced slave (`master_dt * (1 + 3 * osc_sync)`)
    /// by one sample, applying analytical 2-sample `PolyBLEP` anti-aliasing at both slave wraps
    /// and master hard-sync resets.
    #[inline]
    pub fn step_sample(
        &mut self,
        patch: PolySynthPatch,
        master_dt_raw: f32,
        osc_sync: f32,
        filter_env_mod: f32,
        timbre: f32,
        fm_offset: f32,
    ) -> f32 {
        let master_dt = master_dt_raw.abs().max(MIN_SYNC_MASTER_DT);
        if master_dt >= crate::dsp::blep::BLEP_NYQUIST_PHASE_INC {
            return 0.0;
        }
        let sync_amt = osc_sync.clamp(0.0, 1.0);
        let ratio = 1.0
            + sync_amt
                * (MAX_OSC_SYNC_RATIO_SPAN
                    + SYNC_FILTER_ENV_SWEEP * filter_env_mod.clamp(0.0, 1.0));
        let slave_dt = (master_dt * ratio).min(MAX_SYNC_SLAVE_DT);

        if !self.initialized {
            self.z0 = eval_naive_sync_wave(patch, self.slave_phase + fm_offset, timbre);
            self.initialized = true;
        }
        let mut cur_out = self.z0;
        let mut next_corr = 0.0_f32;

        let m_unwrapped = self.master_phase + master_dt;
        if m_unwrapped >= 1.0 {
            let t_frac = ((m_unwrapped - 1.0) / master_dt).clamp(0.0, 1.0);
            let pre_master_frac = 1.0 - t_frac;
            let s_at_wrap = self.slave_phase + pre_master_frac * slave_dt;
            Self::step_slave_internal_wraps(
                patch,
                self.slave_phase,
                s_at_wrap,
                slave_dt,
                timbre,
                t_frac,
                (&mut cur_out, &mut next_corr),
            );

            let s_before_reset = wrap_unit_phase(s_at_wrap);
            let y_before = eval_naive_sync_wave(patch, s_before_reset + fm_offset, timbre);
            let y_after = eval_naive_sync_wave(patch, fm_offset, timbre);
            let step_amplitude = y_after - y_before;
            add_two_sample_blep(step_amplitude, t_frac, &mut cur_out, &mut next_corr);

            let s_after_wrap = t_frac * slave_dt;
            Self::step_slave_internal_wraps(
                patch,
                0.0,
                s_after_wrap,
                slave_dt,
                timbre,
                0.0,
                (&mut cur_out, &mut next_corr),
            );
            self.master_phase = wrap_unit_phase(m_unwrapped);
            self.slave_phase = wrap_unit_phase(s_after_wrap);
        } else {
            let s_unwrapped = self.slave_phase + slave_dt;
            Self::step_slave_internal_wraps(
                patch,
                self.slave_phase,
                s_unwrapped,
                slave_dt,
                timbre,
                0.0,
                (&mut cur_out, &mut next_corr),
            );
            self.master_phase = m_unwrapped;
            self.slave_phase = wrap_unit_phase(s_unwrapped);
        }

        self.z0 = eval_naive_sync_wave(patch, self.slave_phase + fm_offset, timbre) + next_corr;
        cur_out
    }
}
