#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

pub mod oversample;
pub use oversample::VoiceOversampler2x;

use super::{
    ACOUSTIC_SATURATION_DRIVE, ACOUSTIC_SATURATION_MAKEUP, OscillatorVoice,
    PULSE_SATURATION_INPUT_HEADROOM, PULSE_SATURATION_OUTPUT_COMPENSATION, PolySynthPatch,
    VOICE_SATURATION_DRIVE, VOICE_SATURATION_INPUT_HEADROOM, VOICE_SATURATION_MAKEUP,
    VOICE_SATURATION_OUTPUT_COMPENSATION,
};
use crate::{
    dsp::{
        filter::BUTTERWORTH_Q,
        filter_diode::{DiodeLadderCoeffs, DiodeLadderKernel},
        filter_korg35::{Korg35Coeffs, Korg35Kernel, Korg35Mode},
        zdf_ladder::DEFAULT_BASS_COMP,
    },
    fast_math::FastMathExt,
};

/// Multi-mode per-voice filter topology for [`OscillatorVoice`].
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum PolySynthFilterType {
    #[default]
    SvfLp = 0,
    SvfHp = 1,
    SvfBp = 2,
    SvfNotch = 3,
    Ladder12 = 4,
    Ladder24 = 5,
    Korg35 = 6,
    Korg35Hp = 7,
    Diode = 8,
}

impl PolySynthFilterType {
    #[inline]
    #[must_use]
    pub const fn from_u8(val: u8) -> Self {
        match val {
            1 => Self::SvfHp,
            2 => Self::SvfBp,
            3 => Self::SvfNotch,
            4 => Self::Ladder12,
            5 => Self::Ladder24,
            6 => Self::Korg35,
            7 => Self::Korg35Hp,
            8 => Self::Diode,
            _ => Self::SvfLp,
        }
    }

    #[inline]
    #[must_use]
    pub const fn from_f32(val: f32) -> Self {
        Self::from_u8(val.clamp(0.0, 8.0) as u8)
    }

    #[inline]
    #[must_use]
    pub const fn to_f32(self) -> f32 {
        self as u8 as f32
    }
}

const DEFAULT_VOICE_SAMPLE_RATE_HZ: f32 = 48_000.0;
const DEFAULT_VOICE_SAMPLE_RATE_INV: f32 = 1.0 / DEFAULT_VOICE_SAMPLE_RATE_HZ;
pub(super) const MIN_SAMPLE_RATE_INV: f32 = 1.0e-6;
pub(super) const DEFAULT_TOPOLOGY_CUTOFF_HZ: f32 = 1_000.0;
const UNSET_BITS: u32 = u32::MAX;
const SVF_Q_QUAD_LINEAR: f32 = 1.5;
const SVF_Q_QUAD_DISC_BASE: f32 = SVF_Q_QUAD_LINEAR * SVF_Q_QUAD_LINEAR;
const SVF_Q_QUAD_DISC_SCALE: f32 = 4.0 * 5.8;
const SVF_Q_QUAD_DENOM_INV: f32 = 1.0 / (2.0 * 5.8);
const MAX_INVERTED_NORM_RES: f32 = 1.05;
pub const KORG35_VOICE_HEADROOM: f32 = 0.25;
const KORG35_VOICE_RESTORE: f32 = 4.0;
pub(super) const KORG35_GEO_DRIVE_GAIN: f32 = 1.8;
const KORG35_GEO_DRIVE_NORM: f32 = 0.45;
pub const DIODE_VOICE_HEADROOM: f32 = 0.25;
const DIODE_VOICE_RESTORE: f32 = 4.0;
pub(super) const DIODE_GEO_DRIVE_GAIN: f32 = 1.8;
const DIODE_GEO_DRIVE_NORM: f32 = 0.55;

/// Effective-drive thresholds above which a per-voice filter topology steps at `2.0 * sample_rate`.
///
/// Each value is the lowest drive at which 2× stepping measurably lowers folded aliasing below
/// 16 kHz on saw and sine notes from F#5 to C#7 at 48 kHz. Below it the 1× and 2× renders measure
/// the same, so the 1× path saves 45–80 % of the voice cost and keeps the flat 1× top end.
/// The SVF and diode waveshapers fold earliest; the Korg-35 and transistor ladder stay clean longer.
pub const SVF_OVERSAMPLE_DRIVE_MIN: f32 = 1.20;
/// See [`SVF_OVERSAMPLE_DRIVE_MIN`].
pub const DIODE_OVERSAMPLE_DRIVE_MIN: f32 = 1.20;
/// See [`SVF_OVERSAMPLE_DRIVE_MIN`].
pub const KORG35_OVERSAMPLE_DRIVE_MIN: f32 = 1.40;
/// See [`SVF_OVERSAMPLE_DRIVE_MIN`].
pub const LADDER_OVERSAMPLE_DRIVE_MIN: f32 = 1.55;

