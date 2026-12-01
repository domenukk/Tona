use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

#[test]
fn test_measure_bass_harmonic_purity_and_distortion() {
    let script = r#"
bpm: 135
sub_clean = PolySynth(waveform: #sine, cutoff: 85hz, attack: 4ms, decay: 180ms, sustain: 0.85, release: 60ms)

#sub_solo 4bars {
    sub_clean [Eb1@1:1beat Eb1@1:1beat Eb1@1:1beat Eb1@1:1beat]
}
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0 * (60.0 / 135.0) * 4.0);
    assert_ne!(left.len(), 0);

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    println!("\n=== BASS HARMONIC & HIGH-FREQUENCY NOISE MEASUREMENT ===");
    println!("Peak Level: Left {:.2} dBFS", report.peak_db_l);
    println!(
        "Sub (20-60Hz): {:.2}% ({:.2} dB)",
        report.spectral.sub_pct * 100.0,
        report.spectral.sub_db
    );
    println!(
        "Low (60-250Hz): {:.2}% ({:.2} dB)",
        report.spectral.low_pct * 100.0,
        report.spectral.low_db
    );
    println!(
        "Low-Mid (250-1000Hz): {:.2}% ({:.2} dB)",
        report.spectral.mid_pct * 100.0,
        report.spectral.low_mid_db
    );
    println!(
        "High-Mid (1-4kHz): {:.2}% ({:.2} dB)",
        report.spectral.high_pct * 100.0,
        report.spectral.high_mid_db
    );
    println!(
        "Air / Treble (10-20kHz): {:.4}% ({:.2} dB)",
        report.spectral.air_pct * 100.0,
        report.spectral.air_db
    );
    println!("Spectral Centroid: {:.1} Hz", report.spectral_centroid_hz);
    assert!(
        report.spectral.air_pct < 0.001,
        "Air / treble noise must be < 0.1%"
    );
    assert!(
        report.spectral.high_pct < 0.005,
        "High-mid spurious noise must be < 0.5%"
    );
}
