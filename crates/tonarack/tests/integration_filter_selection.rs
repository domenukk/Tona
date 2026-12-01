use tonarack::{
    audio::graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
        ProcessContext,
    },
    modules::filter_selection::{FilterSelectionNode, SelectedFilterType},
};

/// A simple noise source for testing filters.
#[derive(Debug, Default)]
struct TestNoiseNode {
    seed: f32,
}

impl GraphNode for TestNoiseNode {
    // We use the macro directly from the engine if possible,
    // or just implement the two required methods manually.
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "IntegrationFilterSelection".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                tonarack::audio::graph::PortType::Mandatory,
                "Noise Out",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        mut _inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext,
    ) -> DataBatch {
        let mut out = pool.get_audio_buffer(frames, context.channels);
        let raw = out.as_raw_mut();
        for x in raw.iter_mut() {
            // Very basic pseudo-random noise
            self.seed = (self.seed + 0.1).fract();
            *x = (self.seed * 1234.567).sin() * 0.5;
        }
        DataBatch::new(vec![DataValue::Audio(out)])
    }
}

#[test]
fn test_filter_selection_passthrough() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let frames = 64;

    let mut filter = FilterSelectionNode::default();
    // Set to Ladder and high cutoff
    filter.set_parameter(
        "type",
        DataValue::Control(SelectedFilterType::Ladder as i32 as f32),
    );
    filter.set_parameter("cutoff", DataValue::Control(20000.0));
    filter.set_parameter("res", DataValue::Control(0.0));

    // Generate some noise
    let mut noise = TestNoiseNode::default();
    let mut noise_batch =
        noise.process_buffer(DataBatch::new(Vec::default()), frames, &mut pool, &context);
    let noise_val = noise_batch.remove(0);
    let noise_clone = noise_val.clone_with_pool(&mut pool);

    // Process through filter
    let input_batch = DataBatch::new(vec![noise_val]);
    let outputs = filter.process_buffer(input_batch, frames, &mut pool, &context);
    let output_val = outputs.get(0).unwrap();

    let out_buf = output_val.as_audio().unwrap();
    let in_buf = noise_clone.as_audio().unwrap();

    // With high cutoff and 0 res, LP filter should pass most energy.
    assert!(!out_buf.is_silent());

    let mut in_rms = 0.0;
    let mut out_rms = 0.0;
    for (&i, &o) in in_buf.as_raw().iter().zip(out_buf.as_raw().iter()) {
        in_rms += i * i;
        out_rms += o * o;
    }
    in_rms = (in_rms / in_buf.as_raw().len() as f32).sqrt();
    out_rms = (out_rms / out_buf.as_raw().len() as f32).sqrt();

    println!("Passthrough - In RMS: {in_rms}, Out RMS: {out_rms}");
    assert!(out_rms > 0.1);

    noise_clone.recycle(&mut pool);
}

#[test]
fn test_filter_selection_switching() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let frames = 64;

    let mut filter = FilterSelectionNode::default();

    // 1. Process noise through Ladder (Low Pass)
    filter.set_parameter(
        "type",
        DataValue::Control(SelectedFilterType::Ladder as i32 as f32),
    );
    filter.set_parameter("cutoff", DataValue::Control(100.0)); // Low cutoff

    let mut buf = pool.get_audio_buffer(frames, 2);
    buf.fill(1.0); // DC input

    let input_batch = DataBatch::new(vec![DataValue::Audio(buf)]);
    let out_ladder = filter.process_buffer(input_batch, frames, &mut pool, &context);
    let mut out_ladder_vec = out_ladder.into_inner();
    let val_ladder = out_ladder_vec.pop().unwrap();

    // 2. Process same input through EQ (Low Shelf Cut)
    filter.set_parameter(
        "type",
        DataValue::Control(SelectedFilterType::Eq as i32 as f32),
    );
    filter.set_parameter("cutoff", DataValue::Control(100.0));
    filter.set_parameter("gain", DataValue::Control(-24.0)); // EQ mode: Heavy gain cut at low shelf

    let mut buf = pool.get_audio_buffer(frames, 2);
    buf.fill(1.0);

    let input_batch = DataBatch::new(vec![DataValue::Audio(buf)]);
    let out_eq = filter.process_buffer(input_batch, frames, &mut pool, &context);
    let mut out_eq_vec = out_eq.into_inner();
    let val_eq = out_eq_vec.pop().unwrap();

    // Verify they are different
    let b_ladder = val_ladder.as_audio().unwrap().as_raw();
    let b_eq = val_eq.as_audio().unwrap().as_raw();

    let mut diff = 0.0;
    for (&l, &e) in b_ladder.iter().zip(b_eq.iter()) {
        diff += (l - e).abs();
    }

    println!("Switching Diff: {diff}");
    assert!(diff > 0.1, "Ladder and EQ outputs should be different");

    val_ladder.recycle(&mut pool);
    val_eq.recycle(&mut pool);
}

#[test]
fn test_filter_selection_parameter_forwarding() {
    let mut filter = FilterSelectionNode::default();

    // Set parameter on wrapper
    filter.set_parameter("cutoff", DataValue::Control(1234.0));

    // Check internal Ladder
    assert_eq!(
        filter
            .ladder
            .get_parameter("cutoff")
            .unwrap()
            .as_control()
            .unwrap(),
        1234.0
    );
    // Check internal EQ (which maps to low_freq)
    assert_eq!(
        filter
            .eq
            .get_parameter("low_freq")
            .unwrap()
            .as_control()
            .unwrap(),
        1234.0
    );

    filter.set_parameter("res", DataValue::Control(0.5));
    assert_eq!(
        filter
            .ladder
            .get_parameter("res")
            .unwrap()
            .as_control()
            .unwrap(),
        0.5
    );
    assert_eq!(
        filter
            .eq
            .get_parameter("peak1_q")
            .unwrap()
            .as_control()
            .unwrap(),
        0.5
    );
}

#[test]
fn test_filter_selection_port_forwarding() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();
    let frames = 64;

    let mut filter = FilterSelectionNode::default();
    filter.set_parameter(
        "type",
        DataValue::Control(SelectedFilterType::Ladder as i32 as f32),
    );

    // Ports: [in, type, cutoff, res, drive, gain]
    // We'll modulate cutoff via port 2.

    let audio_in = pool.get_audio_buffer(frames, 2);
    let type_in = DataValue::Control(SelectedFilterType::Ladder as i32 as f32);
    let cutoff_in = DataValue::Control(500.0);

    let inputs = DataBatch::new(vec![DataValue::Audio(audio_in), type_in, cutoff_in]);

    filter.process_buffer(inputs, frames, &mut pool, &context);

    // Verify that internal ladder cutoff was updated from the port
    assert_eq!(
        filter
            .ladder
            .get_parameter("cutoff")
            .unwrap()
            .as_control()
            .unwrap(),
        500.0
    );
}
