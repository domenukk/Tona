use tonband::{graph::GraphNode, modules::lfo::LfoNode};

use crate::harness::TestHarness;

/// Basic LFO: should oscillate.
#[test]
fn test_lfo_oscillates() {
    let mut harness = TestHarness::new();
    let mut lfo = LfoNode::default();

    lfo.set_parameter("rate", harness.create_control(100.0));
    lfo.set_parameter("shape", harness.create_control(0.0)); // Sine

    let outputs = harness.process(&mut lfo, vec![], 441); // 10ms
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.5, "LFO should oscillate, max={max}");
}

/// Verify LFO frequency accuracy via zero crossings.
#[test]
fn test_lfo_frequency_accuracy() {
    let mut harness = TestHarness::new(); // 44100Hz
    let mut lfo = LfoNode::default();

    let rate = 10.0; // 10 Hz
    lfo.set_parameter("rate", harness.create_control(rate));
    lfo.set_parameter("shape", harness.create_control(0.0)); // Sine

    // 1 second of LFO
    let frames = 44_100;
    let outputs = harness.process(&mut lfo, vec![], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Count zero crossings on channel 0
    let channels = 2;
    let mut crossings = 0u32;
    for i in 1..frames {
        let prev = data[(i - 1) * channels];
        let curr = data[i * channels];
        if (prev >= 0.0 && curr < 0.0) || (prev < 0.0 && curr >= 0.0) {
            crossings += 1;
        }
    }

    // Expected: 2 crossings per cycle * 10 cycles = 20
    let expected = (rate * 2.0) as u32;
    let tolerance = 4;
    assert!(
        crossings.abs_diff(expected) <= tolerance,
        "LFO at {rate}Hz: expected ~{expected} zero crossings, got {crossings}"
    );
}

/// Verify LFO bipolar output range: output should span negative to positive.
#[test]
fn test_lfo_bipolar_output() {
    let mut harness = TestHarness::new();
    let mut lfo = LfoNode::default();

    lfo.set_parameter("rate", harness.create_control(5.0));
    lfo.set_parameter("shape", harness.create_control(0.0)); // Sine

    let frames = 44_100; // 1 second = 5 cycles
    let outputs = harness.process(&mut lfo, vec![], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let ch0: Vec<f32> = data.iter().step_by(2).copied().collect();
    let max_val = ch0.iter().fold(f32::MIN, |a, &b| a.max(b));
    let min_val = ch0.iter().fold(f32::MAX, |a, &b| a.min(b));

    assert!(max_val > 0.5, "LFO max should be positive, got {max_val}");
    assert!(min_val < -0.5, "LFO min should be negative, got {min_val}");
}

/// Verify that changing rate affects the output frequency.
#[test]
fn test_lfo_rate_sensitivity() {
    let mut harness = TestHarness::new();

    let mut count_crossings_for_rate = |rate: f32| -> u32 {
        let mut lfo = LfoNode::default();
        lfo.set_parameter("rate", harness.create_control(rate));
        lfo.set_parameter("shape", harness.create_control(0.0));

        let frames = 44_100;
        let outputs = harness.process(&mut lfo, vec![], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        let channels = 2;
        let mut crossings = 0u32;
        for i in 1..frames {
            let prev = data[(i - 1) * channels];
            let curr = data[i * channels];
            if (prev >= 0.0 && curr < 0.0) || (prev < 0.0 && curr >= 0.0) {
                crossings += 1;
            }
        }
        crossings
    };

    let crossings_5hz = count_crossings_for_rate(5.0);
    let crossings_20hz = count_crossings_for_rate(20.0);

    let ratio = f64::from(crossings_20hz) / f64::from(crossings_5hz);
    assert!(
        (ratio - 4.0).abs() < 1.0,
        "20Hz should have ~4x crossings of 5Hz: ratio={ratio} (5Hz={crossings_5hz}, 20Hz={crossings_20hz})"
    );
}

#[test]
fn test_lfo_parameters() {
    let mut node = LfoNode::default();

    node.set_parameter("rate", tonband::graph::DataValue::Control(5.0));
    if let Some(tonband::graph::DataValue::Control(v)) = node.get_parameter("rate") {
        assert_eq!(v, 5.0);
    } else {
        panic!("Failed to get rate parameter");
    }
}
