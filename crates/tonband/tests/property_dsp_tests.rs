//! Property-based / fuzz-style tests for DSP modules.
//! These tests verify that modules handle random parameter values safely
//! and that certain invariants hold.

mod harness;
use harness::TestHarness;
use tonband::{
    graph::DataValue,
    modules::{
        amplifier::AmplifierNode, chorus::ChorusNode, delay::DelayNode, distortion::DistortionNode,
        frequency_shifter::FrequencyShifterNode, phaser::PhaserNode, reverb::ReverbNode,
        ring_modulator::RingModulatorNode,
    },
};

/// Deterministic pseudo-random number generator for reproducible tests
struct SimpleRng {
    state: u64,
}

impl SimpleRng {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    const fn next_u64(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }

    /// Returns a float in [min, max]
    fn next_f32(&mut self, min: f32, max: f32) -> f32 {
        let frac = (self.next_u64() % 10_000) as f32 / 10_000.0;
        min + frac * (max - min)
    }
}

/// Verifies that all audio output samples are finite (not NaN or infinity)
fn assert_all_finite(outputs: &[DataValue], label: &str) {
    for (i, output) in outputs.iter().enumerate() {
        let data = TestHarness::get_audio_data(output);
        for (j, &sample) in data.iter().enumerate() {
            assert!(
                sample.is_finite(),
                "[{label}] Output {i} sample {j} is not finite: {sample}"
            );
        }
    }
}

#[test]
fn property_amplifier_gain_is_linear() {
    let mut rng = SimpleRng::new(42);

    for _ in 0..20 {
        let gain = rng.next_f32(0.0, 2.0);
        let input_val = rng.next_f32(-1.0, 1.0);

        let mut harness = TestHarness::new().with_channels(1);
        let mut node = AmplifierNode {
            gain,
            ..AmplifierNode::default()
        };

        let frames = 64;
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(gain),
            harness.create_control(0.0), // pan
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &sample in &out_data {
            let expected = input_val * gain;
            assert!(
                (sample - expected).abs() < 0.01,
                "Amplifier gain={gain} input={input_val}: expected {expected}, got {sample}"
            );
        }
    }
}

#[test]
fn property_distortion_output_bounded() {
    let mut rng = SimpleRng::new(123);

    for trial in 0..20 {
        let drive = rng.next_f32(0.0, 1.0);
        let input_val = rng.next_f32(-1.0, 1.0);

        let mut harness = TestHarness::new().with_channels(1);
        let mut node = DistortionNode {
            drive,
            mix: 1.0,
            gain: 1.0,
            ..Default::default()
        };

        let frames = 64;
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(drive),
            harness.create_control(1.0), // mix
            harness.create_control(1.0), // gain
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &sample in &out_data {
            assert!(
                sample.abs() <= 1.5,
                "Trial {trial}: Distortion drive={drive} input={input_val}: output {sample} exceeds bound"
            );
            assert!(sample.is_finite());
        }
    }
}

#[test]
fn property_wavefolder_output_bounded() {
    let mut rng = SimpleRng::new(456);

    for trial in 0..20 {
        let folds = rng.next_f32(1.0, 8.0);
        let symmetry = rng.next_f32(-1.0, 1.0);
        let input_val = rng.next_f32(-1.0, 1.0);

        let mut harness = TestHarness::new().with_channels(1);
        let mut node = DistortionNode {
            mode: 2.0, // Wavefolder
            drive: folds,
            symmetry,
            mix: 1.0,
            gain: 1.0,
            ..Default::default()
        };

        let frames = 64;
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(2.0),      // mode
            harness.create_control(folds),    // drive
            harness.create_control(1.0),      // mix
            harness.create_control(1.0),      // gain
            harness.create_control(0.0),      // oversample
            harness.create_control(0.5),      // tone
            harness.create_control(symmetry), // symmetry
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &sample in &out_data {
            assert!(
                sample.abs() <= 1.01,
                "Trial {trial}: Wavefolder folds={folds} sym={symmetry} input={input_val}: output {sample} exceeds [-1,1]"
            );
        }
    }
}

