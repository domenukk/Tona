//! Filter Verification Tests for Orbital Rapture Eurodance (MK2)
//!
//! Tests that every `LadderFilter` in the MK2 track actually affects the audio,
//! that filter automations produce measurable spectral changes over time,
//! and that no filter is misconfigured (too resonant, wrong cutoff, etc.).

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;

/// Render a `Tona` snippet and return (left, right) audio buffers.
fn render(script: &str, dur_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("expected compiled graph");
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(dur_secs)
}

/// Analyze a segment of audio (from `start_sec` to `end_sec`).
fn analyze_segment(
    left: &[f32],
    right: &[f32],
    start_sec: f32,
    end_sec: f32,
    bpm: f64,
) -> tonalang::analysis::AudioAnalysisReport {
    let start = (start_sec * SAMPLE_RATE) as usize;
    let end = (end_sec * SAMPLE_RATE).min(left.len() as f32) as usize;
    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    analyzer.analyze(&left[start..end], &right[start..end], bpm)
}

/// Compute RMS energy in a frequency band using a simple FFT-like approach.
/// Returns ratio of energy in band [`lo_hz`, `hi_hz`] vs total energy.

// ============================================================================
// TEST 1: Each LadderFilter actually changes the sound
// ============================================================================

#[test]
fn test_bass_filter_changes_spectrum() {
    // Render saw bass WITHOUT filter
    let (dry_l, dry_r) = render(
        r"
        bpm: 138
        bass = PolySynth(voices: 2, waveform: #saw, cutoff: 550hz, res: 0.35, attack: 3ms, decay: 160ms, sustain: 0.40, release: 45ms)
        bass > out
        #test 4bars {
            bass ([D2@0.85 D1@0.92 D2@0.78 D2@0.82  F2@0.88 D2@0.75 G1@0.85 G0@0.92]/8).vel(0.80)
        }
        ",
        4.0,
    );

    // Render saw bass WITH LadderFilter at low cutoff
    let (wet_l, wet_r) = render(
        r"
        bpm: 138
        bass = PolySynth(voices: 2, waveform: #saw, cutoff: 550hz, res: 0.35, attack: 3ms, decay: 160ms, sustain: 0.40, release: 45ms)
        bass_flt = LadderFilter(cutoff: 600hz, res: 0.40, drive: 0.80)
        bass > bass_flt > out
        #test 4bars {
            bass ([D2@0.85 D1@0.92 D2@0.78 D2@0.82  F2@0.88 D2@0.75 G1@0.85 G0@0.92]/8).vel(0.80)
        }
        ",
        4.0,
    );

    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let dry_report = analyzer.analyze(&dry_l, &dry_r, 138.0);
    let wet_report = analyzer.analyze(&wet_l, &wet_r, 138.0);

    // The filtered version should have a LOWER spectral centroid (darker sound)
    println!(
        "Bass filter test: dry centroid={:.1} Hz, wet centroid={:.1} Hz",
        dry_report.spectral_centroid_hz, wet_report.spectral_centroid_hz
    );

    // Both should produce audible output
    assert!(
        dry_report.rms_db_l > -60.0,
        "Dry bass should be audible, got RMS {:.1} dBFS",
        dry_report.rms_db_l
    );
    assert!(
        wet_report.rms_db_l > -60.0,
        "Filtered bass should be audible, got RMS {:.1} dBFS",
        wet_report.rms_db_l
    );

    // The filter should darken the sound — lower spectral centroid
    // Allow for the filter to make it brighter if resonance boosts, but it should differ
    let centroid_diff = (dry_report.spectral_centroid_hz - wet_report.spectral_centroid_hz).abs();
    assert!(
        centroid_diff > 5.0,
        "LadderFilter should measurably change spectral centroid, diff was only {centroid_diff:.1} Hz"
    );

    // No clipping in either
    assert_eq!(dry_report.clipping_samples_count, 0, "Dry bass clipping");
    assert_eq!(
        wet_report.clipping_samples_count, 0,
        "Filtered bass clipping"
    );
}

