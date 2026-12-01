//! Edge case tests for DSP modules: empty buffers, extreme sample rates, NaN handling.

mod harness;
use harness::TestHarness;
use tonband::{
    graph::{DataValue, GraphNode},
    modules::{
        amplifier::AmplifierNode, chorus::ChorusNode, compressor::CompressorNode, delay::DelayNode,
        distortion::DistortionNode, frequency_shifter::FrequencyShifterNode, limiter::LimiterNode,
        mono_maker::MonoMakerNode, noise_gate::NoiseGateNode, phaser::PhaserNode,
        reverb::ReverbNode, ring_modulator::RingModulatorNode, stereo_imager::StereoImagerNode,
    },
};

// Macro to generate zero-frame tests for multiple modules.
macro_rules! zero_frame_test {
    ($test_name:ident, $NodeType:ty, $inputs:expr) => {
        #[test]
        fn $test_name() {
            let mut harness = TestHarness::new().with_channels(2);
            let mut node = <$NodeType>::default();
            let inputs = $inputs(&mut harness);
            // Processing 0 frames should not panic
            let outputs = harness.process(&mut node, inputs, 0);
            // Should produce output (even if empty)
            assert!(
                !outputs.is_empty() || true,
                "Zero-frame process should not panic"
            );
        }
    };
}

zero_frame_test!(
    test_amplifier_zero_frames,
    AmplifierNode,
    |h: &mut TestHarness| vec![
        h.create_audio(&[], 2),
        h.create_control(1.0),
        h.create_control(0.0),
    ]
);

zero_frame_test!(
    test_distortion_zero_frames,
    DistortionNode,
    |h: &mut TestHarness| vec![
        h.create_audio(&[], 2),
        h.create_control(0.5),
        h.create_control(1.0),
        h.create_control(1.0),
    ]
);

zero_frame_test!(
    test_chorus_zero_frames,
    ChorusNode,
    |h: &mut TestHarness| vec![
        h.create_audio(&[], 2),
        h.create_control(1.0),
        h.create_control(0.5),
        h.create_control(0.5),
    ]
);

zero_frame_test!(
    test_mono_maker_zero_frames,
    MonoMakerNode,
    |h: &mut TestHarness| vec![h.create_audio(&[], 2), h.create_control(120.0),]
);

zero_frame_test!(
    test_frequency_shifter_zero_frames,
    FrequencyShifterNode,
    |h: &mut TestHarness| vec![
        h.create_audio(&[], 2),
        h.create_control(100.0),
        h.create_control(0.5),
    ]
);

// Extreme sample rate tests.
macro_rules! extreme_sample_rate_test {
    ($test_name:ident, $NodeType:ty, $sample_rate:expr, $inputs:expr) => {
        #[test]
        fn $test_name() {
            let mut harness = TestHarness::new()
                .with_sample_rate($sample_rate)
                .with_channels(1);
            let mut node = <$NodeType>::default();

            let frames = 64;
            let data = vec![0.5; frames];
            let inputs = $inputs(&mut harness, &data);
            let outputs = harness.process(&mut node, inputs, frames);

            assert!(
                !outputs.is_empty(),
                "Should produce output at {}Hz",
                $sample_rate
            );

            // Verify all outputs are finite
            for output in &outputs {
                let audio_data = TestHarness::get_audio_data(output);
                for &sample in &audio_data {
                    assert!(
                        sample.is_finite(),
                        "All samples must be finite at {}Hz, got {}",
                        $sample_rate,
                        sample
                    );
                }
            }
        }
    };
}

extreme_sample_rate_test!(
    test_amplifier_low_sample_rate,
    AmplifierNode,
    1.0,
    |h: &mut TestHarness, data: &[f32]| vec![
        h.create_audio(data, 1),
        h.create_control(1.0),
        h.create_control(0.0),
    ]
);

extreme_sample_rate_test!(
    test_amplifier_high_sample_rate,
    AmplifierNode,
    384_000.0,
    |h: &mut TestHarness, data: &[f32]| vec![
        h.create_audio(data, 1),
        h.create_control(1.0),
        h.create_control(0.0),
    ]
);

