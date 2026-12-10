//! SIMD-accelerated (`wide::f32x4`) AAA 3D game-audio spatialization primitives.
//!
//! Zero-allocation, `#![no_std]` + `alloc` compatible DSP building blocks designed for high voice
//! counts across x86_64 SSE/AVX, ARM64 NEON, and `wasm32+simd128`:
//! - Exact **ISO 9613-1** atmospheric sound absorption (`O₂` & `N₂` vibrational relaxation)
//! - Dynamic **occlusion & vehicle cabin-seal** dual-stage lowpass filtering
//! - Temperature-aware **343 m/s speed-of-sound** Hermite cubic fractional delay line (Doppler)
//! - 4-wide SIMD batch spatial math ([`compute_spatial_batch_x4`])
//! - End-to-end zero-alloc 3D binaural voice processor ([`Spatial3dProcessor`]) reusing
//!   [`super::BinauralHrtfDecoder`]

use core::f32::consts::PI;

use wide::f32x4;

use super::{BinauralHrtfDecoder, BinauralPanCoeffs, SPEED_OF_SOUND_MPS, SpatialPosition3D};

/// Reference atmospheric pressure in kilopascals (`101.325 kPa`, ISO 9613-1).
pub const ISO9613_REF_PRESSURE_KPA: f32 = 101.325;
/// Reference ambient temperature in Kelvin (`293.15 K` = `20 °C`, ISO 9613-1).
pub const ISO9613_REF_TEMP_K: f32 = 293.15;
/// Triple-point temperature of water in Kelvin (`273.16 K`, ISO 9613-1).
const WATER_TRIPLE_POINT_K: f32 = 273.16;
/// Minimum safe sample rate (Hz).
const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
/// Power-of-two capacity for the speed-of-sound propagation delay ring (`~341 ms` / `~117 m` at `48 kHz`).
pub const PROPAGATION_DELAY_RING_LEN: usize = 16_384;
const PROPAGATION_DELAY_RING_MASK: usize = PROPAGATION_DELAY_RING_LEN - 1;
/// Maximum distance-delay slew per sample (`0.25` ≈ `85.8 m/s` / `309 km/h` relative speed).
const DEFAULT_MAX_DELAY_SLEW_SAMPLES: f32 = 0.25;
/// Fully open filter cutoff (Hz).
const OPEN_CUTOFF_HZ: f32 = 20_000.0;
/// Deep occlusion floor cutoff (Hz).
const MIN_OCCLUSION_CUTOFF_HZ: f32 = 280.0;
/// Sealed vehicle cabin floor cutoff (Hz).
const MIN_CABIN_SEAL_CUTOFF_HZ: f32 = 420.0;

/// Ambient atmospheric properties driving ISO 9613-1 air absorption and speed of sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtmosphereConditions {
    /// Ambient air temperature in degrees Celsius (e.g. `20.0`, tropical coastal `28.0`).
    pub temperature_c: f32,
    /// Relative humidity percentage in `[5.0, 100.0]`.
    pub relative_humidity_pct: f32,
    /// Static atmospheric pressure in kPa (standard sea level: `101.325`).
    pub pressure_kpa: f32,
}

impl Default for AtmosphereConditions {
    #[inline]
    fn default() -> Self {
        Self {
            temperature_c: 20.0,
            relative_humidity_pct: 50.0,
            pressure_kpa: ISO9613_REF_PRESSURE_KPA,
        }
    }
}

impl AtmosphereConditions {
    /// Returns temperature-adjusted speed of sound in dry/moist air ($c \approx 331.3\sqrt{1 + T/273.15}\text{ m/s}$).
    /// Returns [`SPEED_OF_SOUND_MPS`] (`343.0`) at `20 °C`.
    #[inline]
    #[must_use]
    pub fn speed_of_sound_mps(self) -> f32 {
        let t_c = if self.temperature_c.is_finite() {
            self.temperature_c.clamp(-50.0, 60.0)
        } else {
            20.0
        };
        if (t_c - 20.0).abs() < 1e-3 {
            return SPEED_OF_SOUND_MPS;
        }
        331.3 * libm::sqrtf(1.0 + t_c / 273.15)
    }
}

/// Precomputed frequency-independent ISO 9613-1 relaxation constants for a given atmosphere.
#[derive(Debug, Clone, Copy)]
struct Iso9613Coeffs {
    fr_o: f32,
    fr_n: f32,
    term_classic: f32,
    scale_o: f32,
    scale_n: f32,
}

