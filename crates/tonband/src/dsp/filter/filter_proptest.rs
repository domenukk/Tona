use proptest::prelude::*;

use super::*;

proptest! {
    /// The filter should always produce finite output for finite input signals,
    /// regardless of cutoff and resonance settings.
    #[test]
    fn prop_svf_output_is_always_finite(
        cutoff in 20.0_f32..20000.0,
        res in 0.01_f32..10.0,
        input_val in -1.0_f32..1.0,
    ) {
        let mut svf = LiteSvf::default();
        svf.set_svf(cutoff, res, FilterType::Lowpass, 44100.0);
        for _ in 0..100 {
            let out = svf.process(input_val);
            prop_assert!(out.is_finite(), "output must be finite, got {out} for cutoff={cutoff}, res={res}, input={input_val}");
        }
    }

    /// The filter should not blow up (exceed reasonable bounds) for extreme resonance.
    #[test]
    fn prop_svf_high_resonance_bounded(
        cutoff in 0.0_f32..22050.0,
        res in 0.0_f32..10.0,
    ) {
        let mut svf = LiteSvf::default();
        svf.set_svf(cutoff, res, FilterType::Lowpass, 44100.0);
        let mut max_out = 0.0_f32;
        for i in 0..500 {
            let t = i as f32 / 44100.0;
            let input = (t * 1000.0 * core::f32::consts::TAU).sin();
            let out = svf.process(input);
            max_out = max_out.max(out.abs());
        }
        // Soft-clip feedback keeps the output bounded
        prop_assert!(max_out < 100.0, "output should be bounded, got {max_out}");
    }

    /// Bandpass filter always produces finite output.
    #[test]
    fn prop_svf_bandpass_finite(
        cutoff in 20.0_f32..20000.0,
        res in 0.01_f32..5.0,
        input_val in -1.0_f32..1.0,
    ) {
        let mut svf = LiteSvf::default();
        svf.set_svf(cutoff, res, FilterType::Bandpass, 44100.0);
        for _ in 0..100 {
            let out = svf.process(input_val);
            prop_assert!(out.is_finite(), "bandpass output must be finite, got {out}");
        }
    }

    /// Highpass filter always produces finite output.
    #[test]
    fn prop_svf_highpass_finite(
        cutoff in 20.0_f32..20000.0,
        res in 0.01_f32..5.0,
        input_val in -1.0_f32..1.0,
    ) {
        let mut svf = LiteSvf::default();
        svf.set_svf(cutoff, res, FilterType::Highpass, 44100.0);
        for _ in 0..100 {
            let out = svf.process(input_val);
            prop_assert!(out.is_finite(), "highpass output must be finite, got {out}");
        }
    }

    /// Notch filter always produces finite output.
    #[test]
    fn prop_svf_notch_finite(
        cutoff in 20.0_f32..20000.0,
        res in 0.01_f32..5.0,
        input_val in -1.0_f32..1.0,
    ) {
        let mut svf = LiteSvf::default();
        svf.set_svf(cutoff, res, FilterType::Notch, 44100.0);
        for _ in 0..100 {
            let out = svf.process(input_val);
            prop_assert!(out.is_finite(), "notch output must be finite, got {out}");
        }
    }
}
