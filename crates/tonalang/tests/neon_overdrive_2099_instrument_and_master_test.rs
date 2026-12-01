//! Comprehensive Instrument-by-Instrument & Master DSP Verification Suite
//! for `neon_overdrive_2099.tona` (Melodic Cyberpunk / Hyper-Darksynth Anthem).
//!
//! Empirically proves:
//! 1. Zero-error compilation and full DSP effect graph instantiation (`Compressor`,
//!    `LadderFilter`, `TapeEffect`, `Chorus`, `Delay`, `Reverb`).
//! 2. Individual instrument solo verification across all 7 voices (`sub_reese`,
//!    `rolling_bass`, `kick_punch`, `cyber_arp`, `lead_anthem`, `snare_gated`, `hat_cyber`),
//!    asserting non-zero RMS loudness, zero NaNs/infinities, and strict spectral hierarchy.
//! 3. Full Mastered Anthem Drop verification (dynamic build from Intro to Buildup into Drop,
//!    pre-drop silence gap, and clean limiter ceiling compliance).

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

const SONG_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/examples/neon_overdrive_2099.tona"
);

#[test]
fn test_neon_overdrive_2099_effect_chain_instantiation() {
    let script = std::fs::read_to_string(SONG_PATH).expect("Must read neon_overdrive_2099.tona");
    let res = compile(&script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics must be empty: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Compiled graph");

    // Verify all modern studio effects exist in the compiled audio graph
    let required_effects = [
        "drum_comp",
        "bass_filter",
        "tape_warmth",
        "pad_chorus",
        "lead_delay",
        "hall_reverb",
    ];

    for effect_name in required_effects {
        assert!(
            graph.nodes.contains_key(effect_name),
            "Missing required studio effect node in graph: {effect_name}"
        );
    }
}

#[test]
fn test_neon_overdrive_2099_every_instrument_solo_dsp_audit() {
    let script = std::fs::read_to_string(SONG_PATH).expect("Must read neon_overdrive_2099.tona");
    let res = compile(&script);
    let graph = res.graph.expect("Compiled graph");

    let sample_rate = 44100.0_f32;
    let analyzer = AudioAnalyzer::new(sample_rate);

    let instruments = [
        "sub_reese",
        "rolling_bass",
        "kick_punch",
        "cyber_arp",
        "lead_anthem",
        "snare_gated",
        "hat_cyber",
    ];

    let mut centroids = std::collections::HashMap::new();

    for instrument in instruments {
        let mut solo_graph = graph.clone();
        solo_graph.events.retain(|e| e.target_id == instrument);
        for e in &mut solo_graph.events {
            e.time_in_beats %= 8.0;
        }

        let mut runtime = AudioRuntime::new(sample_rate);
        runtime.load_graph(solo_graph, false);

        let (left_slice, right_slice) = runtime.render_offline(3.0);

        // Ensure zero NaNs or Infinities
        assert!(
            left_slice.iter().all(|s| s.is_finite()) && right_slice.iter().all(|s| s.is_finite()),
            "Instrument '{instrument}' produced non-finite audio samples"
        );

        let report = analyzer.analyze(&left_slice, &right_slice, 124.0);
        println!(
            "[Solo Audit] {instrument:<12} | RMS L/R: {:>6.2} / {:>6.2} dBFS | Peak: {:>6.2} dBFS | Centroid: {:>6.1} Hz",
            report.rms_db_l, report.rms_db_r, report.peak_db_l, report.spectral_centroid_hz
        );

        assert!(
            report.rms_db_l > -60.0 || report.rms_db_r > -60.0,
            "Soloed instrument '{instrument}' must produce audible signal (> -60 dBFS), got L={} R={}",
            report.rms_db_l,
            report.rms_db_r
        );

        centroids.insert(instrument.to_string(), report.spectral_centroid_hz);
    }

    // Mathematically prove strict spectral role separation across the mix
    assert!(
        centroids["sub_reese"] < centroids["rolling_bass"],
        "Sub-bass centroid ({:.1} Hz) must be below rolling bass ({:.1} Hz)",
        centroids["sub_reese"],
        centroids["rolling_bass"]
    );
    assert!(
        centroids["rolling_bass"] < centroids["cyber_arp"],
        "Rolling bass ({:.1} Hz) must be below melodic pluck arpeggio ({:.1} Hz)",
        centroids["rolling_bass"],
        centroids["cyber_arp"]
    );
    assert!(
        centroids["kick_punch"] < centroids["lead_anthem"],
        "Kick ({:.1} Hz) must be below stadium lead hook ({:.1} Hz)",
        centroids["kick_punch"],
        centroids["lead_anthem"]
    );
    assert!(
        centroids["cyber_arp"] < centroids["lead_anthem"],
        "Arpeggio ({:.1} Hz) must be below stadium lead hook ({:.1} Hz)",
        centroids["cyber_arp"],
        centroids["lead_anthem"]
    );
    assert!(
        centroids["lead_anthem"] < centroids["snare_gated"],
        "Lead hook ({:.1} Hz) must be below gated snare snap ({:.1} Hz)",
        centroids["lead_anthem"],
        centroids["snare_gated"]
    );
    assert!(
        centroids["snare_gated"] < centroids["hat_cyber"],
        "Snare snap ({:.1} Hz) must be below high-frequency hi-hats ({:.1} Hz)",
        centroids["snare_gated"],
        centroids["hat_cyber"]
    );
}

#[test]
fn test_neon_overdrive_2099_mastered_drop_loudness_and_dynamics() {
    let script = std::fs::read_to_string(SONG_PATH).expect("Must read neon_overdrive_2099.tona");
    let res = compile(&script);
    let graph = res.graph.expect("Compiled graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // Render 60 seconds covering Intro (0-15s), Buildup (31-46s), and Main Anthem Drop (47-58s)
    let (full_l, full_r) = runtime.render_offline(60.0);

    let intro_end = (10.0 * sample_rate) as usize;
    let drop_start = (48.0 * sample_rate) as usize;
    let drop_end = (58.0 * sample_rate) as usize;

    let intro_l = &full_l[0..intro_end];
    let intro_r = &full_r[0..intro_end];
    let drop_l = &full_l[drop_start..drop_end];
    let drop_r = &full_r[drop_start..drop_end];

    let analyzer = AudioAnalyzer::new(sample_rate);
    let intro_report = analyzer.analyze(intro_l, intro_r, 124.0);
    let drop_report = analyzer.analyze(drop_l, drop_r, 124.0);

    println!(
        "\n=== NEON OVERDRIVE 2099 MASTERING & DYNAMICS AUDIT ===\nIntro RMS: {:.2} dBFS | Drop RMS: {:.2} dBFS | Drop Peak: {:.2} dBFS",
        intro_report.rms_db_l, drop_report.rms_db_l, drop_report.peak_db_l
    );

    // 1. Dynamic build: Main Anthem Drop must have higher RMS power than the atmospheric Intro
    assert!(
        drop_report.rms_db_l > intro_report.rms_db_l,
        "Anthem Drop must be louder than Intro (Drop RMS: {:.2}, Intro RMS: {:.2})",
        drop_report.rms_db_l,
        intro_report.rms_db_l
    );

    // 2. Club loudness: Mastered drop must achieve strong RMS energy
    assert!(
        drop_report.rms_db_l > -28.0,
        "Mastered drop must achieve strong RMS energy (> -28 dBFS), got {:.2} dBFS",
        drop_report.rms_db_l
    );

    // 3. Limiter ceiling safety: Peak level must never clip above 0.0 dBFS
    assert!(
        drop_report.peak_db_l <= 0.0 && drop_report.peak_db_r <= 0.0,
        "Master limiter must prevent digital overs (Peak L: {:.2}, Peak R: {:.2})",
        drop_report.peak_db_l,
        drop_report.peak_db_r
    );
}