impl Iso9613Coeffs {
    #[must_use]
    fn from_conditions(cond: AtmosphereConditions) -> Self {
        let t_c = if cond.temperature_c.is_finite() {
            cond.temperature_c.clamp(-40.0, 60.0)
        } else {
            20.0
        };
        let rh = if cond.relative_humidity_pct.is_finite() {
            cond.relative_humidity_pct.clamp(1.0, 100.0)
        } else {
            50.0
        };
        let p_ratio = if cond.pressure_kpa.is_finite() {
            (cond.pressure_kpa / ISO9613_REF_PRESSURE_KPA).clamp(0.4, 1.5)
        } else {
            1.0
        };
        let t_k = t_c + 273.15;
        let t_ratio = t_k / ISO9613_REF_TEMP_K;

        // Saturation vapor pressure ratio (ISO 9613-1 Annex B) and molar humidity concentration `h` (%).
        let c_exp = -6.8346 * libm::powf(WATER_TRIPLE_POINT_K / t_k, 1.261) + 4.6151;
        let psat_ratio = libm::powf(10.0, c_exp);
        let h = rh * (psat_ratio / p_ratio);

        // Oxygen and nitrogen vibrational relaxation frequencies (Hz).
        let fr_o = p_ratio * (24.0 + 4.04e4 * h * ((0.02 + h) / (0.391 + h)));
        let fr_n = p_ratio
            * libm::powf(t_ratio, -0.5)
            * (9.0 + 280.0 * h * libm::expf(-4.17 * (libm::powf(t_ratio, -1.0 / 3.0) - 1.0)));

        let term_classic = 1.84e-11 * (1.0 / p_ratio) * libm::sqrtf(t_ratio);
        let t_pow = libm::powf(t_ratio, -2.5);
        Self {
            fr_o,
            fr_n,
            term_classic,
            scale_o: t_pow * 0.01275 * libm::expf(-2239.1 / t_k),
            scale_n: t_pow * 0.1068 * libm::expf(-3352.0 / t_k),
        }
    }

    #[inline]
    #[must_use]
    fn absorption_db_per_m(self, freq_hz: f32) -> f32 {
        if !freq_hz.is_finite() || freq_hz <= 1.0 {
            return 0.0;
        }
        let f = freq_hz.clamp(20.0, 24_000.0);
        let f2 = f * f;
        let term_o = self.scale_o / (self.fr_o + f2 / self.fr_o);
        let term_n = self.scale_n / (self.fr_n + f2 / self.fr_n);
        let alpha_db_m = 8.686 * f2 * (self.term_classic + term_o + term_n);
        if alpha_db_m.is_finite() {
            alpha_db_m.max(0.0)
        } else {
            0.0
        }
    }
}

/// Computes exact ISO 9613-1 pure-tone atmospheric attenuation in **dB per meter** at `freq_hz`.
#[must_use]
pub fn iso9613_absorption_db_per_m(freq_hz: f32, cond: AtmosphereConditions) -> f32 {
    if !freq_hz.is_finite() || freq_hz <= 1.0 {
        return 0.0;
    }
    Iso9613Coeffs::from_conditions(cond).absorption_db_per_m(freq_hz)
}

