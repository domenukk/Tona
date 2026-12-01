use std::f32::consts::PI;

use tonband::fast_math::*;

fn prng(state: &mut u64) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    let res = *state as u32;
    ((res as f32) / (u32::MAX as f32)) * 20.0 - 10.0
}

fn prng_fc(state: &mut u64) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    let res = *state as u32;
    ((res as f32) / (u32::MAX as f32)) * 23_980.0 + 20.0
}

#[test]
fn stress_fast_atan2() {
    let mut state = 42_u64;
    let mut max_err = 0.0_f32;
    for _ in 0..10_000_000 {
        let y: f32 = prng(&mut state);
        let x: f32 = prng(&mut state);

        let actual = fast_atan2(y, x);
        let expected = y.atan2(x);

        // Allowed error ~0.005
        let err = (actual - expected).abs();

        // Account for wrap-around at PI/-PI
        let pi2 = 2.0 * PI;
        let err = if err > PI { pi2 - err } else { err };

        if err > max_err {
            max_err = err;
        }

        assert!(
            err < 0.006,
            "fast_atan2({y}, {x}) = {actual}, expected = {expected}, err = {err}"
        );
    }
    println!("fast_atan2 max error: {max_err}");
}

#[test]
fn stress_fast_sin_fixed() {
    let mut max_err = 0.0_f32;
    for phase in (0..=u32::MAX).step_by(100_000) {
        let actual = fast_sin_fixed(phase);
        let expected =
            ((f64::from(phase) / f64::from(u32::MAX)) * 2.0 * std::f64::consts::PI).sin() as f32;
        let err = (actual - expected).abs();
        if err > max_err {
            max_err = err;
        }
        // fast_sin_fixed has ~4% max error => ~0.04 error
        assert!(
            err < 0.06,
            "fast_sin_fixed({phase}) = {actual}, expected = {expected}, err = {err}"
        );
    }
    println!("fast_sin_fixed max error: {max_err}");
}

#[test]
fn stress_fast_tan_for_filter() {
    let mut state = 42_u64;
    let mut max_err = 0.0_f32;
    let sr_inv = 1.0 / 48_000.0;
    for _ in 0..100_000 {
        let fc = prng_fc(&mut state); // up to Nyquist
        let actual = fast_tan_for_filter(fc, sr_inv);
        let expected = (std::f32::consts::PI * fc * sr_inv).tan();

        let err = (actual - expected).abs();
        if fc < 23_000.0 {
            let rel_err = err / expected.abs().max(1.0);
            if rel_err > max_err {
                max_err = rel_err;
            }
            assert!(rel_err < 0.1, "fc={fc} err={rel_err} expected={expected}");
        }
    }
    println!("fast_tan_for_filter max rel error: {max_err}");
}
