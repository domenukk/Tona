use tonband::{
    dsp::mtdm::{MtdmStatus, synthesize_frame},
    graph::{GraphMessage, GraphNode},
    modules::external_hardware_fx::ExternalHardwareFxNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_external_hardware_fx_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ExternalHardwareFxNode::default();

    let in_audio = harness.create_audio(&[0.5; FRAMES * 2], 2);
    let return_audio = harness.create_audio(&[0.8; FRAMES * 2], 2);

    let outputs = harness.process(&mut node, vec![in_audio, return_audio], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Default is just returning return_audio
    let diff: f32 = out_data.iter().map(|&x| (x - 0.8).abs()).sum::<f32>() / out_data.len() as f32;
    assert!(diff < 0.01, "Expected return_audio output");
}

#[test]
fn test_external_hardware_fx_no_return() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ExternalHardwareFxNode::default();

    let in_audio = harness.create_audio(&[0.5; FRAMES * 2], 2);
    // Provide no return_audio (second input)
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Should fallback to in_audio
    let diff: f32 = out_data.iter().map(|&x| (x - 0.5).abs()).sum::<f32>() / out_data.len() as f32;
    assert!(
        diff < 0.01,
        "Expected in_audio output when return_audio is missing"
    );
}

#[test]
fn test_external_hardware_fx_ping() {
    const TARGET_DELAY: usize = FRAMES + 64;

    let mut harness = TestHarness::new()
        .with_sample_rate(48_000.0)
        .with_channels(2);
    let mut node = ExternalHardwareFxNode::default();
    node.activate(48_000.0, FRAMES);

    node.handle_message_impl(GraphMessage::TriggerLatencyPing);
    assert!(node.ping_active);

    let mut ring = vec![0.0_f32; TARGET_DELAY];
    let mut cursor = 0usize;
    let mut verified_first_block = false;

    for _ in 0..300 {
        let mut return_data = vec![0.0_f32; FRAMES * 2];
        for f in 0..FRAMES {
            let sample = ring[cursor];
            return_data[f * 2] = sample;
            return_data[f * 2 + 1] = sample;
            cursor = (cursor + 1) % TARGET_DELAY;
        }
        let in_audio = harness.create_audio(&[0.0; FRAMES * 2], 2);
        let return_audio = harness.create_audio(&return_data, 2);

        let outputs = harness.process(&mut node, vec![in_audio, return_audio], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        if !verified_first_block {
            for f in 0..FRAMES {
                let expected = synthesize_frame(f as u64);
                assert!(
                    (out_data[f * 2] - expected).abs() < 1e-6,
                    "Left channel MTDM stimulus mismatch at frame {f}"
                );
                assert!(
                    (out_data[f * 2 + 1] - expected).abs() < 1e-6,
                    "Right channel MTDM stimulus mismatch at frame {f}"
                );
            }
            assert!(node.ping_active);
            verified_first_block = true;
        }

        let mut write_cursor = (cursor + TARGET_DELAY - (FRAMES % TARGET_DELAY)) % TARGET_DELAY;
        for f in 0..FRAMES {
            ring[write_cursor] = out_data[f * 2];
            write_cursor = (write_cursor + 1) % TARGET_DELAY;
        }

        if !node.ping_active {
            break;
        }
    }

    assert!(!node.ping_active);
    assert_eq!(node.measurement_status, MtdmStatus::Resolved);
    assert_eq!(node.measured_latency_samples, Some(TARGET_DELAY));
    assert_eq!(node.latency_samples(), TARGET_DELAY as u32);
}