/// Derives an equivalent `-3 dB` lowpass cutoff frequency (Hz) matching ISO 9613-1 high-frequency
/// roll-off over `distance_m` using bisection over `[350 Hz, 20 kHz]`.
#[must_use]
pub fn iso9613_equivalent_lpf_hz(distance_m: f32, cond: AtmosphereConditions) -> f32 {
    if !distance_m.is_finite() || distance_m <= 0.5 {
        return OPEN_CUTOFF_HZ;
    }
    let coeffs = Iso9613Coeffs::from_conditions(cond);
    let d = distance_m.clamp(0.5, 2_000.0);
    if coeffs.absorption_db_per_m(OPEN_CUTOFF_HZ) * d < 3.0 {
        return OPEN_CUTOFF_HZ;
    }
    if coeffs.absorption_db_per_m(350.0) * d >= 3.0 {
        return 350.0;
    }
    let mut lo = 350.0_f32;
    let mut hi = OPEN_CUTOFF_HZ;
    for _ in 0..10 {
        let mid = libm::sqrtf(lo * hi);
        if coeffs.absorption_db_per_m(mid) * d >= 3.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    libm::sqrtf(lo * hi)
}

/// Computes the exact `-3 dB` matched one-pole lowpass coefficient `alpha = 1 - exp(-2*pi*fc/fs)`.
#[inline]
#[must_use]
fn one_pole_alpha(cutoff_hz: f32, sample_rate_hz: f32) -> f32 {
    let sr = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
    let fc = cutoff_hz.clamp(40.0, sr * 0.48);
    (1.0 - crate::fast_math::fast_exp((-2.0 * PI * fc) / sr)).clamp(0.0005, 1.0)
}

/// Zero-allocation 2-pole cascaded ISO 9613-1 atmospheric air-absorption lowpass filter.
#[derive(Debug, Clone, Copy)]
pub struct Iso9613AirFilter {
    sample_rate_hz: f32,
    alpha: f32,
    z1: f32,
    z2: f32,
}

impl Iso9613AirFilter {
    /// Creates an open air-absorption filter at `sample_rate_hz`.
    #[must_use]
    pub const fn new(sample_rate_hz: f32) -> Self {
        Self {
            sample_rate_hz: sample_rate_hz.max(MIN_SAMPLE_RATE_HZ),
            alpha: 1.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Updates filter cutoff for `distance_m` and atmospheric `cond`.
    #[inline]
    pub fn update_distance(&mut self, distance_m: f32, cond: AtmosphereConditions) {
        let fc = iso9613_equivalent_lpf_hz(distance_m, cond);
        if fc >= OPEN_CUTOFF_HZ {
            self.alpha = 1.0;
            return;
        }
        // Scale single-pole cutoff by ~1.55 so the 2-pole cascade hits -3 dB at `fc`.
        self.alpha = one_pole_alpha(fc * 1.5538, self.sample_rate_hz);
    }

    /// Updates the sample rate and clears filter memory without allocating.
    #[inline]
    pub const fn set_sample_rate(&mut self, sample_rate_hz: f32) {
        self.sample_rate_hz = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        self.alpha = 1.0;
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// Processes a single mono sample with zero allocations.
    #[inline]
    pub fn process_sample(&mut self, x: f32) -> f32 {
        self.z1 += self.alpha * (x - self.z1);
        self.z2 += self.alpha * (self.z1 - self.z2);
        self.z2
    }

    /// Resets filter memory to zero.
    #[inline]
    pub const fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Dynamic wall occlusion and vehicle cabin-seal 2-pole lowpass + broadband attenuation filter.
#[derive(Debug, Clone, Copy)]
pub struct OcclusionCabinFilter {
    sample_rate_hz: f32,
    ln_occ_ratio: f32,
    ln_cab_ratio: f32,
    smoothed_occlusion: f32,
    smoothed_cabin: f32,
    cached_occ: f32,
    cached_cab: f32,
    cached_alpha: f32,
    cached_gain: f32,
    smooth_alpha: f32,
    z1: f32,
    z2: f32,
}

impl OcclusionCabinFilter {
    /// Creates an unoccluded filter at `sample_rate_hz`.
    #[must_use]
    pub fn new(sample_rate_hz: f32) -> Self {
        let sr = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        let smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.015 * sr))).clamp(0.0, 1.0);
        Self {
            sample_rate_hz: sr,
            ln_occ_ratio: libm::logf(MIN_OCCLUSION_CUTOFF_HZ / OPEN_CUTOFF_HZ),
            ln_cab_ratio: libm::logf(MIN_CABIN_SEAL_CUTOFF_HZ / OPEN_CUTOFF_HZ),
            smoothed_occlusion: 0.0,
            smoothed_cabin: 0.0,
            cached_occ: 0.0,
            cached_cab: 0.0,
            cached_alpha: 1.0,
            cached_gain: 1.0,
            smooth_alpha,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Updates the operating sample rate and resets filter memory without allocating.
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate_hz: f32) {
        let sr = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        self.sample_rate_hz = sr;
        self.smooth_alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (0.015 * sr))).clamp(0.0, 1.0);
        self.reset();
    }

    #[inline]
    fn refresh_coeffs_if_dirty(&mut self) {
        if (self.smoothed_occlusion - self.cached_occ).abs() <= 1e-4
            && (self.smoothed_cabin - self.cached_cab).abs() <= 1e-4
        {
            return;
        }
        self.cached_occ = self.smoothed_occlusion;
        self.cached_cab = self.smoothed_cabin;
        if self.cached_occ < 1e-5 && self.cached_cab < 1e-5 {
            self.cached_alpha = 1.0;
            self.cached_gain = 1.0;
            return;
        }
        let occ_fc =
            OPEN_CUTOFF_HZ * crate::fast_math::fast_exp(self.cached_occ * self.ln_occ_ratio);
        let cab_fc =
            OPEN_CUTOFF_HZ * crate::fast_math::fast_exp(self.cached_cab * self.ln_cab_ratio);
        let cutoff = occ_fc.min(cab_fc);
        self.cached_alpha = one_pole_alpha(cutoff, self.sample_rate_hz);
        // Broadband attenuation: up to -12 dB wall occlusion + -9 dB sealed cabin body.
        let atten_db = -(self.cached_occ * 12.0 + self.cached_cab * 9.0);
        self.cached_gain = crate::fast_math::db_to_linear(atten_db);
    }

    /// Processes one sample with normalized `occlusion` (`0..1`) and `cabin_seal` (`0..1`).
    #[inline]
    pub fn process_sample(&mut self, x: f32, occlusion: f32, cabin_seal: f32) -> f32 {
        let tgt_occ = occlusion.clamp(0.0, 1.0);
        let tgt_cab = cabin_seal.clamp(0.0, 1.0);
        if tgt_occ == 0.0
            && tgt_cab == 0.0
            && self.smoothed_occlusion < 1e-5
            && self.smoothed_cabin < 1e-5
        {
            self.smoothed_occlusion = 0.0;
            self.smoothed_cabin = 0.0;
            self.cached_occ = 0.0;
            self.cached_cab = 0.0;
            self.cached_alpha = 1.0;
            self.cached_gain = 1.0;
            self.z1 = x;
            self.z2 = x;
            return x;
        }
        self.smoothed_occlusion += self.smooth_alpha * (tgt_occ - self.smoothed_occlusion);
        self.smoothed_cabin += self.smooth_alpha * (tgt_cab - self.smoothed_cabin);
        self.refresh_coeffs_if_dirty();

        let scaled = x * self.cached_gain;
        self.z1 += self.cached_alpha * (scaled - self.z1);
        self.z2 += self.cached_alpha * (self.z1 - self.z2);
        self.z2
    }

    /// Resets filter state.
    #[inline]
    pub const fn reset(&mut self) {
        self.smoothed_occlusion = 0.0;
        self.smoothed_cabin = 0.0;
        self.cached_occ = 0.0;
        self.cached_cab = 0.0;
        self.cached_alpha = 1.0;
        self.cached_gain = 1.0;
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Zero-allocation fractional propagation delay line modeling `343 m/s` speed of sound with
/// 4-point Hermite cubic interpolation and slew-limited Doppler smoothing.
#[derive(Debug, Clone)]
pub struct SpeedOfSoundDelay {
    ring: alloc::boxed::Box<[f32]>,
    write_pos: usize,
    sample_rate_hz: f32,
    current_delay_samples: f32,
    max_slew_per_sample: f32,
    initialized: bool,
}

impl SpeedOfSoundDelay {
    /// Allocates the fixed propagation delay ring directly on the heap (off the audio thread).
    #[must_use]
    pub fn new(sample_rate_hz: f32) -> Self {
        Self {
            ring: alloc::vec![0.0_f32; PROPAGATION_DELAY_RING_LEN].into_boxed_slice(),
            write_pos: 0,
            sample_rate_hz: sample_rate_hz.max(MIN_SAMPLE_RATE_HZ),
            current_delay_samples: 0.0,
            max_slew_per_sample: DEFAULT_MAX_DELAY_SLEW_SAMPLES,
            initialized: false,
        }
    }

    /// Clears the ring buffer and resets delay slew state with zero allocations.
    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.write_pos = 0;
        self.current_delay_samples = 0.0;
        self.initialized = false;
    }

    /// Updates the operating sample rate and clears the existing ring buffer with zero allocations.
    pub fn set_sample_rate(&mut self, sample_rate_hz: f32) {
        self.sample_rate_hz = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        self.reset();
    }

    /// Returns the maximum representable propagation distance in meters at `speed_of_sound_mps`.
    #[inline]
    #[must_use]
    pub fn max_distance_m(&self, speed_of_sound_mps: f32) -> f32 {
        let max_samples = (PROPAGATION_DELAY_RING_LEN - 4) as f32;
        (max_samples / self.sample_rate_hz) * speed_of_sound_mps.max(100.0)
    }

    /// Pushes `input` and reads the Hermite-interpolated sample delayed by `distance_m / c`.
    #[inline]
    pub fn process_sample(&mut self, input: f32, distance_m: f32, speed_of_sound_mps: f32) -> f32 {
        let wp = self.write_pos & PROPAGATION_DELAY_RING_MASK;
        self.ring[wp] = if input.is_finite() { input } else { 0.0 };

        let c = speed_of_sound_mps.max(100.0);
        let max_delay = (PROPAGATION_DELAY_RING_LEN - 4) as f32;
        let target_delay = if distance_m.is_finite() {
            ((distance_m.max(0.0) / c) * self.sample_rate_hz).clamp(0.0, max_delay)
        } else {
            0.0
        };
        if self.initialized {
            let delta = (target_delay - self.current_delay_samples)
                .clamp(-self.max_slew_per_sample, self.max_slew_per_sample);
            self.current_delay_samples += delta;
        } else {
            self.current_delay_samples = target_delay;
            self.initialized = true;
        }

        let out = self.read_hermite(wp, self.current_delay_samples);
        self.write_pos = (wp + 1) & PROPAGATION_DELAY_RING_MASK;
        out
    }

    #[inline]
    fn read_hermite(&self, write_pos: usize, delay_samples: f32) -> f32 {
        if delay_samples <= 1e-5 {
            return self.ring[write_pos & PROPAGATION_DELAY_RING_MASK];
        }
        // For sub-sample delays (`0 < d < 1`), avoid reading `write_pos + 1` (the oldest sample in
        // the circular buffer) as a fake future tap by using causal linear interpolation.
        if delay_samples < 1.0 {
            let x0 = self.ring[write_pos & PROPAGATION_DELAY_RING_MASK];
            let x1 = self.ring
                [(write_pos + PROPAGATION_DELAY_RING_LEN - 1) & PROPAGATION_DELAY_RING_MASK];
            return x0 + (x1 - x0) * delay_samples;
        }
        let d_int = delay_samples as usize;
        let t = delay_samples - (d_int as f32);
        let xm1 = self.ring
            [(write_pos + PROPAGATION_DELAY_RING_LEN - d_int + 1) & PROPAGATION_DELAY_RING_MASK];
        let x0 = self.ring
            [(write_pos + PROPAGATION_DELAY_RING_LEN - d_int) & PROPAGATION_DELAY_RING_MASK];
        let x1 = self.ring
            [(write_pos + PROPAGATION_DELAY_RING_LEN - d_int - 1) & PROPAGATION_DELAY_RING_MASK];
        let x2 = self.ring
            [(write_pos + PROPAGATION_DELAY_RING_LEN - d_int - 2) & PROPAGATION_DELAY_RING_MASK];
        let c0 = x0;
        let c1 = 0.5 * (x1 - xm1);
        let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
        let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
        ((c3 * t + c2) * t + c1) * t + c0
    }
}

/// Listener pose (right-handed basis: `forward`, `left`, `up` orthonormal) for SIMD batch evaluation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialListenerFrame {
    pub position: SpatialPosition3D,
    pub forward: SpatialPosition3D,
    pub left: SpatialPosition3D,
    pub up: SpatialPosition3D,
    pub velocity: SpatialPosition3D,
}

impl Default for SpatialListenerFrame {
    fn default() -> Self {
        Self {
            position: SpatialPosition3D::new(0.0, 0.0, 0.0),
            forward: SpatialPosition3D::new(1.0, 0.0, 0.0),
            left: SpatialPosition3D::new(0.0, 1.0, 0.0),
            up: SpatialPosition3D::new(0.0, 0.0, 1.0),
            velocity: SpatialPosition3D::new(0.0, 0.0, 0.0),
        }
    }
}

/// 4-source Structure-of-Arrays input packet for [`compute_spatial_batch_x4`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialBatchInputX4 {
    pub pos_x: [f32; 4],
    pub pos_y: [f32; 4],
    pub pos_z: [f32; 4],
    pub vel_x: [f32; 4],
    pub vel_y: [f32; 4],
    pub vel_z: [f32; 4],
    pub ref_distance_m: [f32; 4],
    pub rolloff: [f32; 4],
}

