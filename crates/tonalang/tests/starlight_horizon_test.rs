use std::fs;

use tonalang::compile;

#[test]
fn test_inspect_outro_events() {
    let script_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/starlight_horizon_anthem.tona"
    );
    let script_content =
        fs::read_to_string(script_path).expect("Failed to read starlight_horizon_anthem.tona");
    let res = compile(&script_content);
    let graph = res.graph.expect("Expected compiled graph");

    println!("=== EVENTS AROUND 4:35 - 4:50 (275s - 290s) ===");
    for event in &graph.events {
        let time_sec = event.time_in_beats * (60.0 / 128.0);
        if (275.0..=290.0).contains(&time_sec)
            && !event.target_id.starts_with("hat")
            && !event.target_id.starts_with("shaker")
        {
            println!(
                "t={:.2}s (beat {:.1}) target={} event_type={}",
                time_sec, event.time_in_beats, event.target_id, event.event_type
            );
        }
    }
}

#[test]
fn test_starlight_horizon_chartbreaker_e2e() {
    let script_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/starlight_horizon_anthem.tona"
    );
    let script_content =
        fs::read_to_string(script_path).expect("Failed to read starlight_horizon_anthem.tona");

    let res = compile(&script_content);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile errors in starlight_horizon_anthem.tona: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let sample_rate = 44100.0;
    let mut rt = tonalang::runtime::AudioRuntime::new(sample_rate);
    rt.load_graph(graph, false);

    // Render first 30 seconds for audio validation
    let (left, right) = rt.render_offline(30.0);
    let max_abs = left
        .iter()
        .chain(right.iter())
        .map(|s| s.abs())
        .fold(0.0_f32, f32::max);
    let peak_db = 20.0 * max_abs.max(1e-6).log10();

    let sum_sq: f64 = left
        .iter()
        .zip(right.iter())
        .map(|(l, r)| f64::midpoint((*l as f64).powi(2), (*r as f64).powi(2)))
        .sum();
    let rms_db = 10.0 * (sum_sq / left.len() as f64).max(1e-12).log10() as f32;

    println!("=== STARLIGHT HORIZON CHARTBREAKER TEST METRICS ===");
    println!("  Duration: 30.00s ({} samples)", left.len());
    println!("  Peak dBFS: {peak_db:.2} dB");
    println!("  RMS dBFS: {rms_db:.2} dB");

    assert!(
        !left
            .iter()
            .chain(right.iter())
            .any(|s| s.is_nan() || s.is_infinite()),
        "Starlight Horizon produced NaN or Inf audio samples!"
    );
    assert!(
        peak_db <= -0.1,
        "Starlight Horizon exceeded -0.1 dBFS peak ceiling! Peak: {peak_db:.2} dB"
    );
    assert!(
        rms_db > -25.0,
        "Starlight Horizon RMS is too quiet! RMS: {rms_db:.2} dB"
    );
}
