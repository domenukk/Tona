//! Zero-allocation Pitch-Synchronous Overlap-Add (`PSOLA`) & granular combustion engine
//! synthesizer (`#![no_std]`, zero heap allocations).
//!
//! Decouples cylinder firing cadence (`firing_hz`, driven continuously by RPM & engine geometry)
//! from per-grain exhaust manifold formant playback (`grain_formant_hz`), eliminating linear
//! speed-up "chipmunk" distortion across wide idle-to-redline sweeps while keeping compact
//! swap-remove grain scheduling and `wide::f32x4` SIMD saturation on the audio thread.

use core::f32::consts::TAU;

use fast_rands::{Rand, StdRand};
use wide::f32x4;

use super::simd_filters::{fast_tanh_f32x4, fast_tanh_pade76};
use crate::fast_math::{fast_tanh, sin_exact_f32, sincos_exact_f32};

/// Canonical audio sample rate in Hz (`48 kHz`) for PSOLA combustion synthesis.
pub const PSOLA_DEFAULT_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Fixed power-of-two single-cycle combustion grain wavetable length (`256` samples).
pub const PSOLA_GRAIN_TABLE_LEN: usize = 256;

/// Mask wrapping grain table indices cleanly into `0..PSOLA_GRAIN_TABLE_LEN`.
const PSOLA_GRAIN_TABLE_MASK: usize = PSOLA_GRAIN_TABLE_LEN - 1;

/// Fixed overlap-add grain pool capacity (`16` concurrent Hann-windowed combustion pulses).
pub const PSOLA_MAX_ACTIVE_GRAINS: usize = 16;

/// Minimum supported sample rate in Hz guarding against division by zero.
const PSOLA_MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;

/// Deterministic non-zero initial PRNG seed for cyclic combustion micro-dispersion.
const PSOLA_INITIAL_RNG_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// Scale mapping top 24 bits of PRNG output into `[0.0, 1.0)`.
const UNIT_24BIT_SCALE: f32 = 1.0 / 16_777_216.0;

/// Constant-overlap-add peak ceiling leaving `-0.54 dBFS` bus headroom.
pub const PSOLA_OUTPUT_CEILING: f32 = 0.94;

/// Maximum firing-period overlap retained at high RPM (`4.2` grains).
const PSOLA_MAX_OVERLAP_PERIODS: f32 = 4.2;

/// Minimum combustion grain window duration in seconds (`4.5 ms`).
const PSOLA_MIN_WINDOW_SECS: f32 = 0.0045;

/// Maximum combustion grain window duration in seconds (`55 ms`).
const PSOLA_MAX_WINDOW_SECS: f32 = 0.055;

/// Exact mean-square power integral of a unit Hann window (`3/8`).
const PSOLA_HANN_POWER_INTEGRAL: f32 = 0.375;

/// Mild cyclic exhaust-runner start-phase dispersion in cycles (`±0.06` = `±21.6°`).
const PSOLA_RUNNER_PHASE_DISPERSION: f32 = 0.06;

#[inline]
#[must_use]
const fn sanitize_clamp(x: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

/// Mechanical engine damage condition driving stochastic cylinder misfire drops and power loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EngineDamageState {
    /// Normal firing on all cylinders (`0%` misfire).
    #[default]
    Healthy,
    /// Overheating / steam warning (`0%` misfire).
    Steam,
    /// Heavy exhaust smoke with `24%` stochastic cylinder misfire drops.
    Misfire,
    /// Critical fire/mechanical failure with `36%` misfire drops and reduced amplitude.
    Critical,
    /// Engine destroyed / stalled (`100%` muted).
    Wrecked,
}

