//! Free-running phase accumulators for the detuned secondary oscillator, FM modulator,
//! 5-voice vintage analog ensemble unison (`1 + 4` copies), and opt-in 7-voice festival
//! supersaw unison (`1 + 6` copies).
//!
//! Every sub-oscillator integrates its own frequency (`phase_inc * ratio`) and wraps on its own.

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

#[cfg(test)]
use super::advance_cont_phase;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use super::advance_cont_phase_block_q53;
use super::{PolySynthPatch, advance_cont_phase_q53, cycles_f32_to_q11_53};
#[cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]
use super::{SUBBLOCK_SAMPLES, advance_cont_phase_scalar_block_8};
use crate::{fast_math::FastMathExt, graph::buffers::audio_buffer::stereo_balance_gains};

/// Unison voice-stack voicing mode for [`super::OscillatorVoice`].
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum UnisonMode {
    /// Classic 5-voice (`1 + 4`) vintage analog ensemble (`±14.6` cents max, warm center focus).
    #[default]
    VintageEnsemble = 0,
    /// Wide 7-voice (`1 + 6`) festival supersaw (`±32–38` cents outer spread, balanced side power).
    FestivalSupersaw = 1,
}

impl UnisonMode {
    /// Resolves [`UnisonMode`] from raw `u8` parameter value.
    #[inline]
    #[must_use]
    pub const fn from_u8(val: u8) -> Self {
        match val {
            1 => Self::FestivalSupersaw,
            _ => Self::VintageEnsemble,
        }
    }

    /// Resolves [`UnisonMode`] from control `f32` value.
    #[inline]
    #[must_use]
    pub const fn from_f32(val: f32) -> Self {
        if val >= 0.5 {
            Self::FestivalSupersaw
        } else {
            Self::VintageEnsemble
        }
    }

    /// Returns control `f32` representation (`0.0` or `1.0`).
    #[inline]
    #[must_use]
    pub const fn to_f32(self) -> f32 {
        self as u8 as f32
    }

    /// Resolves effective unison voicing from patch (`#supersaw` opts in automatically) or explicit mode.
    #[inline]
    #[must_use]
    pub const fn effective(patch: PolySynthPatch, configured: Self) -> Self {
        if matches!(patch, PolySynthPatch::Supersaw) {
            Self::FestivalSupersaw
        } else {
            configured
        }
    }
}

/// Detuned unison copies layered around the main oscillator in [`UnisonMode::VintageEnsemble`].
pub(super) const UNISON_COPY_COUNT: usize = 4;
/// Detuned unison copies layered around the main oscillator in [`UnisonMode::FestivalSupersaw`].
pub(super) const SUPERSAW_COPY_COUNT: usize = 6;
/// Fractional detune per unit of `unison` (`0.75%` at `unison = 1`) for [`UnisonMode::VintageEnsemble`].
const UNISON_SPREAD_PER_UNIT: f32 = 0.0075;
/// Fractional detune per unit of `unison` (`2.15%` -> `±37.4 cents` at `1.0`, `±33.0 cents` at `0.88`).
const SUPERSAW_SPREAD_PER_UNIT: f32 = 0.0215;
/// Symmetric conjugate-paired detune weights for [`UnisonMode::VintageEnsemble`]:
/// inner pair `±0.43` (Left `-0.62` / Right `+0.62`) and outer pair `±1.05` (Right `+0.96` / Left `-0.96`),
/// with incommensurate `2.4419` outer/inner ratio so inner and outer beat rates never coincide while L/R power stays balanced.
pub(super) const UNISON_DETUNE_WEIGHTS: [f32; UNISON_COPY_COUNT] = [0.43, -0.43, 1.05, -1.05];
/// Asymmetric 3-tier festival 6-copy detune weights spanning inner (`±0.28`), middle (`±0.62`), and outer (`±1.00`) pairs.
pub(super) const SUPERSAW_DETUNE_WEIGHTS: [f32; SUPERSAW_COPY_COUNT] =
    [0.27, -0.29, -0.61, 0.63, 1.015, -0.985];
