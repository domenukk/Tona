//! Integration and AST compilation tests for direct sample-to-wavetable ingestion (Track K.2).

use audio_engine::modules::wavetable::{MultiFrameWavetable, WavetableWindow};
use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_tona_sample_to_wavetable_dynamic_creation() {
    let sample_rate = 44100.0;
    let total_samples = 44100; // 1 second sample
    let f0 = 220.0_f32; // 220 Hz fundamental
    let mut pcm_data = Vec::with_capacity(total_samples);
    for i in 0..total_samples {
        let t = i as f32 / sample_rate;
        // Rich harmonic signal: fundamental + 2nd harmonic + 3rd harmonic
        let s = (2.0 * std::f32::consts::PI * f0 * t).sin()
            + 0.5 * (2.0 * std::f32::consts::PI * 2.0 * f0 * t).sin()
            + 0.25 * (2.0 * std::f32::consts::PI * 3.0 * f0 * t).sin();
        pcm_data.push(s);
    }

    // 1. Verify MultiFrameWavetable slicing directly
    let frame_size = 2048;
    let mf = MultiFrameWavetable::from_sample(&pcm_data, frame_size, WavetableWindow::Hann, true);
    let num_f = mf.num_frames;
    assert!(
        num_f >= 20,
        "Expected at least 20 single-cycle frames from 44100 samples / 2048, got {num_f}"
    );
    for (idx, frame) in mf.frames.iter().enumerate() {
        assert_eq!(frame.len(), frame_size, "Frame {idx} has invalid length");
        let peak = frame
            .iter()
            .copied()
            .fold(0.0_f32, |acc, v| acc.max(v.abs()));
        assert!(
            (0.90..=1.05).contains(&peak),
            "Frame {idx} peak normalized magnitude should be ~1.0, got {peak}"
        );
    }

    // 2. Compile Tona using Wavetable.from_sample
    let script = r#"
        pad = Wavetable.from_sample("vocal.wav", frame_size: 2048, window: #hann, morph: #spectral)
        pad [C4:1beat E4:1beat G4:1beat _:1beat]
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("Compiled graph");

    assert!(
        compiled.nodes.contains_key("pad"),
        "Compiled graph missing 'pad' node"
    );
    let pad_node = &compiled.nodes["pad"];
    assert_eq!(
        pad_node.module_type, "Wavetable",
        "Expected module_type 'Wavetable', got {}",
        pad_node.module_type
    );

    // 3. Load into AudioRuntime and register sample buffer
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.register_sample("vocal.wav", pcm_data, sample_rate, 1);
    runtime.load_graph(compiled, false);
    runtime.play();

    // 4. Render blocks and verify active audio output
    let mut out_l = vec![0.0_f32; 256];
    let mut out_r = vec![0.0_f32; 256];
    let mut max_abs = 0.0_f32;

    for _ in 0..16 {
        runtime.process(&mut out_l, &mut out_r);
        for &s in out_l.iter().chain(out_r.iter()) {
            assert!(!s.is_nan(), "Audio output contained NaN");
            assert!(!s.is_infinite(), "Audio output contained Inf");
            max_abs = max_abs.max(s.abs());
        }
    }

    assert!(
        max_abs > 0.001,
        "Expected non-zero audio output from Wavetable node, max peak was {max_abs}"
    );
}

#[test]
fn test_tona_sample_to_wavetable_window_and_morph_parameters() {
    let script = r#"
        lead = Wavetable.from_sample("lead.wav", frame_size: 1024, window: #blackman, morph: #linear)
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let compiled = res.graph.expect("Compiled graph");

    let lead_node = compiled.nodes.get("lead").expect("lead node");
    assert_eq!(lead_node.module_type, "Wavetable");

    let win = lead_node
        .params
        .get("window")
        .and_then(|v| v.as_f64())
        .expect("window param");
    assert_eq!(win, 2.0, "Expected Blackman window ID (2.0), got {win}");

    let table_size = lead_node
        .params
        .get("custom_table_size")
        .and_then(|v| v.as_f64())
        .expect("custom_table_size param");
    assert_eq!(
        table_size, 1024.0,
        "Expected custom_table_size 1024.0, got {table_size}"
    );

    let morph = lead_node
        .params
        .get("spectral_morph")
        .and_then(|v| v.as_f64())
        .expect("spectral_morph param");
    assert_eq!(morph, 0.0, "Expected linear morph (0.0), got {morph}");
}
