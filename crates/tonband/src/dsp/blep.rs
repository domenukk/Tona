//! Eight-point polynomial band-limited step (`BLEP`) residual.
//!
//! The classic two-point `PolyBLEP` (parabolic residual spanning one sample each side of the
//! discontinuity) leaves sawtooth and pulse aliases only 30-40 dB below the fundamental at
//! lead-register pitches (C6 saw at 44.1 kHz: worst alias -35 dBc). The residual here is the
//! integral of the septic (7th-order) B-spline minus the unit step: a smooth step spanning four
//! samples on each side of the discontinuity. It is still evaluated statelessly from the phase
//! distance to the nearest edge, so every oscillator that calls `poly_blep` benefits, and at the
//! same C6 the worst alias drops to about -60 dBc (inharmonic-to-harmonic HF energy -41 dB).
//!
//! The polynomial pieces were derived symbolically (`sympy`) from the Cox-de Boor form of the
//! B-spline; the integral over the support is exactly 1 and the residual is exactly ±1/2 at the
//! edge and 0 at ±4 samples.

#[cfg(feature = "simd")]
use wide::f32x8;

/// Half the kernel support in samples: the residual is non-zero for `|x| < BLEP_HALF_SUPPORT`.
pub const BLEP_HALF_SUPPORT: f32 = 4.0;
/// Largest phase increment (`1 / 8 = 0.125`) at which the `±4`-sample septic BLEP support does
/// not wrap onto itself across one period.
pub const BLEP_MAX_PHASE_INC: f32 = 1.0 / (2.0 * BLEP_HALF_SUPPORT);
/// Nyquist phase increment (`0.5` cycles/sample) at or above which oscillators mute to `0.0`.
pub const BLEP_NYQUIST_PHASE_INC: f32 = 0.5;
/// Smallest phase increment accepted (avoids division by zero for a stopped oscillator).
pub const BLEP_MIN_PHASE_INC: f32 = 1e-9;
/// Number of unit-width polynomial segments across `[-4, 4)`.
const SEGMENT_COUNT: usize = 8;
/// Degree-8 polynomial: nine coefficients per segment, lowest order first.
const COEFF_COUNT: usize = 9;
/// Offset that maps `x in [-4, 4)` onto the segment index `0..8`.
const SEGMENT_INDEX_OFFSET: f32 = BLEP_HALF_SUPPORT;
/// The unit step of a bipolar saw / pulse is 2.0, so the unit-step residual is doubled.
const BIPOLAR_STEP_HEIGHT: f32 = 2.0;

/// Residual `R(x) = S(x) - u(x)` of the integrated septic B-spline, one polynomial per unit
/// segment of `x` (distance to the discontinuity in samples), lowest order coefficient first.
/// Exact rationals from the symbolic derivation (`sympy`), evaluated at compile time.
const RESIDUAL_SEGMENTS: [[f32; COEFF_COUNT]; SEGMENT_COUNT] = [
    // x in [-4, -3)
    [
        512.0 / 315.0,
        1024.0 / 315.0,
        128.0 / 45.0,
        64.0 / 45.0,
        4.0 / 9.0,
        4.0 / 45.0,
        1.0 / 90.0,
        1.0 / 1260.0,
        1.0 / 40320.0,
    ],
    // x in [-3, -2)
    [
        233.0 / 720.0,
        -139.0 / 630.0,
        -217.0 / 180.0,
        -23.0 / 18.0,
        -49.0 / 72.0,
        -19.0 / 90.0,
        -7.0 / 180.0,
        -1.0 / 252.0,
        -1.0 / 5760.0,
    ],
    // x in [-2, -1)
    [
        361.0 / 720.0,
        103.0 / 210.0,
        7.0 / 180.0,
        -1.0 / 30.0,
        7.0 / 72.0,
        1.0 / 10.0,
        7.0 / 180.0,
        1.0 / 140.0,
        1.0 / 1920.0,
    ],
    // x in [-1, 0)
    [
        1.0 / 2.0,
        151.0 / 315.0,
        0.0,
        -1.0 / 9.0,
        0.0,
        1.0 / 45.0,
        0.0,
        -1.0 / 252.0,
        -1.0 / 1152.0,
    ],
    // x in [0, 1)
    [
        -1.0 / 2.0,
        151.0 / 315.0,
        0.0,
        -1.0 / 9.0,
        0.0,
        1.0 / 45.0,
        0.0,
        -1.0 / 252.0,
        1.0 / 1152.0,
    ],
    // x in [1, 2)
    [
        -361.0 / 720.0,
        103.0 / 210.0,
        -7.0 / 180.0,
        -1.0 / 30.0,
        -7.0 / 72.0,
        1.0 / 10.0,
        -7.0 / 180.0,
        1.0 / 140.0,
        -1.0 / 1920.0,
    ],
    // x in [2, 3)
    [
        -233.0 / 720.0,
        -139.0 / 630.0,
        217.0 / 180.0,
        -23.0 / 18.0,
        49.0 / 72.0,
        -19.0 / 90.0,
        7.0 / 180.0,
        -1.0 / 252.0,
        1.0 / 5760.0,
    ],
    // x in [3, 4)
    [
        -512.0 / 315.0,
        1024.0 / 315.0,
        -128.0 / 45.0,
        64.0 / 45.0,
        -4.0 / 9.0,
        4.0 / 45.0,
        -1.0 / 90.0,
        1.0 / 1260.0,
        -1.0 / 40320.0,
    ],
];