/// Symmetric inner/outer stereo pan anchors (`[-1.0, 1.0]`) scaled continuously by `spread`:
/// copies `0` (`+0.43`) & `3` (`-1.05`) sit Left; copies `1` (`-0.43`) & `2` (`+1.05`) sit Right.
const UNISON_STEREO_PANS: [f32; UNISON_COPY_COUNT] = [-0.55, 0.55, 0.86, -0.86];
/// Balanced 3-tier stereo pan anchors (`inner ±0.40`, `mid ±0.72`, `outer ±0.95`) preserving `corr >= +0.55`.
const SUPERSAW_STEREO_PANS: [f32; SUPERSAW_COPY_COUNT] = [-0.40, 0.40, 0.72, -0.72, -0.95, 0.95];
/// Scales the note's phase increment into a per-note start-phase seed.
const UNISON_NOTE_SEED_SCALE: f32 = 437.585_45;
/// Fourth-quadrant lead-in magnitude (`0.16..0.22` cycles) so positively detuned inner copy sweeps through `0` (`corr >= 0.55`).
const VINTAGE_INNER_BASE_PHASE: f32 = 0.16;
/// Orthogonal lead-in magnitude (`0.26..0.30` cycles) for the outer R/L conjugate pair in [`UnisonMode::VintageEnsemble`].
const VINTAGE_OUTER_BASE_PHASE: f32 = 0.26;
/// Per-note phase-seed excursion around lead-in phase for [`UnisonMode::VintageEnsemble`].
const VINTAGE_SEED_SPAN: f32 = 0.06;
/// Golden-ratio decorrelation factor for the outer conjugate pair's per-note seed.
const VINTAGE_OUTER_SEED_RATIO: f32 = 0.618_034;
/// Share of the note seed in each supersaw copy's start phase.
const SUPERSAW_SEED_WEIGHTS: [f32; SUPERSAW_COPY_COUNT] = [1.0, 0.61, 0.37, 0.83, 0.53, 0.71];
/// Fixed start-phase offset of each supersaw copy, in cycles.
const SUPERSAW_PHASE_OFFSETS: [f32; SUPERSAW_COPY_COUNT] =
    [0.173, 0.527, 0.719, 0.291, 0.863, 0.089];
/// Shift converting Q0.64 Weyl strides into Q0.53 fractional cycle offsets (`< 1.0` cycle).
const Q64_TO_Q53_FRAC_SHIFT: u32 = 11;
/// Shift extracting the top 24 bits of a Q0.64 Weyl stride into a `[0.0, 1.0)` `f32` seed offset.
const Q64_TO_F32_MANTISSA_SHIFT: u32 = 40;
/// Scale converting a 24-bit integer into `[0.0, 1.0)`.
const Q24_TO_UNIT_F32: f32 = 1.0 / ((1_u32 << 24) as f32);
/// Center midpoint of `[0.0, 1.0)` uniform jitter.
const JITTER_MIDPOINT: f32 = 0.5;
/// Bounded per-retrigger quadrature micro-excursion (`±0.004` cycles) for [`UnisonMode::VintageEnsemble`].
const VINTAGE_TRIGGER_JITTER_SPAN: f32 = 0.008;
/// Conjugate-symmetric irrational Q0.64 per-trigger phase strides for `VintageEnsemble` inner & outer pairs.
const VINTAGE_INNER_TRIGGER_STRIDE_U64: u64 = 0x9E37_79B9_7F4A_7C15;
const VINTAGE_OUTER_TRIGGER_STRIDE_U64: u64 = 0xBB67_AE85_84CA_A73B;
/// Six incommensurate irrational Q0.64 per-trigger phase strides for `FestivalSupersaw` copies so
/// repeated notes of the same pitch land on living, free-running analog phase constellations.
const SUPERSAW_TRIGGER_STRIDES_U64: [u64; SUPERSAW_COPY_COUNT] = [
    0x9E37_79B9_7F4A_7C15,
    0xBB67_AE85_84CA_A73B,
    0x3C6E_F372_FE94_F82B,
    0xA54F_F53A_5F1D_36F1,
    0x510E_527F_ADE6_82D1,
    0x9B05_688C_2B3E_6C1F,
];
/// Distinct per-trigger Q0.64 phase stride offsetting secondary unison copies from primary copies.
const SECONDARY_UNISON_TRIGGER_STRIDE_U64: u64 = 0x1F83_D9AB_FB41_BD6B;
/// Equal-power normalized level of the centre oscillator in [`UnisonMode::VintageEnsemble`]
/// (`0.6941069^2 + 2 * 0.4048957^2 + 2 * 0.30849196^2 = 1.0`).
const UNISON_CENTER_GAIN: f32 = 0.694_106_9;
/// Equal-power normalized level of each copy in [`UnisonMode::VintageEnsemble`].
const UNISON_COPY_GAINS: [f32; UNISON_COPY_COUNT] =
    [0.404_895_7, 0.404_895_7, 0.308_491_96, 0.308_491_96];
