use tonband::{
    dsp::mtdm::{MtdmStatus, synthesize_frame},
    graph::{DataValue, GraphNode},
    modules::hardware_ping::HardwarePingNode,
};

use crate::harness::TestHarness;

#[test]
fn test_hardware_ping_latency_measurement() {
    const TARGET_DELAY: usize = 138;
    const FRAMES: usize = 64;

    let mut harness = TestHarness::new().with_sample_rate(48_000.0);
    let mut ping_node = HardwarePingNode::default();
    ping_node.activate(48_000.0, FRAMES);

    // Block 1: verify node metadata, pass-through size, and MTDM stimulus on `hardware_out`.
    let mut ring = vec![0.0_f32; TARGET_DELAY];
    let mut cursor = 0usize;

    let mut first_block_checked = false;
    for _ in 0..500 {
        let mut hw_in_data = vec![0.0_f32; FRAMES];
        for sample in &mut hw_in_data {
            *sample = ring[cursor];
            cursor = (cursor + 1) % TARGET_DELAY;
        }
        let inputs = vec![DataValue::None, harness.create_audio(&hw_in_data, 1)];
        let outputs = harness.process(&mut ping_node, inputs, FRAMES);
        if !first_block_checked {
            assert_eq!(ping_node.definition().name, "HardwarePing");
            let main_out = TestHarness::get_audio_data(&outputs[0]);
            assert_eq!(main_out.len(), FRAMES * 2);
            let hw_out = TestHarness::get_audio_data(&outputs[1]);
            for f in 0..FRAMES {
                let expected = synthesize_frame(f as u64);
                assert!(
                    (hw_out[f * 2] - expected).abs() < 1e-6,
                    "MTDM stimulus mismatch at frame {f}"
                );
            }
            first_block_checked = true;
        }
        let hw_out = TestHarness::get_audio_data(&outputs[1]);
        let mut write_cursor = (cursor + TARGET_DELAY - (FRAMES % TARGET_DELAY)) % TARGET_DELAY;
        for f in 0..FRAMES {
            ring[write_cursor] = hw_out[f * 2];
            write_cursor = (write_cursor + 1) % TARGET_DELAY;
        }
        if ping_node.is_locked() {
            break;
        }
    }

    assert!(
        ping_node.is_locked(),
        "HardwarePingNode must lock onto loopback"
    );
    assert_eq!(ping_node.measurement_status, MtdmStatus::Resolved);
    assert_eq!(ping_node.latency_samples_impl(), TARGET_DELAY as u32);
}