/// 4-source SIMD spatial evaluation output (`wide::f32x4` on SSE/NEON/`wasm32+simd128`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialBatchOutputX4 {
    /// Euclidean distance from listener to each source in meters.
    pub distance_m: [f32; 4],
    /// Inverse-distance linear attenuation gain in `[0.0, 1.0]`.
    pub distance_gain: [f32; 4],
    /// Head-relative horizontal azimuth in radians (`0` = front, `+PI/2` = left).
    pub azimuth_rad: [f32; 4],
    /// Head-relative vertical elevation in radians (`+PI/2` = up).
    pub elevation_rad: [f32; 4],
    /// Doppler pitch ratio `(c + v_listener_r) / (c + v_source_r)` along listener->source, clamped to `[0.5, 2.0]`.
    pub doppler_ratio: [f32; 4],
    /// Propagation delay in seconds (`distance_m / speed_of_sound_mps`).
    pub delay_secs: [f32; 4],
}

/// Evaluates 4 3D audio sources simultaneously using portable `wide::f32x4` SIMD lanes.
#[must_use]
pub fn compute_spatial_batch_x4(
    listener: &SpatialListenerFrame,
    sources: &SpatialBatchInputX4,
    speed_of_sound_mps: f32,
) -> SpatialBatchOutputX4 {
    let dx = f32x4::from(sources.pos_x) - f32x4::splat(listener.position.x);
    let dy = f32x4::from(sources.pos_y) - f32x4::splat(listener.position.y);
    let dz = f32x4::from(sources.pos_z) - f32x4::splat(listener.position.z);

    let dist_sq = dx * dx + dy * dy + dz * dz;
    let eps = f32x4::splat(1e-6);
    let dist = dist_sq.max(eps).sqrt();
    let inv_dist = f32x4::splat(1.0) / dist;

    let nx = dx * inv_dist;
    let ny = dy * inv_dist;
    let nz = dz * inv_dist;

    // Project onto listener head-local frame.
    let local_fwd = nx * f32x4::splat(listener.forward.x)
        + ny * f32x4::splat(listener.forward.y)
        + nz * f32x4::splat(listener.forward.z);
    let local_left = nx * f32x4::splat(listener.left.x)
        + ny * f32x4::splat(listener.left.y)
        + nz * f32x4::splat(listener.left.z);
    let local_up = (nx * f32x4::splat(listener.up.x)
        + ny * f32x4::splat(listener.up.y)
        + nz * f32x4::splat(listener.up.z))
    .max(f32x4::splat(-1.0))
    .min(f32x4::splat(1.0));

    // Inverse-distance rolloff: ref / (ref + rolloff * max(d - ref, 0)).
    let ref_d = f32x4::from(sources.ref_distance_m).max(f32x4::splat(0.1));
    let rolloff = f32x4::from(sources.rolloff).max(f32x4::splat(0.0));
    let excess = (dist - ref_d).max(f32x4::splat(0.0));
    let gain = (ref_d / (ref_d + rolloff * excess))
        .max(f32x4::splat(0.0))
        .min(f32x4::splat(1.0));

    // Radial velocities for Doppler pitch shift.
    let c = f32x4::splat(speed_of_sound_mps.max(100.0));
    let v_src_r = f32x4::from(sources.vel_x) * nx
        + f32x4::from(sources.vel_y) * ny
        + f32x4::from(sources.vel_z) * nz;
    let v_lis_r = f32x4::splat(listener.velocity.x) * nx
        + f32x4::splat(listener.velocity.y) * ny
        + f32x4::splat(listener.velocity.z) * nz;
    let denom = (c + v_src_r).max(f32x4::splat(20.0));
    let doppler = ((c + v_lis_r) / denom)
        .max(f32x4::splat(0.5))
        .min(f32x4::splat(2.0));
    let delay_secs = dist / c;

    let fwd_arr: [f32; 4] = local_fwd.into();
    let left_arr: [f32; 4] = local_left.into();
    let up_arr: [f32; 4] = local_up.into();
    let mut azimuth_rad = [0.0_f32; 4];
    let mut elevation_rad = [0.0_f32; 4];
    for i in 0..4 {
        azimuth_rad[i] = libm::atan2f(left_arr[i], fwd_arr[i]);
        elevation_rad[i] = libm::asinf(up_arr[i]);
    }

    SpatialBatchOutputX4 {
        distance_m: dist.into(),
        distance_gain: gain.into(),
        azimuth_rad,
        elevation_rad,
        doppler_ratio: doppler.into(),
        delay_secs: delay_secs.into(),
    }
}

