use tonband::dsp::filter::{FilterType, LiteSvf};
#[test]
fn test_filter_nan() {
    let mut svf = LiteSvf::default();
    svf.set_svf(f32::NAN, f32::NAN, FilterType::Lowpass, f32::NAN);
    let out = svf.process(1.0);
    assert!(out.is_finite(), "Output is not finite: {out}");
}
