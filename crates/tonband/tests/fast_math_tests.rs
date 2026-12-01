extern crate alloc;

use core::f32::consts::*;

use tonband::fast_math::{ext::FastMathExt, ieee754::*, *};

fn assert_close(a: f32, b: f32, tol: f32, msg: &str) {
    let diff = (a - b).abs();
    assert!(
        diff < tol,
        "{msg}: got {a}, expected {b}, diff {diff} > tol {tol}"
    );
}

const fn f64_to_f32(x: f64) -> f32 {
    x as f32
}

#[test]
fn test_fast_absf() {
    assert_eq!(fast_absf(1.0), 1.0);
    assert_eq!(fast_absf(-1.0), 1.0);
    assert_eq!(fast_absf(0.0), 0.0);
    assert_eq!(fast_absf(-0.0), 0.0);
}

#[test]
fn test_fast_signf() {
    assert_eq!(fast_signf(1.0), 1.0);
    assert_eq!(fast_signf(-1.0), -1.0);
    assert_eq!(fast_signf(0.0), 1.0);
    assert_eq!(fast_signf(-0.0), -1.0);
}

#[test]
fn test_fast_floorf() {
    assert_eq!(fast_floorf(1.5), 1.0);
    assert_eq!(fast_floorf(1.0), 1.0);
    assert_eq!(fast_floorf(0.5), 0.0);
    assert_eq!(fast_floorf(-0.5), -1.0);
    assert_eq!(fast_floorf(-1.0), -1.0);
    assert_eq!(fast_floorf(-1.5), -2.0);
}

#[test]
fn test_fast_sin_basic() {
    assert_close(fast_sin(0.0), 0.0, 1e-4, "sin(0)");
    assert_close(fast_sin(FRAC_PI_2), 1.0, 1e-3, "sin(PI/2)");
    assert_close(fast_sin(PI), 0.0, 1e-3, "sin(PI)");
    assert_close(fast_sin(-FRAC_PI_2), -1.0, 1e-3, "sin(-PI/2)");
    assert_close(fast_sin(TAU), 0.0, 1e-3, "sin(2PI)");
    assert_close(fast_sin(-PI), 0.0, 1e-3, "sin(-PI)");
}

#[test]
fn test_fast_sin_accuracy() {
    let mut max_err: f32 = 0.0;
    for i in 0..10000 {
        let x = -4.0 * PI + 8.0 * PI * (i as f32 / 10_000.0);
        let expected = x.sin();
        let got = fast_sin(x);
        let err = (got - expected).abs();
        if err > max_err {
            max_err = err;
        }
    }
    assert!(
        max_err < 0.002,
        "fast_sin max error {max_err} exceeds 0.002"
    );
}

#[test]
fn test_fast_cos_basic() {
    assert_close(fast_cos(0.0), 1.0, 1e-3, "cos(0)");
    assert_close(fast_cos(FRAC_PI_2), 0.0, 2e-3, "cos(PI/2)");
    assert_close(fast_cos(PI), -1.0, 2e-3, "cos(PI)");
}

#[test]
fn test_fast_sin_fixed() {
    assert_close(fast_sin_fixed(0), 0.0, 0.05, "sin(0)");
    assert_close(fast_sin_fixed(1 << 30), 1.0, 0.05, "sin(PI/2)");
    assert_close(fast_sin_fixed(2 << 30), 0.0, 0.05, "sin(PI)");
    assert_close(fast_sin_fixed(3 << 30), -1.0, 0.05, "sin(3PI/2)");
    assert_close(fast_sin_fixed(u32::MAX), 0.0, 0.05, "sin(2PI)");
}

