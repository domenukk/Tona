#![cfg(all(feature = "simd", not(target_arch = "wasm32")))]
use proptest::prelude::*;
use tonband::{data_model::Waveform, dsp::oscillator::LiteOscillator};
use wide::f32x8;

proptest! {

    #[test]
    #[cfg(feature = "simd")]
    fn test_lite_oscillator_simd_matches_scalar(
        phase_incs in prop::array::uniform8(0.001f32..0.1),
        wave_idx in 0..4usize
    ) {
        let waveform = match wave_idx {
            0 => Waveform::Sine,
            1 => Waveform::Saw,
            2 => Waveform::Square,
            _ => Waveform::Triangle,
        };

        let mut osc_simd = LiteOscillator::default();
        let mut osc_scalar = LiteOscillator::default();

        let inc_vec = f32x8::from(phase_incs);
        let out_vec = osc_simd.process_vector(inc_vec, waveform);
        let out_arr: [f32; 8] = out_vec.into();

        for i in 0..8 {
            let expected = osc_scalar.process_sample(phase_incs[i], waveform);
            prop_assert!((out_arr[i] - expected).abs() < 1e-3, "Mismatch at index {}: SIMD {} vs Scalar {}", i, out_arr[i], expected);
        }
    }
}
