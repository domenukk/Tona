use tonband::{
    data_model::SequencerData,
    graph::{DataValue, GraphNode},
    modules::sequencer::SequencerNode,
};

use crate::harness::TestHarness;

#[test]
fn test_sequencer_automation() {
    let mut harness = TestHarness::new();
    let mut seq = SequencerNode::default();
    harness.set_playing(true);

    let mut data = SequencerData::default();
    let mut pattern = tonband::data_model::Pattern::default();

    // Add an automation lane
    let mut lane = tonband::data_model::AutomationLane::default();
    lane.points.push(tonband::data_model::AutomationPoint {
        position_beats: 0.0,
        value: 0.5,
        curve: tonband::data_model::CurveType::Linear,
    });
    lane.points.push(tonband::data_model::AutomationPoint {
        position_beats: 1.0,
        value: 1.0,
        curve: tonband::data_model::CurveType::Linear,
    });
    pattern.automation_lanes.push(("test_param".into(), lane));

    // Put it in track 0, pattern 0
    data.tracks[0].patterns[0] = pattern;

    // Send update message to properly initialize automation_targets and ports
    seq.handle_message(tonband::graph::GraphMessage::UpdateSequencer(Box::new(
        data,
    )));

    let inputs = vec![];
    // Process a small block
    let outputs = harness.process(&mut seq, inputs, 100);

    // Outputs should contain dynamic ports!
    // Total ports = track_count * 4 + 18 + automation_targets.len()
    let base_ports = seq.track_count * 4 + 18;
    let automation_idx = base_ports;

    assert!(
        outputs.len() > automation_idx,
        "Outputs len {} should be > {}",
        outputs.len(),
        automation_idx
    );
    if let DataValue::Audio(buf) = &outputs[automation_idx] {
        assert!(!buf.is_silent(), "Automation output should not be silent");
        // At beat 0, value should be around 0.5
        let first_val = buf.get(0, 0).unwrap_or(0.0);
        assert!(
            (first_val - 0.5).abs() < 0.1,
            "Expected ~0.5, got {first_val}"
        );
    } else {
        panic!(
            "Output {} should be Audio (Automation), got {:?}",
            automation_idx, outputs[automation_idx]
        );
    }
}