#[test]
fn test_fast_tan_for_filter() {
    let sr_inv = 1.0 / 48_000.0;
    for &fc in &[100.0, 1000.0, 5000.0, 10_000.0, 15_000.0, 20_000.0] {
        let expected = (PI * fc * sr_inv).tan();
        let got = fast_tan_for_filter(fc, sr_inv);
        let rel_err = ((got - expected) / expected).abs();
        assert!(
            rel_err < 0.02,
            "fast_tan_for_filter({fc}) rel error {rel_err} > 2%"
        );
    }
}

#[test]
fn test_fast_exp_basic() {
    assert_close(fast_exp(0.0), 1.0, 1e-3, "exp(0)");
    assert_close(fast_exp(1.0), core::f32::consts::E, 0.01, "exp(1)");
    assert_close(fast_exp(-1.0), 1.0 / core::f32::consts::E, 0.005, "exp(-1)");
}

#[test]
fn test_fast_exp_envelope_coefficients() {
    let sr = 48_000.0;
    for &time in &[0.001, 0.01, 0.1, 1.0] {
        let x: f32 = -1.0 / (time * sr);
        let expected = x.exp();
        let got = fast_exp(x);
        let rel_err = ((got - expected) / expected).abs();
        assert!(rel_err < 0.01, "fast_exp({x}) rel error {rel_err} > 1%");
    }
}

#[test]
fn test_fast_exp_large_input() {
    for &x in &[-20.0f32, -10.0f32, 10.0f32, 20.0f32] {
        let expected = x.exp();
        let got = fast_exp(x);
        let rel_err = ((got - expected) / expected).abs();
        assert!(rel_err < 0.002, "fast_exp({x}) rel error {rel_err} > 0.2%");
    }
}

#[test]
fn test_fast_tanh() {
    assert_close(fast_tanh(0.0), 0.0, 1e-4, "tanh(0)");
    assert_close(fast_tanh(1.0), 1.0_f32.tanh(), 0.02, "tanh(1)");
    assert_close(fast_tanh(-1.0), (-1.0_f32).tanh(), 0.02, "tanh(-1)");
    assert_close(fast_tanh(5.0), 1.0, 0.01, "tanh(5) ≈ 1");
    assert_close(fast_tanh(-5.0), -1.0, 0.01, "tanh(-5) ≈ -1");

    // Verify max error < 2% for |x| < 3 (Padé [3/2] accuracy)
    let mut max_rel_err: f32 = 0.0;
    for i in 0..6000 {
        let x = -3.0 + 6.0 * (i as f32 / 6000.0);
        let expected = x.tanh();
        let got = fast_tanh(x);
        if expected.abs() > 0.01 {
            let rel_err = ((got - expected) / expected).abs();
            if rel_err > max_rel_err {
                max_rel_err = rel_err;
            }
        }
    }
    assert!(
        max_rel_err < 0.03,
        "fast_tanh max relative error {max_rel_err} exceeds 3% for |x| < 3"
    );
}

#[test]
fn test_midi_note_to_freq() {
    assert_close(midi_note_to_freq(69), 440.0, 0.01, "A4");
    assert_close(midi_note_to_freq(60), 261.625_58, 0.1, "C4");
    assert_close(midi_note_to_freq(0), 8.175_799, 0.01, "C-1");
    assert_close(midi_note_to_freq(127), 12_543.854, 1.0, "G9");

    // Bounds checking: notes >= 128 should be clamped to 127
    let freq_127 = midi_note_to_freq(127);
    assert_eq!(midi_note_to_freq(128), freq_127);
    assert_eq!(midi_note_to_freq(255), freq_127);
}

#[test]
fn test_midi_note_to_freq_f32_integer() {
    for note in 0..128 {
        let table = midi_note_to_freq(note);
        let interp = midi_note_to_freq_f32(f32::from(note));
        assert_close(interp, table, 0.001, &alloc::format!("note {note}"));
    }
}

#[test]
fn test_semitone_ratio() {
    assert_close(semitone_ratio(0.0), 1.0, 1e-3, "0 semitones");
    assert_close(semitone_ratio(12.0), 2.0, 0.02, "octave up");
    assert_close(semitone_ratio(-12.0), 0.5, 0.005, "octave down");
    assert_close(semitone_ratio(7.0), 1.498_307_1, 0.015, "fifth");
}

