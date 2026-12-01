use tonband::dsp::filter::{FilterType, LiteSvf};
#[test]
fn test_svf_negative_cutoff() {
    let mut svf = LiteSvf::default();
    let sample_rate = 44_100.0;
    svf.set_svf(-sample_rate * 0.5, 0.5, FilterType::Lowpass, sample_rate);
    let out = svf.process(1.0);
    assert!(out.is_finite(), "Output is not finite: {out}");
}
