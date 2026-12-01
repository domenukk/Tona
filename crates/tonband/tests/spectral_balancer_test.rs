#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::modules::spectral_balancer::{
    HIGH_MIN_FRACTION_DEFAULT, LOW_MAX_FRACTION_DEFAULT, SpectralBalancerNode,
};

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 8192;

#[test]
fn test_spectral_balancer_low_dominance_reduction() {
    let mut balancer = SpectralBalancerNode::new(SAMPLE_RATE);
    balancer.low_max_fraction = LOW_MAX_FRACTION_DEFAULT; // 0.58

    // Signal with 90% low-band energy: 80 Hz sine wave with small 1000 Hz mid content
    let mut buffer: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            let low = (2.0 * core::f32::consts::PI * 80.0 * t).sin() * 0.9;
            let mid = (2.0 * core::f32::consts::PI * 1000.0 * t).sin() * 0.1;
            low + mid
        })
        .collect();

    balancer.process_in_place(&mut buffer, 1, FRAMES, SAMPLE_RATE);

    let (f_low, _f_mid, _f_high) = balancer.band_fractions();
    assert!(
        f_low > 0.5,
        "Low fraction detector should measure high bass content, got {f_low}"
    );

    let low_gain = balancer.current_low_gain_db();
    assert!(
        low_gain < -1.0,
        "Low gain should be attenuated when low fraction exceeds threshold (got {low_gain} dB)"
    );
}

#[test]
fn test_spectral_balancer_high_deficiency_boost() {
    let mut balancer = SpectralBalancerNode::new(SAMPLE_RATE);
    balancer.high_min_fraction = HIGH_MIN_FRACTION_DEFAULT; // 0.035

    // Signal with mid-frequency only (500 Hz), completely lacking high frequencies (> 4 kHz)
    let mut buffer: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 500.0 * t).sin() * 0.5
        })
        .collect();

    balancer.process_in_place(&mut buffer, 1, FRAMES, SAMPLE_RATE);

    let (_f_low, _f_mid, f_high) = balancer.band_fractions();
    assert!(
        f_high < 0.02,
        "High fraction detector should detect lack of high frequencies, got {f_high}"
    );

    let high_gain = balancer.current_high_gain_db();
    assert!(
        high_gain > 1.0,
        "High gain should be boosted when high presence is deficient (got {high_gain} dB)"
    );
}

#[test]
fn test_spectral_balancer_transparent_when_disabled() {
    let mut balancer = SpectralBalancerNode::new(SAMPLE_RATE);
    balancer.enabled = false;

    let original: Vec<f32> = (0..FRAMES).map(|i| (i as f32 * 0.1).sin()).collect();
    let mut buffer = original.clone();

    balancer.process_in_place(&mut buffer, 1, FRAMES, SAMPLE_RATE);

    for (i, (&out, &inp)) in buffer.iter().zip(original.iter()).enumerate() {
        assert_eq!(
            out, inp,
            "Disabled spectral balancer must be bit-for-bit transparent at frame {i}"
        );
    }
}

#[test]
fn test_spectral_balancer_stereo_and_reset() {
    let mut balancer = SpectralBalancerNode::new(SAMPLE_RATE);
    let mut stereo_buf = vec![0.5f32; FRAMES * 2];

    balancer.process_in_place(&mut stereo_buf, 2, FRAMES, SAMPLE_RATE);

    for (i, &s) in stereo_buf.iter().enumerate() {
        assert!(s.is_finite(), "Output sample {i} must be finite, got {s}");
    }

    balancer.reset();
    assert_eq!(balancer.current_low_gain_db(), 0.0);
    assert_eq!(balancer.current_high_gain_db(), 0.0);
}
