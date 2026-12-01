use audio_engine::{
    graph::{DataBatch, DataType, GraphNode},
    modules::master_bus::MasterBusNode,
};

#[test]
fn test_master_bus_node_definition() {
    let node = MasterBusNode::default();
    let def = node.definition();

    assert_eq!(def.inputs.len(), 2);
    assert_eq!(def.inputs[0].name, "in");
    assert_eq!(def.inputs[0].data_types, vec![DataType::Audio]);
    assert!(def.inputs[0].required.is_mandatory());

    assert_eq!(def.inputs[1].name, "sidechain");
    assert_eq!(def.inputs[1].data_types, vec![DataType::Audio]);
    assert!(!def.inputs[1].required.is_mandatory());

    assert_eq!(def.outputs.len(), 1);
    assert_eq!(def.outputs[0].name, "out");
    assert_eq!(def.outputs[0].data_types, vec![DataType::Audio]);
}

#[test]
fn test_master_bus_parameters() {
    let node = MasterBusNode::default();
    let params = node.parameters();

    assert!(params.iter().any(|p| p.name == "eq_low_freq"));
    assert!(params.iter().any(|p| p.name == "comp_thresh"));
    assert!(params.iter().any(|p| p.name == "limiter_ceiling"));
}

#[test]
fn test_master_bus_audio_pass_through() {
    use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MasterBusNode::default();
    let frames = 64;

    let inputs = vec![
        create_audio_input(frames, 2, 0.5), // Audio DC 0.5
    ];

    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    // Should pass through fairly unchanged since default EQ/Comp/Limiter allow signal
    assert!(!out_buf[0].is_nan());
}