/// Hysteresis margin applied when releasing a voice from 2× half-band oversampling back to 1×.
///
/// Prevents rapid toggling when automated `drive` / `resonance` or MPE timbre hovers near
/// [`oversample_drive_min`].
pub const OVERSAMPLE_HYSTERESIS: f32 = 0.10;

/// Active per-voice filter oversampling state for hysteresis and click-free gate transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OversampleGateState {
    /// Voice has not yet processed a sample/sub-block (`NoteOn` initial state).
    #[default]
    Uninitialized,
    /// Running on the 1× base-rate fast path.
    Rate1x,
    /// Running on the 2× polyphase half-band IIR oversampled path.
    Rate2x,
}

/// Returns whether a voice currently in `current` should step at `2×` rate on the next sub-block,
/// applying [`OVERSAMPLE_HYSTERESIS`] when dropping back down to `1×`.
#[inline]
#[must_use]
pub const fn next_oversample_rate(
    current: OversampleGateState,
    filter_type: PolySynthFilterType,
    waveform: PolySynthPatch,
    current_timbre: f32,
    resonance: f32,
) -> bool {
    let eff = effective_nonlinear_filter_drive(filter_type, waveform, current_timbre, resonance);
    let threshold = oversample_drive_min(filter_type);
    match current {
        OversampleGateState::Uninitialized | OversampleGateState::Rate1x => eff > threshold,
        OversampleGateState::Rate2x => eff >= threshold - OVERSAMPLE_HYSTERESIS,
    }
}

/// Returns the effective-drive threshold above which `filter_type` engages 2× oversampling.
#[inline]
#[must_use]
pub const fn oversample_drive_min(filter_type: PolySynthFilterType) -> f32 {
    match filter_type {
        PolySynthFilterType::Ladder12 | PolySynthFilterType::Ladder24 => {
            LADDER_OVERSAMPLE_DRIVE_MIN
        }
        PolySynthFilterType::Korg35 | PolySynthFilterType::Korg35Hp => KORG35_OVERSAMPLE_DRIVE_MIN,
        PolySynthFilterType::Diode => DIODE_OVERSAMPLE_DRIVE_MIN,
        PolySynthFilterType::SvfLp
        | PolySynthFilterType::SvfHp
        | PolySynthFilterType::SvfBp
        | PolySynthFilterType::SvfNotch => SVF_OVERSAMPLE_DRIVE_MIN,
    }
}

/// Recovers normalized `resonance in [0.0, 1.05]` from a TPT SVF `Q` produced by [`resonance_to_svf_q`].
#[inline]
#[must_use]
fn svf_q_to_normalized_resonance(q: f32) -> f32 {
    if !q.is_finite() || q <= BUTTERWORTH_Q {
        return 0.0;
    }
    let delta_q = q - BUTTERWORTH_Q;
    let disc = SVF_Q_QUAD_DISC_SCALE.fast_mul_add(delta_q, SVF_Q_QUAD_DISC_BASE);
    ((libm::sqrtf(disc) - SVF_Q_QUAD_LINEAR) * SVF_Q_QUAD_DENOM_INV)
        .clamp(0.0, MAX_INVERTED_NORM_RES)
}

#[derive(Debug, Clone)]
pub struct VoiceSvfState {
    pub(crate) ic1eq: f32,
    pub(crate) ic2eq: f32,
    pub(crate) s3: f32,
    pub(crate) s4: f32,
    pub(crate) last_output: f32,
    pub(crate) last_filter_type: PolySynthFilterType,
    pub(crate) last_fc: f32,
    pub(crate) last_q: f32,
    pub(crate) sample_rate_inv: f32,
    pub(crate) ladder_last_fc: f32,
    pub(crate) ladder_last_q: f32,
    pub(crate) g: f32,
    pub(crate) k: f32,
    pub(crate) a1: f32,
    pub(crate) a2: f32,
    pub(crate) a3: f32,
    pub(crate) big_g: f32,
    pub(crate) inv_1pg: f32,
    pub(crate) big_g2: f32,
    pub(crate) big_g3: f32,
    pub(crate) big_g4: f32,
    pub(crate) norm_res: f32,
    pub(crate) korg35_kernel: Korg35Kernel,
    pub(crate) korg35_coeffs: Korg35Coeffs,
    pub(crate) korg35_cached_fc_bits: u32,
    pub(crate) korg35_cached_sr_inv_bits: u32,
    pub(crate) korg35_cached_q_bits: u32,
    pub(crate) korg35_cached_drive_bits: u32,
    pub(crate) korg35_cached_k: f32,
    pub(crate) korg35_cached_in_drive: f32,
    pub(crate) korg35_cached_out_norm: f32,
    pub(crate) diode_kernel: DiodeLadderKernel,
    pub(crate) diode_coeffs: DiodeLadderCoeffs,
    pub(crate) diode_cached_fc_bits: u32,
    pub(crate) diode_cached_sr_inv_bits: u32,
    pub(crate) diode_cached_q_bits: u32,
    pub(crate) diode_cached_drive_bits: u32,
    pub(crate) diode_cached_k: f32,
    pub(crate) diode_cached_in_drive: f32,
    pub(crate) diode_cached_out_norm: f32,
}