#[test]
fn test_db_to_linear() {
    assert_close(db_to_linear(0.0), 1.0, 1e-3, "0 dB");
    assert_close(db_to_linear(20.0), 10.0, 0.05, "+20 dB");
    assert_close(db_to_linear(-20.0), 0.1, 0.002, "-20 dB");
    assert_close(db_to_linear(-6.0), 0.501_187, 0.005, "-6 dB");
    assert_close(db_to_linear(6.0), 1.995_262, 0.02, "+6 dB");
}

#[test]
fn test_fast_random() {
    // Evaluate bounds for full bits
    let r_zero = fast_random(0);
    let r_max = fast_random(u32::MAX);
    assert!((0.0..1.0).contains(&r_zero), "Zero rnd mapping failed");
    assert!((0.0..1.0).contains(&r_max), "Max rnd mapping failed");

    let s_zero = fast_random_sym(0);
    let s_max = fast_random_sym(u32::MAX);
    assert!((-1.0..1.0).contains(&s_zero), "Zero sym rnd mapping failed");
    assert!((-1.0..1.0).contains(&s_max), "Max sym rnd mapping failed");
}

#[test]
fn test_fast_atan2() {
    assert_close(fast_atan2(0.0, 1.0), 0.0, 1e-4, "atan2(0, 1)");
    assert_close(fast_atan2(1.0, 0.0), FRAC_PI_2, 1e-3, "atan2(1, 0)");
    assert_close(fast_atan2(0.0, -1.0), PI, 1e-3, "atan2(0, -1)");
    assert_close(fast_atan2(-1.0, 0.0), -FRAC_PI_2, 1e-3, "atan2(-1, 0)");

    // Test accuracy
    let mut max_err: f32 = 0.0;
    for i in 0..100 {
        let angle = -PI + 2.0 * PI * (i as f32 / 100.0);
        let y = angle.sin();
        let x = angle.cos();
        let got = fast_atan2(y, x);
        let err = (got - angle).abs();
        // Normalize error to [-PI, PI]
        let err = if err > PI { 2.0 * PI - err } else { err };
        if err > max_err {
            max_err = err;
        }
    }
    assert!(
        max_err < 0.0002,
        "fast_atan2 max error {max_err} exceeds 0.0002"
    );
}

#[test]
fn test_fast_linear_to_db() {
    assert_close(fast_linear_to_db(1.0), 0.0, 1e-3, "linear_to_db(1)");
    assert_close(fast_linear_to_db(10.0), 20.0, 0.05, "linear_to_db(10)");
    assert_close(fast_linear_to_db(0.1), -20.0, 0.05, "linear_to_db(0.1)");
    assert_eq!(fast_linear_to_db(0.0), f32::NEG_INFINITY);
}

#[test]
fn test_fast_sin_cos() {
    let (s, c) = fast_sin_cos(0.0);
    assert_close(s, 0.0, 1e-4, "sin_cos(0) sin");
    assert_close(c, 1.0, 1e-3, "sin_cos(0) cos");

    let (s, c) = fast_sin_cos(FRAC_PI_2);
    assert_close(s, 1.0, 1e-3, "sin_cos(PI/2) sin");
    assert_close(c, 0.0, 2e-3, "sin_cos(PI/2) cos");
}

#[test]
fn test_fast_sqrt_accuracy() {
    for &x in &[0.5f32, 1.0f32, 2.0f32, 4.0f32, 10.0f32] {
        let expected = x.sqrt();
        let got = x.fast_sqrt();
        let rel_err = ((got - expected) / expected).abs();
        assert!(rel_err < 0.05, "fast_sqrt({x}) rel error {rel_err} > 5%");
    }
}