/// Per-voice instantaneous 3D spatial pose and obstruction state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialVoicePose {
    /// Distance from listener to emitter in meters (`>= 0.0`).
    pub distance_m: f32,
    /// Head-relative horizontal azimuth in radians (`0` = front, `+PI/2` = left).
    pub azimuth_rad: f32,
    /// Head-relative vertical elevation in radians (`+PI/2` = up).
    pub elevation_rad: f32,
    /// Normalized wall/obstacle occlusion in `[0.0, 1.0]`.
    pub occlusion: f32,
    /// Normalized interior/vehicle cabin seal in `[0.0, 1.0]`.
    pub cabin_seal: f32,
}

impl Default for SpatialVoicePose {
    #[inline]
    fn default() -> Self {
        Self {
            distance_m: 1.5,
            azimuth_rad: 0.0,
            elevation_rad: 0.0,
            occlusion: 0.0,
            cabin_seal: 0.0,
        }
    }
}

/// Complete zero-allocation 3D spatial voice processor:
/// `SpeedOfSoundDelay` -> `Iso9613AirFilter` -> `OcclusionCabinFilter` -> `BinauralHrtfDecoder`.
#[derive(Debug, Clone)]
pub struct Spatial3dProcessor {
    delay: SpeedOfSoundDelay,
    air: Iso9613AirFilter,
    occlusion: OcclusionCabinFilter,
    hrtf: BinauralHrtfDecoder,
    atmosphere: AtmosphereConditions,
    cached_speed_mps: f32,
    cached_pan: BinauralPanCoeffs,
    last_azimuth_rad: f32,
    last_elevation_rad: f32,
    pan_initialized: bool,
    ref_distance_m: f32,
    rolloff: f32,
    last_air_dist_m: f32,
    smoothed_dist_gain: f32,
    gain_smooth_alpha: f32,
    gain_initialized: bool,
}