impl Default for VoiceSvfState {
    fn default() -> Self {
        Self {
            ic1eq: 0.0,
            ic2eq: 0.0,
            s3: 0.0,
            s4: 0.0,
            last_output: 0.0,
            last_filter_type: PolySynthFilterType::SvfLp,
            last_fc: -1.0,
            last_q: -1.0,
            sample_rate_inv: DEFAULT_VOICE_SAMPLE_RATE_INV,
            ladder_last_fc: -1.0,
            ladder_last_q: -1.0,
            g: 0.0,
            k: core::f32::consts::SQRT_2,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
            big_g: 0.0,
            inv_1pg: 1.0,
            big_g2: 0.0,
            big_g3: 0.0,
            big_g4: 0.0,
            norm_res: 0.0,
            korg35_kernel: Korg35Kernel::new(),
            korg35_coeffs: Korg35Coeffs::default(),
            korg35_cached_fc_bits: UNSET_BITS,
            korg35_cached_sr_inv_bits: UNSET_BITS,
            korg35_cached_q_bits: UNSET_BITS,
            korg35_cached_drive_bits: UNSET_BITS,
            korg35_cached_k: 0.0,
            korg35_cached_in_drive: 1.0,
            korg35_cached_out_norm: KORG35_VOICE_RESTORE,
            diode_kernel: DiodeLadderKernel::new(),
            diode_coeffs: DiodeLadderCoeffs::default(),
            diode_cached_fc_bits: UNSET_BITS,
            diode_cached_sr_inv_bits: UNSET_BITS,
            diode_cached_q_bits: UNSET_BITS,
            diode_cached_drive_bits: UNSET_BITS,
            diode_cached_k: 0.0,
            diode_cached_in_drive: 1.0,
            diode_cached_out_norm: DIODE_VOICE_RESTORE,
        }
    }
}

/// Numerical stability bound on per-voice TPT filter integrator states (`±64.0`).
pub const MAX_VOICE_FILTER_STATE_F32: f32 = 64.0;
pub(super) const SVF_Q_RESONANCE_SPAN_INV: f32 = 1.0 / 7.3;
pub(super) const LADDER_SELF_OSC_K: f32 = 4.08;
pub(super) const LADDER_NORM_RES_MAX: f32 = 1.05;
pub(super) const LADDER_MIN_FEEDBACK_K: f32 = 1e-6;
pub(super) const LADDER_MIN_SECH2: f32 = 1e-4;
pub(super) const LADDER_INPUT_HEADROOM: f32 = 0.5;
pub(super) const LADDER_HEADROOM_RESTORE: f32 = 2.0;
pub(super) const LADDER_PASSBAND_COMP: f32 = 0.36;
pub(super) const LADDER_GEO_DRIVE_GAIN: f32 = 1.5;
pub(super) const LADDER_GEO_DRIVE_NORM: f32 = 0.55;
pub(super) const MAX_LADDER_NYQUIST_RATIO: f32 = 0.42;
pub(super) const SVF_GEO_DRIVE_BOOST: f32 = 1.2;
const SVF_GEO_DRIVE_MAKEUP_DAMP: f32 = 0.35;
const LADDER_RES_FEEDBACK_DRIVE_WEIGHT: f32 = 0.90;

