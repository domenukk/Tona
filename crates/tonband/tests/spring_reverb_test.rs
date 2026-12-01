#![cfg(feature = "all_modules")]
mod harness;

use harness::TestHarness;
use tonband::modules::spring_reverb::SpringReverbNode;

const SAMPLE_RATE: f32 = 44_100.0;

/// Parameters for building `SpringReverbNode` test inputs.
struct SpringTestParams<'a> {
    audio_data: &'a [f32],
    channels: usize,
    tension: f32,
    damping: f32,
    feedback: f32,
    drive: f32,
    spring_count: f32,
    mix: f32,
}

impl SpringTestParams<'_> {
    /// Build the full input vec for `SpringReverbNode`.
    /// Inputs order: in, tension, damping, feedback, drive, `spring_count`, mix
    fn build_inputs(&self, harness: &TestHarness) -> Vec<tonband::graph::DataValue> {
        let audio = harness.create_audio(self.audio_data, self.channels);
        vec![
            audio,
            harness.create_control(self.tension),
            harness.create_control(self.damping),
            harness.create_control(self.feedback),
            harness.create_control(self.drive),
            harness.create_control(self.spring_count),
            harness.create_control(self.mix),
        ]
    }
}

impl Default for SpringTestParams<'_> {
    fn default() -> Self {
        Self {
            audio_data: &[],
            channels: 1,
            tension: 0.5,
            damping: 0.4,
            feedback: 0.5,
            drive: 0.0,
            spring_count: 3.0,
            mix: 1.0,
        }
    }
}

#[test]
fn test_spring_reverb_impulse_produces_tail() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = SpringReverbNode::default();

    let frames = 11_025; // 0.25s — enough for check_end at 0.2s
    let mut input_data = vec![0.0f32; frames * 2];
    input_data[0] = 1.0;
    input_data[1] = 1.0;

    let inputs = SpringTestParams {
        audio_data: &input_data,
        channels: 2,
        ..Default::default()
    }
    .build_inputs(&harness);
    let outputs = harness.process(&mut node, inputs, frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Check for reverb tail after initial delay.
    let check_start = (0.05 * SAMPLE_RATE) as usize * 2; // stereo
    let check_end = (0.2 * SAMPLE_RATE) as usize * 2;
    let rms: f32 = (out_data[check_start..check_end]
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        / (check_end - check_start) as f32)
        .sqrt();

    assert!(
        rms > 1e-4,
        "Spring reverb should have energy after initial delay: rms={rms}"
    );
}

#[test]
fn test_spring_reverb_silence_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = SpringReverbNode::default();

    let frames = 2048;
    let input_data = vec![0.0f32; frames];

    let inputs = SpringTestParams {
        audio_data: &input_data,
        ..Default::default()
    }
    .build_inputs(&harness);
    let outputs = harness.process(&mut node, inputs, frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-6,
            "Silence in should produce silence at {i}, got {val}"
        );
    }
}

#[test]
fn test_spring_reverb_tension_affects_output() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 8192;
    let mut input_data = vec![0.0f32; frames];
    input_data[0] = 1.0;

    // Low tension
    let mut node_low = SpringReverbNode::default();
    let inputs_low = SpringTestParams {
        audio_data: &input_data,
        tension: 0.0,
        ..Default::default()
    }
    .build_inputs(&harness);
    let out_low = harness.process(&mut node_low, inputs_low, frames);
    let data_low = TestHarness::get_audio_data(&out_low[0]);

    // High tension
    let mut node_high = SpringReverbNode::default();
    let inputs_high = SpringTestParams {
        audio_data: &input_data,
        tension: 1.0,
        ..Default::default()
    }
    .build_inputs(&harness);
    let out_high = harness.process(&mut node_high, inputs_high, frames);
    let data_high = TestHarness::get_audio_data(&out_high[0]);

    let diff: f32 = data_low
        .iter()
        .zip(data_high.iter())
        .map(|(a, b)| (a - b).abs())
        .sum();
    assert!(
        diff > 1e-4,
        "Different tension should produce different output, diff: {diff}"
    );
}