/// Calibrated stock combustion engine presets for [`PsolaEngineSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PsolaEnginePreset {
    /// High-revving naturally aspirated V10 (`1,050–8,800 RPM`).
    ExoticV10,
    /// Cross-plane 90-degree V8 with uneven bank burble (`720–6,200 RPM`).
    #[default]
    ClassicV8,
    /// Low-RPM high-torque inline-6 diesel (`620–3,100 RPM`).
    HeavyDiesel,
    /// Everyday four-cylinder inline utility engine (`780–6,400 RPM`).
    UtilityInline4,
    /// Asymmetric 270-degree twin motorcycle (`1,150–10,200 RPM`).
    StreetTwinMoto,
    /// High-output interceptor V8 (`780–6,800 RPM`).
    PursuitV8,
    /// Twin outboard marine motor (`750–5,800 RPM`).
    TwinOutboardMarine,
    /// Turboshaft rotorcraft powerplant (`1,800–4,200 RPM`).
    TurbineHelicopter,
}

impl PsolaEnginePreset {
    /// Returns the calibrated [`PsolaEngineSpec`] for this preset.
    #[must_use]
    pub const fn spec(self) -> PsolaEngineSpec {
        match self {
            Self::ExoticV10 => PsolaEngineSpec {
                idle_rpm: 1_050.0,
                redline_rpm: 8_800.0,
                firing_events_per_rev: 5.0,
                formant_base_hz: 215.0,
                formant_rpm_tracking: 0.22,
                grain_window_ms: 19.0,
                firing_jitter_pattern: [0.96, 1.04, 0.97, 1.03],
                stereo_bank_spread: 0.26,
                harmonic_tilt: 1.05,
            },
            Self::ClassicV8 => PsolaEngineSpec {
                idle_rpm: 720.0,
                redline_rpm: 6_200.0,
                firing_events_per_rev: 4.0,
                formant_base_hz: 132.0,
                formant_rpm_tracking: 0.16,
                grain_window_ms: 28.0,
                firing_jitter_pattern: [0.88, 1.12, 0.94, 1.06],
                stereo_bank_spread: 0.30,
                harmonic_tilt: 1.48,
            },
            Self::HeavyDiesel => PsolaEngineSpec {
                idle_rpm: 620.0,
                redline_rpm: 3_100.0,
                firing_events_per_rev: 3.0,
                formant_base_hz: 108.0,
                formant_rpm_tracking: 0.12,
                grain_window_ms: 34.0,
                firing_jitter_pattern: [0.97, 1.03, 0.98, 1.02],
                stereo_bank_spread: 0.14,
                harmonic_tilt: 1.35,
            },
            Self::UtilityInline4 => PsolaEngineSpec {
                idle_rpm: 780.0,
                redline_rpm: 6_400.0,
                firing_events_per_rev: 2.0,
                formant_base_hz: 162.0,
                formant_rpm_tracking: 0.18,
                grain_window_ms: 24.0,
                firing_jitter_pattern: [0.99, 1.01, 0.99, 1.01],
                stereo_bank_spread: 0.10,
                harmonic_tilt: 1.42,
            },
            Self::StreetTwinMoto => PsolaEngineSpec {
                idle_rpm: 1_150.0,
                redline_rpm: 10_200.0,
                firing_events_per_rev: 1.0,
                formant_base_hz: 240.0,
                formant_rpm_tracking: 0.24,
                grain_window_ms: 21.0,
                firing_jitter_pattern: [0.80, 1.20, 0.84, 1.16],
                stereo_bank_spread: 0.12,
                harmonic_tilt: 1.12,
            },
            Self::PursuitV8 => PsolaEngineSpec {
                idle_rpm: 780.0,
                redline_rpm: 6_800.0,
                firing_events_per_rev: 4.0,
                formant_base_hz: 148.0,
                formant_rpm_tracking: 0.18,
                grain_window_ms: 25.0,
                firing_jitter_pattern: [0.90, 1.10, 0.95, 1.05],
                stereo_bank_spread: 0.28,
                harmonic_tilt: 1.32,
            },
            Self::TwinOutboardMarine => PsolaEngineSpec {
                idle_rpm: 750.0,
                redline_rpm: 5_800.0,
                firing_events_per_rev: 3.0,
                formant_base_hz: 140.0,
                formant_rpm_tracking: 0.17,
                grain_window_ms: 27.0,
                firing_jitter_pattern: [0.95, 1.05, 0.95, 1.05],
                stereo_bank_spread: 0.24,
                harmonic_tilt: 1.45,
            },
            Self::TurbineHelicopter => PsolaEngineSpec {
                idle_rpm: 1_800.0,
                redline_rpm: 4_200.0,
                firing_events_per_rev: 4.0,
                formant_base_hz: 195.0,
                formant_rpm_tracking: 0.14,
                grain_window_ms: 22.0,
                firing_jitter_pattern: [1.0, 1.0, 1.0, 1.0],
                stereo_bank_spread: 0.18,
                harmonic_tilt: 1.55,
            },
        }
    }
}