/// Maps normalized `current_timbre` (`PolySynth` `drive:` on `#saw`/`#triangle`/`#sine`)
/// to filter/waveshaper overdrive in `[0.0, 1.0]`, returning `0.0` for `#pulse` and acoustic patches.
#[inline]
#[must_use]
pub const fn geometric_drive(waveform: PolySynthPatch, current_timbre: f32) -> f32 {
    if matches!(
        waveform,
        PolySynthPatch::Saw
            | PolySynthPatch::Supersaw
            | PolySynthPatch::Triangle
            | PolySynthPatch::Sine
    ) {
        current_timbre.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Computes the effective nonlinear loop/waveshaper drive compared against [`oversample_drive_min`].
#[inline]
#[must_use]
pub const fn effective_nonlinear_filter_drive(
    filter_type: PolySynthFilterType,
    waveform: PolySynthPatch,
    current_timbre: f32,
    resonance: f32,
) -> f32 {
    let geo = geometric_drive(waveform, current_timbre);
    let res = resonance.clamp(0.0, 1.0);
    match filter_type {
        PolySynthFilterType::Ladder12 | PolySynthFilterType::Ladder24 => {
            1.0 + LADDER_GEO_DRIVE_GAIN * geo + LADDER_RES_FEEDBACK_DRIVE_WEIGHT * res
        }
        PolySynthFilterType::Korg35 | PolySynthFilterType::Korg35Hp => {
            1.0 + KORG35_GEO_DRIVE_GAIN * geo
        }
        PolySynthFilterType::Diode => 1.0 + DIODE_GEO_DRIVE_GAIN * geo,
        PolySynthFilterType::SvfLp
        | PolySynthFilterType::SvfHp
        | PolySynthFilterType::SvfBp
        | PolySynthFilterType::SvfNotch => 1.0 + SVF_GEO_DRIVE_BOOST * geo,
    }
}

#[cfg(test)]
#[inline]
#[must_use]
pub const fn should_oversample_nonlinear_filter(
    filter_type: PolySynthFilterType,
    waveform: PolySynthPatch,
    current_timbre: f32,
    resonance: f32,
) -> bool {
    effective_nonlinear_filter_drive(filter_type, waveform, current_timbre, resonance)
        > oversample_drive_min(filter_type)
}

impl VoiceSvfState {
    /// Resets all TPT SVF, transistor ladder, Korg-35, and Diode ladder integrator states to silence.
    #[inline]
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[inline]
    pub(crate) fn update_coeffs(&mut self, fc: f32, q: f32, sample_rate_inv: f32) {
        let sr_inv = sample_rate_inv.max(MIN_SAMPLE_RATE_INV);
        if fc != self.last_fc || q != self.last_q || sr_inv != self.sample_rate_inv {
            self.last_fc = fc;
            self.last_q = q;
            self.sample_rate_inv = sr_inv;
            let g = crate::fast_math::fast_tan_for_filter(fc, sr_inv);
            let k = 1.0 / q;
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;
            self.g = g;
            self.k = k;
            self.a1 = a1;
            self.a2 = a2;
            self.a3 = a3;
        }
    }

    #[inline]
    pub(crate) fn update_ladder_coeffs(&mut self, fc: f32, q: f32, sample_rate_inv: f32) {
        const MIN_LADDER_G: f32 = 1.0e-6;
        const MAX_LADDER_G: f32 = 20.0;
        let sr_inv = sample_rate_inv.max(MIN_SAMPLE_RATE_INV);
        if fc != self.ladder_last_fc || q != self.ladder_last_q || sr_inv != self.sample_rate_inv {
            self.ladder_last_fc = fc;
            self.ladder_last_q = q;
            self.sample_rate_inv = sr_inv;
            let fc_nyq_safe = fc.min(MAX_LADDER_NYQUIST_RATIO / sr_inv);
            let g_clamped = crate::fast_math::fast_tan_for_filter(fc_nyq_safe, sr_inv)
                .clamp(MIN_LADDER_G, MAX_LADDER_G);
            let inv_1pg = 1.0 / (1.0 + g_clamped);
            let big_g = g_clamped * inv_1pg;
            let big_g2 = big_g * big_g;
            self.inv_1pg = inv_1pg;
            self.big_g = big_g;
            self.big_g2 = big_g2;
            self.big_g3 = big_g2 * big_g;
            self.big_g4 = big_g2 * big_g2;
            self.norm_res = (q - BUTTERWORTH_Q) * SVF_Q_RESONANCE_SPAN_INV;
        }
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    pub(crate) fn refresh_korg35_q_drive_only(&mut self, q: f32, drive_f32: f32) {
        const MAX_KORG35_RES_NORM: f32 = 1.15;
        let q_bits = q.to_bits();
        let drive_bits = drive_f32.to_bits();
        if q_bits != self.korg35_cached_q_bits || drive_bits != self.korg35_cached_drive_bits {
            let res_norm = svf_q_to_normalized_resonance(q).clamp(0.0, MAX_KORG35_RES_NORM);
            self.korg35_cached_k = res_norm * crate::dsp::filter_korg35::SELF_OSC_KORG35_K;
            self.korg35_cached_in_drive = KORG35_GEO_DRIVE_GAIN.fast_mul_add(drive_f32, 1.0);
            self.korg35_cached_out_norm =
                KORG35_VOICE_RESTORE / KORG35_GEO_DRIVE_NORM.fast_mul_add(drive_f32, 1.0);
            self.korg35_cached_q_bits = q_bits;
            self.korg35_cached_drive_bits = drive_bits;
        }
        self.korg35_cached_fc_bits = UNSET_BITS;
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    pub(crate) fn refresh_diode_q_drive_only(&mut self, q: f32, drive_f32: f32) {
        self.refresh_diode_q_drive_cache(q, drive_f32);
        self.diode_cached_fc_bits = UNSET_BITS;
    }

    #[inline]
    pub(crate) fn refresh_korg35_coeffs(
        &mut self,
        fc: f32,
        q: f32,
        drive_f32: f32,
        sample_rate_inv: f32,
    ) {
        const MAX_KORG35_RES_NORM: f32 = 1.15;
        let sr_inv = sample_rate_inv.max(MIN_SAMPLE_RATE_INV);
        let q_bits = q.to_bits();
        let drive_bits = drive_f32.to_bits();
        if q_bits != self.korg35_cached_q_bits || drive_bits != self.korg35_cached_drive_bits {
            let res_norm = svf_q_to_normalized_resonance(q).clamp(0.0, MAX_KORG35_RES_NORM);
            self.korg35_cached_k = res_norm * crate::dsp::filter_korg35::SELF_OSC_KORG35_K;
            self.korg35_cached_in_drive = KORG35_GEO_DRIVE_GAIN.fast_mul_add(drive_f32, 1.0);
            self.korg35_cached_out_norm =
                KORG35_VOICE_RESTORE / KORG35_GEO_DRIVE_NORM.fast_mul_add(drive_f32, 1.0);
            self.korg35_cached_q_bits = q_bits;
            self.korg35_cached_drive_bits = drive_bits;
            self.korg35_cached_fc_bits = UNSET_BITS;
        }
        let fc_bits = fc.to_bits();
        let sr_inv_bits = sr_inv.to_bits();
        if fc_bits != self.korg35_cached_fc_bits || sr_inv_bits != self.korg35_cached_sr_inv_bits {
            self.korg35_coeffs = Korg35Coeffs::from_cutoff_k_inv_sr(
                fc,
                self.korg35_cached_k,
                self.korg35_cached_in_drive,
                sr_inv,
            );
            self.korg35_cached_fc_bits = fc_bits;
            self.korg35_cached_sr_inv_bits = sr_inv_bits;
        }
    }

    #[inline]
    fn refresh_diode_q_drive_cache(&mut self, q: f32, drive_f32: f32) {
        const MAX_DIODE_RES_NORM: f32 = 1.03;
        let q_bits = q.to_bits();
        let drive_bits = drive_f32.to_bits();
        if q_bits != self.diode_cached_q_bits || drive_bits != self.diode_cached_drive_bits {
            let res_norm = svf_q_to_normalized_resonance(q).clamp(0.0, MAX_DIODE_RES_NORM);
            self.diode_cached_k = res_norm * crate::dsp::filter_diode::SELF_OSC_DIODE_K;
            self.diode_cached_in_drive = DIODE_GEO_DRIVE_GAIN.fast_mul_add(drive_f32, 1.0);
            self.diode_cached_out_norm =
                DIODE_VOICE_RESTORE / DIODE_GEO_DRIVE_NORM.fast_mul_add(drive_f32, 1.0);
            self.diode_cached_q_bits = q_bits;
            self.diode_cached_drive_bits = drive_bits;
            self.diode_cached_fc_bits = UNSET_BITS;
        }
    }

    #[inline]
    pub(crate) fn refresh_diode_coeffs_block_8(
        &mut self,
        fc: f32,
        q: f32,
        drive_f32: f32,
        sample_rate_inv: f32,
    ) {
        let sr_inv = sample_rate_inv.max(MIN_SAMPLE_RATE_INV);
        self.refresh_diode_q_drive_cache(q, drive_f32);
        let fc_bits = fc.to_bits();
        let sr_inv_bits = sr_inv.to_bits();
        if fc_bits != self.diode_cached_fc_bits
            || sr_inv_bits != self.diode_cached_sr_inv_bits
            || !self.diode_coeffs.has_block_8_matrix()
        {
            self.diode_coeffs = DiodeLadderCoeffs::from_cutoff_k_inv_sr_block_8(
                fc,
                self.diode_cached_k,
                self.diode_cached_in_drive,
                DEFAULT_BASS_COMP,
                sr_inv,
            );
            self.diode_cached_fc_bits = fc_bits;
            self.diode_cached_sr_inv_bits = sr_inv_bits;
        }
    }

    #[inline]
    pub(crate) fn refresh_diode_coeffs(
        &mut self,
        fc: f32,
        q: f32,
        drive_f32: f32,
        sample_rate_inv: f32,
    ) {
        const HALF_COUPLE: f32 = 0.5;
        let sr_inv = sample_rate_inv.max(MIN_SAMPLE_RATE_INV);
        self.refresh_diode_q_drive_cache(q, drive_f32);
        let fc_bits = fc.to_bits();
        let sr_inv_bits = sr_inv.to_bits();
        if fc_bits != self.diode_cached_fc_bits || sr_inv_bits != self.diode_cached_sr_inv_bits {
            self.diode_coeffs = DiodeLadderCoeffs::from_cutoff_k_inv_sr(
                fc,
                self.diode_cached_k,
                self.diode_cached_in_drive,
                DEFAULT_BASS_COMP,
                sr_inv,
            );
            self.diode_cached_fc_bits = fc_bits;
            self.diode_cached_sr_inv_bits = sr_inv_bits;
        } else if self.diode_coeffs.gamma[1] == 0.0 {
            let inv_g = 1.0 / self.diode_coeffs.g1;
            self.diode_coeffs.gamma = [HALF_COUPLE * inv_g, inv_g, inv_g];
        }
    }

    #[inline]
    pub(crate) fn sync_topology(&mut self, filter_type: PolySynthFilterType) {
        if filter_type != self.last_filter_type {
            let y_prev = self
                .last_output
                .clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
            match filter_type {
                PolySynthFilterType::SvfLp
                | PolySynthFilterType::SvfHp
                | PolySynthFilterType::SvfBp
                | PolySynthFilterType::SvfNotch => {
                    self.ic1eq = 0.0;
                    self.ic2eq = y_prev;
                }
                PolySynthFilterType::Ladder12 | PolySynthFilterType::Ladder24 => {
                    self.ic1eq = y_prev;
                    self.ic2eq = y_prev;
                    self.s3 = y_prev;
                    self.s4 = y_prev;
                }
                PolySynthFilterType::Korg35 => {
                    let scaled = y_prev * KORG35_VOICE_HEADROOM;
                    self.korg35_kernel.s1 = scaled;
                    self.korg35_kernel.s2 = scaled;
                }
                PolySynthFilterType::Korg35Hp => {
                    self.korg35_kernel.reset();
                }
                PolySynthFilterType::Diode => {
                    let scaled = y_prev * DIODE_VOICE_HEADROOM;
                    self.diode_kernel.s1 = scaled;
                    self.diode_kernel.s2 = scaled;
                    self.diode_kernel.s3 = scaled;
                    self.diode_kernel.s4 = scaled;
                }
            }
            self.last_filter_type = filter_type;
        }
    }

    #[inline]
    pub(super) fn step_ladder_scalar(&mut self, v0: f32, is_12: bool, geo_drive: f32) -> f32 {
        if self.ladder_last_fc < 0.0
            || (self.last_fc > 0.0
                && (self.last_fc != self.ladder_last_fc || self.last_q != self.ladder_last_q))
        {
            let fc = if self.last_fc > 0.0 {
                self.last_fc
            } else {
                DEFAULT_TOPOLOGY_CUTOFF_HZ
            };
            let q = if self.last_q > 0.0 {
                self.last_q
            } else {
                BUTTERWORTH_Q
            };
            self.update_ladder_coeffs(fc, q, self.sample_rate_inv);
        }
        let big_g = self.big_g;
        let norm_res = self.norm_res.clamp(0.0, LADDER_NORM_RES_MAX);
        let k_lad = LADDER_SELF_OSC_K * norm_res;
        let in_scale = LADDER_INPUT_HEADROOM * (1.0 + LADDER_GEO_DRIVE_GAIN * geo_drive);
        let out_comp = LADDER_HEADROOM_RESTORE * (1.0 + LADDER_PASSBAND_COMP * k_lad)
            / (1.0 + LADDER_GEO_DRIVE_NORM * geo_drive);
        let v_in = v0 * in_scale;
        let u = if k_lad <= LADDER_MIN_FEEDBACK_K {
            crate::fast_math::fast_tanh(v_in)
        } else {
            let inv_1pg = self.inv_1pg;
            let big_g2 = self.big_g2;
            let big_g3 = self.big_g3;
            let big_g4 = self.big_g4;
            let sigma =
                (big_g3 * self.ic1eq + big_g2 * self.ic2eq + big_g * self.s3 + self.s4) * inv_1pg;
            let mut y4_est = (big_g4 * v_in + sigma) / (1.0 + k_lad * big_g4);
            let arg = v_in - k_lad * y4_est;
            let t = crate::fast_math::fast_tanh(arg);
            let sech2 = (1.0 - t * t).max(LADDER_MIN_SECH2);
            let f_val = big_g4 * t + sigma - y4_est;
            let df_val = -big_g4 * k_lad * sech2 - 1.0;
            y4_est -= f_val / df_val;
            crate::fast_math::fast_tanh(v_in - k_lad * y4_est)
        };
        let v_1 = (u - self.ic1eq) * big_g;
        let y1 = v_1 + self.ic1eq;
        self.ic1eq = (y1 + v_1).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);

        let v_2 = (y1 - self.ic2eq) * big_g;
        let y2 = v_2 + self.ic2eq;
        self.ic2eq = (y2 + v_2).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);

        let v_3 = (y2 - self.s3) * big_g;
        let y3 = v_3 + self.s3;
        self.s3 = (y3 + v_3).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);

        let v_4 = (y3 - self.s4) * big_g;
        let y4 = v_4 + self.s4;
        self.s4 = (y4 + v_4).clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);

        (if is_12 { y2 } else { y4 }) * out_comp
    }

    #[inline]
    fn step_korg35_delegated(&mut self, v0: f32, mode: Korg35Mode, geo_drive: f32) -> f32 {
        let fc = if self.last_fc > 0.0 {
            self.last_fc
        } else {
            DEFAULT_TOPOLOGY_CUTOFF_HZ
        };
        let q = if self.last_q > 0.0 {
            self.last_q
        } else {
            BUTTERWORTH_Q
        };
        let drive_f32 = geo_drive.clamp(0.0, 1.0);
        self.refresh_korg35_coeffs(fc, q, drive_f32, self.sample_rate_inv);
        let y = self.korg35_kernel.process_sample(
            v0 * KORG35_VOICE_HEADROOM,
            &self.korg35_coeffs,
            mode,
        );
        y * self.korg35_cached_out_norm
    }

    #[inline]
    fn step_diode_delegated(&mut self, v0: f32, geo_drive: f32) -> f32 {
        let fc = if self.last_fc > 0.0 {
            self.last_fc
        } else {
            DEFAULT_TOPOLOGY_CUTOFF_HZ
        };
        let q = if self.last_q > 0.0 {
            self.last_q
        } else {
            BUTTERWORTH_Q
        };
        let drive_f32 = geo_drive.clamp(0.0, 1.0);
        self.refresh_diode_coeffs(fc, q, drive_f32, self.sample_rate_inv);
        let y = self
            .diode_kernel
            .process_sample(v0 * DIODE_VOICE_HEADROOM, &self.diode_coeffs);
        y * self.diode_cached_out_norm
    }

    #[inline]
    pub(crate) fn step_topology(
        &mut self,
        v0: f32,
        filter_type: PolySynthFilterType,
        geo_drive: f32,
    ) -> f32 {
        self.sync_topology(filter_type);
        let out = match filter_type {
            PolySynthFilterType::SvfLp
            | PolySynthFilterType::SvfHp
            | PolySynthFilterType::SvfBp
            | PolySynthFilterType::SvfNotch => {
                let v3 = v0 - self.ic2eq;
                let v1 = self.a1 * self.ic1eq + self.a2 * v3;
                let v2 = self.ic2eq + self.a2 * self.ic1eq + self.a3 * v3;
                self.ic1eq = (2.0 * v1 - self.ic1eq)
                    .clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
                self.ic2eq = (2.0 * v2 - self.ic2eq)
                    .clamp(-MAX_VOICE_FILTER_STATE_F32, MAX_VOICE_FILTER_STATE_F32);
                match filter_type {
                    PolySynthFilterType::SvfHp => v0 - self.k * v1 - v2,
                    PolySynthFilterType::SvfBp => v1,
                    PolySynthFilterType::SvfNotch => v0 - self.k * v1,
                    _ => v2,
                }
            }
            PolySynthFilterType::Ladder12 => self.step_ladder_scalar(v0, true, geo_drive),
            PolySynthFilterType::Ladder24 => self.step_ladder_scalar(v0, false, geo_drive),
            PolySynthFilterType::Korg35 => {
                self.step_korg35_delegated(v0, Korg35Mode::LowPass12, geo_drive)
            }
            PolySynthFilterType::Korg35Hp => {
                self.step_korg35_delegated(v0, Korg35Mode::HighPass12, geo_drive)
            }
            PolySynthFilterType::Diode => self.step_diode_delegated(v0, geo_drive),
        };
        self.last_output = out;
        out
    }
}