impl Spatial3dProcessor {
    /// Constructs a pre-allocated 3D binaural emitter processor at `sample_rate_hz`.
    #[must_use]
    pub fn new(sample_rate_hz: f32) -> Self {
        let sr = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        let atmosphere = AtmosphereConditions::default();
        let hrtf = BinauralHrtfDecoder::new(sr);
        let cached_pan = hrtf.compute_pan_coeffs(0.0, 0.0);
        let gain_smooth_alpha =
            (1.0 - crate::fast_math::fast_exp(-1.0 / (0.005 * sr))).clamp(0.0, 1.0);
        Self {
            delay: SpeedOfSoundDelay::new(sr),
            air: Iso9613AirFilter::new(sr),
            occlusion: OcclusionCabinFilter::new(sr),
            hrtf,
            cached_speed_mps: atmosphere.speed_of_sound_mps(),
            atmosphere,
            cached_pan,
            last_azimuth_rad: 0.0,
            last_elevation_rad: 0.0,
            pan_initialized: true,
            ref_distance_m: 1.5,
            rolloff: 1.0,
            last_air_dist_m: -1.0,
            smoothed_dist_gain: 1.0,
            gain_smooth_alpha,
            gain_initialized: false,
        }
    }

    /// Updates the sample rate in place and clears delay/filter state with zero heap allocations.
    pub fn set_sample_rate(&mut self, sample_rate_hz: f32) {
        let sr = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        self.delay.set_sample_rate(sr);
        self.air.set_sample_rate(sr);
        self.occlusion.set_sample_rate(sr);
        self.hrtf.set_sample_rate(sr);
        self.gain_smooth_alpha =
            (1.0 - crate::fast_math::fast_exp(-1.0 / (0.005 * sr))).clamp(0.0, 1.0);
        self.pan_initialized = false;
        self.last_air_dist_m = -1.0;
        self.gain_initialized = false;
    }

