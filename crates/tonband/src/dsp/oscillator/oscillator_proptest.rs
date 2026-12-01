#[cfg(test)]
mod proptests {
    use proptest::prelude::*;
    #[cfg(feature = "simd")]
    use wide::f32x8;

    use crate::dsp::oscillator::{LiteOscillator, Waveform};

    proptest! {
        #[cfg(feature = "simd")]
        #[test]
        fn test_oscillator_simd_matches_scalar(
            phase_inc in -0.5..0.5f32, // Realistic range: ≤Nyquist (>0.5 is aliased anyway)
            start_phase in 0.0..1.0f32,
            wave_id in 0..4u32
        ) {
            let mut osc_simd = LiteOscillator { phase: start_phase, ..Default::default() };
            let mut osc_scalar = LiteOscillator { phase: start_phase, ..Default::default() };

            let inc_vec = f32x8::splat(phase_inc);

            let waveform = match wave_id {
                0 => Waveform::Sine,
                1 => Waveform::Saw,
                2 => Waveform::Square,
                _ => Waveform::Triangle,
            };

            let out_simd = osc_simd.process_vector(inc_vec, waveform);
            let out_arr: [f32; 8] = out_simd.into();

            for (i, item) in out_arr.iter().enumerate() {
                let expected = osc_scalar.process_sample(phase_inc, waveform);
                assert!(
                    (*item - expected).abs() <= 1e-3,
                    "Mismatch at sample {}: got {}, expected {}, waveform {:?}",
                    i, *item, expected, waveform
                );
            }

            // Phase wraps to [0,1), so compare using circular distance
            // to handle the boundary (e.g. 0.999999 vs 0.000001 are close).
            let phase_diff = (osc_simd.phase - osc_scalar.phase).abs();
            let circular_diff = phase_diff.min(1.0 - phase_diff);
            assert!(
                circular_diff <= 1e-3,
                "Phase mismatch: got {}, expected {} (circular diff {})",
                osc_simd.phase, osc_scalar.phase, circular_diff
            );
        }

        /// All waveforms must produce finite output for arbitrary phase increments.
        #[test]
        fn prop_oscillator_output_is_finite(
            phase_inc in -0.5_f32..0.5,
            wave_id in 0..4u32,
        ) {
            let mut osc = LiteOscillator::default();
            let waveform = match wave_id {
                0 => Waveform::Sine,
                1 => Waveform::Saw,
                2 => Waveform::Square,
                _ => Waveform::Triangle,
            };
            for _ in 0..200 {
                let out = osc.process_sample(phase_inc, waveform);
                prop_assert!(out.is_finite(), "Output must be finite, got {out} for phase_inc={phase_inc}, waveform={waveform:?}");
            }
        }

        /// Phase should always remain in [0, 1) after processing.
        #[test]
        fn prop_oscillator_phase_stays_normalized(
            phase_inc in -0.5_f32..0.5,
            wave_id in 0..4u32,
        ) {
            let mut osc = LiteOscillator::default();
            let waveform = match wave_id {
                0 => Waveform::Sine,
                1 => Waveform::Saw,
                2 => Waveform::Square,
                _ => Waveform::Triangle,
            };
            for _ in 0..500 {
                osc.process_sample(phase_inc, waveform);
                prop_assert!(osc.phase >= 0.0 && osc.phase < 1.0,
                    "Phase should be in [0, 1), got {} for phase_inc={phase_inc}", osc.phase);
            }
        }

        /// Saw output should stay in approximately [-1.1, 1.1] (with `PolyBLEP` corrections).
        #[test]
        fn prop_saw_output_bounded(
            phase_inc in 0.001_f32..0.5,
        ) {
            let mut osc = LiteOscillator::default();
            for _ in 0..1000 {
                let out = osc.process_sample(phase_inc, Waveform::Saw);
                prop_assert!((-1.5..=1.5).contains(&out),
                    "Saw output should be bounded, got {out} for phase_inc={phase_inc}");
            }
        }

        /// Triangle output should stay bounded in approximately [-1.1, 1.1].
        #[test]
        fn prop_triangle_output_bounded(
            phase_inc in 0.001_f32..0.5,
        ) {
            let mut osc = LiteOscillator::default();
            for _ in 0..1000 {
                let out = osc.process_sample(phase_inc, Waveform::Triangle);
                prop_assert!((-1.5..=1.5).contains(&out),
                    "Triangle output should be bounded, got {out} for phase_inc={phase_inc}");
            }
        }
    }
}