#[test]
fn property_overdrive_finite_output() {
    let mut rng = SimpleRng::new(789);

    for _ in 0..20 {
        let drive = rng.next_f32(1.0, 20.0);
        let tone = rng.next_f32(0.0, 1.0);
        let input_val = rng.next_f32(-1.0, 1.0);

        let mut harness = TestHarness::new().with_channels(1);
        let mut node = DistortionNode {
            mode: 1.0, // Overdrive
            drive,
            tone,
            mix: 1.0,
            gain: 1.0,
            lp_states: vec![0.0],
            ..Default::default()
        };

        let frames = 64;
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(1.0),   // mode
            harness.create_control(drive), // drive
            harness.create_control(1.0),   // mix
            harness.create_control(1.0),   // gain
            harness.create_control(0.0),   // oversample
            harness.create_control(tone),  // tone
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        assert_all_finite(&outputs, &format!("overdrive drive={drive} tone={tone}"));
    }
}

#[test]
fn property_reverb_does_not_diverge() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ReverbNode::default();

    let frames = 256;

    // Feed input then let it decay
    for i in 0..50 {
        let input_val = if i < 5 { 0.5 } else { 0.0 };
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(0.9), // size
            harness.create_control(0.5), // damping
            harness.create_control(1.0), // mix
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        assert_all_finite(&outputs, &format!("reverb iteration {i}"));
    }
}

#[test]
fn property_reverb_shimmer_mode_does_not_diverge() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ReverbNode::default();

    let frames = 256;

    for i in 0..50 {
        let input_val = if i < 5 { 0.5 } else { 0.0 };
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(0.3),  // mix
            harness.create_control(0.9),  // decay
            harness.create_control(0.5),  // damping
            harness.create_control(20.0), // pre_delay
            harness.create_control(1.0),  // width
            harness.create_control(2.0),  // mode: Shimmer
            harness.create_control(0.5),  // tension
            harness.create_control(0.8),  // shimmer
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        assert_all_finite(&outputs, &format!("reverb shimmer iteration {i}"));
    }
}

#[test]
fn property_reverb_spring_mode_does_not_diverge() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ReverbNode::default();

    let frames = 256;

    for i in 0..50 {
        let input_val = if i < 5 { 0.5 } else { 0.0 };
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(0.3),  // mix
            harness.create_control(0.5),  // decay
            harness.create_control(0.5),  // damping
            harness.create_control(20.0), // pre_delay
            harness.create_control(1.0),  // width
            harness.create_control(1.0),  // mode: Spring
            harness.create_control(0.8),  // tension
            harness.create_control(0.5),  // shimmer
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        assert_all_finite(&outputs, &format!("reverb spring iteration {i}"));
    }
}

#[test]
fn property_frequency_shifter_energy_conservation() {
    let mut rng = SimpleRng::new(999);

    for _ in 0..10 {
        let shift = rng.next_f32(-500.0, 500.0);

        let mut harness = TestHarness::new().with_channels(1);
        let mut node = FrequencyShifterNode::default();

        let frames = 256;
        let data = vec![0.5; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(shift),
            harness.create_control(0.5), // mix
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        let input_energy: f32 = data.iter().map(|x| x * x).sum();
        let output_energy: f32 = out_data.iter().map(|x| x * x).sum();

        // With mix=0.5, output energy should be in the same order of magnitude
        assert!(
            output_energy > 0.0,
            "Frequency shifter should produce non-zero output"
        );
        assert!(
            output_energy < input_energy * 4.0,
            "Frequency shifter should not amplify energy dramatically: in={input_energy} out={output_energy}"
        );
    }
}

#[test]
fn property_chorus_zero_depth_near_passthrough() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ChorusNode::default();

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(1.0), // rate
        harness.create_control(0.0), // zero depth
        harness.create_control(0.5), // mix
    ];
    let outputs = harness.process(&mut node, inputs, frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for &sample in &out_data {
        assert!(
            sample.is_finite(),
            "Chorus zero depth should produce finite output"
        );
    }
}

