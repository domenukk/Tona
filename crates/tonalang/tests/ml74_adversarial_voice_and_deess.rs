//! Adversarial QA tests (`ML.74-D1`) for `Voice(gain:)`, `Voice(vibrato:)`, `.pitch_lock(...)`,
//! `mix {}` interaction, section `lead.gain` overrides, and `.de_ess(...)` parameter translation.

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph, compile, runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const RENDER_SECS: f32 = 2.0;
const SILENCE_PEAK_CEILING: f32 = 1e-6;
const EXPECTED_PLUS_6DB: f64 = 6.020_6;
const EXPECTED_PLUS_12DB: f64 = 12.041_2;
const EXPECTED_MINUS_6DB: f64 = -6.020_6;
const GAIN_DB_TOLERANCE: f64 = 0.75;
const PITCH_LOCK_GAIN_DB_TOLERANCE: f64 = 1.0;
const EXPECTED_DE_ESS_THRESH_DB: f32 = -45.0;

fn render_stereo_stats(script: &str) -> (f32, f64) {
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "Expected zero compile diagnostics, got: {:?}\nScript:\n{script}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("clean compile must emit graph");
    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);
    runtime.play();

    let frames = (SAMPLE_RATE_HZ * RENDER_SECS) as usize;
    let (left, right) = runtime.process_block(frames);
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(l.is_finite() && r.is_finite(), "non-finite rendered sample");
        peak = peak.max(l.abs()).max(r.abs());
        sum_sq += f64::midpoint(f64::from(l).powi(2), f64::from(r).powi(2));
    }
    let rms = (sum_sq / (frames.max(1) as f64)).sqrt();
    let rms_db = if rms > 1e-12 {
        20.0 * rms.log10()
    } else {
        -240.0
    };
    (peak, rms_db)
}

fn assert_compile_error_mentions(script: &str, needle: &str) {
    let res = compile(script);
    assert!(
        res.graph.is_none(),
        "Expected compile failure (graph == None) for:\n{script}\ndiagnostics: {:?}",
        res.diagnostics
    );
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains(needle)),
        "Expected error diagnostic containing '{needle}' for:\n{script}\ngot: {:?}",
        res.diagnostics
    );
}

#[test]
fn voice_gain_exact_linear_and_db_boundaries() {
    for zero_spelling in ["0", "0.0"] {
        let script = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nlead = Voice(voice: #nova, model: #formant, gain: {zero_spelling})\n#v 1bar {{\n    lead [C4@0.4:4 E4@0.4:4 G4@0.4:4 C5@0.4:4]\n        \"la la la la\"\n}}\n"
        );
        let (peak, _) = render_stereo_stats(&script);
        assert!(
            peak <= SILENCE_PEAK_CEILING,
            "Voice(gain: {zero_spelling}) must render silence, got peak={peak}"
        );
    }

    let make_voice = |gain_lit: &str| {
        format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nlead = Voice(voice: #nova, model: #formant, gain: {gain_lit})\n#v 1bar {{\n    lead [C4@0.15:4 E4@0.15:4 G4@0.15:4 C5@0.15:4]\n        \"la la la la\"\n}}\n"
        )
    };
    let (_, db_unity) = render_stereo_stats(&make_voice("1.0"));
    let (peak_four, db_four) = render_stereo_stats(&make_voice("4.0"));
    let (_, db_zero_db) = render_stereo_stats(&make_voice("0db"));
    let (_, db_plus_12_db) = render_stereo_stats(&make_voice("+12db"));
    let (_, db_minus_6_db) = render_stereo_stats(&make_voice("-6db"));

    assert!(
        peak_four < 0.99,
        "Test fixture velocity @0.15 should avoid hard clipping at gain 4.0, peak={peak_four}"
    );
    let delta_four = db_four - db_unity;
    assert!(
        (delta_four - EXPECTED_PLUS_12DB).abs() <= GAIN_DB_TOLERANCE,
        "Voice(gain: 4.0) vs 1.0 expected +{EXPECTED_PLUS_12DB:.2} dB, got {delta_four:+.2} dB"
    );
    let delta_plus_12 = db_plus_12_db - db_zero_db;
    assert!(
        (delta_plus_12 - 12.0).abs() <= GAIN_DB_TOLERANCE,
        "Voice(gain: +12db) vs 0db expected +12.0 dB, got {delta_plus_12:+.2} dB"
    );
    let delta_minus_6 = db_minus_6_db - db_zero_db;
    assert!(
        (delta_minus_6 - EXPECTED_MINUS_6DB).abs() <= GAIN_DB_TOLERANCE,
        "Voice(gain: -6db) vs 0db expected {EXPECTED_MINUS_6DB:.2} dB, got {delta_minus_6:+.2} dB"
    );

    assert_compile_error_mentions(
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, gain: 4.0001)\nlead [C4:4 _ _ _]\n",
        "gain",
    );
    assert_compile_error_mentions(
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, gain: +12.1db)\nlead [C4:4 _ _ _]\n",
        "gain",
    );
    assert_compile_error_mentions(
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, gain: -0.0001)\nlead [C4:4 _ _ _]\n",
        "gain",
    );
}

