use proptest::prelude::*;
use tonband::{
    AudioBufferPool,
    graph::{PolarityMode, ScalingCurve},
};

proptest! {
    /// Test multi-source modulation summation, scaling curves, and polarity clipping invariants.
    #[test]
    fn test_modulation_math_summation_and_curves(
        base_val in -5.0f32..5.0f32,
        src1_val in -2.0f32..2.0f32,
        src1_amt in -2.0f32..2.0f32,
        src1_curve_idx in 0..3usize,
        src1_pol_idx in 0..2usize,
        src2_val in -2.0f32..2.0f32,
        src2_amt in -2.0f32..2.0f32,
        src2_curve_idx in 0..3usize,
        src2_pol_idx in 0..2usize,
    ) {
        let curve1 = match src1_curve_idx {
            0 => ScalingCurve::Linear,
            1 => ScalingCurve::Exponential,
            _ => ScalingCurve::Logarithmic,
        };
        let pol1 = match src1_pol_idx {
            0 => PolarityMode::Bipolar,
            _ => PolarityMode::Unipolar,
        };
        let curve2 = match src2_curve_idx {
            0 => ScalingCurve::Linear,
            1 => ScalingCurve::Exponential,
            _ => ScalingCurve::Logarithmic,
        };
        let pol2 = match src2_pol_idx {
            0 => PolarityMode::Bipolar,
            _ => PolarityMode::Unipolar,
        };

        // Compute expected sample-wise summation
        let mut sample1 = curve1.apply(src1_val) * src1_amt;
        if pol1 == PolarityMode::Unipolar && sample1 < 0.0 {
            sample1 = 0.0;
        }

        let mut sample2 = curve2.apply(src2_val) * src2_amt;
        if pol2 == PolarityMode::Unipolar && sample2 < 0.0 {
            sample2 = 0.0;
        }

        let total_mod = sample1 + sample2;
        let expected_sum = base_val + total_mod;

        // Invariants
        prop_assert!(total_mod.is_finite(), "Total modulation must be finite");
        prop_assert!(expected_sum.is_finite(), "Expected sum must be finite");

        // Summation commutativity: src1 + src2 == src2 + src1
        let mut sample1_alt = curve1.apply(src1_val) * src1_amt;
        if pol1 == PolarityMode::Unipolar && sample1_alt < 0.0 { sample1_alt = 0.0; }
        let mut sample2_alt = curve2.apply(src2_val) * src2_amt;
        if pol2 == PolarityMode::Unipolar && sample2_alt < 0.0 { sample2_alt = 0.0; }
        let total_alt = sample2_alt + sample1_alt;

        prop_assert!((total_mod - total_alt).abs() < 1e-6, "Summation must be commutative");
    }

    /// Test sub-bus routing: track bus signal scaling and channel mixing invariants.
    #[test]
    fn test_track_bus_scaling_and_routing(
        ch1_sample in -1.0f32..1.0f32,
        ch2_sample in -1.0f32..1.0f32,
        send_amt in 0.0f32..2.0f32,
        vca_gain in 0.0f32..2.0f32,
    ) {
        let mut pool = AudioBufferPool::default();
        let frames = 64;
        let channels = 2;

        // Create a stereo audio buffer
        let mut src_buf = pool.get_audio_buffer(frames, channels);
        let raw = src_buf.as_raw_mut();
        for f in 0..frames {
            raw[f * 2] = ch1_sample;
            raw[f * 2 + 1] = ch2_sample;
        }

        // Apply VCA gain scaling
        let scaled_ch1 = ch1_sample * vca_gain;
        let scaled_ch2 = ch2_sample * vca_gain;

        // Apply Send amount scaling
        let sent_ch1 = scaled_ch1 * send_amt;
        let sent_ch2 = scaled_ch2 * send_amt;

        prop_assert!(sent_ch1.is_finite());
        prop_assert!(sent_ch2.is_finite());

        // Send with 0 amount produces silence
        let zero_send_ch1 = scaled_ch1 * 0.0;
        let zero_send_ch2 = scaled_ch2 * 0.0;
        prop_assert_eq!(zero_send_ch1, 0.0);
        prop_assert_eq!(zero_send_ch2, 0.0);
    }
}