impl OscillatorVoice {
    /// Selects the post-filter drive and makeup for this voice's patch and geometric `drive`/`timbre`.
    #[inline]
    #[must_use]
    pub(crate) fn saturation_curve(
        waveform: PolySynthPatch,
        unison: f32,
        current_timbre: f32,
    ) -> (f32, f32) {
        let (base_drive, base_makeup) = match waveform {
            PolySynthPatch::Saw
            | PolySynthPatch::Supersaw
            | PolySynthPatch::Pulse
            | PolySynthPatch::Triangle
            | PolySynthPatch::Sine => {
                if unison <= 0.0 {
                    (VOICE_SATURATION_DRIVE, VOICE_SATURATION_MAKEUP)
                } else {
                    let w = super::sub_oscillators::unison_crossfade_weight(unison);
                    (
                        VOICE_SATURATION_DRIVE
                            + (ACOUSTIC_SATURATION_DRIVE - VOICE_SATURATION_DRIVE) * w,
                        VOICE_SATURATION_MAKEUP
                            + (ACOUSTIC_SATURATION_MAKEUP - VOICE_SATURATION_MAKEUP) * w,
                    )
                }
            }
            _ => (ACOUSTIC_SATURATION_DRIVE, ACOUSTIC_SATURATION_MAKEUP),
        };
        let geo_drive = geometric_drive(waveform, current_timbre);
        if geo_drive > 0.0 {
            let damp = SVF_GEO_DRIVE_MAKEUP_DAMP * geo_drive;
            let d2 = damp * damp;
            let inv_damp = (1.0 - damp) * (1.0 + d2) * (1.0 + d2 * d2);
            (
                base_drive * SVF_GEO_DRIVE_BOOST.fast_mul_add(geo_drive, 1.0),
                base_makeup * inv_damp,
            )
        } else {
            (base_drive, base_makeup)
        }
    }