/// Equal-power normalized centre gain (`22.0%` power share) in [`UnisonMode::FestivalSupersaw`]
/// (`0.46904156^2 + 6 * 0.3605551^2 = 1.0`).
const SUPERSAW_CENTER_GAIN: f32 = 0.469_041_56;
/// Balanced festival equal-power side gains (`78.0%` total side power, `13.0%` per detuned saw).
const SUPERSAW_COPY_GAINS: [f32; SUPERSAW_COPY_COUNT] = [0.360_555_1; SUPERSAW_COPY_COUNT];
/// Unison range over which the centre and detuned copies smoothly crossfade in from `[1.0, 0..0]`.
pub(super) const UNISON_FADE_IN: f32 = 0.15;
/// Mono-safe focused stereo pan scale for [`UnisonMode::FestivalSupersaw`] below [`SUPERSAW_FULL_SPREAD_KNEE`].
const SUPERSAW_FOCUSED_SPREAD_SCALE: f32 = 0.72;
/// Remaining stereo pan bloom opened smoothly across `SUPERSAW_FULL_SPREAD_KNEE..=1.0`.
const SUPERSAW_FULL_SPREAD_BLOOM: f32 = 1.0 - SUPERSAW_FOCUSED_SPREAD_SCALE;
/// Unison threshold above which [`UnisonMode::FestivalSupersaw`] blooms to `100%` stadium pan width.
const SUPERSAW_FULL_SPREAD_KNEE: f32 = 0.90;
/// Reciprocal of `1.0 - SUPERSAW_FULL_SPREAD_KNEE` (`10.0`).
const SUPERSAW_FULL_SPREAD_INV_SPAN: f32 = 10.0;

/// Secondary detune at or below this many semitones counts as fine (chorus) detune.
const FINE_DETUNE_LIMIT_SEMITONES: f32 = 0.50;
/// Scale applied to fine detune so small settings thicken the tone instead of beating.
const FINE_DETUNE_SCALE: f32 = 0.35;

/// Q11.53 fixed-point phases of one voice's secondary oscillator, FM modulator, conjugate-balanced
/// 4-copy vintage unison, and 6-copy festival supersaw unison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubOscillatorPhases {
    secondary: u64,
    fm_mod: u64,
    vintage_unison: [u64; UNISON_COPY_COUNT],
    vintage_unison_secondary: [u64; UNISON_COPY_COUNT],
    supersaw: [u64; SUPERSAW_COPY_COUNT],
    supersaw_secondary: [u64; SUPERSAW_COPY_COUNT],
}

impl SubOscillatorPhases {
    /// Starts the secondary and FM modulator in phase with the main oscillator (`start_phase` Q11.53),
    /// pairs standard 4-copy unison in exact L/R conjugate quadrature symmetry (`±phi_in`, `±phi_out`),
    /// and spreads 6-copy festival supersaw voices with per-note seeds.
    #[must_use]
    pub(super) fn new(phase_inc: f32, start_phase: u64) -> Self {
        Self::new_with_trigger(phase_inc, start_phase, 0)
    }

    /// Like [`Self::new`], and when `trigger_seed > 0` advances each unison/supersaw copy by an
    /// independent irrational Weyl stride so repeated triggers of the same pitch evolve like
    /// free-running analog oscillators instead of freezing into a static comb-filter attack.
    #[must_use]
    pub(super) fn new_with_trigger(phase_inc: f32, start_phase: u64, trigger_seed: u64) -> Self {
        let seed_raw = phase_inc * UNISON_NOTE_SEED_SCALE;
        let note_seed = if seed_raw.is_finite() {
            seed_raw - seed_raw.fast_floor()
        } else {
            0.0
        };
        let v_trig = trigger_seed.saturating_sub(1);
        let trig_in_jitter = if v_trig > 0 {
            ((((v_trig.wrapping_mul(VINTAGE_INNER_TRIGGER_STRIDE_U64) >> Q64_TO_F32_MANTISSA_SHIFT)
                as f32)
                * Q24_TO_UNIT_F32)
                - JITTER_MIDPOINT)
                * VINTAGE_TRIGGER_JITTER_SPAN
        } else {
            0.0
        };
        let trig_out_jitter = if v_trig > 0 {
            ((((v_trig.wrapping_mul(VINTAGE_OUTER_TRIGGER_STRIDE_U64) >> Q64_TO_F32_MANTISSA_SHIFT)
                as f32)
                * Q24_TO_UNIT_F32)
                - JITTER_MIDPOINT)
                * VINTAGE_TRIGGER_JITTER_SPAN
        } else {
            0.0
        };
        let d_in = cycles_f32_to_q11_53(
            VINTAGE_INNER_BASE_PHASE + note_seed * VINTAGE_SEED_SPAN + trig_in_jitter,
        );
        let d_out = cycles_f32_to_q11_53(
            VINTAGE_OUTER_BASE_PHASE
                + note_seed * (VINTAGE_SEED_SPAN * VINTAGE_OUTER_SEED_RATIO)
                + trig_out_jitter,
        );
        let vintage_unison = [
            start_phase.wrapping_sub(d_in),
            start_phase.wrapping_add(d_in),
            start_phase.wrapping_sub(d_out),
            start_phase.wrapping_add(d_out),
        ];
        let supersaw = core::array::from_fn(|copy| {
            let offset_cycles =
                note_seed * SUPERSAW_SEED_WEIGHTS[copy] + SUPERSAW_PHASE_OFFSETS[copy];
            let trig_copy = trigger_seed.wrapping_mul(SUPERSAW_TRIGGER_STRIDES_U64[copy])
                >> Q64_TO_Q53_FRAC_SHIFT;
            start_phase
                .wrapping_add(cycles_f32_to_q11_53(offset_cycles))
                .wrapping_add(trig_copy)
        });
        let sec_offset =
            trigger_seed.wrapping_mul(SECONDARY_UNISON_TRIGGER_STRIDE_U64) >> Q64_TO_Q53_FRAC_SHIFT;
        let vintage_unison_secondary = vintage_unison;
        let supersaw_secondary = supersaw.map(|p| p.wrapping_add(sec_offset));
        Self {
            secondary: start_phase,
            fm_mod: start_phase,
            vintage_unison,
            vintage_unison_secondary,
            supersaw,
            supersaw_secondary,
        }
    }