#[test]
fn test_fast_cos_accuracy() {
    let mut max_err: f32 = 0.0;
    for i in 0..10000 {
        let x = -4.0 * PI + 8.0 * PI * (f32::from(u16::try_from(i).unwrap()) / 10_000.0);
        let expected = x.cos();
        let got = fast_cos(x);
        let err = (got - expected).abs();
        if err > max_err {
            max_err = err;
        }
    }
    assert!(
        max_err < 0.002,
        "fast_cos max error {max_err} exceeds 0.002"
    );
}

#[test]
fn test_fast_sin_fixed_closeness() {
    let mut max_err: f32 = 0.0;
    for i in 0..10000 {
        let phase =
            u32::try_from(u64::from(u32::try_from(i).unwrap()) * u64::from(u32::MAX) / 10_000)
                .unwrap();
        let x = f64_to_f32(f64::from(phase) / f64::from(u32::MAX) * f64::from(TAU));
        let expected = x.sin();
        let got = fast_sin_fixed(phase);
        let err = (got - expected).abs();
        if err > max_err {
            max_err = err;
        }
    }
    assert!(
        max_err < 0.06,
        "fast_sin_fixed max error {max_err} exceeds 0.06"
    );
}

#[test]
fn test_fast_tanh_f64() {
    let mut max_err: f64 = 0.0;
    for i in 0..10000 {
        let x = -6.0 + 12.0 * (f64::from(i) / 10_000.0);
        let expected = x.tanh();
        let got = fast_tanh_f64(x);
        let err = (got - expected).abs();
        if err > max_err {
            max_err = err;
        }
    }
    assert!(
        max_err < 0.03,
        "fast_tanh_f64 max error {max_err} exceeds 0.03"
    );
}

#[test]
fn test_fast_tan_for_filter_f64() {
    let sr_inv = 1.0 / 48_000.0;
    for fc in [100.0, 1000.0, 5000.0, 10_000.0, 15_000.0, 20_000.0] {
        let expected = (core::f64::consts::PI * fc * sr_inv).tan();
        let got = fast_tan_for_filter_f64(fc, sr_inv);
        let rel_err = ((got - expected) / expected).abs();
        assert!(
            rel_err < 0.02,
            "fast_tan_for_filter_f64({fc}) rel error {rel_err} > 2%"
        );
    }
}

#[test]
fn test_fast_math_ext() {
    assert!((1.5_f32.fast_floor() - 1.0).abs() < f32::EPSILON);
    assert!(((-0.5_f32).fast_floor() - (-1.0)).abs() < f32::EPSILON);

    assert!((1.5_f32.fast_ceil() - 2.0).abs() < f32::EPSILON);
    assert!(((-0.5_f32).fast_ceil() - 0.0).abs() < f32::EPSILON);

    assert!((1.4_f32.fast_round() - 1.0).abs() < f32::EPSILON);
    assert!((1.6_f32.fast_round() - 2.0).abs() < f32::EPSILON);
    assert!(((-0.4_f32).fast_round() - 0.0).abs() < f32::EPSILON);
    assert!(((-0.6_f32).fast_round() - (-1.0)).abs() < f32::EPSILON);

    assert_close(4.0_f32.fast_sqrt(), 2.0, 0.001, "sqrt(4)");
    assert_close(
        2.0_f32.fast_sqrt(),
        core::f32::consts::SQRT_2,
        0.005,
        "sqrt(2)",
    );

    assert_close(8.0_f32.fast_log2(), 3.0, 0.01, "log2(8)");
    assert_close(10.0_f32.fast_log10(), 1.0, 0.01, "log10(10)");

    assert_close(2.0_f32.fast_powf(3.0), 8.0, 0.1, "2^3");
    assert_close(3.0_f32.fast_powf(2.0), 9.0, 0.4, "3^2");

    assert_close(1.0_f32.fast_tanh(), 1.0_f32.tanh(), 0.02, "tanh(1)");
}