    #[inline]
    #[must_use]
    pub(crate) const fn saturation_headroom_pair(waveform: PolySynthPatch) -> (f32, f32) {
        if matches!(waveform, PolySynthPatch::Pulse) {
            (
                PULSE_SATURATION_INPUT_HEADROOM,
                PULSE_SATURATION_OUTPUT_COMPENSATION,
            )
        } else {
            (
                VOICE_SATURATION_INPUT_HEADROOM,
                VOICE_SATURATION_OUTPUT_COMPENSATION,
            )
        }
    }

    /// Patch-aware post-filter saturation.
    #[inline]
    #[must_use]
    pub(crate) fn saturate_voice(
        sample: f32,
        waveform: PolySynthPatch,
        unison: f32,
        current_timbre: f32,
    ) -> f32 {
        let (drive, makeup) = Self::saturation_curve(waveform, unison, current_timbre);
        let (in_headroom, out_comp) = Self::saturation_headroom_pair(waveform);
        crate::dsp::soft_clip(sample * drive * in_headroom) * (out_comp * makeup)
    }

    /// Applies the bitcrush (color) effect to a sample.
    #[inline]
    #[must_use]
    pub(crate) fn apply_color_scalar(sample: f32, color: f32) -> f32 {
        if color > 0.001 {
            let bits = (16.0_f32 - color * 14.0_f32).max(1.0);
            let levels = bits.fast_exp2();
            (sample * levels).fast_round() / levels
        } else {
            sample
        }
    }