    /// Returns this sample's secondary phase, then advances it by `phase_inc * ratio`.
    #[cfg(test)]
    pub(super) fn next_secondary(&mut self, phase_inc: f32, ratio: f32) -> f32 {
        advance_cont_phase(&mut self.secondary, phase_inc * ratio)
    }

    /// Returns `(cont_phase, exact_frac_phase)` for the secondary oscillator, then advances it.
    pub(super) fn next_secondary_precise(&mut self, phase_inc: f32, ratio: f32) -> (f32, f32) {
        advance_cont_phase_q53(&mut self.secondary, phase_inc * ratio)
    }

    /// Returns wrapped `[0.0, 1.0)` modulator phase for linear FM, then advances by `phase_inc * ratio`.
    pub(super) fn next_fm_mod_frac(&mut self, phase_inc: f32, ratio: f32) -> f32 {
        advance_cont_phase_q53(&mut self.fm_mod, phase_inc * ratio).1
    }

    /// Returns this sample's 4-copy vintage unison phases, then advances each copy.
    #[cfg(test)]
    pub(super) fn next_unison(&mut self, phase_inc: f32, unison: f32) -> [f32; UNISON_COPY_COUNT] {
        let ratios = unison_ratios(unison);
        core::array::from_fn(|copy| {
            advance_cont_phase(&mut self.vintage_unison[copy], phase_inc * ratios[copy])
        })
    }

    /// Returns `(cont_phase, exact_frac_phase)` for each of `N` unison copies, then advances them.
    pub(super) fn next_unison_precise_n<const N: usize>(
        &mut self,
        phase_inc: f32,
        ratios: &[f32; N],
    ) -> [(f32, f32); N] {
        if N == UNISON_COPY_COUNT {
            core::array::from_fn(|copy| {
                advance_cont_phase_q53(&mut self.vintage_unison[copy], phase_inc * ratios[copy])
            })
        } else {
            core::array::from_fn(|copy| {
                advance_cont_phase_q53(&mut self.supersaw[copy], phase_inc * ratios[copy])
            })
        }
    }

    /// Returns `(cont_phase, exact_frac_phase)` for each of `N` secondary-oscillator unison copies.
    pub(super) fn next_unison_secondary_precise_n<const N: usize>(
        &mut self,
        phase_inc: f32,
        ratios: &[f32; N],
        sec_ratio: f32,
    ) -> [(f32, f32); N] {
        if N == UNISON_COPY_COUNT {
            core::array::from_fn(|copy| {
                advance_cont_phase_q53(
                    &mut self.vintage_unison_secondary[copy],
                    phase_inc * ratios[copy] * sec_ratio,
                )
            })
        } else {
            core::array::from_fn(|copy| {
                advance_cont_phase_q53(
                    &mut self.supersaw_secondary[copy],
                    phase_inc * ratios[copy] * sec_ratio,
                )
            })
        }
    }