    /// Updates ambient atmospheric temperature, humidity, and pressure.
    #[inline]
    pub fn set_atmosphere(&mut self, atmosphere: AtmosphereConditions) {
        if self.atmosphere != atmosphere {
            self.atmosphere = atmosphere;
            self.cached_speed_mps = atmosphere.speed_of_sound_mps();
            self.last_air_dist_m = -1.0;
        }
    }

    /// Sets inverse-distance reference distance (`>= 0.1 m`) and rolloff factor (`>= 0.0`).
    #[inline]
    pub const fn set_distance_curve(&mut self, ref_distance_m: f32, rolloff: f32) {
        self.ref_distance_m = ref_distance_m.max(0.1);
        self.rolloff = rolloff.max(0.0);
    }

    /// Resets all delay lines and filter states without allocating.
    pub fn reset(&mut self) {
        self.delay.reset();
        self.air.reset();
        self.occlusion.reset();
        self.hrtf.reset();
        self.last_air_dist_m = -1.0;
        self.pan_initialized = false;
        self.gain_initialized = false;
    }

    #[inline]
    fn refresh_pose_caches(
        &mut self,
        distance_m: f32,
        azimuth_rad: f32,
        elevation_rad: f32,
    ) -> f32 {
        let d = if distance_m.is_finite() {
            distance_m.max(0.0)
        } else {
            0.0
        };
        if (d - self.last_air_dist_m).abs() > 0.25 {
            self.air.update_distance(d, self.atmosphere);
            self.last_air_dist_m = d;
        }
        let az = if azimuth_rad.is_finite() {
            azimuth_rad
        } else {
            0.0
        };
        let el = if elevation_rad.is_finite() {
            elevation_rad
        } else {
            0.0
        };
        if !self.pan_initialized
            || (az - self.last_azimuth_rad).abs() > 1e-4
            || (el - self.last_elevation_rad).abs() > 1e-4
        {
            self.cached_pan = self.hrtf.compute_pan_coeffs(az, el);
            self.last_azimuth_rad = az;
            self.last_elevation_rad = el;
            self.pan_initialized = true;
        }
        d
    }

