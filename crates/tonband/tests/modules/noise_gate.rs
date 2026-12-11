use tonband::{graph::GraphNode, modules::noise_gate::NoiseGateNode};

use crate::harness::TestHarness;

/// Test that signal above threshold passes through.
#[test]
fn test_noise_gate_above_threshold() {
    let mut harness = TestHarness::new();
    let mut gate = NoiseGateNode::default();

    gate.set_parameter("threshold", harness.create_control(-20.0));
    gate.set_parameter("hysteresis", harness.create_control(0.0));
    gate.set_parameter("attack", harness.create_control(1.0)); // Fast attack
    gate.set_parameter("release", harness.create_control(1.0)); // Fast release

    let frames = 1000;
    // Signal at 0dB (1.0), well above -20dB
    let input_data = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    // Warm up to let attack phase pass
    let input_buf_clone = input_buf.clone_with_pool(&mut harness.pool);
    harness.process(&mut gate, vec![input_buf_clone], frames);

    let outputs = harness.process(&mut gate, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_amp = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp > 0.9,
        "Signal above threshold should pass, got max amp {max_amp}"
    );
}

/// Test that signal below threshold is silenced.
#[test]
fn test_noise_gate_below_threshold() {
    let mut harness = TestHarness::new();
    let mut gate = NoiseGateNode::default();

    gate.set_parameter("threshold", harness.create_control(-20.0));
    gate.set_parameter("hysteresis", harness.create_control(0.0));
    gate.set_parameter("attack", harness.create_control(1.0));
    gate.set_parameter("release", harness.create_control(10.0));

    let frames = 1000;
    // Signal at -40dB (0.01), well below -20dB
    let input_data = vec![0.01; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    // Warm up to let release phase pass
    let input_buf_clone = input_buf.clone_with_pool(&mut harness.pool);
    harness.process(&mut gate, vec![input_buf_clone], frames);

    let outputs = harness.process(&mut gate, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_amp = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp < 0.001,
        "Signal below threshold should be silenced, got max amp {max_amp}"
    );
}

/// Test that hysteresis works as expected.
#[test]
fn test_noise_gate_hysteresis() {
    let mut harness = TestHarness::new();
    let mut gate = NoiseGateNode::default();

    gate.set_parameter("threshold", harness.create_control(-20.0));
    gate.set_parameter("hysteresis", harness.create_control(10.0)); // Off at -30dB
    gate.set_parameter("attack", harness.create_control(1.0));
    gate.set_parameter("release", harness.create_control(10.0));

    let frames = 1000;

    // 1. Start with signal at -40dB (0.01) -> should be closed
    let input_data1 = vec![0.01; frames];
    let input_buf1 = harness.create_audio(&input_data1, 1);
    harness.process(&mut gate, vec![input_buf1], frames);

    // 2. Signal at -15dB (0.177) -> should open
    let input_data2 = vec![0.177; frames];
    let input_buf2 = harness.create_audio(&input_data2, 1);
    let input_buf2_clone = input_buf2.clone_with_pool(&mut harness.pool);
    harness.process(&mut gate, vec![input_buf2_clone], frames); // Warm up
    let outputs2 = harness.process(&mut gate, vec![input_buf2], frames);
    let data2 = TestHarness::get_audio_data(&outputs2[0]);
    let max_amp2 = data2.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp2 > 0.15,
        "Signal at -15dB should open gate, got max amp {max_amp2}"
    );

    // 3. Signal at -25dB (0.056) -> should stay open (above -30dB)
    let input_data3 = vec![0.056; frames];
    let input_buf3 = harness.create_audio(&input_data3, 1);
    let outputs3 = harness.process(&mut gate, vec![input_buf3], frames);
    let data3 = TestHarness::get_audio_data(&outputs3[0]);
    let max_amp3 = data3.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp3 > 0.05,
        "Signal at -25dB should stay open due to hysteresis, got max amp {max_amp3}"
    );

    // 4. Signal at -35dB (0.017) -> should close (below -30dB; allow >5 release time constants at 10ms)
    let input_data4 = vec![0.017; frames];
    for _ in 0..3 {
        let warmup_buf = harness.create_audio(&input_data4, 1);
        harness.process(&mut gate, vec![warmup_buf], frames);
    }
    let input_buf4 = harness.create_audio(&input_data4, 1);
    let outputs4 = harness.process(&mut gate, vec![input_buf4], frames);
    let data4 = TestHarness::get_audio_data(&outputs4[0]);
    let max_amp4 = data4.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp4 < 0.002,
        "Signal at -35dB should close gate, got max amp {max_amp4}"
    );
}