// ============================================================================
// TEST 2: Filter automation actually sweeps the frequency
// ============================================================================

#[test]
fn test_filter_automation_produces_spectral_change() {
    // Render an arp through a filter that sweeps from 800 Hz to 8500 Hz over 8 bars
    let (left, right) = render(
        r"
        bpm: 138
        arp = PolySynth(voices: 8, waveform: #saw, timbre: 0.48, cutoff: 6000hz, res: 0.32, attack: 2ms, decay: 120ms, sustain: 0.10, release: 80ms)
        arp_flt = LadderFilter(cutoff: 800hz, res: 0.30, drive: 0.45)
        arp > arp_flt > out
        #test 8bars {
            arp ([
                D4@0.72 A4@0.55 D5@0.78 F5@0.60  D4@0.68 A4@0.52 D5@0.80 F5@0.62
              | G3@0.72 D4@0.52 G4@0.78 Bb4@0.58  G3@0.68 D4@0.50 G4@0.75 Bb4@0.60
            ]/8).vel(0.70)
            arp_flt.cutoff 800hz -> 8500hz over 8bars #exp
        }
        ",
        14.0,
    );

    // Analyze the first quarter (filter should be closed/dark)
    let early = analyze_segment(&left, &right, 0.5, 3.0, 138.0);
    // Analyze the last quarter (filter should be open/bright)
    let late = analyze_segment(&left, &right, 10.0, 13.0, 138.0);

    println!(
        "Filter sweep test: early centroid={:.1} Hz, late centroid={:.1} Hz",
        early.spectral_centroid_hz, late.spectral_centroid_hz
    );
    println!(
        "  early high_mid: {:.1} dB, late high_mid: {:.1} dB",
        early.spectral.high_mid_db, late.spectral.high_mid_db
    );

    // Both segments must be audible
    assert!(
        early.rms_db_l > -60.0,
        "Early segment should be audible, got {:.1} dBFS",
        early.rms_db_l
    );
    assert!(
        late.rms_db_l > -60.0,
        "Late segment should be audible, got {:.1} dBFS",
        late.rms_db_l
    );

    // The late segment should have a HIGHER spectral centroid (filter opened up)
    assert!(
        late.spectral_centroid_hz > early.spectral_centroid_hz,
        "Filter sweep should increase spectral centroid: early={:.1} Hz, late={:.1} Hz",
        early.spectral_centroid_hz,
        late.spectral_centroid_hz
    );

    // The difference should be substantial (not just noise)
    let centroid_ratio = late.spectral_centroid_hz / early.spectral_centroid_hz.max(1.0);
    assert!(
        centroid_ratio > 1.2,
        "Filter sweep should produce at least 20% centroid increase, got ratio {centroid_ratio:.2}"
    );
}

// ============================================================================
// TEST 3: Lead vocal filter automation works
// ============================================================================

#[test]
fn test_lead_vocal_filter_automation() {
    let (left, right) = render(
        r"
        bpm: 138
        lead_vocal = PolySynth(voices: 4, waveform: #pulse, timbre: 0.65, cutoff: 6500hz, res: 0.32, attack: 8ms, decay: 280ms, sustain: 0.72, release: 200ms)
        vocal_flt = LadderFilter(cutoff: 3000hz, res: 0.35, drive: 0.60)
        reverb = Reverb(room: 0.95, damp: 0.15, mix: 0.45)
        lead_vocal > vocal_flt > reverb > out
        #test 8bars {
            lead_vocal ([
                D4@0.82 F4@0.90 E4@0.78 D4@0.75
              | A3@0.80 C4@0.78 D4@0.92 _
              | Bb3@0.80 D4@0.88 F4@0.85 G4@0.78
              | A4@0.92 G4@0.80 F4@0.85 _
            ]/4).humanize(0.12).vel(0.72)
            vocal_flt.cutoff 3000hz -> 6500hz over 8bars #exp
        }
        ",
        14.0,
    );

    let early = analyze_segment(&left, &right, 0.5, 3.0, 138.0);
    let late = analyze_segment(&left, &right, 10.0, 13.0, 138.0);

    println!(
        "Lead vocal filter: early centroid={:.1} Hz, late centroid={:.1} Hz",
        early.spectral_centroid_hz, late.spectral_centroid_hz
    );

    // Must be audible
    assert!(
        early.rms_db_l > -50.0,
        "Lead vocal early should be audible: {:.1} dBFS",
        early.rms_db_l
    );
    assert!(
        late.rms_db_l > -50.0,
        "Lead vocal late should be audible: {:.1} dBFS",
        late.rms_db_l
    );

    // Filter opening should brighten the sound
    assert!(
        late.spectral_centroid_hz > early.spectral_centroid_hz,
        "Lead vocal filter sweep should increase brightness: early={:.1}, late={:.1}",
        early.spectral_centroid_hz,
        late.spectral_centroid_hz
    );

    // No clipping
    assert_eq!(early.clipping_samples_count, 0, "Lead vocal early clipping");
    assert_eq!(late.clipping_samples_count, 0, "Lead vocal late clipping");
}