#[test]
fn voice_vibrato_exact_boundaries_zero_two_and_two_point_zero_one() {
    for valid_vib in ["0.0", "2.0"] {
        let script = format!(
            "bpm: 120\nlead = Voice(voice: #nova, model: #formant, vibrato: {valid_vib})\nlead [C4:4 _ _ _]\n"
        );
        let res = compile(&script);
        assert!(
            res.diagnostics.is_empty() && res.graph.is_some(),
            "Voice(vibrato: {valid_vib}) must compile cleanly, got: {:?}",
            res.diagnostics
        );
    }

    assert_compile_error_mentions(
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, vibrato: 2.01)\nlead [C4:4 _ _ _]\n",
        "vibrato",
    );
    assert_compile_error_mentions(
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, vibrato: -0.01)\nlead [C4:4 _ _ _]\n",
        "vibrato",
    );
}

#[test]
fn voice_gain_with_pitch_lock_and_mix_row_applies_gain_once() {
    let pl_one = "\
bpm: 120
root: C4
scale: #major
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 1.0).pitch_lock(#scale)
#v 1bar {
    lead [C4@0.15:4 E4@0.15:4 G4@0.15:4 C5@0.15:4]
        \"la la la la\"
}
";
    let pl_two = "\
bpm: 120
root: C4
scale: #major
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 2.0).pitch_lock(#scale)
#v 1bar {
    lead [C4@0.15:4 E4@0.15:4 G4@0.15:4 C5@0.15:4]
        \"la la la la\"
}
";
    let (_, db_pl_one) = render_stereo_stats(pl_one);
    let (_, db_pl_two) = render_stereo_stats(pl_two);
    let pl_delta = db_pl_two - db_pl_one;
    assert!(
        (pl_delta - EXPECTED_PLUS_6DB).abs() <= PITCH_LOCK_GAIN_DB_TOLERANCE,
        "Voice(gain: 2.0).pitch_lock(#scale) must apply +6.02 dB exactly once (not 0 dB or +12 dB), got {pl_delta:+.2} dB"
    );

    let mix_compensated = "\
bpm: 120
root: C4
scale: #major
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 2.0).pitch_lock(#scale)
mix {
    lead -6db
}
#v 1bar {
    lead [C4@0.15:4 E4@0.15:4 G4@0.15:4 C5@0.15:4]
        \"la la la la\"
}
";
    let mix_unity = "\
bpm: 120
root: C4
scale: #major
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 1.0).pitch_lock(#scale)
mix {
    lead 0db
}
#v 1bar {
    lead [C4@0.15:4 E4@0.15:4 G4@0.15:4 C5@0.15:4]
        \"la la la la\"
}
";
    let (_, db_comp) = render_stereo_stats(mix_compensated);
    let (_, db_unit) = render_stereo_stats(mix_unity);
    assert!(
        (db_comp - db_unit).abs() <= GAIN_DB_TOLERANCE,
        "Voice(gain: 2.0) + mix {{ lead -6db }} must cancel back to unity ({db_unit:.2} dB), got {db_comp:.2} dB"
    );
}

#[test]
fn voice_gain_section_assignment_overrides_post_gain_cleanly() {
    let direct_half = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 0.5)
#v 1bar {
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"la la la la\"
}
";
    let overridden_half = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 2.0)
#v 1bar {
    lead.gain = 0.5
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"la la la la\"
}
";
    let (_, db_direct) = render_stereo_stats(direct_half);
    let (_, db_overridden) = render_stereo_stats(overridden_half);
    assert!(
        (db_overridden - db_direct).abs() <= GAIN_DB_TOLERANCE,
        "`lead.gain = 0.5` in section on `Voice(gain: 2.0)` must set effective gain to 0.5 ({db_direct:.2} dB) instead of multiplying 2.0 * 0.5 = 1.0 (got {db_overridden:.2} dB)"
    );
}

#[test]
fn de_ess_thresh_alias_in_tona_translates_to_engine_threshold() {
    let script = "\
bpm: 120
lead = Saw().de_ess(thresh: -45db, ratio: 10)
lead [C4:4 _ _ _]
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "`.de_ess(thresh: -45db)` is accepted by strict_diagnostics with 0 diagnostics, got: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let (serialized, _) = compile_to_serialized_graph(&graph);
    let de_esser = serialized
        .nodes
        .values()
        .find(|n| n.module_type == "DeEsser")
        .expect("serialized graph must contain DeEsser node");
    let thresh_val = de_esser.parameters.get("threshold").copied();
    assert_eq!(
        thresh_val,
        Some(EXPECTED_DE_ESS_THRESH_DB),
        "`.de_ess(thresh: -45db)` compiled without diagnostics but failed to populate `DeEsser.threshold` (params: {:?})",
        de_esser.parameters
    );
}