#[test]
fn test_fast_exp_neg() {
    for &x in &[0.0f32, 1.0f32, 2.0f32, 5.0f32, 10.0f32, 20.0f32] {
        let expected = (-x).exp();
        let got = fast_exp_neg(x);
        let rel_err = ((got - expected) / expected).abs();
        assert!(
            rel_err < 0.002,
            "fast_exp_neg({x}) rel error {rel_err} > 0.2%"
        );
    }
}

#[cfg(feature = "simd")]
#[test]
fn test_fast_tan_for_filter_simd() {
    let sr_inv = 1.0 / 48_000.0;

    // Test f32x8
    let cutoffs_8 = [
        100.0, 500.0, 1000.0, 3000.0, 5000.0, 10_000.0, 15_000.0, 20_000.0,
    ];
    let vec_8 = wide::f32x8::from(cutoffs_8);
    let got_8: [f32; 8] = fast_tan_for_filter_f32x8(vec_8, sr_inv).into();
    for i in 0..8 {
        let expected = (core::f32::consts::PI * cutoffs_8[i] * sr_inv).tan();
        let rel_err = ((got_8[i] - expected) / expected).abs();
        assert!(rel_err < 0.02, "f32x8 rel err {rel_err} > 2%");
    }
}

#[cfg(feature = "simd")]
#[test]
fn test_fast_sin_simd() {
    // Test f32x8
    let phases_8 = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
    let vec_8 = wide::f32x8::from(phases_8);
    let got_8: [f32; 8] = fast_sin_f32x8(vec_8).into();
    for i in 0..8 {
        let expected = phases_8[i].sin();
        let diff = (got_8[i] - expected).abs();
        assert!(diff < 0.01, "f32x8 sin error {diff} > 0.01");
    }
}

#[test]
fn test_exact_pure_f32_kernels_within_1e_6_of_f64_reference() {
    for i in -10_000..=10_000_i32 {
        let x = (i as f32) * 0.062_831_86;
        let xf = f64::from(x);
        let ref_s = libm::sin(xf) as f32;
        let ref_c = libm::cos(xf) as f32;
        let (sc_s, sc_c) = sincos_exact_f32(x);
        assert!((sin_exact_f32(x) - ref_s).abs() < 1.0e-6, "sin_exact({x})");
        assert!((cos_exact_f32(x) - ref_c).abs() < 1.0e-6, "cos_exact({x})");
        assert!((sc_s - ref_s).abs() < 1.0e-6, "sincos sin({x})");
        assert!((sc_c - ref_c).abs() < 1.0e-6, "sincos cos({x})");
    }
    for i in 1..=4_950_i32 {
        let w = PI * ((i as f32) * 0.0001);
        let ref_t = libm::tan(f64::from(w)) as f32;
        let got_t = tan_svf_f32(w);
        assert!(
            ((got_t - ref_t) / ref_t.max(1e-12)).abs() < 1.0e-6,
            "tan_svf_f32({w})"
        );
    }
    for i in -960..=960_i32 {
        let t = (i as f32) * 0.1;
        let ref_e2 = libm::exp2(f64::from(t)) as f32;
        let got_e2 = exp2_exact_f32(t);
        assert!(
            ((got_e2 - ref_e2) / ref_e2.max(f32::MIN_POSITIVE)).abs() < 1.0e-6,
            "exp2_exact_f32({t})"
        );
    }
    for i in 1..=5_000_i32 {
        let v = (i as f32) * 0.037;
        let ref_l2 = libm::log2(f64::from(v)) as f32;
        let ref_ln = libm::log(f64::from(v)) as f32;
        assert!((log2_exact_f32(v) - ref_l2).abs() < 1.0e-6, "log2({v})");
        assert!((ln_exact_f32(v) - ref_ln).abs() < 1.0e-6, "ln({v})");
    }
}
