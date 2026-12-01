use tonband::{buffer_pool::AudioBufferPool, graph::*};

#[test]
fn test_node_id_uniqueness() {
    let id1 = NodeId::new();
    let id2 = NodeId::new();
    assert_ne!(id1, id2);
}

#[test]
fn test_datatype_display() {
    assert_eq!(DataType::Audio.to_string(), "Audio");
    assert_eq!(DataType::Midi.to_string(), "Midi");
    assert_eq!(DataType::Control.to_string(), "Control");
    assert_eq!(DataType::Any.to_string(), "Any");
    assert_eq!(DataType::Asset.to_string(), "Asset");
    assert_eq!(DataType::MemoryBuffer.to_string(), "MemoryBuffer");
    assert_eq!(DataType::Automation.to_string(), "Automation");
}

#[test]
fn test_datatype_compatibility_extended() {
    // Test some cases not covered in mod.rs type_tests
    assert!(DataType::Any.is_compatible_with(&DataType::Audio));
    assert!(DataType::Audio.is_compatible_with(&DataType::Any));
    assert!(!DataType::Control.is_compatible_with(&DataType::Automation));
    assert!(!DataType::Asset.is_compatible_with(&DataType::Audio));
}
#[test]
fn test_datavalue_methods() {
    let mut pool = AudioBufferPool::new();

    let val_none = DataValue::None;
    assert_eq!(val_none.variant_name(), "None");
    assert!(val_none.is_silent());
    assert_eq!(val_none.as_control(), None);

    let val_control = DataValue::Control(1.0);
    assert_eq!(val_control.variant_name(), "Control");
    assert!(!val_control.is_silent());
    assert_eq!(val_control.as_control(), Some(1.0));

    let val_control_zero = DataValue::Control(0.0);
    assert!(val_control_zero.is_silent());

    // Test Audio: freshly pooled zeroed buffer starts marked silent until written
    let mut buf = pool.get_audio_buffer(64, 2);
    assert!(buf.is_silent());
    buf.as_raw_mut()[0] = 0.25;
    let val_audio = DataValue::Audio(buf);
    assert_eq!(val_audio.variant_name(), "Audio");
    assert!(val_audio.is_audio());
    assert!(!val_audio.is_silent()); // Mutating clears silent flag

    // Test recycle
    val_audio.recycle(&mut pool);
    val_none.recycle(&mut pool);
    val_control.recycle(&mut pool);
    val_control_zero.recycle(&mut pool);
}

#[test]
fn test_audio_buffer_silence() {
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer(64, 2);
    assert!(buf.is_silent()); // Fresh zeroed buffer from pool starts silent
    buf.as_raw_mut()[0] = 0.0;
    assert!(!buf.is_silent()); // Mutable access clears silent flag
    buf.make_silent();
    assert!(buf.is_silent()); // Now it is true again

    pool.return_audio_buffer(buf);
}

#[test]
fn test_audio_buffer_resize() {
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer(64, 1);
    buf.fill(1.0);
    assert_eq!(buf.frames(), 64);
    assert_eq!(buf.channels(), 1);

    // Upmix to stereo
    buf.resize(64, 2, 0.0);
    assert_eq!(buf.frames(), 64);
    assert_eq!(buf.channels(), 2);
    // Check that samples are duplicated
    let raw = buf.as_raw();
    assert_eq!(raw[0], 1.0);
    assert_eq!(raw[1], 1.0);

    // Downmix to mono
    buf.resize(64, 1, 0.0);
    assert_eq!(buf.frames(), 64);
    assert_eq!(buf.channels(), 1);
    // Check that samples are averaged (1.0 + 1.0) * 0.5 = 1.0
    let raw = buf.as_raw();
    assert_eq!(raw[0], 1.0);

    pool.return_audio_buffer(buf);
}

#[test]
fn test_audio_buffer_gain() {
    let mut pool = AudioBufferPool::new();
    let mut buf = pool.get_audio_buffer(64, 1);
    buf.fill(1.0);

    buf.apply_gain(0.5);
    assert_eq!(buf.peak(), 0.5);

    buf.bake_gain();
    assert_eq!(buf.as_raw()[0], 0.5);

    pool.return_audio_buffer(buf);
}

#[test]
fn test_audio_buffer_mix() {
    let mut pool = AudioBufferPool::new();
    let mut buf1 = pool.get_audio_buffer(64, 1);
    buf1.fill(1.0);

    let mut buf2 = pool.get_audio_buffer(64, 1);
    buf2.fill(2.0);

    buf1.mix_from(&buf2, 0.5).unwrap();

    // buf1 = 1.0 + 2.0 * 0.5 = 2.0
    assert_eq!(buf1.as_raw()[0], 2.0);

    pool.return_audio_buffer(buf1);
    pool.return_audio_buffer(buf2);
}

#[test]
fn test_audio_buffer_mix_mono_to_stereo() {
    let mut pool = AudioBufferPool::new();
    let mut stereo_buf = pool.get_audio_buffer(64, 2);
    stereo_buf.fill(0.0);

    let mut mono_buf = pool.get_audio_buffer(64, 1);
    mono_buf.fill(1.0);
    mono_buf.set_pan(0.0); // Center

    stereo_buf.mix_from(&mono_buf, 1.0).unwrap();

    let raw = stereo_buf.as_raw();
    assert!((raw[0] - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
    assert!((raw[1] - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);

    pool.return_audio_buffer(stereo_buf);
    pool.return_audio_buffer(mono_buf);
}

#[test]
fn test_data_batch_methods() {
    let mut pool = AudioBufferPool::new();
    let mut batch = pool.get_data_batch(4);

    assert_eq!(batch.len(), 0);
    assert_eq!(batch.len(), 0);

    batch.push(DataValue::Control(1.0));
    batch.push(DataValue::Control(2.0));

    assert_ne!(batch.len(), 0);
    assert_eq!(batch.len(), 2);

    assert_eq!(batch.get(0).and_then(DataValue::as_control), Some(1.0));
    assert_eq!(batch.get(1).and_then(DataValue::as_control), Some(2.0));

    // Test set
    batch.set(1, DataValue::Control(3.0), &mut pool);
    assert_eq!(batch.get(1).and_then(DataValue::as_control), Some(3.0));

    // Test clear
    batch.clear(&mut pool);
    assert_eq!(batch.len(), 0);

    batch.return_to_pool(&mut pool);
}

#[test]
fn test_process_context_parameters() {
    let param_id = tonband::data_model::ParameterId::Custom("test".into());
    let param_buffer = [0.5, 0.6, 0.7];
    let param_pair = (0, &param_buffer[..]);

    let registry = vec![param_id.clone()];
    let context = ProcessContext {
        active_take: None,
        parameters: core::slice::from_ref(&param_pair),
        parameter_registry: &registry,
        ..ProcessContext::default()
    };

    assert_eq!(context.get_parameter(&param_id, 0), Some(0.5));
    assert_eq!(context.get_parameter(&param_id, 1), Some(0.6));
    assert_eq!(context.get_parameter(&param_id, 2), Some(0.7));
    assert_eq!(context.get_parameter(&param_id, 3), None);

    assert_eq!(context.evaluate_param(&param_id, 0, 0.0), 0.5);
    assert_eq!(context.evaluate_param(&param_id, 3, 0.0), 0.0);

    let unknown_param = tonband::data_model::ParameterId::Custom("unknown".into());
    assert_eq!(context.get_parameter(&unknown_param, 0), None);
    assert_eq!(context.evaluate_param(&unknown_param, 0, 1.0), 1.0);
}