/// Firing geometry, exhaust formant envelope, and crank-pin asymmetry specification for
/// [`PsolaEngineSynth`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PsolaEngineSpec {
    /// Nominal idle speed in revolutions per minute (`RPM`).
    pub idle_rpm: f32,
    /// Nominal redline speed in revolutions per minute (`RPM`).
    pub redline_rpm: f32,
    /// Combustion firing events per crankshaft revolution (e.g., `4.0` for 4-stroke V8).
    pub firing_events_per_rev: f32,
    /// Exhaust manifold primary resonant formant frequency at idle (`Hz`).
    pub formant_base_hz: f32,
    /// Fractional formant shift across `[0.0, 1.0]` normalized RPM (`<< 1.0` preserves formant).
    pub formant_rpm_tracking: f32,
    /// Base Hann overlap-add grain window length in milliseconds (`ms`).
    pub grain_window_ms: f32,
    /// Four-step uneven crank firing interval multipliers (mean `1.0`).
    pub firing_jitter_pattern: [f32; 4],
    /// Alternating dual-bank stereo exhaust spread in `[0.0, 0.35]` (strictly energy-symmetric).
    pub stereo_bank_spread: f32,
    /// Harmonic roll-off sharpness (`1.0` bright V10/moto, `1.8` warm V8/diesel).
    pub harmonic_tilt: f32,
}

impl Default for PsolaEngineSpec {
    fn default() -> Self {
        PsolaEnginePreset::ClassicV8.spec()
    }
}

/// Instantaneous real-time control vector feeding [`PsolaEngineSynth`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PsolaDriveParams {
    /// Normalized engine RPM in `[0.0, 1.0]`.
    pub rpm_norm: f32,
    /// Driver throttle position in `[0.0, 1.0]`.
    pub throttle: f32,
    /// Combined intake/exhaust harmonic load factor in `[0.0, 1.0]`.
    pub load_factor: f32,
    /// Mechanical engine damage stage (drives stochastic cylinder misfire drops).
    pub damage: EngineDamageState,
    /// Output linear gain multiplier in `[0.0, 1.0]`.
    pub gain: f32,
}

