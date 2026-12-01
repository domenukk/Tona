use tonband::{
    buffer_pool::AudioBufferPool,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::wavetable::WavetableNode,
};

#[test]
fn test_wavetable_node() {
    let mut node = WavetableNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 1, 1000);

    let mut inputs = DataBatch::default();
    // Port 0: freq (Control)
    inputs.push(DataValue::Control(440.0));
    // Port 1: morph (Control)
    inputs.push(DataValue::Control(0.0));

    let output = node.process_buffer(inputs, 64, &mut pool, &context);

    // Verify output
    let out_val = output.0.as_vec().first().unwrap();
    if let DataValue::Audio(buf) = out_val {
        assert_eq!(buf.frames(), 64);
        assert_eq!(buf.channels(), 1);

        let raw = buf.as_raw();
        let mut non_zero = false;
        for &sample in raw {
            if sample != 0.0 {
                non_zero = true;
                break;
            }
        }
        assert!(non_zero, "Output should not be all zeros");
    } else {
        panic!("Expected Audio output, got {out_val:?}");
    }
}
