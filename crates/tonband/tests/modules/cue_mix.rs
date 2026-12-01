use tonband::{graph::DataValue, modules::cue_mix::CueMixNode};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_cue_mix_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = CueMixNode::default();

    // Default cue_mix is 1.0 (Master only)
    let master_in = harness.create_audio(&[0.5; FRAMES * 2], 2);
    let cue_in = harness.create_audio(&[0.2; FRAMES * 2], 2);

    let outputs = harness.process(&mut node, vec![master_in, cue_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // mix=1.0 by default, smoother starts at 1.0 so output should match master immediately
    let diff: f32 = out_data.iter().map(|&x| (x - 0.5).abs()).sum::<f32>() / out_data.len() as f32;
    assert!(diff < 0.01, "Expected output to match master_in");
}

#[test]
fn test_cue_mix_cue_only() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = CueMixNode::default();
    node.set_parameter("cue_mix", DataValue::Control(0.0));

    // Process enough blocks (~5 * tau for 10 ms smoother) to let smoother settle to 0.0
    for _ in 0..25 {
        let master_in = harness.create_audio(&[0.5; FRAMES * 2], 2);
        let cue_in = harness.create_audio(&[0.2; FRAMES * 2], 2);
        let settling_output = harness.process(&mut node, vec![master_in, cue_in], FRAMES);
        assert!(
            !settling_output.is_empty(),
            "Process must return output during smoother settling"
        );
    }

    let master_in = harness.create_audio(&[0.5; FRAMES * 2], 2);
    let cue_in = harness.create_audio(&[0.2; FRAMES * 2], 2);
    let outputs = harness.process(&mut node, vec![master_in, cue_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let diff: f32 = out_data.iter().map(|&x| (x - 0.2).abs()).sum::<f32>() / out_data.len() as f32;
    assert!(
        diff < 0.01,
        "Expected output to match cue_in after settling"
    );
}

#[test]
fn test_cue_mix_no_cue_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = CueMixNode::default();
    node.set_parameter("cue_mix", DataValue::Control(0.5));

    for _ in 0..25 {
        let master_in = harness.create_audio(&[1.0; FRAMES * 2], 2);
        // Only one input (master)
        let settling_output = harness.process(&mut node, vec![master_in], FRAMES);
        assert!(
            !settling_output.is_empty(),
            "Process must return output during smoother settling"
        );
    }

    let master_in = harness.create_audio(&[1.0; FRAMES * 2], 2);
    let outputs = harness.process(&mut node, vec![master_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let diff: f32 = out_data.iter().map(|&x| (x - 0.5).abs()).sum::<f32>() / out_data.len() as f32;
    assert!(
        diff < 0.01,
        "Expected output to be scaled master_in since cue_in is not provided"
    );
}