impl Default for PsolaDriveParams {
    fn default() -> Self {
        Self {
            rpm_norm: 0.0,
            throttle: 0.0,
            load_factor: 0.0,
            damage: EngineDamageState::Healthy,
            gain: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ActivePsolaGrain {
    window_pos: f32,
    window_step: f32,
    table_phase: f32,
    table_step: f32,
    load_blend: f32,
    gain_l: f32,
    gain_r: f32,
}

/// Zero-allocation Pitch-Synchronous Overlap-Add (`PSOLA`) & granular combustion engine synthesizer.
///
/// Uses a `16`-voice compact swap-remove Hann grain pool, `256`-sample dual idle/load combustion
/// tables, and a precomputed `256`-entry Hann LUT for zero per-sample trigonometry.
#[derive(Debug, Clone)]
pub struct PsolaEngineSynth {
    spec: PsolaEngineSpec,
    inv_jitter: [f32; 4],
    sample_rate_hz: f32,
    inv_sample_rate: f32,
    idle_grain: [f32; PSOLA_GRAIN_TABLE_LEN],
    load_grain: [f32; PSOLA_GRAIN_TABLE_LEN],
    hann_window: [f32; PSOLA_GRAIN_TABLE_LEN],
    grains: [ActivePsolaGrain; PSOLA_MAX_ACTIVE_GRAINS],
    active_grain_count: usize,
    firing_phase: f32,
    firing_step_idx: usize,
    rng: StdRand,
}

impl Default for PsolaEngineSynth {
    fn default() -> Self {
        Self::from_preset(PsolaEnginePreset::ClassicV8, PSOLA_DEFAULT_SAMPLE_RATE_HZ)
    }
}

fn build_hann_window_table() -> [f32; PSOLA_GRAIN_TABLE_LEN] {
    const INV_LEN: f32 = 1.0 / (PSOLA_GRAIN_TABLE_LEN as f32);
    let mut table = [0.0_f32; PSOLA_GRAIN_TABLE_LEN];
    for (idx_u8, dst) in (0_u8..=u8::MAX).zip(table.iter_mut()) {
        let (_, cos_w) = sincos_exact_f32(f32::from(idx_u8) * INV_LEN * TAU);
        *dst = (0.5 * (1.0 - cos_w)).clamp(0.0, 1.0);
    }
    table
}

fn build_combustion_grain_tables(
    spec: PsolaEngineSpec,
    idle_out: &mut [f32; PSOLA_GRAIN_TABLE_LEN],
    load_out: &mut [f32; PSOLA_GRAIN_TABLE_LEN],
) {
    const INV_LEN: f32 = 1.0 / (PSOLA_GRAIN_TABLE_LEN as f32);
    let mut idle_sum = 0.0_f32;
    let mut load_sum = 0.0_f32;
    let tilt = sanitize_clamp(spec.harmonic_tilt, 1.35, 0.8, 2.2);
    let sqrt_tilt = libm::sqrtf(tilt);
    let sq_tilt = tilt * tilt;

    for (idx_u8, (idle_dst, load_dst)) in
        (0_u8..=u8::MAX).zip(idle_out.iter_mut().zip(load_out.iter_mut()))
    {
        let phase = f32::from(idx_u8) * INV_LEN;
        let theta = phase * TAU;
        let decay = libm::expf(-phase * 2.2);
        let h1 = sin_exact_f32(theta);
        let h2 = sin_exact_f32(theta * 2.0 + 0.35);
        let h3 = sin_exact_f32(theta * 3.0 + 0.72);
        let h4 = sin_exact_f32(theta * 4.0 + 1.05);
        let h5 = sin_exact_f32(theta * 5.0 + 1.40);
        let h6 = sin_exact_f32(theta * 6.0 + 1.85);
        let idle_raw =
            (h1 * 0.62 + h2 * (0.34 / tilt) + h3 * (0.18 / sq_tilt) + h4 * (0.09 / sq_tilt))
                * (0.45 + 0.55 * decay);
        let load_raw = fast_tanh(
            (h1 * 0.54
                + h2 * (0.48 / sqrt_tilt)
                + h3 * (0.38 / tilt)
                + h4 * (0.28 / tilt)
                + h5 * (0.18 / tilt)
                + h6 * (0.12 / tilt))
                * 1.45,
        ) * (0.55 + 0.45 * decay);
        *idle_dst = idle_raw;
        *load_dst = load_raw;
        idle_sum += idle_raw;
        load_sum += load_raw;
    }

    let idle_mean = idle_sum * INV_LEN;
    let load_mean = load_sum * INV_LEN;
    let mut idle_sq_sum = 0.0_f32;
    let mut load_sq_sum = 0.0_f32;
    for (idle_dst, load_dst) in idle_out.iter_mut().zip(load_out.iter_mut()) {
        *idle_dst -= idle_mean;
        *load_dst -= load_mean;
        idle_sq_sum += *idle_dst * *idle_dst;
        load_sq_sum += *load_dst * *load_dst;
    }
    let idle_norm = libm::sqrtf(idle_sq_sum * INV_LEN).max(1.0e-4).recip();
    let load_norm = libm::sqrtf(load_sq_sum * INV_LEN).max(1.0e-4).recip();
    for s in idle_out.iter_mut() {
        *s *= idle_norm * 0.65;
    }
    for s in load_out.iter_mut() {
        *s *= load_norm * 0.65;
    }
}

#[inline]
#[must_use]
fn usize_index_256(scaled: f32) -> usize {
    if !scaled.is_finite() || scaled <= 0.0 {
        return 0;
    }
    (scaled as usize) & PSOLA_GRAIN_TABLE_MASK
}

#[inline]
#[must_use]
fn sample_grain_table_linear_unit(table: &[f32; PSOLA_GRAIN_TABLE_LEN], phase_01: f32) -> f32 {
    let scaled = phase_01 * (PSOLA_GRAIN_TABLE_LEN as f32);
    let base_idx = usize_index_256(scaled);
    let next_idx = (base_idx + 1) & PSOLA_GRAIN_TABLE_MASK;
    let frac = scaled - libm::floorf(scaled);
    let a = match table.get(base_idx) {
        Some(&v) => v,
        None => 0.0,
    };
    let b = match table.get(next_idx) {
        Some(&v) => v,
        None => 0.0,
    };
    a + (b - a) * frac
}

#[inline]
#[must_use]
fn sample_dual_grain_linear_unit(
    idle_table: &[f32; PSOLA_GRAIN_TABLE_LEN],
    load_table: &[f32; PSOLA_GRAIN_TABLE_LEN],
    phase_01: f32,
) -> (f32, f32) {
    let scaled = phase_01 * (PSOLA_GRAIN_TABLE_LEN as f32);
    let base_idx = usize_index_256(scaled);
    let next_idx = (base_idx + 1) & PSOLA_GRAIN_TABLE_MASK;
    let frac = scaled - libm::floorf(scaled);
    let (Some(&idle_a), Some(&idle_b), Some(&load_a), Some(&load_b)) = (
        idle_table.get(base_idx),
        idle_table.get(next_idx),
        load_table.get(base_idx),
        load_table.get(next_idx),
    ) else {
        return (0.0, 0.0);
    };
    (
        idle_a + (idle_b - idle_a) * frac,
        load_a + (load_b - load_a) * frac,
    )
}

#[inline]
#[must_use]
fn compute_inv_jitter(pattern: [f32; 4]) -> [f32; 4] {
    pattern.map(|m| sanitize_clamp(m, 1.0, 0.4, 2.5).recip())
}

impl PsolaEngineSynth {
    /// Creates a new zero-allocation [`PsolaEngineSynth`] pre-baked for `spec`.
    #[must_use]
    pub fn new(spec: PsolaEngineSpec, sample_rate_hz: f32) -> Self {
        let sr = sanitize_clamp(
            sample_rate_hz,
            PSOLA_DEFAULT_SAMPLE_RATE_HZ,
            PSOLA_MIN_SAMPLE_RATE_HZ,
            384_000.0,
        );
        let mut synth = Self {
            spec,
            inv_jitter: compute_inv_jitter(spec.firing_jitter_pattern),
            sample_rate_hz: sr,
            inv_sample_rate: sr.recip(),
            idle_grain: [0.0; PSOLA_GRAIN_TABLE_LEN],
            load_grain: [0.0; PSOLA_GRAIN_TABLE_LEN],
            hann_window: build_hann_window_table(),
            grains: [ActivePsolaGrain::default(); PSOLA_MAX_ACTIVE_GRAINS],
            active_grain_count: 0,
            firing_phase: 1.0,
            firing_step_idx: 0,
            rng: StdRand::with_seed(PSOLA_INITIAL_RNG_SEED),
        };
        build_combustion_grain_tables(spec, &mut synth.idle_grain, &mut synth.load_grain);
        synth
    }

    /// Creates a new [`PsolaEngineSynth`] from a calibrated [`PsolaEnginePreset`].
    #[must_use]
    pub fn from_preset(preset: PsolaEnginePreset, sample_rate_hz: f32) -> Self {
        Self::new(preset.spec(), sample_rate_hz)
    }

    /// Switches engine specification and rebuilds combustion tables in place (`0` allocations).
    pub fn set_spec(&mut self, spec: PsolaEngineSpec) {
        if self.spec == spec {
            return;
        }
        self.spec = spec;
        self.inv_jitter = compute_inv_jitter(spec.firing_jitter_pattern);
        build_combustion_grain_tables(spec, &mut self.idle_grain, &mut self.load_grain);
    }

    /// Switches engine specification to a calibrated [`PsolaEnginePreset`] (`0` allocations).
    pub fn set_preset(&mut self, preset: PsolaEnginePreset) {
        self.set_spec(preset.spec());
    }

    /// Returns the currently active [`PsolaEngineSpec`].
    #[inline]
    #[must_use]
    pub const fn spec(&self) -> PsolaEngineSpec {
        self.spec
    }

    /// Deterministically resets all active overlap-add grains and phase counters (`0` allocations).
    pub fn reset(&mut self) {
        self.grains = [ActivePsolaGrain::default(); PSOLA_MAX_ACTIVE_GRAINS];
        self.active_grain_count = 0;
        self.firing_phase = 1.0;
        self.firing_step_idx = 0;
        self.rng = StdRand::with_seed(PSOLA_INITIAL_RNG_SEED);
    }

    /// Returns the number of currently active overlapping Hann-windowed combustion grains.
    #[inline]
    #[must_use]
    pub const fn active_grain_count(&self) -> usize {
        self.active_grain_count
    }

    /// Computes instantaneous cylinder firing frequency in Hz (`(rpm / 60) * firing_events_per_rev`).
    #[must_use]
    pub fn firing_frequency_hz(spec: PsolaEngineSpec, rpm_norm: f32) -> f32 {
        let clamped_rpm = sanitize_clamp(rpm_norm, 0.0, 0.0, 1.0);
        let idle = sanitize_clamp(spec.idle_rpm, 720.0, 200.0, 6_000.0);
        let redline = sanitize_clamp(spec.redline_rpm, 6_200.0, idle, 24_000.0);
        let events = sanitize_clamp(spec.firing_events_per_rev, 4.0, 0.5, 16.0);
        let rpm = idle + (redline - idle) * clamped_rpm;
        ((rpm / 60.0) * events).clamp(8.0, 900.0)
    }

    /// Computes formant-preserving per-grain playback frequency in Hz (shifts gently with RPM
    /// instead of scaling linearly with `firing_frequency_hz`).
    #[must_use]
    pub fn grain_formant_hz(spec: PsolaEngineSpec, rpm_norm: f32, throttle: f32) -> f32 {
        let clamped_rpm = sanitize_clamp(rpm_norm, 0.0, 0.0, 1.0);
        let clamped_throttle = sanitize_clamp(throttle, 0.0, 0.0, 1.0);
        let base = sanitize_clamp(spec.formant_base_hz, 140.0, 55.0, 1_000.0);
        let tracking = sanitize_clamp(spec.formant_rpm_tracking, 0.16, 0.0, 1.0);
        (base * (1.0 + tracking * clamped_rpm + 0.08 * clamped_throttle)).clamp(55.0, 1_200.0)
    }

    #[inline]
    fn next_bipolar_jitter(&mut self) -> f32 {
        let raw = self.rng.next() >> 40;
        ((raw as f32) * UNIT_24BIT_SCALE) * 2.0 - 1.0
    }

    fn trigger_combustion_grain(&mut self, drive: PsolaDriveParams, firing_hz: f32) {
        let misfire_draw = self.next_bipolar_jitter();
        let (misfire_prob, damage_amp_scale) = match drive.damage {
            EngineDamageState::Healthy | EngineDamageState::Steam => (0.0, 1.0),
            EngineDamageState::Misfire => (0.24, 0.84),
            EngineDamageState::Critical => (0.36, 0.74),
            EngineDamageState::Wrecked => (1.0, 0.0),
        };
        if misfire_prob > 0.0 && (misfire_draw * 0.5 + 0.5) < misfire_prob {
            return;
        }
        // Independent draw so misfire thresholding never biases formant or amplitude upward.
        let jitter = self.next_bipolar_jitter();

        let formant_hz = Self::grain_formant_hz(self.spec, drive.rpm_norm, drive.throttle)
            * (1.0 + 0.018 * jitter);
        let adaptive_max_window_secs = (PSOLA_MAX_OVERLAP_PERIODS / firing_hz)
            .clamp(PSOLA_MIN_WINDOW_SECS, PSOLA_MAX_WINDOW_SECS);
        let window_secs = (sanitize_clamp(self.spec.grain_window_ms, 24.0, 4.5, 55.0) * 1.0e-3)
            .max(1.65 / firing_hz)
            .min(adaptive_max_window_secs)
            .clamp(PSOLA_MIN_WINDOW_SECS, PSOLA_MAX_WINDOW_SECS);
        let window_samples = (window_secs * self.sample_rate_hz).max(16.0);
        let expected_power_overlap =
            (firing_hz * window_secs * PSOLA_HANN_POWER_INTEGRAL).clamp(0.62, 4.0);
        let amp = ((0.80 + 0.07 * jitter) * damage_amp_scale) / libm::sqrtf(expected_power_overlap);

        let phase_offset = self.next_bipolar_jitter() * PSOLA_RUNNER_PHASE_DISPERSION;
        let initial_table_phase = if phase_offset < 0.0 {
            phase_offset + 1.0
        } else {
            phase_offset
        };

        let bank_sign = if (self.firing_step_idx & 1) == 0 {
            1.0_f32
        } else {
            -1.0_f32
        };
        let spread = sanitize_clamp(self.spec.stereo_bank_spread, 0.2, 0.0, 0.35) * bank_sign;
        let gain_l = amp * (1.0 + spread);
        let gain_r = amp * (1.0 - spread);

        let slot_idx = if self.active_grain_count < PSOLA_MAX_ACTIVE_GRAINS {
            let idx = self.active_grain_count;
            self.active_grain_count += 1;
            idx
        } else {
            // Evict the oldest grain (max `window_pos`, lowest Hann tail) to avoid mid-peak clicks.
            let mut oldest_idx = 0_usize;
            let mut oldest_pos = -1.0_f32;
            for (i, grain) in self.grains.iter().enumerate() {
                if grain.window_pos > oldest_pos {
                    oldest_pos = grain.window_pos;
                    oldest_idx = i;
                }
            }
            oldest_idx
        };
        if let Some(slot) = self.grains.get_mut(slot_idx) {
            *slot = ActivePsolaGrain {
                window_pos: 0.0,
                window_step: window_samples.recip(),
                table_phase: initial_table_phase,
                table_step: formant_hz * self.inv_sample_rate,
                load_blend: sanitize_clamp(drive.load_factor, 0.0, 0.0, 1.0),
                gain_l,
                gain_r,
            };
        }
    }

    #[inline]
    fn step_raw_stereo_frame(
        &mut self,
        drive: PsolaDriveParams,
        firing_hz: f32,
        firing_hz_step: f32,
    ) -> (f32, f32) {
        let inv_mult = match self.inv_jitter.get(self.firing_step_idx & 3) {
            Some(&v) => v,
            None => 1.0,
        };
        self.firing_phase += firing_hz_step * inv_mult;
        if self.firing_phase >= 1.0 {
            self.firing_phase = (self.firing_phase - 1.0).min(0.99);
            self.trigger_combustion_grain(drive, firing_hz);
            self.firing_step_idx = self.firing_step_idx.wrapping_add(1);
        }

        let mut acc_l = 0.0_f32;
        let mut acc_r = 0.0_f32;
        let mut idx = 0_usize;
        while idx < self.active_grain_count {
            let Some(grain) = self.grains.get_mut(idx) else {
                break;
            };
            let hann = sample_grain_table_linear_unit(&self.hann_window, grain.window_pos);
            let (idle_s, load_s) = sample_dual_grain_linear_unit(
                &self.idle_grain,
                &self.load_grain,
                grain.table_phase,
            );
            let body = (idle_s + (load_s - idle_s) * grain.load_blend) * hann;
            acc_l += body * grain.gain_l;
            acc_r += body * grain.gain_r;

            let next_phase = grain.table_phase + grain.table_step;
            grain.table_phase = if next_phase >= 1.0 {
                next_phase - 1.0
            } else {
                next_phase
            };
            grain.window_pos += grain.window_step;
            if grain.window_pos >= 1.0 {
                self.active_grain_count = self.active_grain_count.saturating_sub(1);
                let tail_idx = self.active_grain_count;
                if idx < tail_idx
                    && let Some(&moved) = self.grains.get(tail_idx)
                    && let Some(dst) = self.grains.get_mut(idx)
                {
                    *dst = moved;
                }
            } else {
                idx += 1;
            }
        }
        (acc_l, acc_r)
    }

    /// Renders one stereo frame `(left, right)` with zero heap allocations and finite peak ceiling.
    #[inline]
    #[must_use]
    pub fn render_stereo_frame(&mut self, drive: PsolaDriveParams) -> (f32, f32) {
        let gain = sanitize_clamp(drive.gain, 0.0, 0.0, 1.0);
        if gain <= 1.0e-5 || drive.damage == EngineDamageState::Wrecked {
            self.active_grain_count = 0;
            return (0.0, 0.0);
        }
        let firing_hz = Self::firing_frequency_hz(self.spec, drive.rpm_norm);
        let firing_hz_step = firing_hz * self.inv_sample_rate;
        let (acc_l, acc_r) = self.step_raw_stereo_frame(drive, firing_hz, firing_hz_step);
        let out_l =
            (fast_tanh_pade76(acc_l) * gain).clamp(-PSOLA_OUTPUT_CEILING, PSOLA_OUTPUT_CEILING);
        let out_r =
            (fast_tanh_pade76(acc_r) * gain).clamp(-PSOLA_OUTPUT_CEILING, PSOLA_OUTPUT_CEILING);
        (out_l, out_r)
    }

    /// Renders a contiguous stereo block into `out_l` and `out_r` (`0` allocs), hoisting firing
    /// frequency computation and saturating 4 stereo frames per pass via [`fast_tanh_f32x4`].
    pub fn render_stereo_block(
        &mut self,
        drive: PsolaDriveParams,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let gain = sanitize_clamp(drive.gain, 0.0, 0.0, 1.0);
        if gain <= 1.0e-5 || drive.damage == EngineDamageState::Wrecked {
            self.active_grain_count = 0;
            out_l.fill(0.0);
            out_r.fill(0.0);
            return;
        }
        let firing_hz = Self::firing_frequency_hz(self.spec, drive.rpm_norm);
        let firing_hz_step = firing_hz * self.inv_sample_rate;
        let len = out_l.len().min(out_r.len());
        let (Some(left_out), Some(right_out)) = (out_l.get_mut(..len), out_r.get_mut(..len)) else {
            return;
        };
        let gain_v = f32x4::splat(gain);
        let ceil_v = f32x4::splat(PSOLA_OUTPUT_CEILING);
        let neg_ceil_v = -ceil_v;
        let (chunks_l, rem_l) = left_out.as_chunks_mut::<4>();
        let (chunks_r, rem_r) = right_out.as_chunks_mut::<4>();
        for (dst4_l, dst4_r) in chunks_l.iter_mut().zip(chunks_r.iter_mut()) {
            let mut raw_l = [0.0_f32; 4];
            let mut raw_r = [0.0_f32; 4];
            for (slot_l, slot_r) in raw_l.iter_mut().zip(&mut raw_r) {
                let (l, r) = self.step_raw_stereo_frame(drive, firing_hz, firing_hz_step);
                *slot_l = l;
                *slot_r = r;
            }
            *dst4_l = (fast_tanh_f32x4(f32x4::from_array(raw_l)) * gain_v)
                .max(neg_ceil_v)
                .min(ceil_v)
                .to_array();
            *dst4_r = (fast_tanh_f32x4(f32x4::from_array(raw_r)) * gain_v)
                .max(neg_ceil_v)
                .min(ceil_v)
                .to_array();
        }
        for (dst_l, dst_r) in rem_l.iter_mut().zip(rem_r.iter_mut()) {
            let (acc_l, acc_r) = self.step_raw_stereo_frame(drive, firing_hz, firing_hz_step);
            *dst_l =
                (fast_tanh_pade76(acc_l) * gain).clamp(-PSOLA_OUTPUT_CEILING, PSOLA_OUTPUT_CEILING);
            *dst_r =
                (fast_tanh_pade76(acc_r) * gain).clamp(-PSOLA_OUTPUT_CEILING, PSOLA_OUTPUT_CEILING);
        }
    }
}
