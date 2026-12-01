#![cfg(feature = "std")]

use tonband::dsp::delay::DelayLine;

#[test]
fn test_delay_line_underflow_edge_cases() {
    let mut delay = DelayLine::new(64);

    // Set delay to exact capacity
    delay.set_delay(64.0);

    // Process single sample at write index 0
    let out = delay.process(1.0);
    assert!(
        out.is_finite(),
        "Output must be finite for exact capacity delay"
    );

    // Process block with zero delay
    delay.set_delay(0.0);
    let out0 = delay.process(0.5);
    assert_eq!(out0, 0.5);
}

#[test]
fn test_delay_line_read_at_index_zero() {
    let mut delay = DelayLine::new(16);
    delay.set_delay(16.0);

    // Fill buffer
    for i in 0..16 {
        let sample = delay.process(i as f32);
        assert!(sample.is_finite());
    }

    // Read sample with wrap around
    let val = delay.process(99.0);
    assert!(val.is_finite());
}
