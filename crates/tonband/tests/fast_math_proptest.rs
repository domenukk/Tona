#![cfg(not(target_arch = "wasm32"))]

use core::f32::consts::PI;

use proptest::prelude::*;
use tonband::fast_math::{
    fast_atan2, fast_cos, fast_exp_neg, fast_sin, fast_tan_for_filter, fast_tanh,
};

proptest! {
    #[test]
    fn prop_fast_sin(x in -100.0f32..100.0f32) {
        let expected = x.sin();
        let got = fast_sin(x);
        prop_assert!(
            (got - expected).abs() < 0.005,
            "fast_sin({}) = {}; expected {}",
            x, got, expected
        );
    }

    #[test]
    fn prop_fast_cos(x in -100.0f32..100.0f32) {
        let expected = x.cos();
        let got = fast_cos(x);
        prop_assert!(
            (got - expected).abs() < 0.005,
            "fast_cos({}) = {}; expected {}",
            x, got, expected
        );
    }

    #[test]
    fn prop_fast_tanh(x in -10.0f32..10.0f32) {
        let expected = x.tanh();
        let got = fast_tanh(x);
        let error = (got - expected).abs();

        let bound = if x.abs() > 3.0 { 0.05 } else { 0.03 };

        prop_assert!(
            error < bound,
            "fast_tanh({}) = {}; expected {}, error {} > {}",
            x, got, expected, error, bound
        );
    }

    #[test]
    fn prop_fast_exp_neg(x in 0.0f32..25.0f32) {
        let expected = (-x).exp();
        let got = fast_exp_neg(x);
        let error = (got - expected).abs();

        prop_assert!(
            error < 0.01,
            "fast_exp_neg({}) = {}; expected {}, error {}",
            x, got, expected, error
        );
    }

    #[test]
    fn prop_fast_tan_for_filter(fc in 20.0f32..20_000.0f32) {
        let sr_inv = 1.0 / 48_000.0;
        let expected = (PI * fc * sr_inv).tan();
        let got = fast_tan_for_filter(fc, sr_inv);
        let rel_err = ((got - expected) / expected).abs();

        prop_assert!(
            rel_err < 0.02,
            "fast_tan_for_filter({}, 1/48k) = {}; expected {} (rel err {} > 2%)",
            fc, got, expected, rel_err
        );
    }

    #[test]
    fn prop_fast_atan2(y in -10.0f32..10.0f32, x in -10.0f32..10.0f32) {
        let expected = y.atan2(x);
        let got = fast_atan2(y, x);
        let mut diff = (got - expected).abs();
        if diff > PI {
            diff = 2.0 * PI - diff;
        }

        prop_assert!(
            diff < 0.005,
            "fast_atan2({}, {}) = {}; expected {}; diff {}",
            y, x, got, expected, diff
        );
    }
}
