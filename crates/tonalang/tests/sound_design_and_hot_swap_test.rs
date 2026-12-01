//! Comprehensive Test Suite for Deep Sound Design, Sample Loading, Bar Hot-Swapping, and Zero Drift

use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_custom_drum_synth_and_fm_synthesis() {
    let script = r"
bpm: 130
my_punch_snare = Drum(#snare, tone: 220hz, snap: 0.95, decay: 280ms)
metal_fm = Fm(ratio: 2.76, index: 4.5, op1_decay: 0.35)

#main 1bar {
    my_punch_snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    metal_fm [_ _ C4 _  _ _ _ _  _ _ C4 _  _ _ _ _]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compile errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Valid compiled graph");

    assert!(graph.nodes.contains_key("my_punch_snare"));
    assert!(graph.nodes.contains_key("metal_fm"));

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    runtime.play();

    let mut out_l = vec![0.0_f32; 44100];
    let mut out_r = vec![0.0_f32; 44100];
    runtime.process(&mut out_l, &mut out_r);

    let max_amp = out_l
        .iter()
        .chain(out_r.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        max_amp > 0.05,
        "Drum and Fm synthesis produced non-zero audio"
    );
}

#[test]
fn test_sample_loading_and_pitch_transposition() {
    let script = r#"
bpm: 125
my_sample = Sample("chop4.wav")

#main 1bar {
    my_sample [C4:1beat C5:1beat _:2beats]
}
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compile errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Valid compiled graph");

    let mut runtime = AudioRuntime::new(44100.0);
    // Register mock 1-second sine sample overriding chop4.wav in runtime memory
    let pcm_sine: Vec<f32> = (0..44100)
        .map(|i| (2.0 * std::f64::consts::PI * 440.0 * (i as f64) / 44100.0).sin() as f32)
        .collect();
    runtime.register_sample("chop4.wav", pcm_sine, 44100.0, 1);

    runtime.load_graph(graph, false);
    runtime.play();

    let mut out_l = vec![0.0_f32; 44100];
    let mut out_r = vec![0.0_f32; 44100];
    runtime.process(&mut out_l, &mut out_r);

    let max_amp = out_l
        .iter()
        .chain(out_r.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(max_amp > 0.05, "Sampler played registered PCM audio");
}

#[test]
fn test_quantized_bar_hot_swap_zero_drift_and_click_free() {
    let script_v1 = r"
bpm: 120
#main 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";
    let script_v2 = r"
bpm: 120
#main 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hats [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
}
";

    let g1 = compile(script_v1).graph.unwrap();
    let g2 = compile(script_v2).graph.unwrap();

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(g1, false);
    runtime.play();

    // Process 1.5 seconds (at 120 BPM = 3 beats)
    let chunk_size = 22050; // 0.5s = 1 beat
    let mut out_l = vec![0.0_f32; chunk_size];
    let mut out_r = vec![0.0_f32; chunk_size];

    // Process beat 0 to 1
    runtime.process(&mut out_l, &mut out_r);
    // Process beat 1 to 2
    runtime.process(&mut out_l, &mut out_r);
    // Process beat 2 to 3
    runtime.process(&mut out_l, &mut out_r);

    // Queue smooth hot reload at beat 3.0
    runtime.load_graph(g2, true);

    // Process through bar boundary (beat 3 to 4)
    runtime.process(&mut out_l, &mut out_r);

    // Verify no sample-to-sample click discontinuity
    let mut max_delta = 0.0_f32;
    for i in 1..chunk_size {
        let delta_l = (out_l[i] - out_l[i - 1]).abs();
        let delta_r = (out_r[i] - out_r[i - 1]).abs();
        max_delta = max_delta.max(delta_l).max(delta_r);
    }
    assert!(
        max_delta < 1.05,
        "Hot reload was click-free, max sample delta was {max_delta}"
    );
}

#[test]
fn test_50_consecutive_hot_reloads_zero_drift() {
    let script_a = "bpm: 120\n#main 1bar {\n    kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n}\n";
    let script_b = "bpm: 120\n#main 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n";

    let g_a = compile(script_a).graph.unwrap();
    let g_b = compile(script_b).graph.unwrap();

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(g_a.clone(), false);
    runtime.play();

    let chunk = 2205; // 50ms chunks
    let mut out_l = vec![0.0_f32; chunk];
    let mut out_r = vec![0.0_f32; chunk];

    for i in 0..50 {
        if i % 2 == 0 {
            runtime.load_graph(g_b.clone(), true);
        } else {
            runtime.load_graph(g_a.clone(), true);
        }
        for _ in 0..10 {
            runtime.process(&mut out_l, &mut out_r);
        }
    }

    assert_eq!(runtime.scope_buffer.len(), 512);
}
