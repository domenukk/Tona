use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, Transport},
    core::module::TonaRackModule,
    modules::{limiter::LimiterModule, oscillator::OscillatorModule},
};

#[test]
fn test_oscillator_oversampling() {
    let mut pool = AudioBufferPool::default();
    let sample_rate = 44100.0;

    // Create Node (Oscillator)
    let module = OscillatorModule;
    let mut node = module.spawn_audio_node();

    // Setup Context
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: f64::from(sample_rate),
        channels: 1,
        transport: &Transport::default(),
        delta_time: 1.0 / sample_rate,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        ..Default::default()
    };

    // 1. Run 1x
    // Set Params manually or via set_parameter
    node.set_parameter("freq", DataValue::Control(440.0));
    node.set_parameter("oversample", DataValue::Control(0.0)); // Off

    let inputs = DataBatch::new(Vec::default());
    let frames = 256;
    let mut outputs_1x = node.process_buffer(inputs, frames, &mut pool, &context);
    let buf_1x = outputs_1x[0].as_audio().unwrap().clone_with_pool(&mut pool);
    outputs_1x.clear(&mut pool);

    // Check it produced something
    assert_eq!(buf_1x.frames(), frames);
    assert_eq!(buf_1x.channels(), 1);
    let max_amp_1x = buf_1x.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max_amp_1x > 0.1, "1x Output should be audible");

    // 2. Run 2x
    node.set_parameter("oversample", DataValue::Control(1.0)); // On

    let inputs = DataBatch::new(Vec::default());
    let mut outputs_2x = node.process_buffer(inputs, frames, &mut pool, &context);
    let buf_2x = outputs_2x[0].as_audio().unwrap().clone_with_pool(&mut pool);
    outputs_2x.clear(&mut pool);

    assert_eq!(buf_2x.frames(), frames);
    let max_amp_2x = buf_2x.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max_amp_2x > 0.1, "2x Output should be audible");

    // Compare RMS or similar?
    // Sine wave RMS should be roughly 0.707 * 1.0 = 0.707
    let rms_1x: f32 = (buf_1x.as_raw().iter().map(|v| v * v).sum::<f32>() / frames as f32).sqrt();
    let rms_2x: f32 = (buf_2x.as_raw().iter().map(|v| v * v).sum::<f32>() / frames as f32).sqrt();

    println!("Osc RMS 1x: {rms_1x}, 2x: {rms_2x}");
    assert!(
        (rms_1x - rms_2x).abs() < 0.2,
        "RMS should be somewhat similar (initial differences allowed)"
    );

    // Return buffers
    pool.return_audio_buffer(buf_1x);
    pool.return_audio_buffer(buf_2x);
    // Note: Node owns upsamplers etc, they drop with Node.
}

#[test]
fn test_limiter_oversampling() {
    let mut pool = AudioBufferPool::default();
    let sample_rate = 44100.0;

    // Create Node (Limiter)
    let module = LimiterModule;
    let mut node = module.spawn_audio_node();

    // Setup Context
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: f64::from(sample_rate),
        channels: 1,
        transport: &Transport::default(),
        delta_time: 1.0 / sample_rate,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        ..Default::default()
    };

    // Param Setup
    node.set_parameter("ceiling", DataValue::Control(-6.0)); // -6dB approx 0.5
    node.set_parameter("release", DataValue::Control(10.0)); // fast release

    let frames = 256;

    // Create Input Signal (High Amp Sine to Trigger Limiting)
    let mut input_buf = pool.get_audio_buffer(frames, 1);
    for (i, v) in input_buf.as_raw_mut().iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        *v = (t * 440.0 * 2.0 * std::f32::consts::PI).sin() * 2.0; // +/- 2.0 amplitude (approx +6dB)
    }

    // 1. Run 1x
    node.set_parameter("oversample", DataValue::Control(0.0));

    let batch_1x = DataBatch::new(vec![DataValue::Audio(input_buf.clone_with_pool(&mut pool))]);
    let mut outputs_1x = node.process_buffer(batch_1x, frames, &mut pool, &context);
    let buf_1x = outputs_1x[0].as_audio().unwrap().clone_with_pool(&mut pool);
    outputs_1x.clear(&mut pool);

    // Check limiting
    let max_1x = buf_1x.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    println!("Limiter 1x Max: {max_1x}");
    assert!(max_1x < 1.0, "Should be limited below 1.0 (approx 0.5)");

    // 2. Run 2x
    node.set_parameter("oversample", DataValue::Control(1.0));

    let batch_2x = DataBatch::new(vec![DataValue::Audio(input_buf)]); // Move original buf
    let mut outputs_2x = node.process_buffer(batch_2x, frames, &mut pool, &context);
    let buf_2x = outputs_2x[0].as_audio().unwrap().clone_with_pool(&mut pool);
    outputs_2x.clear(&mut pool);

    let max_2x = buf_2x.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    println!("Limiter 2x Max: {max_2x}");
    assert!(max_2x < 1.0, "Should be limited below 1.0");

    // Compare
    assert!(
        (max_1x - max_2x).abs() < 0.1,
        "Limiting should be consistent"
    );

    pool.return_audio_buffer(buf_1x);
    pool.return_audio_buffer(buf_2x);
}