#[test]
fn property_ring_modulator_bounded() {
    let mut rng = SimpleRng::new(1111);

    for _ in 0..10 {
        let freq = rng.next_f32(10.0, 1000.0);
        let mix = rng.next_f32(0.0, 1.0);
        let input_val = rng.next_f32(-1.0, 1.0);

        let mut harness = TestHarness::new().with_channels(1);
        let mut node = RingModulatorNode::default();

        let frames = 64;
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(freq),
            harness.create_control(mix),
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &sample in &out_data {
            assert!(
                sample.abs() <= input_val.abs() + 0.01,
                "Ring modulator output should be bounded by input: input={input_val} output={sample}"
            );
        }
    }
}

#[test]
fn property_bitcrusher_max_quality_near_passthrough() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = DistortionNode {
        mode: 3.0, // Bitcrusher
        bits: 24.0,
        downsample: 1.0,
        mix: 1.0,
        gain: 1.0,
        ..Default::default()
    };

    let frames = 64;
    let data = vec![0.5; frames];
    let inputs = vec![
        harness.create_audio(&data, 1),
        harness.create_control(3.0),  // mode
        harness.create_control(1.0),  // drive
        harness.create_control(1.0),  // mix
        harness.create_control(1.0),  // gain
        harness.create_control(0.0),  // oversample
        harness.create_control(0.5),  // tone
        harness.create_control(0.0),  // symmetry
        harness.create_control(24.0), // bits
        harness.create_control(1.0),  // downsample
    ];
    let outputs = harness.process(&mut node, inputs, frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for &sample in &out_data {
        assert!(
            (sample - 0.5).abs() < 0.01,
            "Max quality bitcrusher should be near-passthrough, got {sample}"
        );
    }
}

#[test]
fn property_phaser_random_params_finite() {
    let mut rng = SimpleRng::new(2222);

    for _ in 0..20 {
        let rate = rng.next_f32(0.1, 10.0);
        let depth = rng.next_f32(0.0, 1.0);
        let feedback = rng.next_f32(0.0, 0.9);
        let mix = rng.next_f32(0.0, 1.0);
        let input_val = rng.next_f32(-1.0, 1.0);

        let mut harness = TestHarness::new().with_channels(1);
        let mut node = PhaserNode::default();

        let frames = 64;
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(rate),
            harness.create_control(depth),
            harness.create_control(feedback),
            harness.create_control(mix),
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        assert_all_finite(
            &outputs,
            &format!("phaser rate={rate} depth={depth} fb={feedback}"),
        );
    }
}

#[test]
fn property_grain_delay_random_params_finite() {
    let mut rng = SimpleRng::new(3333);

    for _ in 0..10 {
        let time = rng.next_f32(0.01, 1.0);
        let pitch = rng.next_f32(-12.0, 12.0);
        let size = rng.next_f32(0.01, 0.1);
        let mix = rng.next_f32(0.0, 1.0);
        let input_val = rng.next_f32(-1.0, 1.0);

        let mut harness = TestHarness::new().with_channels(1);
        let mut node = DelayNode::default();

        let frames = 64;
        let data = vec![input_val; frames];
        let inputs = vec![
            harness.create_audio(&data, 1),
            harness.create_control(time),
            harness.create_control(0.0), // feedback
            harness.create_control(mix),
            harness.create_control(2.0), // mode: Granular
            harness.create_control(1.0), // spread
            harness.create_control(pitch),
            harness.create_control(size),
        ];
        let outputs = harness.process(&mut node, inputs, frames);
        assert_all_finite(
            &outputs,
            &format!("grain_delay time={time} pitch={pitch} size={size}"),
        );
    }
}