#[test]
fn test_spring_reverb_feedback_produces_longer_tail() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 22_050; // 0.5s
    let mut input_data = vec![0.0f32; frames];
    input_data[0] = 1.0;

    // Low feedback
    let mut node_low_fb = SpringReverbNode::default();
    let inputs_low = SpringTestParams {
        audio_data: &input_data,
        feedback: 0.1,
        ..Default::default()
    }
    .build_inputs(&harness);
    let out_low = harness.process(&mut node_low_fb, inputs_low, frames);
    let data_low = TestHarness::get_audio_data(&out_low[0]);

    // High feedback
    let mut node_high_fb = SpringReverbNode::default();
    let inputs_high = SpringTestParams {
        audio_data: &input_data,
        feedback: 0.9,
        ..Default::default()
    }
    .build_inputs(&harness);
    let out_high = harness.process(&mut node_high_fb, inputs_high, frames);
    let data_high = TestHarness::get_audio_data(&out_high[0]);

    // Check late energy.
    let late_start = frames * 3 / 4;
    let late_rms_low: f32 = (data_low[late_start..].iter().map(|x| x * x).sum::<f32>()
        / (frames - late_start) as f32)
        .sqrt();
    let late_rms_high: f32 = (data_high[late_start..].iter().map(|x| x * x).sum::<f32>()
        / (frames - late_start) as f32)
        .sqrt();

    assert!(
        late_rms_high > late_rms_low || late_rms_low < 1e-6,
        "Higher feedback should produce more late energy. Low: {late_rms_low}, High: {late_rms_high}"
    );
}

#[test]
fn test_spring_reverb_dry_wet_mix() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = SpringReverbNode::default();

    let frames = 256;
    let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();

    let inputs = SpringTestParams {
        audio_data: &input_data,
        mix: 0.0,
        ..Default::default()
    }
    .build_inputs(&harness);
    let outputs = harness.process(&mut node, inputs, frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, (&out, &inp)) in out_data.iter().zip(input_data.iter()).enumerate() {
        assert!(
            (out - inp).abs() < 1e-5,
            "Mix=0 should produce dry signal at {i}: got {out}, expected {inp}"
        );
    }
}

#[test]
fn test_spring_reverb_drive_changes_character() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 4096;
    let mut input_data = vec![0.0f32; frames];
    input_data[0] = 0.3; // Moderate amplitude so tanh saturation is visible

    // Clean (drive=0)
    let mut node_clean = SpringReverbNode::default();
    let inputs_clean = SpringTestParams {
        audio_data: &input_data,
        ..Default::default()
    }
    .build_inputs(&harness);
    let out_clean = harness.process(&mut node_clean, inputs_clean, frames);
    let data_clean = TestHarness::get_audio_data(&out_clean[0]);

    // Driven (drive=1)
    let mut node_driven = SpringReverbNode::default();
    let inputs_driven = SpringTestParams {
        audio_data: &input_data,
        drive: 1.0,
        ..Default::default()
    }
    .build_inputs(&harness);
    let out_driven = harness.process(&mut node_driven, inputs_driven, frames);
    let data_driven = TestHarness::get_audio_data(&out_driven[0]);

    let differs = data_clean
        .iter()
        .zip(data_driven.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Drive should change the reverb character");
}

#[test]
fn test_spring_reverb_output_is_finite() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = SpringReverbNode::default();

    for block in 0..5 {
        let frames = 1024;
        let mut input_data = vec![0.0f32; frames * 2];
        if block == 0 {
            input_data[0] = 1.0;
            input_data[1] = 1.0;
        }
        let inputs = SpringTestParams {
            audio_data: &input_data,
            channels: 2,
            feedback: 0.9,
            drive: 0.8,
            mix: 0.5,
            ..Default::default()
        }
        .build_inputs(&harness);
        let outputs = harness.process(&mut node, inputs, frames);
        let data = TestHarness::get_audio_data(&outputs[0]);
        for (i, &s) in data.iter().enumerate() {
            assert!(s.is_finite(), "Block {block} sample {i} is not finite: {s}");
        }
    }
}

#[test]
fn test_spring_reverb_multiple_springs() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 4096;
    let mut input_data = vec![0.0f32; frames];
    input_data[0] = 1.0;

    // 1 spring
    let mut node_1 = SpringReverbNode::default();
    let inputs_1 = SpringTestParams {
        audio_data: &input_data,
        spring_count: 1.0,
        ..Default::default()
    }
    .build_inputs(&harness);
    let out_1 = harness.process(&mut node_1, inputs_1, frames);
    let data_1 = TestHarness::get_audio_data(&out_1[0]);

    // 6 springs
    let mut node_6 = SpringReverbNode::default();
    let inputs_6 = SpringTestParams {
        audio_data: &input_data,
        spring_count: 6.0,
        ..Default::default()
    }
    .build_inputs(&harness);
    let out_6 = harness.process(&mut node_6, inputs_6, frames);
    let data_6 = TestHarness::get_audio_data(&out_6[0]);

    let differs = data_1
        .iter()
        .zip(data_6.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(
        differs,
        "Different spring count should produce different output"
    );
}
