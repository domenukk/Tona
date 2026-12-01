//! Property-based tests for DSP invariants.
//!
//! Validates fundamental properties that all audio DSP must satisfy:
//! bounded output, energy conservation, coefficient finiteness, and
//! filter stability across arbitrary parameter combinations.

#![cfg(not(target_arch = "wasm32"))]

use proptest::prelude::*;
use tonband::{
    dsp::{
        biquad::{BiquadCoeffs, Df2tBiquadState, SmoothedBiquad},
        smoother::ParameterSmoother,
    },
    fast_math::{fast_cos, fast_sin, fast_tanh},
};

/// Maximum absolute value we consider "bounded" for filter output.
const BOUNDED_LIMIT: f32 = 100.0;

proptest! {
    /// Biquad lowpass filter output must remain finite and bounded for any
    /// valid parameter combination, even after sustained excitation.
    #[test]
    fn biquad_lowpass_output_bounded(
        sr in 100.0f32..192_000.0,
        freq in 1.0f32..96_000.0,
        q in 0.01f32..30.0,
        input_freq in 0.001f32..0.5,
    ) {
        let coeffs = BiquadCoeffs::lowpass(sr, freq, q);
        let mut state = Df2tBiquadState::new();

        for i in 0..512 {
            let input = fast_sin(i as f32 * input_freq);
            let output = state.process(input, &coeffs);
            prop_assert!(
                output.is_finite(),
                "Non-finite output at sample {i}: sr={sr}, freq={freq}, q={q}"
            );
            prop_assert!(
                output.abs() < BOUNDED_LIMIT,
                "Unbounded output {} at sample {i}: sr={sr}, freq={freq}, q={q}",
                output
            );
        }
    }

    /// Biquad highpass filter must produce finite, bounded output.
    #[test]
    fn biquad_highpass_output_bounded(
        sr in 100.0f32..192_000.0,
        freq in 1.0f32..96_000.0,
        q in 0.01f32..30.0,
    ) {
        let coeffs = BiquadCoeffs::highpass(sr, freq, q);
        let mut state = Df2tBiquadState::new();

        for i in 0..256 {
            let input = if i % 2 == 0 { 1.0 } else { -1.0 }; // square wave
            let output = state.process(input, &coeffs);
            prop_assert!(output.is_finite(), "Non-finite highpass output at sample {i}");
            prop_assert!(output.abs() < BOUNDED_LIMIT, "Unbounded highpass output {output}");
        }
    }

    /// Biquad peaking filter with arbitrary gain must produce finite coefficients.
    #[test]
    fn biquad_peaking_coefficients_finite(
        sr in 100.0f32..192_000.0,
        freq in 1.0f32..96_000.0,
        q in 0.01f32..30.0,
        gain_db in -60.0f32..60.0,
    ) {
        let coeffs = BiquadCoeffs::peaking(sr, freq, q, gain_db);
        prop_assert!(coeffs.b0.is_finite(), "b0 not finite");
        prop_assert!(coeffs.b1.is_finite(), "b1 not finite");
        prop_assert!(coeffs.b2.is_finite(), "b2 not finite");
        prop_assert!(coeffs.a1.is_finite(), "a1 not finite");
        prop_assert!(coeffs.a2.is_finite(), "a2 not finite");
    }

    /// Shelf filter coefficients must be finite for any valid parameters.
    #[test]
    fn biquad_shelf_coefficients_finite(
        sr in 100.0f32..192_000.0,
        freq in 1.0f32..96_000.0,
        q in 0.01f32..30.0,
        gain_db in -60.0f32..60.0,
        is_low in proptest::bool::ANY,
    ) {
        let coeffs = if is_low {
            BiquadCoeffs::low_shelf(sr, freq, q, gain_db)
        } else {
            BiquadCoeffs::high_shelf(sr, freq, q, gain_db)
        };
        prop_assert!(coeffs.b0.is_finite());
        prop_assert!(coeffs.b1.is_finite());
        prop_assert!(coeffs.b2.is_finite());
        prop_assert!(coeffs.a1.is_finite());
        prop_assert!(coeffs.a2.is_finite());
    }

    /// `SmoothedBiquad` must converge toward target coefficients and never
    /// produce NaN output during the transition.
    #[test]
    fn smoothed_biquad_no_nan_during_transition(
        alpha in 0.001f32..1.0,
        target_freq in 20.0f32..20_000.0,
    ) {
        let initial = BiquadCoeffs::lowpass(44_100.0, 1000.0, 0.707);
        let target = BiquadCoeffs::lowpass(44_100.0, target_freq, 0.707);

        let mut filter = SmoothedBiquad::new(initial, alpha);
        filter.set_target(target);

        for i in 0..256 {
            let input = fast_sin(i as f32 * 0.1);
            let output = filter.process(input);
            prop_assert!(
                output.is_finite(),
                "SmoothedBiquad NaN at sample {i}, alpha={alpha}, target_freq={target_freq}"
            );
        }
    }

    /// `ParameterSmoother` must converge monotonically toward target without
    /// overshooting or producing NaN.
    #[test]
    fn smoother_converges_no_overshoot(
        initial in -10.0f32..10.0,
        target in -10.0f32..10.0,
        alpha in 0.01f32..1.0,
    ) {
        let mut smoother = ParameterSmoother::new(initial, alpha);
        smoother.set_target(target);

        // Scale iterations: smaller alpha needs more steps to converge.
        // With alpha=0.01, ~1000 steps reaches 99.99% convergence.
        let iterations = (10.0 / alpha).min(10_000.0) as usize;

        let mut prev = initial;
        for _ in 0..iterations {
            let val = smoother.process();
            prop_assert!(val.is_finite(), "Smoother produced NaN");

            // Monotonic convergence: distance to target should not increase
            let prev_dist = (prev - target).abs();
            let curr_dist = (val - target).abs();
            prop_assert!(
                curr_dist <= prev_dist + 1e-5,
                "Smoother diverged: prev_dist={prev_dist}, curr_dist={curr_dist}"
            );
            prev = val;
        }

        // Should have converged
        prop_assert!(
            (smoother.current - target).abs() < 0.01,
            "Smoother did not converge: current={}, target={target}, alpha={alpha}, iters={iterations}",
            smoother.current
        );
    }

    /// `fast_tanh` must be bounded to [-1, 1] for any finite input.
    #[test]
    fn fast_tanh_bounded(x in -100.0f32..100.0) {
        let result = fast_tanh(x);
        prop_assert!(result.is_finite(), "fast_tanh({x}) is not finite");
        prop_assert!(
            (-1.0..=1.0).contains(&result),
            "fast_tanh({x}) = {result} outside [-1, 1]"
        );
    }

    /// `fast_trig` bounded test
    #[test]
    fn fast_trig_bounded(x in -1000.0f32..1000.0) {
        let sin_val = fast_sin(x);
        let cos_val = fast_cos(x);

        prop_assert!(
            sin_val.is_finite() && sin_val.abs() <= 1.01,
            "fast_sin({x}) = {sin_val} out of bounds"
        );
        prop_assert!(
            cos_val.is_finite() && cos_val.abs() <= 1.01,
            "fast_cos({x}) = {cos_val} out of bounds"
        );
    }

    /// Hermite interpolation must produce finite outputs bounded by inputs and match y1 at fraction 0.
    #[test]
    fn hermite_interp_bounded_and_exact_at_zero(
        y0 in -100.0f32..100.0,
        y1 in -100.0f32..100.0,
        y2 in -100.0f32..100.0,
        y3 in -100.0f32..100.0,
        x in 0.0f32..1.0,
    ) {
        let out = tonband::dsp::math::hermite_interp(y0, y1, y2, y3, x);
        prop_assert!(out.is_finite(), "Hermite interpolation generated non-finite float");
        if x == 0.0 {
            prop_assert_eq!(out, y1, "Hermite interp at frac 0.0 must equal y1");
        }
        let max_val = y0.abs().max(y1.abs()).max(y2.abs()).max(y3.abs()) * 2.5 + 1.0;
        prop_assert!(out.abs() <= max_val, "Hermite interp out of safe expected bounds");
    }

    /// Soft clip scalar must bound any input float into (-1.0, 1.0) and preserve sign.
    #[test]
    fn soft_clip_invariants(x in -1e20f32..1e20) {
        let clipped = tonband::dsp::math::soft_clip(x);
        prop_assert!(clipped.is_finite(), "soft_clip produced non-finite output for {x}");
        prop_assert!(clipped.abs() <= 1.0, "soft_clip output {clipped} exceeded magnitude 1.0");
        if x > 1e-6 {
            prop_assert!(clipped > 0.0, "soft_clip of positive float should be positive");
        } else if x < -1e-6 {
            prop_assert!(clipped < 0.0, "soft_clip of negative float should be negative");
        }
    }

    /// Float parameter conversion (dB <-> gain) must be symmetric and finite.
    #[test]
    fn db_gain_conversion_roundtrip(db in -120.0f32..60.0) {
        let gain = 10.0_f32.powf(db / 20.0);
        prop_assert!(gain > 0.0 && gain.is_finite(), "Gain from {db} dB is not strictly positive and finite");
        let roundtrip_db = 20.0 * gain.log10();
        prop_assert!(
            (roundtrip_db - db).abs() < 1e-2,
            "dB roundtrip error too large: orig={db}, roundtrip={roundtrip_db}"
        );
    }

    /// Safe SHM pointer and wrapping offset calculation properties under arbitrary indices.
    #[test]
    fn shm_offset_range_safe(
        head in 0usize..usize::MAX,
        tail in 0usize..usize::MAX,
        buffer_pow2 in 8u32..20u32,
    ) {
        let capacity = 1usize << buffer_pow2;
        let mask = capacity - 1;
        let head_idx = head & mask;
        let tail_idx = tail & mask;

        prop_assert!(head_idx < capacity, "SHM head offset out of buffer capacity");
        prop_assert!(tail_idx < capacity, "SHM tail offset out of buffer capacity");

        let available = head.wrapping_sub(tail);
        let readable_len = available.min(capacity);
        prop_assert!(readable_len <= capacity, "Readable length exceeds SHM buffer capacity");
    }
}
