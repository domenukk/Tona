//! Instrument-by-Instrument & Section-by-Section Acoustic Verification Suite
//! for `examples/cumbia_electrica_selva_neon.tona` ("Quantic & El Combo del Mar — Cumbia Sobre el Río").

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

const SAMPLE_RATE_HZ: f32 = 44100.0;
const COMPOSITION_BPM: f64 = 96.0;

#[test]
fn test_cumbia_electrica_every_instrument_solo_and_section_audit() {
    let script = include_str!("../../../examples/cumbia_electrica_selva_neon.tona");
    let compiled_res = compile(script);
    assert!(
        compiled_res.diagnostics.is_empty(),
        "Expected zero compilation diagnostics, got: {:?}",
        compiled_res.diagnostics
    );

    let graph = compiled_res.graph.expect("Expected compiled graph");
    let analyzer = AudioAnalyzer::new(SAMPLE_RATE_HZ);
    let lint_warnings = analyzer.lint_graph(&graph);
    assert!(
        lint_warnings.is_empty(),
        "Expected zero mix topology lint warnings, got: {lint_warnings:?}"
    );

    let instruments = [
        "bombo",
        "tambores",
        "guacharaca",
        "contrabajo",
        "wurli_skank",
        "marimba_chonta",
        "acordeon",
        "guitarra_costa",
        "metales",
    ];

    println!("\n=== CUMBIA SOBRE EL RIO PER-INSTRUMENT SOLO ACOUSTIC AUDIT ===");
    println!(
        "{:<18} | {:>13} | {:>8} | {:>9} | {:>9} | {:>8} | {:>8}",
        "Instrument", "RMS L/R (dB)", "Peak dB", "Centroid", "Rolloff", "Low %", "High %"
    );
    println!("{}", "-".repeat(88));

    let mut centroids = std::collections::HashMap::new();
    let mut rms_map = std::collections::HashMap::new();

    for instrument in instruments {
        let mut solo_graph = graph.clone();
        solo_graph
            .events
            .retain(|e| e.target_id == instrument && e.event_type != "automate");
        assert!(
            !solo_graph.events.is_empty(),
            "Instrument '{instrument}' has zero scheduled events!"
        );

        let min_beat = solo_graph
            .events
            .iter()
            .map(|e| e.time_in_beats)
            .fold(f64::INFINITY, f64::min);
        solo_graph
            .events
            .retain(|e| e.time_in_beats >= min_beat && e.time_in_beats < min_beat + 16.0);
        for e in &mut solo_graph.events {
            e.time_in_beats -= min_beat;
        }
        solo_graph.loop_length_beats = 16.0;

        let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
        runtime.load_graph(solo_graph, false);
        let (left, right) = runtime.render_offline(8.0);

        let report = analyzer.analyze(&left, &right, COMPOSITION_BPM);
        let avg_rms = f32::midpoint(report.rms_db_l, report.rms_db_r);
        let max_peak = report.peak_db_l.max(report.peak_db_r);

        println!(
            "{:<18} | {:>5.1} / {:>5.1} | {:>8.2} | {:>7.0}Hz | {:>7.0}Hz | {:>7.1}% | {:>7.1}%",
            instrument,
            report.rms_db_l,
            report.rms_db_r,
            max_peak,
            report.spectral_centroid_hz,
            report.spectral_rolloff_hz,
            report.spectral.low_pct,
            report.spectral.high_pct
        );

        assert_eq!(report.nan_inf_count, 0, "{instrument} produced NaN/Inf");
        assert!(
            avg_rms > -55.0,
            "Instrument '{instrument}' is too quiet or silent (RMS: {avg_rms:.2} dBFS)"
        );

        centroids.insert(instrument.to_string(), report.spectral_centroid_hz);
        rms_map.insert(instrument.to_string(), avg_rms);
    }

    assert!(
        rms_map["acordeon"] > -25.0
            && rms_map["contrabajo"] > -28.0
            && rms_map["tambores"] > -25.0
            && rms_map["guacharaca"] > -30.0
            && rms_map["wurli_skank"] < rms_map["acordeon"] - 2.5,
        "Lead accordion ({:.1} dB), upright bass ({:.1} dB), wooden tambores ({:.1} dB), and guacharaca ({:.1} dB) must have balanced studio presence with wurli_skank ({:.1} dB) tucked behind leads",
        rms_map["acordeon"],
        rms_map["contrabajo"],
        rms_map["tambores"],
        rms_map["guacharaca"],
        rms_map["wurli_skank"]
    );

    // Verify spectral hierarchy of authentic Colombian Cumbia instruments:
    // 1. Muffled leather Bombo & Contrabajo upright bass must sit below mid/high instruments
    assert!(
        centroids["bombo"] < centroids["tambores"] && centroids["tambores"] > 480.0,
        "bombo centroid ({:.0} Hz) must sit below woody tambores ({:.0} Hz > 480 Hz)",
        centroids["bombo"],
        centroids["tambores"]
    );
    assert!(
        centroids["contrabajo"] < centroids["acordeon"],
        "contrabajo ({:.0} Hz) must sit below acordeon ({:.0} Hz)",
        centroids["contrabajo"],
        centroids["acordeon"]
    );
    assert!(
        centroids["contrabajo"] < centroids["guitarra_costa"],
        "contrabajo ({:.0} Hz) must sit below guitarra_costa ({:.0} Hz)",
        centroids["contrabajo"],
        centroids["guitarra_costa"]
    );
    // 2. Melodic & harmonic leads must have warm, articulate upper-harmonic presence (never muffled)
    assert!(
        centroids["acordeon"] > 1100.0,
        "acordeon must have articulate reed presence (> 1100 Hz), got {:.0} Hz",
        centroids["acordeon"]
    );
    assert!(
        centroids["guitarra_costa"] > 1150.0,
        "guitarra_costa must have bright coastal guitar bite (> 1150 Hz), got {:.0} Hz",
        centroids["guitarra_costa"]
    );
    assert!(
        centroids["wurli_skank"] > 900.0,
        "wurli_skank must have clear offbeat Wurlitzer reed presence (> 900 Hz), got {:.0} Hz",
        centroids["wurli_skank"]
    );
    assert!(
        centroids["marimba_chonta"] > 650.0,
        "marimba_chonta must have resonant guadua bamboo buzz (> 650 Hz), got {:.0} Hz",
        centroids["marimba_chonta"]
    );
    // 3. Cane Guacharaca must sit in the upper treble above wooden Tambores
    assert!(
        centroids["guacharaca"] > centroids["tambores"] && centroids["guacharaca"] > 2200.0,
        "Guacharaca ({:.0} Hz) must sit in the upper treble above tambores ({:.0} Hz)",
        centroids["guacharaca"],
        centroids["tambores"]
    );

    // Full 6-section arrangement render (36 bars = 144 beats @ 96 BPM = 90.0s) & section-by-section audit
    let total_beats = 144.0_f64;
    let beat_sec = 60.0 / COMPOSITION_BPM;
    let total_sec = (total_beats * beat_sec) as f32;

    let mut full_runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    full_runtime.load_graph(graph, false);
    let (full_l, full_r) = full_runtime.render_offline(total_sec);

    let sections = [
        ("I. La Llamada", 0.0_f64, 16.0_f64),
        ("II. El Paseo del Acordeon", 16.0, 48.0),
        ("III. Guitarra Costena", 48.0, 80.0),
        ("IV. Sabor a Tambor", 80.0, 96.0),
        ("V. Descarga del Combo", 96.0, 128.0),
        ("VI. Despedida en el Puerto", 128.0, 144.0),
    ];

    println!("\n=== CUMBIA SOBRE EL RIO 6-SECTION ARRANGEMENT AUDIT ===");
    println!(
        "{:<28} | {:>10} | {:>10} | {:>9} | {:>9} | {:>8}",
        "Section", "LUFS", "True Peak", "Centroid", "Rolloff", "Width"
    );
    println!("{}", "-".repeat(86));

    let mut section_lufs = std::collections::HashMap::new();
    let mut section_centroids = Vec::new();
    let mut section_rolloffs = Vec::new();
    for (name, start_b, end_b) in sections {
        let s_idx = ((start_b * beat_sec * f64::from(SAMPLE_RATE_HZ)) as usize).min(full_l.len());
        let e_idx = ((end_b * beat_sec * f64::from(SAMPLE_RATE_HZ)) as usize).min(full_l.len());
        let sec_rep = analyzer.analyze(
            &full_l[s_idx..e_idx],
            &full_r[s_idx..e_idx],
            COMPOSITION_BPM,
        );
        println!(
            "{:<28} | {:>8.2} dB | {:>7.2} dB | {:>7.0}Hz | {:>7.0}Hz | {:>8.2}",
            name,
            sec_rep.integrated_lufs,
            sec_rep.true_peak_db_l.max(sec_rep.true_peak_db_r),
            sec_rep.spectral_centroid_hz,
            sec_rep.spectral_rolloff_hz,
            sec_rep.stereo_width
        );
        section_lufs.insert(name, sec_rep.integrated_lufs);
        section_centroids.push(sec_rep.spectral_centroid_hz);
        section_rolloffs.push(sec_rep.spectral_rolloff_hz);
    }

    let mean_section_centroid =
        section_centroids.iter().sum::<f32>() / (section_centroids.len() as f32);
    let mean_section_rolloff =
        section_rolloffs.iter().sum::<f32>() / (section_rolloffs.len() as f32);

    // Climax (Section V: Descarga del Combo) must have clear macro-dynamic contrast (> 2.0 LUFS) above Intro, Breakdown, and Outro
    assert!(
        section_lufs["V. Descarga del Combo"] > section_lufs["I. La Llamada"] + 2.0,
        "Climax Section V ({:.2} LUFS) must have higher energy than Intro Section I ({:.2} LUFS)",
        section_lufs["V. Descarga del Combo"],
        section_lufs["I. La Llamada"]
    );
    assert!(
        section_lufs["V. Descarga del Combo"] > section_lufs["IV. Sabor a Tambor"] + 2.5,
        "Climax Section V ({:.2} LUFS) must have higher energy than Breakdown Section IV ({:.2} LUFS)",
        section_lufs["V. Descarga del Combo"],
        section_lufs["IV. Sabor a Tambor"]
    );
    assert!(
        section_lufs["V. Descarga del Combo"] > section_lufs["VI. Despedida en el Puerto"] + 2.0,
        "Climax Section V ({:.2} LUFS) must have higher energy than Outro Section VI ({:.2} LUFS)",
        section_lufs["V. Descarga del Combo"],
        section_lufs["VI. Despedida en el Puerto"]
    );

    let full_report = analyzer.analyze(&full_l, &full_r, COMPOSITION_BPM);
    println!(
        "\n=== FULL COMPOSITION MASTERING SUMMARY ===\nLUFS: {:.2} | True Peak: {:.2} dBTP | Phase: {:.3} | Width: {:.2} | Mean Section Centroid: {:.0} Hz | Mean Section Rolloff: {:.0} Hz | Grid: {:.1}%\nDiagnostics: {:?}",
        full_report.integrated_lufs,
        full_report.true_peak_db_l.max(full_report.true_peak_db_r),
        full_report.phase_correlation,
        full_report.stereo_width,
        mean_section_centroid,
        mean_section_rolloff,
        full_report.rhythm_grid_accuracy * 100.0,
        full_report.diagnostics
    );
    assert!(
        full_report.all_checks_passed,
        "Full composition failed studio mastering audit: {:?}",
        full_report.diagnostics
    );
    assert!(
        mean_section_centroid > 1000.0 && mean_section_rolloff > 1900.0,
        "Full composition must have crisp, un-muffled midrange/high clarity across sections (mean_centroid={mean_section_centroid:.0} Hz > 1000 Hz, mean_rolloff={mean_section_rolloff:.0} Hz > 1900 Hz)"
    );
    let non_pass: Vec<&String> = full_report
        .diagnostics
        .iter()
        .filter(|d| !d.starts_with("PASS:"))
        .collect();
    assert!(
        non_pass.is_empty(),
        "Full composition had non-PASS mastering diagnostics: {non_pass:?}"
    );
}