    /// Returns `(cont_phases, wrapped_frac_phases)` for the next 8-sample scalar secondary sub-block.
    #[cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]
    pub(super) fn next_secondary_scalar_block_8(
        &mut self,
        phase_inc: f32,
        ratio: f32,
    ) -> ([f32; SUBBLOCK_SAMPLES], [f32; SUBBLOCK_SAMPLES]) {
        advance_cont_phase_scalar_block_8(&mut self.secondary, phase_inc * ratio)
    }

    /// Returns wrapped `[0.0, 1.0)` modulator phases for the next 8-sample scalar sub-block.
    #[cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]
    pub(super) fn next_fm_mod_scalar_block_8(
        &mut self,
        phase_inc: f32,
        ratio: f32,
    ) -> [f32; SUBBLOCK_SAMPLES] {
        advance_cont_phase_scalar_block_8(&mut self.fm_mod, phase_inc * ratio).1
    }

    /// Returns `(cont_phases, wrapped_frac_phases)` for `N` unison copies across an 8-sample scalar sub-block.
    #[cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]
    pub(super) fn next_unison_scalar_block_8_n<const N: usize>(
        &mut self,
        phase_inc: f32,
        ratios: &[f32; N],
    ) -> [([f32; SUBBLOCK_SAMPLES], [f32; SUBBLOCK_SAMPLES]); N] {
        if N == UNISON_COPY_COUNT {
            core::array::from_fn(|copy| {
                advance_cont_phase_scalar_block_8(
                    &mut self.vintage_unison[copy],
                    phase_inc * ratios[copy],
                )
            })
        } else {
            core::array::from_fn(|copy| {
                advance_cont_phase_scalar_block_8(
                    &mut self.supersaw[copy],
                    phase_inc * ratios[copy],
                )
            })
        }
    }

    /// Returns `(cont_phases, wrapped_frac_phases)` for `N` secondary-unison copies across an 8-sample scalar sub-block.
    #[cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]
    pub(super) fn next_unison_secondary_scalar_block_8_n<const N: usize>(
        &mut self,
        phase_inc: f32,
        ratios: &[f32; N],
        sec_ratio: f32,
    ) -> [([f32; SUBBLOCK_SAMPLES], [f32; SUBBLOCK_SAMPLES]); N] {
        if N == UNISON_COPY_COUNT {
            core::array::from_fn(|copy| {
                advance_cont_phase_scalar_block_8(
                    &mut self.vintage_unison_secondary[copy],
                    phase_inc * ratios[copy] * sec_ratio,
                )
            })
        } else {
            core::array::from_fn(|copy| {
                advance_cont_phase_scalar_block_8(
                    &mut self.supersaw_secondary[copy],
                    phase_inc * ratios[copy] * sec_ratio,
                )
            })
        }
    }

    /// Returns `(cont_phases, wrapped_frac_phases)` for the next 8-sample secondary block.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    pub(super) fn next_secondary_block_precise(
        &mut self,
        phase_inc: f32,
        ratio: f32,
    ) -> (f32x8, f32x8) {
        advance_cont_phase_block_q53(&mut self.secondary, phase_inc * ratio)
    }

    /// Returns wrapped `[0.0, 1.0)` FM modulator phases for the next 8-sample SIMD block.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    pub(super) fn next_fm_mod_block_precise(&mut self, phase_inc: f32, ratio: f32) -> f32x8 {
        advance_cont_phase_block_q53(&mut self.fm_mod, phase_inc * ratio).1
    }

    /// Returns `(cont_phases, wrapped_frac_phases)` for `N` unison copies across an 8-sample SIMD block.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    pub(super) fn next_unison_block_precise_n<const N: usize>(
        &mut self,
        phase_inc: f32,
        ratios: &[f32; N],
    ) -> [(f32x8, f32x8); N] {
        if N == UNISON_COPY_COUNT {
            core::array::from_fn(|copy| {
                advance_cont_phase_block_q53(
                    &mut self.vintage_unison[copy],
                    phase_inc * ratios[copy],
                )
            })
        } else {
            core::array::from_fn(|copy| {
                advance_cont_phase_block_q53(&mut self.supersaw[copy], phase_inc * ratios[copy])
            })
        }
    }

    /// Returns `(cont_phases, wrapped_frac_phases)` for `N` secondary-unison copies across an 8-sample SIMD block.
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    pub(super) fn next_unison_secondary_block_precise_n<const N: usize>(
        &mut self,
        phase_inc: f32,
        ratios: &[f32; N],
        sec_ratio: f32,
    ) -> [(f32x8, f32x8); N] {
        if N == UNISON_COPY_COUNT {
            core::array::from_fn(|copy| {
                advance_cont_phase_block_q53(
                    &mut self.vintage_unison_secondary[copy],
                    phase_inc * ratios[copy] * sec_ratio,
                )
            })
        } else {
            core::array::from_fn(|copy| {
                advance_cont_phase_block_q53(
                    &mut self.supersaw_secondary[copy],
                    phase_inc * ratios[copy] * sec_ratio,
                )
            })
        }
    }
}

