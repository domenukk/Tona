mod harness;

use harness::TestHarness;
use tonband::{graph::GraphNode, modules::reverb::ReverbNode};

const MS_TO_SECONDS: f32 = 0.001;

/// Test extreme parameters on `ReverbNode` in all modes
#[test]
fn test_reverb_extreme_parameters() {
    let mut harness = TestHarness::new()
        .with_channels(2)
        .with_sample_rate(44_100.0);

    // List of extreme parameter values to check
    let extreme_floats = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.5,
        0.000_01,
        -0.000_01,
        999_999.0,
        -999_999.0,
        1e30,
        -1e30,
        1e-30,
        -1e-30,
    ];

    let modes = [0.0, 1.0, 2.0, -1.0, 3.0, f32::NAN, f32::INFINITY];

    let frames = 64;
    let clean_input = vec![0.5; frames * 2]; // Stereo clean signal

    for &mode in &modes {
        for &val in &extreme_floats {
            // Test each parameter individually with extreme value, leaving others at default
            let params = [
                ("mix", val),
                ("decay", val),
                ("damping", val),
                ("pre_delay", val),
                ("width", val),
                ("tension", val),
                ("shimmer", val),
            ];

            for (param_name, param_val) in params {
                let mut node = ReverbNode::default();
                node.set_parameter("mode", harness.create_control(mode));
                node.set_parameter(param_name, harness.create_control(param_val));

                let inputs = vec![harness.create_audio(&clean_input, 2)];

                // The process should not panic!
                let outputs = harness.process(&mut node, inputs, frames);
                assert_eq!(outputs.len(), 1);

                // Extreme parameters must not cause the node to emit non-finite samples.
                let audio_data = TestHarness::get_audio_data(&outputs[0]);
                for sample in audio_data {
                    assert!(sample.is_finite(), "sample must be finite");
                }
            }
        }
    }
}

/// Verify that tail sample lengths are calculated correctly and behave logically across modes
#[test]
fn test_reverb_tail_lengths_behavior() {
    let mut node = ReverbNode {
        sample_rate: 44_100.0,
        ..ReverbNode::default()
    };

    // --- Mode 0: Fdn Reverb ---
    node.mode = 0.0; // Fdn

    // Test that increasing decay (feedback) increases tail length
    node.fdn.feedback = 0.1;
    let tail_short = node.tail_samples_impl();
    node.fdn.feedback = 0.9;
    let tail_long = node.tail_samples_impl();
    assert!(
        tail_long > tail_short,
        "FDN: Larger feedback should yield longer tail. Short: {tail_short}, Long: {tail_long}"
    );

    // Test zero feedback tail (pre-delay + 4 series Schroeder input diffusers + longest FDN line)
    node.fdn.feedback = 0.0;
    let tail_zero = node.tail_samples_impl();
    let pre_delay_samples = (node.pre_delay * MS_TO_SECONDS * node.sample_rate) as u32;
    let diffuser_samples: u32 = node
        .fdn
        .diffusers_l
        .iter()
        .map(|d| d.active_len as u32)
        .sum();
    let max_delay_len = node.fdn.max_delay_len() as u32;
    assert_eq!(
        tail_zero,
        pre_delay_samples + diffuser_samples + max_delay_len,
        "FDN: Zero feedback tail should equal pre-delay + input diffusers + max delay line size"
    );

    // Test extreme feedback values
    node.fdn.feedback = 100.0;
    let tail_extreme_high = node.tail_samples_impl();
    node.fdn.feedback = -10.0;
    let tail_extreme_low = node.tail_samples_impl();
    assert!(tail_extreme_high > 0);
    assert!(tail_extreme_low > 0);

    // --- Mode 1: Spring Reverb ---
    node.mode = 1.0; // Spring

    // Test tension increases tail length (since base_delays depend on tension: 0.037 + tension * 0.010, etc.)
    node.tension = 0.0;
    let tail_tension_low = node.tail_samples_impl();
    node.tension = 1.0;
    let tail_tension_high = node.tail_samples_impl();
    assert!(
        tail_tension_high > tail_tension_low,
        "Spring: Larger tension should yield longer tail"
    );

    // Test extreme tension values
    node.tension = 100.0;
    let tail_tension_extreme = node.tail_samples_impl();
    assert!(tail_tension_extreme > 0);

    // --- Mode 2: Shimmer Reverb ---
    node.mode = 2.0; // Shimmer

    // Test decay increases tail length
    node.decay = 0.1;
    let tail_shimmer_short = node.tail_samples_impl();
    node.decay = 0.9;
    let tail_shimmer_long = node.tail_samples_impl();
    assert!(
        tail_shimmer_long > tail_shimmer_short,
        "Shimmer: Larger decay should yield longer tail"
    );

    // Test zero decay tail
    node.decay = 0.0;
    let tail_shimmer_zero = node.tail_samples_impl();
    assert_eq!(
        tail_shimmer_zero,
        node.shimmer_dsp.buffer.len() as u32,
        "Shimmer: Zero size/decay should return buffer size as tail"
    );

    // Test extreme decay values
    node.decay = 100.0;
    let tail_shimmer_extreme = node.tail_samples_impl();
    assert!(tail_shimmer_extreme > 0);
}