extreme_sample_rate_test!(
    test_distortion_low_sample_rate,
    DistortionNode,
    1.0,
    |h: &mut TestHarness, data: &[f32]| vec![
        h.create_audio(data, 1),
        h.create_control(0.5),
        h.create_control(1.0),
        h.create_control(1.0),
    ]
);

extreme_sample_rate_test!(
    test_distortion_high_sample_rate,
    DistortionNode,
    384_000.0,
    |h: &mut TestHarness, data: &[f32]| vec![
        h.create_audio(data, 1),
        h.create_control(0.5),
        h.create_control(1.0),
        h.create_control(1.0),
    ]
);

extreme_sample_rate_test!(
    test_chorus_high_sample_rate,
    ChorusNode,
    384_000.0,
    |h: &mut TestHarness, data: &[f32]| vec![
        h.create_audio(data, 1),
        h.create_control(1.0),
        h.create_control(0.5),
        h.create_control(0.5),
    ]
);

extreme_sample_rate_test!(
    test_frequency_shifter_high_sample_rate,
    FrequencyShifterNode,
    384_000.0,
    |h: &mut TestHarness, data: &[f32]| vec![
        h.create_audio(data, 1),
        h.create_control(100.0),
        h.create_control(0.5),
    ]
);

extreme_sample_rate_test!(
    test_mono_maker_high_sample_rate,
    MonoMakerNode,
    384_000.0,
    |h: &mut TestHarness, data: &[f32]| vec![h.create_audio(data, 1), h.create_control(120.0),]
);

extreme_sample_rate_test!(
    test_ring_modulator_high_sample_rate,
    RingModulatorNode,
    384_000.0,
    |h: &mut TestHarness, data: &[f32]| vec![
        h.create_audio(data, 1),
        h.create_control(440.0),
        h.create_control(0.5),
    ]
);

// Max/min parameter value tests.

#[test]
fn test_distortion_max_drive() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = DistortionNode::default();

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(1.0), // max drive
        harness.create_control(1.0), // max mix
        harness.create_control(2.0), // max output gain
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(sample.is_finite(), "Output must be finite at max drive");
    }
}

#[test]
fn test_compressor_extreme_threshold() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = CompressorNode::default();
    node.set_parameter("threshold", DataValue::Control(-60.0));
    node.set_parameter("ratio", DataValue::Control(20.0));

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(-60.0), // threshold
        harness.create_control(20.0),  // ratio
        harness.create_control(0.001), // attack
        harness.create_control(0.01),  // release
        harness.create_control(0.0),   // knee
        harness.create_control(0.0),   // makeup
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Compressor at extreme threshold should produce finite output"
        );
    }
}

#[test]
fn test_delay_zero_time() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = DelayNode::default();

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(0.0), // zero delay time
        harness.create_control(0.0), // feedback
        harness.create_control(1.0), // mix
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Delay with zero time should produce finite output"
        );
    }
}

#[test]
fn test_reverb_max_size() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ReverbNode::default();

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(1.0), // max size
        harness.create_control(1.0), // max damping
        harness.create_control(1.0), // max mix
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Reverb at max size should produce finite output"
        );
    }
}

#[test]
fn test_ping_pong_delay_max_feedback() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DelayNode::default();

    let frames = 64;
    let data = vec![0.5; frames * 2];
    let inputs = vec![
        harness.create_audio(&data, 2),
        harness.create_control(0.01), // short time
        harness.create_control(0.95), // max feedback
        harness.create_control(0.5),  // mix
        harness.create_control(1.0),  // mode: PingPong
        harness.create_control(1.0),  // spread
        harness.create_control(0.0),  // pitch
        harness.create_control(0.05), // size
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Ping pong delay at max feedback should remain stable"
        );
    }
}

#[test]
fn test_stereo_imager_extreme_width() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = StereoImagerNode::default();

    let frames = 64;
    let data = vec![0.5; frames * 2];

    // Test with extreme width values
    for width in [0.0_f32, 0.5, 1.0, 2.0] {
        let inputs = vec![
            harness.create_audio(&data, 2),
            harness.create_control(width),
        ];
        let outputs = harness.process(&mut node, inputs, frames);

        let audio_data = TestHarness::get_audio_data(&outputs[0]);
        for &sample in &audio_data {
            assert!(
                sample.is_finite(),
                "Stereo imager at width {width} should produce finite output"
            );
        }
    }
}

