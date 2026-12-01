use tonband::{
    graph::{DataValue, GraphNode},
    modules::filter_selection::{FilterSelectionNode, SelectedFilterType},
};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_filter_selection_ladder() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = FilterSelectionNode::default();
    assert_eq!(node.definition().name, "FilterSelection");
    assert_eq!(SelectedFilterType::from(0.0), SelectedFilterType::Ladder);
    node.activate_impl(44_100.0, FRAMES);

    node.set_parameter("filter_type", DataValue::Control(0.0)); // Ladder
    node.set_parameter("cutoff", DataValue::Control(500.0));

    let in_audio = harness.create_audio(&[0.5; FRAMES * 2], 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert!(!TestHarness::is_silent(&outputs[0]));
    // Output should be filtered
    assert!(out_data[0] != 0.5);
}

#[test]
fn test_filter_selection_eq() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = FilterSelectionNode::default();
    node.activate_impl(44_100.0, FRAMES);

    node.set_parameter("filter_type", DataValue::Control(1.0)); // Eq
    node.set_parameter("cutoff", DataValue::Control(500.0));
    node.set_parameter("gain", DataValue::Control(-12.0));

    let in_audio = harness.create_audio(&[0.5; FRAMES * 2], 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert!(!TestHarness::is_silent(&outputs[0]));
    // Output should be filtered
    assert!(out_data[0] != 0.5);
}

#[test]
fn test_filter_selection_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = FilterSelectionNode::default();
    node.activate_impl(44_100.0, FRAMES);

    let outputs = harness.process(&mut node, vec![], FRAMES);
    assert!(TestHarness::is_silent(&outputs[0]));
}