/// Verify that reset clears all internal state but preserves parameters
#[test]
fn test_reverb_reset_behavior() {
    let mut node = ReverbNode {
        mix: 0.77,
        decay: 0.88,
        damping: 0.66,
        pre_delay: 120.0,
        width: 0.55,
        mode: 2.0, // Shimmer
        tension: 0.44,
        shimmer: 0.33,
        ..ReverbNode::default()
    };

    // 2. Pollute all internal DSP state for FDN
    for delay in &mut node.fdn.delays {
        delay.fill(1.23);
    }
    node.fdn.write_pos = [5; 8];
    node.fdn.lp_state = [4.56; 8];

    // Pollute Spring state
    for buf in &mut node.spring.buffers {
        buf.fill(7.89);
    }
    node.spring.write_cursors = [123; 3];
    node.spring.lp_state = [0.99; 3];

    // Pollute Shimmer state
    node.shimmer_dsp.buffer.fill(5.55);
    node.shimmer_dsp.write_cursor = 77;
    node.shimmer_dsp.phase = 440.0;
    node.shimmer_dsp.diffusion = [1.1, 2.2, 3.3, 4.4];

    // Pollute pre-delay
    node.pre_delay_l.fill(9.99);
    node.pre_delay_r.fill(-9.99);
    node.pre_delay_write = 99;

    // 3. Run reset
    node.reset_impl();

    // 4. Verify parameters are preserved
    assert_eq!(node.mix, 0.77);
    assert_eq!(node.decay, 0.88);
    assert_eq!(node.damping, 0.66);
    assert_eq!(node.pre_delay, 120.0);
    assert_eq!(node.width, 0.55);
    assert_eq!(node.mode, 2.0);
    assert_eq!(node.tension, 0.44);
    assert_eq!(node.shimmer, 0.33);

    // 5. Verify all internal audio states are cleared (zeroed)
    // FDN
    for (i, delay) in node.fdn.delays.iter().enumerate() {
        assert!(
            delay.iter().all(|&s| s == 0.0),
            "FDN delay line {i} should be zeroed after reset"
        );
    }
    assert_eq!(node.fdn.write_pos, [0; 8]);
    assert_eq!(node.fdn.lp_state, [0.0; 8]);

    // Spring
    for (i, buf) in node.spring.buffers.iter().enumerate() {
        assert!(
            buf.iter().all(|&s| s == 0.0),
            "Spring buffer {i} should be zeroed after reset"
        );
    }
    assert_eq!(node.spring.write_cursors, [0; 3]);
    assert_eq!(node.spring.lp_state, [0.0; 3]);

    // Shimmer
    assert!(
        node.shimmer_dsp.buffer.iter().all(|&s| s == 0.0),
        "Shimmer buffer should be zeroed after reset"
    );
    assert_eq!(node.shimmer_dsp.write_cursor, 0);
    assert_eq!(node.shimmer_dsp.phase, 0.0);
    assert_eq!(node.shimmer_dsp.diffusion, [0.0; 4]);

    // Pre-delay
    assert!(node.pre_delay_l.iter().all(|&s| s == 0.0));
    assert!(node.pre_delay_r.iter().all(|&s| s == 0.0));
    assert_eq!(node.pre_delay_write, 0);
}