/// Unit-step residual at a signed distance `x` (in samples) from a discontinuity.
/// Positive just before the edge (`+0.5` at `0-`), negative just after (`-0.5` at `0+`), zero
/// outside `|x| < 4`.
#[inline]
#[must_use]
pub fn unit_step_residual(x: f32) -> f32 {
    if !(x > -BLEP_HALF_SUPPORT && x < BLEP_HALF_SUPPORT) {
        return 0.0;
    }
    let segment = ((x + SEGMENT_INDEX_OFFSET) as usize).min(SEGMENT_COUNT - 1);
    let raw = match segment {
        0 => {
            let u = x + BLEP_HALF_SUPPORT;
            let u2 = u * u;
            let u4 = u2 * u2;
            (u4 * u4) * (1.0 / 40320.0)
        }
        7 => {
            let u = BLEP_HALF_SUPPORT - x;
            let u2 = u * u;
            let u4 = u2 * u2;
            -(u4 * u4) * (1.0 / 40320.0)
        }
        _ => RESIDUAL_SEGMENTS[segment]
            .iter()
            .rev()
            .fold(0.0_f32, |acc, &c| acc * x + c),
    };
    if x < 0.0 {
        raw.clamp(0.0, 0.5)
    } else {
        raw.clamp(-0.5, 0.0)
    }
}

/// Clamped phase increment used to map a phase distance onto samples for the septic kernel.
#[inline]
#[must_use]
pub const fn effective_phase_inc(dt: f32) -> f32 {
    dt.clamp(BLEP_MIN_PHASE_INC, BLEP_MAX_PHASE_INC)
}

/// Classic two-point quadratic `PolyBLEP` residual for high pitches (`0.125 < dt < 0.5`) or
/// narrow pulse widths where the `±4`-sample septic window would overlap adjacent edges.
#[inline]
#[must_use]
pub fn two_point_bipolar_blep(t: f32, dt: f32) -> f32 {
    if dt <= 0.0 || dt >= BLEP_NYQUIST_PHASE_INC {
        return 0.0;
    }
    if t < dt {
        let u = t / dt;
        u + u - u * u - 1.0
    } else if t > 1.0 - dt {
        let u = (t - 1.0) / dt;
        u * u + u + u + 1.0
    } else {
        0.0
    }
}

/// Bipolar BLEP residual for a wrapped phase `t in [0, 1)` with its discontinuity at `t = 0`.
///
/// Uses the 8-point septic B-spline residual for `dt <= BLEP_MAX_PHASE_INC` (`0.125`), falls back
/// to 2-point quadratic `PolyBLEP` for `0.125 < dt < 0.5`, and returns `0.0` at/above Nyquist.
#[inline]
#[must_use]
pub fn bipolar_blep(t: f32, dt: f32) -> f32 {
    if dt >= BLEP_NYQUIST_PHASE_INC {
        return 0.0;
    }
    if dt > BLEP_MAX_PHASE_INC {
        return two_point_bipolar_blep(t, dt);
    }
    let inc = dt.max(BLEP_MIN_PHASE_INC);
    let reach = BLEP_HALF_SUPPORT * inc;
    if t < reach {
        BIPOLAR_STEP_HEIGHT * unit_step_residual(t / inc)
    } else if t > 1.0 - reach {
        BIPOLAR_STEP_HEIGHT * unit_step_residual((t - 1.0) / inc)
    } else {
        0.0
    }
}

