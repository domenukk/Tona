use tonband::dsp::biquad::BiquadCoeffs;
#[test]
fn test_biquad_nan() {
    let coeffs = BiquadCoeffs::lowpass(f32::NAN, 1000.0, f32::NAN);
    assert!(coeffs.b0.is_finite(), "b0 is not finite");
}