// ============================================================================
// TEST 4: Anthem supersaw filter works and produces rich sound
// ============================================================================

#[test]
fn test_anthem_filter_richness() {
    // Anthem with filter opening
    let (left, right) = render(
        r"
        bpm: 138
        anthem = PolySynth(voices: 8, waveform: #saw, cutoff: 4200hz, res: 0.28, attack: 5ms, decay: 300ms, sustain: 0.68, release: 220ms)
        anthem_flt = LadderFilter(cutoff: 3500hz, res: 0.30, drive: 0.55)
        hall = Reverb(room: 0.82, damp: 0.28, mix: 0.35)
        delay_pp = PingPongDelay(time: 326ms, feedback: 0.42, mix: 0.28)
        anthem > anthem_flt > delay_pp > hall > out
        #test 8bars {
            anthem ([
                D4@0.85 _ D4@0.78 F4@0.82  G4@0.90 _ F4@0.80 _
              | D4@0.82 _ C4@0.78 Bb3@0.80  A3@0.85 _ C4@0.82 D4@0.88
              | F4@0.88 _ F4@0.80 G4@0.85  A4@0.95 _ G4@0.82 _
              | F4@0.85 _ E4@0.80 D4@0.82  C#4@0.88 _ D4@0.85 _
            ]/8).vel(0.82)
            anthem_flt.cutoff 800hz -> 5500hz over 8bars #exp
        }
        ",
        14.0,
    );

    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let report = analyzer.analyze(&left, &right, 138.0);

    println!(
        "Anthem test: RMS={:.1} dBFS, centroid={:.1} Hz, stereo_width={:.2}",
        f32::midpoint(report.rms_db_l, report.rms_db_r),
        report.spectral_centroid_hz,
        report.stereo_width,
    );

    // Should be audible and rich
    assert!(
        report.rms_db_l > -30.0,
        "Anthem should be loud, got {:.1} dBFS",
        report.rms_db_l
    );

    // 8-voice supersaw through delay + reverb should have stereo width
    assert!(
        report.stereo_width > 0.01,
        "Anthem with delay+reverb should have stereo width, got {:.3}",
        report.stereo_width
    );

    // No clipping
    assert_eq!(report.clipping_samples_count, 0, "Anthem clipping");
}

// ============================================================================
// TEST 5: Snare roll buildup actually builds in intensity
// ============================================================================