#[test]
fn test_reverb_nan_inf_propagation() {
    let mut harness = TestHarness::new()
        .with_channels(2)
        .with_sample_rate(44_100.0);
    let mut failures = Vec::new();
    let modes = [0.0, 1.0, 2.0]; // 0: FDN, 1: Spring, 2: Shimmer
    let frames = 64;

    for &mode in &modes {
        let mode_str = match mode {
            0.0 => "FDN",
            1.0 => "Spring",
            2.0 => "Shimmer",
            _ => "Unknown",
        };

        // --- Test NaN Propagation ---
        {
            let mut node = ReverbNode::default();
            node.set_parameter("mode", harness.create_control(mode));
            node.set_parameter("mix", harness.create_control(1.0));
            node.set_parameter("decay", harness.create_control(0.8));

            // Warm up with clean silence
            let clean_silence = vec![0.0; frames * 2];
            for _ in 0..5 {
                let inputs = vec![harness.create_audio(&clean_silence, 2)];
                let outputs = harness.process(&mut node, inputs, frames);
                let audio_data = TestHarness::get_audio_data(&outputs[0]);
                for &s in &audio_data {
                    assert!(
                        s.is_finite(),
                        "Mode {mode_str}: Warmup output should be finite"
                    );
                }
            }

            // Inject single NaN sample in one channel
            let mut nan_input = vec![0.0; frames * 2];
            nan_input[0] = f32::NAN;
            let inputs = vec![harness.create_audio(&nan_input, 2)];
            let outputs = harness.process(&mut node, inputs, frames);
            let audio_data = TestHarness::get_audio_data(&outputs[0]);
            println!(
                "Mode {mode_str} polluted buffer output NaN check: contains NaN={}",
                audio_data.iter().any(|&s| !s.is_finite())
            );

            // Feed clean silence and check if it recovers
            let mut nan_detected_in_tail = false;
            for i in 0..500 {
                let inputs = vec![harness.create_audio(&clean_silence, 2)];
                let outputs = harness.process(&mut node, inputs, frames);

                if mode_str == "Spring" && (15..20).contains(&i) {
                    // Just print around where the NaN should hit the filter state
                    println!("Spring lp_state frame {}: {:?}", i, node.spring.lp_state);
                }

                let audio_data = TestHarness::get_audio_data(&outputs[0]);
                let has_nan = audio_data.iter().any(|&s| !s.is_finite());
                if i >= 450 && has_nan {
                    nan_detected_in_tail = true;
                }
            }
            println!("Mode {mode_str} (NaN): nan_detected_in_tail={nan_detected_in_tail}");
            if nan_detected_in_tail {
                failures.push(format!(
                    "Mode {mode_str}: Output remained NaN/infinite in the tail after NaN input"
                ));
            }
        }

        // --- Test Inf Propagation ---
        {
            let mut node = ReverbNode::default();
            node.set_parameter("mode", harness.create_control(mode));
            node.set_parameter("mix", harness.create_control(1.0));
            node.set_parameter("decay", harness.create_control(0.8));

            // Warm up with clean silence
            let clean_silence = vec![0.0; frames * 2];
            for _ in 0..5 {
                let inputs = vec![harness.create_audio(&clean_silence, 2)];
                let outputs = harness.process(&mut node, inputs, frames);
                let audio_data = TestHarness::get_audio_data(&outputs[0]);
                for &s in &audio_data {
                    assert!(
                        s.is_finite(),
                        "Mode {mode_str}: Warmup output should be finite"
                    );
                }
            }

            // Inject single Inf sample
            let mut inf_input = vec![0.0; frames * 2];
            inf_input[0] = f32::INFINITY;
            let inputs = vec![harness.create_audio(&inf_input, 2)];
            // Intentionally discard output — we only verify no panic on Inf input.
            drop(harness.process(&mut node, inputs, frames));

            // Feed clean silence and check if it recovers
            let mut inf_detected_in_tail = false;
            for i in 0..500 {
                let inputs = vec![harness.create_audio(&clean_silence, 2)];
                let outputs = harness.process(&mut node, inputs, frames);
                let audio_data = TestHarness::get_audio_data(&outputs[0]);
                let has_inf = audio_data.iter().any(|&s| !s.is_finite());
                if i >= 450 && has_inf {
                    inf_detected_in_tail = true;
                }
            }
            println!("Mode {mode_str} (Inf): inf_detected_in_tail={inf_detected_in_tail}");
            if inf_detected_in_tail {
                failures.push(format!(
                    "Mode {mode_str}: Output remained NaN/infinite in the tail after Infinity input"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "Stress test failures found:\n{}",
        failures.join("\n")
    );
}