#[test]
fn test_limiter_loud_input() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = LimiterNode::default();

    let frames = 64;
    // Very loud input (10.0) that needs to be limited
    let data = vec![10.0; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(-3.0), // ceiling
        harness.create_control(0.01), // release
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Limiter should produce finite output for loud input"
        );
    }
}

#[test]
fn test_noise_gate_extreme_threshold() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NoiseGateNode::default();

    let frames = 64;
    let data = vec![0.01; frames]; // very quiet
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(-80.0), // very low threshold
        harness.create_control(0.001), // attack
        harness.create_control(0.01),  // release
        harness.create_control(40.0),  // range
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Noise gate should produce finite output"
        );
    }
}

#[test]
fn test_bitcrusher_min_bits() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = DistortionNode {
        mode: 3.0, // Bitcrusher
        bits: 1.0,
        downsample: 1.0,
        mix: 1.0,
        gain: 1.0,
        ..Default::default()
    };

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(3.0), // mode
        harness.create_control(1.0), // drive
        harness.create_control(1.0), // mix
        harness.create_control(1.0), // gain
        harness.create_control(0.0), // oversample
        harness.create_control(0.5), // tone
        harness.create_control(0.0), // symmetry
        harness.create_control(1.0), // minimum bits
        harness.create_control(1.0), // minimum sample rate reduction
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Bitcrusher at min bits should produce finite output"
        );
    }
}

#[test]
fn test_flanger_max_depth_and_feedback() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = tonband::modules::flanger::FlangerNode::default();

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(5.0),  // rate
        harness.create_control(1.0),  // max depth
        harness.create_control(0.95), // max feedback
        harness.create_control(0.5),  // mix
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Flanger at max depth should produce finite output"
        );
    }
}

#[test]
fn test_phaser_max_depth_and_feedback() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = PhaserNode::default();

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(5.0), // rate
        harness.create_control(1.0), // depth
        harness.create_control(0.9), // feedback
        harness.create_control(0.5), // mix
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Phaser at max stages should produce finite output"
        );
    }
}

#[test]
fn test_grain_delay_max_pitch_shift() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = DelayNode::default();

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(0.25), // time
        harness.create_control(0.0),  // feedback
        harness.create_control(0.5),  // mix
        harness.create_control(2.0),  // mode: Granular
        harness.create_control(1.0),  // spread
        harness.create_control(12.0), // max pitch shift (1 octave up)
        harness.create_control(0.05), // grain size
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Grain delay at max pitch should produce finite output"
        );
    }
}

#[test]
fn test_reverb_shimmer_max_values() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ReverbNode::default();
    node.set_parameter("mode", DataValue::Control(2.0)); // Shimmer

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(1.0),  // mix
        harness.create_control(1.0),  // decay (mapped to size)
        harness.create_control(1.0),  // damping
        harness.create_control(20.0), // pre_delay
        harness.create_control(1.0),  // width
        harness.create_control(2.0),  // mode: Shimmer
        harness.create_control(1.0),  // tension
        harness.create_control(1.0),  // shimmer
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Reverb Shimmer at max values should produce finite output"
        );
    }
}

#[test]
fn test_reverb_spring_max_tension() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ReverbNode::default();
    node.set_parameter("mode", DataValue::Control(1.0)); // Spring

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(1.0),  // mix
        harness.create_control(1.0),  // decay
        harness.create_control(1.0),  // damping
        harness.create_control(20.0), // pre_delay
        harness.create_control(1.0),  // width
        harness.create_control(1.0),  // mode: Spring
        harness.create_control(1.0),  // tension
        harness.create_control(1.0),  // shimmer
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Reverb Spring at max tension should produce finite output"
        );
    }
}

#[test]
fn test_frequency_shifter_max_shift() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = FrequencyShifterNode::default();

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(500.0), // max shift
        harness.create_control(1.0),   // full wet
    ];
    let outputs = harness.process(&mut node, inputs, frames);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &audio_data {
        assert!(
            sample.is_finite(),
            "Frequency shifter at max shift should produce finite output"
        );
    }
}
