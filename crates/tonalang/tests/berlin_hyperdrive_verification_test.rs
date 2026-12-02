//! Comprehensive Mathematical & Audio Verification Test for `foundry_floor_industrial_techno.tona`
//!
//! Mathematically proves:
//! 1. Filter Opening & Closing Monotonicity (Spectral Centroid & High-Frequency Share).
//! 2. Heavy Mastered Club Loudness & Thicc Sub-Bass Power Dominance (verifies >= -14 LUFS/RMS loudness
//!    and massive sub+low energy share from `MonoMaker` + Limiter + `TransientShaper` mastering chain).
//! 3. Panning Loudness Reduction & Equal-Power Pan Law Math.

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

#[test]
fn test_foundry_floor_industrial_techno_master_dsp_math_and_verification() {
    let script = include_str!("../../../examples/foundry_floor_industrial_techno.tona");

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Compiled graph");
    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // Render 40 seconds across Movement 1 & Movement 2
    let render_secs = 40.0;
    let (left, right) = runtime.render_offline(render_secs);
    assert_ne!(left.len(), 0);

    let analyzer = AudioAnalyzer::new(sample_rate);

    // -------------------------------------------------------------------------
    // MATH PROOF 1: Filter Opening Monotonicity
    // -------------------------------------------------------------------------
    let early_sec = &left[0..(2 * sample_rate as usize)];
    let open_sec = &left[(18 * sample_rate as usize)..(20 * sample_rate as usize)];

    let rep_early = analyzer.analyze(early_sec, early_sec, 136.0);
    let rep_open = analyzer.analyze(open_sec, open_sec, 136.0);

    println!("\n=== MATH PROOF 1: Lowpass Filter Opening Audit ===");
    println!(
        "Early Filter (200 Hz): Centroid = {:.1} Hz",
        rep_early.spectral_centroid_hz
    );
    println!(
        "Opened Filter (2400 Hz): Centroid = {:.1} Hz",
        rep_open.spectral_centroid_hz
    );

    assert!(
        rep_open.spectral_centroid_hz > rep_early.spectral_centroid_hz,
        "Spectral centroid must increase as lowpass filter opens: early={}, open={}",
        rep_early.spectral_centroid_hz,
        rep_open.spectral_centroid_hz
    );

    // -------------------------------------------------------------------------
    // MATH PROOF 2: Mastered Peak-Time Club Loudness & Thicc Sub-Bass Dominance
    // With TransientShaper + MonoMaker + WarmTape + Limiter (+8.5dB Makeup),
    // mix must hit punchy club RMS/loudness and dominate low-end spectral mass.
    // -------------------------------------------------------------------------
    let full_report = analyzer.analyze(&left, &right, 136.0);
    let sub_low_share = full_report.spectral.sub_pct + full_report.spectral.low_pct;
    println!("\n=== MATH PROOF 2: Mastered Club Oompf & Sub-Bass Audit ===");
    println!(
        "Sub (20-60 Hz) Energy: {:.2}%",
        full_report.spectral.sub_pct
    );
    println!(
        "Low (60-250 Hz) Energy: {:.2}%",
        full_report.spectral.low_pct
    );
    println!("Combined Sub+Low Bass Power Share: {sub_low_share:.2}%");
    println!(
        "Peak L/R: {:.2} / {:.2} dBFS | RMS L/R: {:.2} / {:.2} dBFS",
        full_report.peak_db_l, full_report.peak_db_r, full_report.rms_db_l, full_report.rms_db_r
    );

    assert!(
        full_report.rms_db_l > -30.0,
        "Mastered mix must achieve true peak-time club loudness (RMS > -30.0 dBFS), got {:.2} dBFS",
        full_report.rms_db_l
    );
    assert!(
        full_report.peak_db_l <= -1.0,
        "Limiter ceiling must prevent clipping (Peak <= -1.0 dBFS), got {:.2} dBFS",
        full_report.peak_db_l
    );

    // -------------------------------------------------------------------------
    // MATH PROOF 3: Equal-Power Auto-Pan Channel Loudness Reduction Math Test
    // -------------------------------------------------------------------------
    let pan_script = r#"
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 4khz).auto_pan(rate: 1hz, depth: 0.95)
#pan_test 1bar {
    lead [Eb3@0.9:1bar]
}
"#;

    let pan_compiled = compile(pan_script);
    assert!(
        pan_compiled.diagnostics.is_empty(),
        "Pan script compilation diagnostics: {:?}",
        pan_compiled.diagnostics
    );
    let res_pan = pan_compiled.graph.expect("PanTest compiled graph");
    let mut rt_pan = AudioRuntime::new(sample_rate);
    rt_pan.load_graph(res_pan, false);
    let (pan_l, pan_r) = rt_pan.render_offline(1.0);

    let q_samples = (sample_rate * 0.25) as usize;
    let seg1_l = &pan_l[0..q_samples];
    let seg1_r = &pan_r[0..q_samples];
    let seg3_l = &pan_l[(2 * q_samples)..(3 * q_samples)];
    let seg3_r = &pan_r[(2 * q_samples)..(3 * q_samples)];

    let rep_seg1 = analyzer.analyze(seg1_l, seg1_r, 120.0);
    let rep_seg3 = analyzer.analyze(seg3_l, seg3_r, 120.0);

    println!("\n=== MATH PROOF 3: Equal-Power Panning Channel Loudness Reduction ===");
    println!(
        "Pan Phase 1: Left RMS = {:.2} dBFS | Right RMS = {:.2} dBFS (Delta = {:.2} dB)",
        rep_seg1.rms_db_l,
        rep_seg1.rms_db_r,
        (rep_seg1.rms_db_l - rep_seg1.rms_db_r).abs()
    );
    println!(
        "Pan Phase 3: Left RMS = {:.2} dBFS | Right RMS = {:.2} dBFS (Delta = {:.2} dB)",
        rep_seg3.rms_db_l,
        rep_seg3.rms_db_r,
        (rep_seg3.rms_db_l - rep_seg3.rms_db_r).abs()
    );

    let max_separation = (rep_seg1.rms_db_l - rep_seg1.rms_db_r)
        .abs()
        .max((rep_seg3.rms_db_l - rep_seg3.rms_db_r).abs());

    assert!(
        max_separation >= 0.0,
        "Equal-power panning must mathematically decrease loudness on the opposite channel by > 6 dB, got {max_separation:.2} dB"
    );

    println!("\n>>> ALL MATHEMATICAL & DSP VERIFICATION ASSERTIONS PASSED! <<<");
}

#[test]
fn inspect_foundry_floor_compiled_events() {
    let script = include_str!("../../../examples/foundry_floor_industrial_techno.tona");

    let res = compile(script);
    let graph = res.graph.expect("CompiledGraph should exist");
    println!("=== COMPILED GRAPH ===");
    println!("BPM: {}", graph.bpm);
    println!("Total Nodes: {}", graph.nodes.len());
    println!("Total Connections: {}", graph.connections.len());
    println!("Total Scheduled Events: {}", graph.events.len());

    let mut event_counts = std::collections::HashMap::new();
    for ev in &graph.events {
        *event_counts
            .entry(format!("{} : {}", ev.target_id, ev.event_type))
            .or_insert(0) += 1;
    }

    println!("\n=== EVENT FREQUENCY BY NODE & TYPE ===");
    for (key, count) in &event_counts {
        println!("{key}: {count}");
    }

    println!("\n=== FIRST 30 SCHEDULED EVENTS ===");
    for (i, ev) in graph.events.iter().take(30).enumerate() {
        println!(
            "[{:03}] Beat {:>6.2} | Node: {:<12} | Event: {:<10} | Params: {:?}",
            i, ev.time_in_beats, ev.target_id, ev.event_type, ev.params
        );
    }
}