    #[inline]
    #[must_use]
    pub(crate) fn subblock_mean_cutoff(fc_lanes: &[f32; 8]) -> f32 {
        const STEADY_EPSILON: f32 = 1.0e-4;
        const MEAN_W0: f32 = 0.25;
        const MEAN_W3: f32 = 0.4375;
        const MEAN_W7: f32 = 0.3125;
        if (fc_lanes[7] - fc_lanes[0]).abs() < STEADY_EPSILON
            && (fc_lanes[3] - fc_lanes[0]).abs() < STEADY_EPSILON
        {
            fc_lanes[0]
        } else {
            MEAN_W0 * fc_lanes[0] + MEAN_W3 * fc_lanes[3] + MEAN_W7 * fc_lanes[7]
        }
    }

    /// Applies the pure-`f32` multi-mode filter and saturation across an 8-sample scalar sub-block.
    #[cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]
    #[inline]
    pub(crate) fn apply_scalar_svf_filter_block_8(
        &mut self,
        osc_arr: &mut [f32; 8],
        fc_lanes: &[f32; 8],
        current_timbre: f32,
    ) {
        self.filter_and_saturate_block_8_mono(osc_arr, fc_lanes, current_timbre);
    }

    /// Applies the multi-mode filter across an 8-sample SIMD block (1× fast path or 2× oversampled).
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    pub(crate) fn apply_simd_svf_filter(
        &mut self,
        input: f32x8,
        fc_lanes: &[f32; 8],
        current_timbre: f32,
    ) -> f32x8 {
        let mut osc_arr: [f32; 8] = input.into();
        let next_2x = next_oversample_rate(
            self.oversample_gate_state,
            self.filter_type,
            self.waveform,
            current_timbre,
            self.resonance,
        );
        if next_2x || self.oversample_gate_state == OversampleGateState::Rate2x {
            self.filter_and_saturate_block_8_mono(&mut osc_arr, fc_lanes, current_timbre);
            return f32x8::from_array(osc_arr);
        }
        Self::filter_channel_block_8_1x(
            &mut self.svf_state,
            &mut self.prev_filter_input,
            &mut osc_arr,
            fc_lanes,
            (
                self.filter_type,
                self.waveform,
                self.resonance,
                self.sample_rate_inv,
                current_timbre,
            ),
        );
        let (drive, makeup) = Self::saturation_curve(self.waveform, self.unison, current_timbre);
        let (in_headroom, out_comp) = Self::saturation_headroom_pair(self.waveform);
        let out = crate::dsp::soft_clip_vec(
            f32x8::from_array(osc_arr) * f32x8::splat(drive * in_headroom),
        ) * f32x8::splat(out_comp * makeup);
        self.prev_filter_output = out.as_array()[7];
        self.oversample_gate_state = OversampleGateState::Rate1x;
        out
    }
}
