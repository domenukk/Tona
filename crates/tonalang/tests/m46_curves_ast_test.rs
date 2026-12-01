//! Gate R Integration Tests for M4.6: Interactive Filter Response, Parametric EQ Curve,
//! and ADSR Envelope displays bound to real AST nodes (`SPEC.md` §9, `instruments_fx_audio.md` §B.2).

use tonalang::{
    compile,
    lens::curves::{
        EqBandId, extract_track_adsr_lens, extract_track_eq_lens, extract_track_filter_lens,
        update_track_adsr, update_track_eq_band, update_track_filter,
    },
};

#[test]
fn test_dragging_band1_edits_eq_in_place() {
    let source = r#"bpm: 128
lead = Saw().eq(low: 0db, low_freq: 100hz, high: 0db, high_freq: 8khz)
lead [C4 E4 G4 B4]
"#;

    let res = update_track_eq_band(source, "lead", EqBandId::Low, Some(120.0), Some(3.0), None)
        .expect("Failed to update track eq band 1");

    // Must edit low gain and low freq in place on lead
    assert!(
        res.new_source.contains("low: +3db"),
        "Expected 'low: +3db' in new source, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source.contains("low_freq: 120hz"),
        "Expected 'low_freq: 120hz' in new source, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source.contains(".eq("),
        "Expected .eq(...) method chain on lead"
    );

    // CRITICAL: Never emit broken phantom-synth generator `${track}_eq.band1`
    assert!(
        !res.new_source.contains("lead_eq"),
        "Must NOT emit broken lead_eq phantom synth generator"
    );
    assert!(
        !res.new_source.contains(".band1("),
        "Must NOT emit broken .band1( method call"
    );

    // Verify compiles cleanly with zero diagnostics
    let comp = compile(&res.new_source);
    assert!(
        comp.diagnostics.is_empty(),
        "Diagnostics after eq update: {:?}",
        comp.diagnostics
    );
}

#[test]
fn test_dragging_band1_inserts_eq_if_not_present() {
    let source = r#"bpm: 128
lead = Saw()
lead [C4 E4]
"#;

    let res = update_track_eq_band(source, "lead", EqBandId::Low, Some(120.0), Some(3.0), None)
        .expect("Failed to insert track eq band 1");

    assert!(
        res.new_source.contains("lead = Saw().eq("),
        "Expected inserted .eq(...) on lead chain, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source.contains("low: +3db"),
        "Expected 'low: +3db' in inserted eq call"
    );
    assert!(
        res.new_source.contains("low_freq: 120hz"),
        "Expected 'low_freq: 120hz' in inserted eq call"
    );

    let comp = compile(&res.new_source);
    assert!(
        comp.diagnostics.is_empty(),
        "Diagnostics after inserting eq: {:?}",
        comp.diagnostics
    );
}

#[test]
fn test_adjusting_filter_curve_updates_cutoff_and_resonance_on_lpf() {
    let source = r#"bpm: 128
lead = Saw().lpf(cutoff: 800hz, res: 0.4)
lead [C4 G4]
"#;

    let res = update_track_filter(source, "lead", Some(1200.0), Some(0.7))
        .expect("Failed to update filter cutoff and resonance");

    assert!(
        res.new_source.contains("cutoff: 1.2khz"),
        "Expected 'cutoff: 1.2khz' in new source, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source.contains("res: 0.7"),
        "Expected canonical 'res: 0.7' (SPEC Appendix B) in new source, got:\n{}",
        res.new_source
    );

    let comp = compile(&res.new_source);
    assert!(
        comp.diagnostics.is_empty(),
        "Diagnostics after filter update: {:?}",
        comp.diagnostics
    );
}

#[test]
fn test_adjusting_filter_curve_inserts_lpf_if_not_present() {
    let source = r#"bpm: 128
lead = Saw()
lead [C4]
"#;

    let res = update_track_filter(source, "lead", Some(1200.0), Some(0.7))
        .expect("Failed to insert filter on lead");

    assert!(
        res.new_source.contains("lead = Saw().lpf("),
        "Expected inserted .lpf(...) on lead, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source.contains("cutoff: 1.2khz"),
        "Expected 'cutoff: 1.2khz' in inserted lpf"
    );
    assert!(
        res.new_source.contains("res: 0.7"),
        "Expected canonical 'res: 0.7' (SPEC Appendix B) in inserted lpf:\n{}",
        res.new_source
    );

    let comp = compile(&res.new_source);
    assert!(
        comp.diagnostics.is_empty(),
        "Diagnostics after inserting lpf: {:?}",
        comp.diagnostics
    );
}

#[test]
fn test_adjusting_adsr_handles_updates_attack_on_saw() {
    let source = r#"bpm: 128
lead = Saw(attack: 10ms, decay: 200ms, sustain: 0.7, release: 300ms)
lead [C4 E4 G4]
"#;

    let res = update_track_adsr(source, "lead", Some(20.0), None, None, None)
        .expect("Failed to update adsr attack");

    assert!(
        res.new_source.contains("attack: 20ms"),
        "Expected 'attack: 20ms' in new source, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source.contains("decay: 200ms"),
        "Expected decay: 200ms preserved"
    );
    assert!(
        res.new_source.contains("sustain: 0.7"),
        "Expected sustain: 0.7 preserved"
    );
    assert!(
        res.new_source.contains("release: 300ms"),
        "Expected release: 300ms preserved"
    );

    let comp = compile(&res.new_source);
    assert!(
        comp.diagnostics.is_empty(),
        "Diagnostics after adsr attack update: {:?}",
        comp.diagnostics
    );
}

#[test]
fn test_extract_curves_lenses() {
    let source = r#"bpm: 128
lead = Saw(attack: 15ms, decay: 250ms, sustain: 0.6, release: 400ms).lpf(cutoff: 1.5khz, resonance: 0.65).eq(low: +2db, low_freq: 110hz, mid1: -3db, mid1_freq: 750hz, mid2: +1.5db, mid2_freq: 3khz, high: -2db, high_freq: 9khz)
lead [C4]
"#;

    let eq_lens = extract_track_eq_lens(source, "lead").expect("Expected track eq lens");
    assert_eq!(eq_lens.track_id, "lead");
    assert_eq!(eq_lens.bands.len(), 4);
    assert!((eq_lens.bands[0].gain_db - 2.0).abs() < 1e-4);
    assert!((eq_lens.bands[0].freq_hz - 110.0).abs() < 1e-4);
    assert!((eq_lens.bands[1].gain_db - -3.0).abs() < 1e-4);
    assert!((eq_lens.bands[1].freq_hz - 750.0).abs() < 1e-4);
    assert!((eq_lens.bands[2].gain_db - 1.5).abs() < 1e-4);
    assert!((eq_lens.bands[2].freq_hz - 3000.0).abs() < 1e-4);
    assert!((eq_lens.bands[3].gain_db - -2.0).abs() < 1e-4);
    assert!((eq_lens.bands[3].freq_hz - 9000.0).abs() < 1e-4);

    let filter_lens =
        extract_track_filter_lens(source, "lead").expect("Expected track filter lens");
    assert_eq!(filter_lens.track_id, "lead");
    assert_eq!(filter_lens.filter_type, "lpf");
    assert!((filter_lens.cutoff_hz - 1500.0).abs() < 1e-4);
    assert!((filter_lens.resonance - 0.65).abs() < 1e-4);

    let adsr_lens = extract_track_adsr_lens(source, "lead").expect("Expected track adsr lens");
    assert_eq!(adsr_lens.track_id, "lead");
    assert!((adsr_lens.attack_ms - 15.0).abs() < 1e-4);
    assert!((adsr_lens.decay_ms - 250.0).abs() < 1e-4);
    assert!((adsr_lens.sustain - 0.6).abs() < 1e-4);
    assert!((adsr_lens.release_ms - 400.0).abs() < 1e-4);
}