/// Pure-SIMD 8-lane evaluation of [`bipolar_blep_vec`] for the two-point quadratic fallback.
#[cfg(feature = "simd")]
#[inline]
#[must_use]
pub fn two_point_bipolar_blep_vec(t: f32x8, dt: f32x8) -> f32x8 {
    let one = f32x8::ONE;
    let nyq_mask = dt.simd_ge(f32x8::splat(BLEP_NYQUIST_PHASE_INC));
    let dt_safe = dt.max(f32x8::splat(BLEP_MIN_PHASE_INC));
    let m_lo = t.simd_lt(dt_safe);
    let m_hi = t.simd_gt(one - dt_safe);
    let u_lo = t / dt_safe;
    let b_lo = u_lo + u_lo - u_lo * u_lo - one;
    let u_hi = (t - one) / dt_safe;
    let b_hi = u_hi * u_hi + u_hi + u_hi + one;
    let res = m_lo.select(b_lo, m_hi.select(b_hi, f32x8::ZERO));
    nyq_mask.select(f32x8::ZERO, res)
}

/// Fast 8-lane evaluation of [`bipolar_blep`] when all 8 lanes share a uniform phase increment `dt0`.
#[cfg(feature = "simd")]
#[inline(always)]
#[must_use]
pub fn bipolar_blep_uniform_dt_vec(t: f32x8, dt0: f32) -> f32x8 {
    if !dt0.is_finite() || dt0 <= 0.0 || dt0 >= BLEP_NYQUIST_PHASE_INC {
        return f32x8::ZERO;
    }
    if dt0 > BLEP_MAX_PHASE_INC {
        return two_point_bipolar_blep_vec(t, f32x8::splat(dt0));
    }
    let inc0 = dt0.max(BLEP_MIN_PHASE_INC);
    let reach = f32x8::splat(BLEP_HALF_SUPPORT * inc0);
    let one = f32x8::ONE;
    let mask_low = t.simd_lt(reach);
    let mask_high = t.simd_gt(one - reach);
    let active = mask_low | mask_high;
    if !active.any() {
        return f32x8::ZERO;
    }
    let a = mask_low.select(t, one - t) * f32x8::splat(1.0 / inc0);
    let scale = mask_low.select(
        f32x8::splat(BIPOLAR_STEP_HEIGHT),
        f32x8::splat(-BIPOLAR_STEP_HEIGHT),
    );
    let m1 = a.simd_ge(one);
    let m2 = a.simd_ge(f32x8::splat(2.0));
    let m3 = a.simd_ge(f32x8::splat(3.0));
    let mut poly = f32x8::ZERO;
    for d in (0..COEFF_COUNT).rev() {
        let c01 = m1.select(
            f32x8::splat(RESIDUAL_SEGMENTS[5][d]),
            f32x8::splat(RESIDUAL_SEGMENTS[4][d]),
        );
        let c23 = m3.select(
            f32x8::splat(RESIDUAL_SEGMENTS[7][d]),
            f32x8::splat(RESIDUAL_SEGMENTS[6][d]),
        );
        let coeff = m2.select(c23, c01);
        poly = poly.mul_add(a, coeff);
    }
    let poly = poly.max(f32x8::splat(-0.5)).min(f32x8::ZERO);
    active.select(scale * poly, f32x8::ZERO)
}