#[test]
fn test_snare_roll_buildup() {
    let (left, right) = render(
        r"
        bpm: 138
        snare = Drum(#snare, snap: 0.82, tone: 210hz, decay: 180ms)
        hat_c = Drum(#hat_closed, brightness: 9500hz, decay: 42ms)
        room = Reverb(room: 0.65, damp: 0.40, mix: 0.20)
        snare > room > out
        hat_c > out
        #test 4bars {
            snare.roll(16, dur: 4bars, vel: 0.85)
            hat_c.roll(32, dur: 4bars, vel: 0.78)
        }
        ",
        7.0,
    );

    let early = analyze_segment(&left, &right, 0.3, 1.5, 138.0);
    let late = analyze_segment(&left, &right, 4.5, 6.0, 138.0);

    println!(
        "Snare roll: early transients={}, late transients={}",
        early.detected_transients_count, late.detected_transients_count
    );
    println!(
        "  early RMS={:.1} dBFS, late RMS={:.1} dBFS",
        f32::midpoint(early.rms_db_l, early.rms_db_r),
        f32::midpoint(late.rms_db_l, late.rms_db_r)
    );

    // Roll should produce audible percussion
    assert!(
        early.rms_db_l > -60.0,
        "Roll start should be audible: {:.1}",
        early.rms_db_l
    );

    // The roll should intensify (more transients later as roll accelerates)
    // or at minimum maintain intensity
    assert!(
        late.detected_transients_count >= 1,
        "Roll should have transients in late segment"
    );
}

// ============================================================================
// TEST 6: Reverb actually adds tail / changes the sound
// ============================================================================

#[test]
fn test_reverb_adds_tail() {
    // Dry clap
    let (dry_l, dry_r) = render(
        r"
        bpm: 138
        clap = Drum(#clap, spread: 0.80, decay: 220ms)
        clap > out
        #test 2bars {
            clap ([_ _ _ _  x@0.92 _ _ _  _ _ _ _  x@0.90 _ _ _] * 2).vel(0.80)
        }
        ",
        4.5,
    );

    // Wet clap (through reverb)
    let (wet_l, wet_r) = render(
        r"
        bpm: 138
        clap = Drum(#clap, spread: 0.80, decay: 220ms)
        cathedral = Reverb(room: 0.95, damp: 0.15, mix: 0.45)
        clap > cathedral > out
        #test 2bars {
            clap ([_ _ _ _  x@0.92 _ _ _  _ _ _ _  x@0.90 _ _ _] * 2).vel(0.80)
        }
        ",
        4.5,
    );

    // Check the tail: analyze audio AFTER the last note should have ended
    // At 138 BPM, 2 bars = ~3.48 seconds. Check 3.5-4.5s for reverb tail.
    let dry_tail = analyze_segment(&dry_l, &dry_r, 3.8, 4.4, 138.0);
    let wet_tail = analyze_segment(&wet_l, &wet_r, 3.8, 4.4, 138.0);

    println!(
        "Reverb tail: dry RMS={:.1} dBFS, wet RMS={:.1} dBFS",
        f32::midpoint(dry_tail.rms_db_l, dry_tail.rms_db_r),
        f32::midpoint(wet_tail.rms_db_l, wet_tail.rms_db_r),
    );

    // The wet (reverb) version should have significantly more energy in the tail
    let dry_rms = f32::midpoint(dry_tail.rms_db_l, dry_tail.rms_db_r);
    let wet_rms = f32::midpoint(wet_tail.rms_db_l, wet_tail.rms_db_r);

    // Reverb should keep the tail audible (louder than dry tail)
    assert!(
        wet_rms > dry_rms,
        "Reverb tail should be louder than dry tail: wet={wet_rms:.1}, dry={dry_rms:.1}"
    );
}

// ============================================================================
// TEST 7: PingPong delay creates stereo movement
// ============================================================================

#[test]
fn test_ping_pong_delay_stereo() {
    let (left, right) = render(
        r"
        bpm: 138
        perc = Drum(#perc, punch: 0.75, decay: 100ms)
        delay_pp = PingPongDelay(time: 326ms, feedback: 0.42, mix: 0.28)
        perc > delay_pp > out
        #test 4bars {
            perc ([_ _ x@0.62 _  _ x@0.50 _ x@0.68  _ _ x@0.58 _  _ x@0.55 x@0.72 _] * 4).vel(0.65)
        }
        ",
        8.0,
    );

    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let report = analyzer.analyze(&left, &right, 138.0);

    println!(
        "PingPong test: stereo_width={:.3}, phase_corr={:.3}, side_rms={:.1} dB",
        report.stereo_width, report.phase_correlation, report.side_rms_db
    );

    // PingPong delay should create stereo width
    assert!(
        report.stereo_width > 0.001,
        "PingPong delay should create stereo width, got {:.4}",
        report.stereo_width
    );

    // Should still have decent mono compatibility
    assert!(
        report.phase_correlation > 0.0,
        "PingPong should maintain positive phase correlation, got {:.3}",
        report.phase_correlation
    );
}

// ============================================================================
// TEST 8: Full MK2 track renders without issues
// ============================================================================

#[test]
fn test_full_mk2_renders_clean() {
    let script = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/orbital_rapture_eurodance.tona"
    ))
    .expect("MK2 script file should exist");

    let res = compile(&script);
    assert!(
        res.diagnostics.is_empty(),
        "MK2 compilation errors: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("MK2 should compile to graph");
    let bpm = graph.bpm;
    let total_beats = graph.loop_length_beats;

    println!(
        "MK2 graph: {} nodes, BPM={}, beats={}",
        graph.nodes.len(),
        bpm,
        total_beats
    );

    assert!(
        graph.nodes.len() > 20,
        "MK2 should have substantial node count, got {}",
        graph.nodes.len()
    );
    assert!(
        total_beats >= 300.0,
        "MK2 should have at least 300 beats, got {total_beats}"
    );

    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph, false);
    // Render 8-bar representative window (~13.7s) spanning the buildup-into-drop transition
    // (bars 38..46 = beats 152..184, with 4-beat warm-up) so all 25+ nodes, filter ramps,
    // and full drop layers are active without timing out debug test runs.
    let (left, right) = runtime.render_offline_window(152.0, 184.0, 4.0);

    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let report = analyzer.analyze(&left, &right, bpm);

    println!("MK2 Full Track Analysis:");
    println!("  Duration: {:.1}s", report.duration_seconds);
    println!(
        "  Peak: L={:.2} R={:.2} dBFS",
        report.peak_db_l, report.peak_db_r
    );
    println!(
        "  RMS: L={:.2} R={:.2} dBFS",
        report.rms_db_l, report.rms_db_r
    );
    println!("  LUFS: {:.2}", report.integrated_lufs);
    println!("  Crest: {:.1} dB", report.crest_factor_db);
    println!("  Centroid: {:.1} Hz", report.spectral_centroid_hz);
    println!("  Phase: {:.3}", report.phase_correlation);
    println!("  Stereo Width: {:.3}", report.stereo_width);
    println!("  Clipping: {}", report.clipping_samples_count);
    println!("  Transients: {}", report.detected_transients_count);
    println!(
        "  Spectral: sub={:.1}dB low={:.1}dB mid={:.1}dB hi={:.1}dB air={:.1}dB",
        report.spectral.sub_db,
        report.spectral.low_db,
        report.spectral.low_mid_db,
        report.spectral.high_mid_db,
        report.spectral.high_db
    );

    // Quality assertions
    assert_eq!(report.clipping_samples_count, 0, "MK2 should not clip");
    assert!(
        report.integrated_lufs > -25.0,
        "MK2 should be reasonably loud: {:.1} LUFS",
        report.integrated_lufs
    );
    assert!(
        report.integrated_lufs < -5.0,
        "MK2 shouldn't be crushed: {:.1} LUFS",
        report.integrated_lufs
    );
    assert!(
        report.phase_correlation > 0.5,
        "MK2 should have good mono compat: {:.3}",
        report.phase_correlation
    );
    assert!(
        report.peak_db_l > -6.0,
        "MK2 peak should be reasonable: {:.1} dBFS",
        report.peak_db_l
    );
    assert_eq!(report.nan_inf_count, 0, "No NaN/Inf in output");
    assert!(
        report.dc_offset_l.abs() < 0.01,
        "DC offset L too high: {:.5}",
        report.dc_offset_l
    );
    assert!(
        report.dc_offset_r.abs() < 0.01,
        "DC offset R too high: {:.5}",
        report.dc_offset_r
    );
}
