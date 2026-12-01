use tonband::{
    graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext},
    modules::groove::GrooveNode,
};

#[test]
fn test_groove_instantiation() {
    let node = GrooveNode::default();
    assert_eq!(node.definition().name, "Groove");
}

#[test]
fn test_groove_process() {
    let mut node = GrooveNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let frames = 256;
    let inputs = DataBatch::new(Vec::default());

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    assert_ne!(outputs.len(), 0);
}

#[test]
fn test_groove_parameters() {
    let mut node = GrooveNode::default();

    node.set_parameter("swing", tonband::graph::DataValue::Control(0.5));
    if let Some(tonband::graph::DataValue::Control(v)) = node.get_parameter("swing") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get swing parameter");
    }
}