    #[inline]
    fn step_sample_cached(
        &mut self,
        mono: f32,
        distance_m: f32,
        target_dist_gain: f32,
        occlusion: f32,
        cabin_seal: f32,
    ) -> (f32, f32) {
        if self.gain_initialized {
            self.smoothed_dist_gain +=
                self.gain_smooth_alpha * (target_dist_gain - self.smoothed_dist_gain);
        } else {
            self.smoothed_dist_gain = target_dist_gain;
            self.gain_initialized = true;
        }
        let delayed = self.delay.process_sample(
            mono * self.smoothed_dist_gain,
            distance_m,
            self.cached_speed_mps,
        );
        let aired = self.air.process_sample(delayed);
        let occluded = self.occlusion.process_sample(aired, occlusion, cabin_seal);
        self.hrtf
            .decode_mono_with_coeffs(occluded, &self.cached_pan)
    }

    /// Processes a mono sample into binaural stereo `(left, right)` with zero allocations.
    #[inline]
    pub fn process_sample(&mut self, mono: f32, pose: SpatialVoicePose) -> (f32, f32) {
        let d = self.refresh_pose_caches(pose.distance_m, pose.azimuth_rad, pose.elevation_rad);
        let excess = (d - self.ref_distance_m).max(0.0);
        let target_gain = self.ref_distance_m / (self.ref_distance_m + self.rolloff * excess);
        self.step_sample_cached(mono, d, target_gain, pose.occlusion, pose.cabin_seal)
    }

    /// Processes a mono block into stereo `(out_l, out_r)` with zero allocations and once-per-block
    /// spatial coefficient updates.
    pub fn process_block_into(
        &mut self,
        mono_in: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
        pose: SpatialVoicePose,
    ) {
        let frames = mono_in.len().min(out_l.len()).min(out_r.len());
        if frames == 0 {
            return;
        }
        let d = self.refresh_pose_caches(pose.distance_m, pose.azimuth_rad, pose.elevation_rad);
        let excess = (d - self.ref_distance_m).max(0.0);
        let target_gain = self.ref_distance_m / (self.ref_distance_m + self.rolloff * excess);
        for i in 0..frames {
            let (l, r) = self.step_sample_cached(
                mono_in[i],
                d,
                target_gain,
                pose.occlusion,
                pose.cabin_seal,
            );
            out_l[i] = l;
            out_r[i] = r;
        }
    }
}
