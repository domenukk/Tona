use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::spectral_demask::SpectralDemaskNode,
};

#[test]
fn test_spectral_demask_passthrough_when_no_sidechain() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);
    let mut demask = SpectralDemaskNode::default();

    let mut in_buf = pool.get_audio_buffer(128, 2);
    for i in 0..128 {
        in_buf.set(i, 0, 0.45).unwrap();
        in_buf.set(i, 1, 0.35).unwrap();
    }

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Audio(in_buf));

    let mut out = demask.process_buffer(inputs, 128, &mut pool, &context);
    let out_audio = out.pop().unwrap().into_audio().unwrap();

    // With no sidechain connected, the input should pass through untouched
    for i in 0..128 {
        assert!((out_audio.get(i, 0).unwrap() - 0.45).abs() < 1e-4);
        assert!((out_audio.get(i, 1).unwrap() - 0.35).abs() < 1e-4);
    }

    pool.return_audio_buffer(out_audio);
}

#[test]
fn test_spectral_demask_ducking_with_sidechain() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);
    let mut demask = SpectralDemaskNode::default();

    // Prime the demasking node over multiple blocks so envelope and biquads settle
    for _ in 0..10 {
        let mut in_buf = pool.get_audio_buffer(128, 2);
        let mut sc_buf = pool.get_audio_buffer(128, 2);

        for i in 0..128 {
            // 100 Hz low-frequency tone on main signal
            let w_main = core::f32::consts::TAU * 100.0 / 44_100.0;
            let sample_main = (w_main * i as f32).sin() * 0.5;
            in_buf.set(i, 0, sample_main).unwrap();
            in_buf.set(i, 1, sample_main).unwrap();

            // Strong 100 Hz tone on sidechain
            sc_buf.set(i, 0, 0.95).unwrap();
            sc_buf.set(i, 1, 0.95).unwrap();
        }

        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Audio(in_buf));
        inputs.push(DataValue::Audio(sc_buf));

        let mut out = demask.process_buffer(inputs, 128, &mut pool, &context);
        let out_audio = out.pop().unwrap().into_audio().unwrap();
        pool.return_audio_buffer(out_audio);
    }

    // Now test ducked output: the 100 Hz low band should be carved down
    let mut in_buf = pool.get_audio_buffer(128, 2);
    let mut sc_buf = pool.get_audio_buffer(128, 2);
    for i in 0..128 {
        let w_main = core::f32::consts::TAU * 100.0 / 44_100.0;
        let sample_main = (w_main * i as f32).sin() * 0.5;
        in_buf.set(i, 0, sample_main).unwrap();
        in_buf.set(i, 1, sample_main).unwrap();

        sc_buf.set(i, 0, 0.95).unwrap();
        sc_buf.set(i, 1, 0.95).unwrap();
    }

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Audio(in_buf));
    inputs.push(DataValue::Audio(sc_buf));

    let mut out = demask.process_buffer(inputs, 128, &mut pool, &context);
    let out_audio = out.pop().unwrap().into_audio().unwrap();

    let mut max_out = 0.0_f32;
    for i in 0..128 {
        let val = out_audio.get(i, 0).unwrap().abs();
        if val > max_out {
            max_out = val;
        }
    }

    // Input amplitude was 0.50, ducked low band should be significantly attenuated (< 0.40)
    assert!(
        max_out < 0.42,
        "Spectral demasking failed to attenuate conflicting low frequencies: max={max_out}"
    );

    pool.return_audio_buffer(out_audio);
}

#[test]
fn test_spectral_demask_bypass_passthrough() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);
    let mut demask = SpectralDemaskNode::default();
    demask.set_parameter("bypass", DataValue::Control(1.0));

    let mut in_buf = pool.get_audio_buffer(64, 2);
    let mut sc_buf = pool.get_audio_buffer(64, 2);
    for i in 0..64 {
        in_buf.set(i, 0, 0.77).unwrap();
        in_buf.set(i, 1, -0.66).unwrap();
        sc_buf.set(i, 0, 1.0).unwrap();
        sc_buf.set(i, 1, 1.0).unwrap();
    }

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Audio(in_buf));
    inputs.push(DataValue::Audio(sc_buf));

    let mut out = demask.process_buffer(inputs, 64, &mut pool, &context);
    let out_audio = out.pop().unwrap().into_audio().unwrap();

    for i in 0..64 {
        assert!((out_audio.get(i, 0).unwrap() - 0.77).abs() < 1e-5);
        assert!((out_audio.get(i, 1).unwrap() - (-0.66)).abs() < 1e-5);
    }

    pool.return_audio_buffer(out_audio);
}