/// Pure-SIMD 8-lane evaluation of [`bipolar_blep`].
#[cfg(feature = "simd")]
#[inline]
#[must_use]
pub fn bipolar_blep_vec(t: f32x8, dt: f32x8) -> f32x8 {
    let high_mask = dt.simd_gt(f32x8::splat(BLEP_MAX_PHASE_INC));
    let all_high = high_mask.all();
    if all_high {
        return two_point_bipolar_blep_vec(t, dt);
    }

    let inc = dt
        .max(f32x8::splat(BLEP_MIN_PHASE_INC))
        .min(f32x8::splat(BLEP_MAX_PHASE_INC));
    let reach = f32x8::splat(BLEP_HALF_SUPPORT) * inc;
    let one = f32x8::ONE;
    let mask_low = t.simd_lt(reach);
    let mask_high = t.simd_gt(one - reach);
    let active = mask_low | mask_high;
    let septic = if active.any() {
        let a = mask_low.select(t, one - t) / inc;
        let scale = mask_low.select(
            f32x8::splat(BIPOLAR_STEP_HEIGHT),
            f32x8::splat(-BIPOLAR_STEP_HEIGHT),
        );

        let m1 = a.simd_ge(one);
        let m2 = a.simd_ge(f32x8::splat(2.0));
        let m3 = a.simd_ge(f32x8::splat(3.0));

        let mut poly = f32x8::ZERO;
        for d in (0..COEFF_COUNT).rev() {
            let c01 = m1.select(
                f32x8::splat(RESIDUAL_SEGMENTS[5][d]),
                f32x8::splat(RESIDUAL_SEGMENTS[4][d]),
            );
            let c23 = m3.select(
                f32x8::splat(RESIDUAL_SEGMENTS[7][d]),
                f32x8::splat(RESIDUAL_SEGMENTS[6][d]),
            );
            let coeff = m2.select(c23, c01);
            poly = poly.mul_add(a, coeff);
        }
        let poly = poly.max(f32x8::splat(-0.5)).min(f32x8::ZERO);
        active.select(scale * poly, f32x8::ZERO)
    } else {
        f32x8::ZERO
    };

    if high_mask.any() {
        high_mask.select(two_point_bipolar_blep_vec(t, dt), septic)
    } else {
        septic
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGE_TOLERANCE: f32 = 1e-5;
    const CONTINUITY_TOLERANCE: f32 = 1e-4;
    const FINE_STEPS: usize = 4_000;

    #[test]
    fn residual_is_half_step_at_the_edge_and_zero_at_the_support_ends() {
        assert!((unit_step_residual(-1e-6) - 0.5).abs() < EDGE_TOLERANCE);
        assert!((unit_step_residual(1e-6) + 0.5).abs() < EDGE_TOLERANCE);
        assert!(unit_step_residual(-4.0).abs() < EDGE_TOLERANCE);
        assert!(unit_step_residual(4.0).abs() < EDGE_TOLERANCE);
        assert_eq!(unit_step_residual(-7.0), 0.0);
        assert_eq!(unit_step_residual(9.0), 0.0);
    }

    #[test]
    fn residual_is_continuous_across_segment_boundaries() {
        for boundary in [-3.0_f32, -2.0, -1.0, 1.0, 2.0, 3.0] {
            let before = unit_step_residual(boundary - 1e-4);
            let after = unit_step_residual(boundary + 1e-4);
            assert!(
                (before - after).abs() < CONTINUITY_TOLERANCE,
                "discontinuity at {boundary}: {before} vs {after}"
            );
        }
    }

    #[test]
    fn residual_is_odd_symmetric_and_monotone_step() {
        let mut previous = unit_step_residual(-4.0) + 0.0;
        for i in 1..FINE_STEPS {
            let x = -4.0 + 8.0 * (i as f32) / (FINE_STEPS as f32);
            if x.abs() < 1e-3 {
                continue;
            }
            let value = unit_step_residual(x);
            let mirrored = unit_step_residual(-x);
            assert!(
                (value + mirrored).abs() < CONTINUITY_TOLERANCE,
                "not odd at {x}"
            );
            // S(x) = R(x) + u(x) must never decrease.
            let step = if x >= 0.0 { 1.0 } else { 0.0 };
            let smooth_step = value + step;
            assert!(
                smooth_step + CONTINUITY_TOLERANCE >= previous,
                "S decreases at {x}"
            );
            previous = smooth_step;
        }
    }

    #[test]
    fn bipolar_blep_matches_two_point_sign_convention() {
        let dt = 0.01;
        assert!(
            bipolar_blep(dt * 0.5, dt) < 0.0,
            "just after the edge the residual is negative"
        );
        assert!(
            bipolar_blep(1.0 - dt * 0.5, dt) > 0.0,
            "just before the edge it is positive"
        );
        assert_eq!(bipolar_blep(0.5, dt), 0.0);
    }

    #[cfg(feature = "simd")]
    #[test]
    fn bipolar_blep_vec_matches_scalar_on_inactive_and_mixed_lanes() {
        let dt = 0.02_f32;
        let dt_vec = f32x8::splat(dt);

        // 1. All lanes outside the support window: exercises the fast `!active.any()` early exit.
        let inactive = f32x8::from([0.15, 0.25, 0.35, 0.45, 0.55, 0.65, 0.75, 0.85]);
        assert_eq!(bipolar_blep_vec(inactive, dt_vec).to_array(), [0.0; 8]);

        // 2. Mixed lanes spanning all four positive segments, all four negative segments, and inactive middle.
        let phases = [
            0.25 * dt,
            1.40 * dt,
            2.60 * dt,
            3.75 * dt,
            0.50,
            1.0 - 3.75 * dt,
            1.0 - 2.20 * dt,
            1.0 - 0.35 * dt,
        ];
        let vec_out = bipolar_blep_vec(f32x8::from(phases), dt_vec).to_array();
        for (lane, (&t, &v)) in phases.iter().zip(vec_out.iter()).enumerate() {
            let expected = bipolar_blep(t, dt);
            assert!(
                (v - expected).abs() < EDGE_TOLERANCE,
                "lane {lane} (t={t}): SIMD {v} != scalar {expected}"
            );
        }
    }
}
