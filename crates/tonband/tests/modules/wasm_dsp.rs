#![cfg(feature = "wasmtime")]

use tonband::{graph::GraphNode, modules::wasm_dsp::WasmDspNode};

use crate::harness::TestHarness;

#[test]
fn test_wasm_dsp_gain() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut wasm_node = WasmDspNode::default();

    // Load the test WASM module
    let engine = wasmtime::Engine::default();
    let module = match wasmtime::Module::from_file(&engine, "tests/assets/test_dsp.wasm") {
        Ok(m) => m,
        Err(e1) => {
            eprintln!("Note: Failed to load from tests/assets/test_dsp.wasm: {e1}");
            match wasmtime::Module::from_file(&engine, "crates/tonband/tests/assets/test_dsp.wasm")
            {
                Ok(m) => m,
                Err(e2) => {
                    panic!(
                        "Failed to load test_dsp.wasm from both paths.\nErr 1: {e1}\nErr 2: {e2}"
                    );
                }
            }
        }
    };

    wasm_node.set_wasm_module(engine, module);

    // Set parameter 0 (gain) to 0.5
    wasm_node.set_parameter("param_0", harness.create_control(0.5));
    println!("DEBUG: wasm_node.param_0 = {}", wasm_node.param_0);

    let frames = 100;
    let input_data: Vec<f32> = (0..frames).map(|i| i as f32 * 0.01).collect();

    let input_buf = harness.create_audio(&input_data, 1); // Mono input
    let outputs = harness.process(&mut wasm_node, vec![input_buf], frames);

    let data = TestHarness::get_audio_data(&outputs[0]);

    println!("Input data: {:?}", &input_data[0..10]);
    println!("Output data: {:?}", &data[0..10]);

    // Verify that output is input * 0.5
    for i in 0..frames {
        let expected = input_data[i] * 0.5;
        let actual = data[i];
        assert!(
            (actual - expected).abs() < 1e-5,
            "Mismatch at frame {i}: expected {expected}, got {actual}"
        );
    }
}

#[test]
fn test_wasm_dsp_stereo() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut wasm_node = WasmDspNode::default();

    // Load the test WASM module
    let engine = wasmtime::Engine::default();
    let module = match wasmtime::Module::from_file(&engine, "tests/assets/test_dsp.wasm") {
        Ok(m) => m,
        Err(e1) => {
            eprintln!("Note: Failed to load from tests/assets/test_dsp.wasm: {e1}");
            match wasmtime::Module::from_file(&engine, "crates/tonband/tests/assets/test_dsp.wasm")
            {
                Ok(m) => m,
                Err(e2) => {
                    panic!(
                        "Failed to load test_dsp.wasm from both paths.\nErr 1: {e1}\nErr 2: {e2}"
                    );
                }
            }
        }
    };

    wasm_node.set_wasm_module(engine, module);

    // Set parameter 0 (gain) to 0.8
    wasm_node.set_parameter("param_0", harness.create_control(0.8));

    let frames = 100;
    // Stereo interleaved data: [L, R, L, R, ...]
    let input_data: Vec<f32> = (0..frames * 2).map(|i| i as f32 * 0.005).collect();

    let input_buf = harness.create_audio(&input_data, 2); // Stereo input
    let outputs = harness.process(&mut wasm_node, vec![input_buf], frames);

    let data = TestHarness::get_audio_data(&outputs[0]);

    // Verify that output is input * 0.8
    for i in 0..frames * 2 {
        let expected = input_data[i] * 0.8;
        let actual = data[i];
        assert!(
            (actual - expected).abs() < 1e-5,
            "Mismatch at sample {i}: expected {expected}, got {actual}"
        );
    }
}

#[test]
fn test_wasm_dsp_parameters() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut wasm_node = WasmDspNode::default();

    // Load the test WASM module
    let engine = wasmtime::Engine::default();
    let module = match wasmtime::Module::from_file(&engine, "tests/assets/test_dsp.wasm") {
        Ok(m) => m,
        Err(e1) => {
            eprintln!("Note: Failed to load from tests/assets/test_dsp.wasm: {e1}");
            match wasmtime::Module::from_file(&engine, "crates/tonband/tests/assets/test_dsp.wasm")
            {
                Ok(m) => m,
                Err(e2) => {
                    panic!(
                        "Failed to load test_dsp.wasm from both paths.\nErr 1: {e1}\nErr 2: {e2}"
                    );
                }
            }
        }
    };

    wasm_node.set_wasm_module(engine, module);

    let frames = 100;
    let input_data: Vec<f32> = (0..frames).map(|i| i as f32 * 0.01).collect();

    // Test 1: Gain = 0.2
    wasm_node.set_parameter("param_0", harness.create_control(0.2));
    let input_buf1 = harness.create_audio(&input_data, 1);
    let outputs1 = harness.process(&mut wasm_node, vec![input_buf1], frames);
    let data1 = TestHarness::get_audio_data(&outputs1[0]);

    for i in 0..frames {
        let expected = input_data[i] * 0.2;
        let actual = data1[i];
        assert!(
            (actual - expected).abs() < 1e-5,
            "Mismatch at frame {i} (Gain 0.2): expected {expected}, got {actual}"
        );
    }

    // Test 2: Gain = 0.75 (in-range update)
    wasm_node.set_parameter("param_0", harness.create_control(0.75));
    let input_buf2 = harness.create_audio(&input_data, 1);
    let outputs2 = harness.process(&mut wasm_node, vec![input_buf2], frames);
    let data2 = TestHarness::get_audio_data(&outputs2[0]);

    for i in 0..frames {
        let expected = input_data[i] * 0.75;
        let actual = data2[i];
        assert!(
            (actual - expected).abs() < 1e-5,
            "Mismatch at frame {i} (Gain 0.75): expected {expected}, got {actual}"
        );
    }

    // Test 3: Gain = 1.5 clamps to declared param_0 max (1.0) via ListedRange
    wasm_node.set_parameter("param_0", harness.create_control(1.5));
    let input_buf3 = harness.create_audio(&input_data, 1);
    let outputs3 = harness.process(&mut wasm_node, vec![input_buf3], frames);
    let data3 = TestHarness::get_audio_data(&outputs3[0]);

    for i in 0..frames {
        let expected = input_data[i];
        let actual = data3[i];
        assert!(
            (actual - expected).abs() < 1e-5,
            "Mismatch at frame {i} (clamped Gain 1.0): expected {expected}, got {actual}"
        );
    }
}