/// Frequency ratio of the secondary oscillator for a detune in semitones.
#[must_use]
pub(super) fn secondary_ratio(detune_semitones: f32) -> f32 {
    let effective = if detune_semitones.abs() <= FINE_DETUNE_LIMIT_SEMITONES {
        detune_semitones * FINE_DETUNE_SCALE
    } else {
        detune_semitones
    };
    crate::fast_math::semitone_ratio(effective)
}

/// Smoothstep crossfade weight in `[0.0, 1.0]` as `unison` ramps across `0.0..UNISON_FADE_IN`.
#[inline]
#[must_use]
pub(super) fn unison_crossfade_weight(unison: f32) -> f32 {
    let t = (unison / UNISON_FADE_IN).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
#[must_use]
fn mix_copies_mono<const N: usize>(
    center: f32,
    copies: &[f32; N],
    center_gain_full: f32,
    copy_gains: &[f32; N],
    unison: f32,
) -> f32 {
    let w = unison_crossfade_weight(unison);
    let center_gain = 1.0 + (center_gain_full - 1.0) * w;
    copies
        .iter()
        .zip(copy_gains)
        .fold(center * center_gain, |mix, (&copy, &gain)| {
            mix + copy * (gain * w)
        })
}

#[inline]
#[must_use]
fn mix_copies_stereo<const N: usize>(
    center: f32,
    copies: &[f32; N],
    (center_gain_full, copy_gains, pans): (f32, &[f32; N], &[f32; N]),
    unison: f32,
    spread: f32,
) -> (f32, f32) {
    let sp = spread.clamp(0.0, 1.0);
    if sp <= 0.0 || unison <= 0.0 {
        let mono = mix_copies_mono(center, copies, center_gain_full, copy_gains, unison);
        return (mono, mono);
    }
    let w = unison_crossfade_weight(unison);
    let center_scaled = center * (1.0 + (center_gain_full - 1.0) * w);
    let (mut left, mut right) = (center_scaled, center_scaled);
    for copy_idx in 0..N {
        let (gl, gr) = stereo_balance_gains(pans[copy_idx] * sp);
        let c = copies[copy_idx] * (copy_gains[copy_idx] * w);
        left += c * gl;
        right += c * gr;
    }
    (left, right)
}

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
#[must_use]
fn mix_copies_block<const N: usize>(
    center: f32x8,
    copies: &[f32x8; N],
    center_gain_full: f32,
    copy_gains: &[f32; N],
    unison: f32,
) -> f32x8 {
    let w = unison_crossfade_weight(unison);
    let center_gain = 1.0 + (center_gain_full - 1.0) * w;
    copies
        .iter()
        .zip(copy_gains)
        .fold(center * f32x8::splat(center_gain), |mix, (&copy, &gain)| {
            mix + copy * f32x8::splat(gain * w)
        })
}

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
#[must_use]
fn mix_copies_stereo_block<const N: usize>(
    center: f32x8,
    copies: &[f32x8; N],
    (center_gain_full, copy_gains, pans): (f32, &[f32; N], &[f32; N]),
    unison: f32,
    spread: f32,
) -> (f32x8, f32x8) {
    let sp = spread.clamp(0.0, 1.0);
    if sp <= 0.0 || unison <= 0.0 {
        let mono = mix_copies_block(center, copies, center_gain_full, copy_gains, unison);
        return (mono, mono);
    }
    let w = unison_crossfade_weight(unison);
    let center_scaled = center * f32x8::splat(1.0 + (center_gain_full - 1.0) * w);
    let (mut left, mut right) = (center_scaled, center_scaled);
    for copy_idx in 0..N {
        let (gl, gr) = stereo_balance_gains(pans[copy_idx] * sp);
        let copy_gain = copy_gains[copy_idx] * w;
        left += copies[copy_idx] * f32x8::splat(copy_gain * gl);
        right += copies[copy_idx] * f32x8::splat(copy_gain * gr);
    }
    (left, right)
}

/// Blends the centre oscillator with its 4 vintage unison copies (mono).
#[inline]
#[must_use]
pub(super) fn mix_unison(center: f32, copies: [f32; UNISON_COPY_COUNT], unison: f32) -> f32 {
    mix_copies_mono(
        center,
        &copies,
        UNISON_CENTER_GAIN,
        &UNISON_COPY_GAINS,
        unison,
    )
}

/// Blends the centre oscillator with its 6 festival supersaw copies (mono).
#[inline]
#[must_use]
pub(super) fn mix_supersaw(center: f32, copies: [f32; SUPERSAW_COPY_COUNT], unison: f32) -> f32 {
    mix_copies_mono(
        center,
        &copies,
        SUPERSAW_CENTER_GAIN,
        &SUPERSAW_COPY_GAINS,
        unison,
    )
}

/// Blends the centre oscillator (Mid) with its 4 vintage unison copies across stereo.
#[inline]
#[must_use]
pub(super) fn mix_unison_stereo(
    center: f32,
    copies: [f32; UNISON_COPY_COUNT],
    unison: f32,
    spread: f32,
) -> (f32, f32) {
    mix_copies_stereo(
        center,
        &copies,
        (UNISON_CENTER_GAIN, &UNISON_COPY_GAINS, &UNISON_STEREO_PANS),
        unison,
        spread,
    )
}

#[inline]
#[must_use]
fn supersaw_effective_spread(unison: f32, spread: f32) -> f32 {
    let kt = ((unison.clamp(0.0, 1.0) - SUPERSAW_FULL_SPREAD_KNEE) * SUPERSAW_FULL_SPREAD_INV_SPAN)
        .clamp(0.0, 1.0);
    let bloom = kt * kt * (3.0 - 2.0 * kt);
    spread * (SUPERSAW_FOCUSED_SPREAD_SCALE + SUPERSAW_FULL_SPREAD_BLOOM * bloom)
}

/// Blends the centre oscillator (Mid) with its 6 festival supersaw copies across stereo.
#[inline]
#[must_use]
pub(super) fn mix_supersaw_stereo(
    center: f32,
    copies: [f32; SUPERSAW_COPY_COUNT],
    unison: f32,
    spread: f32,
) -> (f32, f32) {
    mix_copies_stereo(
        center,
        &copies,
        (
            SUPERSAW_CENTER_GAIN,
            &SUPERSAW_COPY_GAINS,
            &SUPERSAW_STEREO_PANS,
        ),
        unison,
        supersaw_effective_spread(unison, spread),
    )
}

/// Blends an 8-sample block of the centre oscillator with its 4 vintage unison copies (mono).
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
#[must_use]
pub(super) fn mix_unison_block(
    center: f32x8,
    copies: [f32x8; UNISON_COPY_COUNT],
    unison: f32,
) -> f32x8 {
    mix_copies_block(
        center,
        &copies,
        UNISON_CENTER_GAIN,
        &UNISON_COPY_GAINS,
        unison,
    )
}

/// Blends an 8-sample block of the centre oscillator with its 6 festival supersaw copies (mono).
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
#[must_use]
pub(super) fn mix_supersaw_block(
    center: f32x8,
    copies: [f32x8; SUPERSAW_COPY_COUNT],
    unison: f32,
) -> f32x8 {
    mix_copies_block(
        center,
        &copies,
        SUPERSAW_CENTER_GAIN,
        &SUPERSAW_COPY_GAINS,
        unison,
    )
}

/// Blends an 8-sample SIMD block of the centre oscillator with its 4 vintage unison copies across stereo.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
#[must_use]
pub(super) fn mix_unison_stereo_block(
    center: f32x8,
    copies: [f32x8; UNISON_COPY_COUNT],
    unison: f32,
    spread: f32,
) -> (f32x8, f32x8) {
    mix_copies_stereo_block(
        center,
        &copies,
        (UNISON_CENTER_GAIN, &UNISON_COPY_GAINS, &UNISON_STEREO_PANS),
        unison,
        spread,
    )
}

/// Blends an 8-sample SIMD block of the centre oscillator with its 6 festival supersaw copies across stereo.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
#[must_use]
pub(super) fn mix_supersaw_stereo_block(
    center: f32x8,
    copies: [f32x8; SUPERSAW_COPY_COUNT],
    unison: f32,
    spread: f32,
) -> (f32x8, f32x8) {
    mix_copies_stereo_block(
        center,
        &copies,
        (
            SUPERSAW_CENTER_GAIN,
            &SUPERSAW_COPY_GAINS,
            &SUPERSAW_STEREO_PANS,
        ),
        unison,
        supersaw_effective_spread(unison, spread),
    )
}

/// Frequency ratio of each 4-copy vintage unison voice for the given `unison` amount.
#[inline]
#[must_use]
pub(super) fn unison_ratios(unison: f32) -> [f32; UNISON_COPY_COUNT] {
    let spread = unison * UNISON_SPREAD_PER_UNIT;
    UNISON_DETUNE_WEIGHTS.map(|weight| 1.0 + spread * weight)
}

/// Frequency ratio of each 6-copy festival supersaw voice (`±32–38` cents outer spread at `unison = 0.88..1.0`).
#[inline]
#[must_use]
pub(super) fn supersaw_ratios(unison: f32) -> [f32; SUPERSAW_COPY_COUNT] {
    let spread = unison * SUPERSAW_SPREAD_PER_UNIT;
    SUPERSAW_DETUNE_WEIGHTS.map(|weight| 1.0 + spread * weight)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHASE_INC: f32 = 440.0 / 48_000.0;
    const DETUNE_SEMITONES: f32 = 0.07;
    const UNISON: f32 = 0.6;
    const SAMPLES: usize = 240_000;
    const PHASE_STEP_TOLERANCE: f32 = 5e-4;
    const NOTE_START_PHASE: u64 = 0;
    const VOICE_START_PHASE: u64 = super::super::cycles_f64_to_q11_53(0.381_966_011_25);

    fn circular_error(step: f32, expected: f32) -> f32 {
        let error = (step - expected).rem_euclid(1.0);
        error.min(1.0 - error)
    }

    #[test]
    fn every_sub_oscillator_advances_by_its_own_increment_across_its_wraps() {
        let mut phases = SubOscillatorPhases::new(PHASE_INC, NOTE_START_PHASE);
        let secondary_inc = PHASE_INC * secondary_ratio(DETUNE_SEMITONES);
        let unison_incs = unison_ratios(UNISON).map(|ratio| PHASE_INC * ratio);
        let mut previous_secondary =
            phases.next_secondary(PHASE_INC, secondary_ratio(DETUNE_SEMITONES));
        let mut previous_unison = phases.next_unison(PHASE_INC, UNISON);
        let mut wraps = 0;
        for _ in 0..SAMPLES {
            let secondary = phases.next_secondary(PHASE_INC, secondary_ratio(DETUNE_SEMITONES));
            let unison = phases.next_unison(PHASE_INC, UNISON);
            wraps += usize::from(secondary < previous_secondary);
            assert!(
                circular_error(secondary - previous_secondary, secondary_inc)
                    < PHASE_STEP_TOLERANCE,
                "secondary jumped from {previous_secondary} to {secondary}"
            );
            for copy in 0..UNISON_COPY_COUNT {
                assert!(
                    circular_error(unison[copy] - previous_unison[copy], unison_incs[copy])
                        < PHASE_STEP_TOLERANCE,
                    "unison copy {copy} jumped from {} to {}",
                    previous_unison[copy],
                    unison[copy]
                );
            }
            previous_secondary = secondary;
            previous_unison = unison;
        }
        assert!(wraps > 0, "the test must cross at least one phase wrap");
    }

    #[test]
    fn zero_detune_secondary_stays_locked_to_the_main_phase() {
        let mut phases = SubOscillatorPhases::new(PHASE_INC, VOICE_START_PHASE);
        let mut main_phase = VOICE_START_PHASE;
        for _ in 0..SAMPLES {
            let main = advance_cont_phase(&mut main_phase, PHASE_INC);
            assert_eq!(phases.next_secondary(PHASE_INC, secondary_ratio(0.0)), main);
        }
    }

    #[test]
    fn unison_and_supersaw_mix_are_equal_power_normalized() {
        let total_gain = UNISON_CENTER_GAIN + UNISON_COPY_GAINS.iter().sum::<f32>();
        assert!((mix_unison(1.0, [1.0; UNISON_COPY_COUNT], 1.0) - total_gain).abs() < 1e-6);
        assert!((mix_unison(1.0, [0.0; UNISON_COPY_COUNT], 1.0) - UNISON_CENTER_GAIN).abs() < 1e-6);
        assert!((mix_unison(1.0, [1.0; UNISON_COPY_COUNT], 0.0) - 1.0).abs() < 1e-6);
        let (l0, r0) = mix_unison_stereo(0.7, [0.3, -0.4, 0.5, -0.2], 0.8, 0.0);
        assert_eq!(l0.to_bits(), r0.to_bits());

        let ss_power = SUPERSAW_CENTER_GAIN * SUPERSAW_CENTER_GAIN
            + SUPERSAW_COPY_GAINS.iter().map(|g| g * g).sum::<f32>();
        assert!((ss_power - 1.0).abs() < 1e-5);
        let (sl, sr) = mix_supersaw_stereo(0.5, [0.2, -0.3, 0.4, -0.1, 0.35, -0.25], 1.0, 0.0);
        assert_eq!(sl.to_bits(), sr.to_bits());
    }
}
