//! `ML.74-B` Task 1: `Voice(gain:)` above `1.0` linear (and dB literals) plus compile-time range
//! diagnostics for out-of-range `Voice(gain:)` and `Voice(vibrato:)`.

use tonalang::{compile, runtime::AudioRuntime, types::constants::SEVERITY_ERROR};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const RENDER_DURATION_SECS: f32 = 2.0;
const MIN_EXPECTED_GAIN_DELTA_DB: f64 = 5.0;
const MIN_AUDIBLE_RMS: f64 = 1e-4;

fn render_rms_db(script: &str) -> f64 {
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}\nScript:\n{script}",
        compiled.diagnostics
    );
    let graph = compiled
        .graph
        .expect("Script with zero diagnostics must produce a graph");

    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);
    runtime.play();

    let total_frames = (SAMPLE_RATE_HZ * RENDER_DURATION_SECS) as usize;
    let (left, right) = runtime.process_block(total_frames);
    let mut sum_sq = 0.0_f64;
    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(l.is_finite() && r.is_finite(), "Non-finite rendered sample");
        let energy = f64::midpoint(f64::from(l).powi(2), f64::from(r).powi(2));
        sum_sq += energy;
    }
    let rms = (sum_sq / (total_frames.max(1) as f64)).sqrt();
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "Expected audible Voice render, got RMS={rms}"
    );
    20.0 * rms.log10()
}

#[test]
fn voice_gain_two_renders_at_least_five_db_louder_than_gain_one() {
    let script_gain_one = r#"
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 1.0)
#verse 1bar {
    lead [C4@0.5:4 E4@0.5:4 G4@0.5:4 C5@0.5:4]
        "la la la la"
}
"#;
    let script_gain_two = r#"
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 2.0)
#verse 1bar {
    lead [C4@0.5:4 E4@0.5:4 G4@0.5:4 C5@0.5:4]
        "la la la la"
}
"#;
    let db_one = render_rms_db(script_gain_one);
    let db_two = render_rms_db(script_gain_two);
    let delta_db = db_two - db_one;
    assert!(
        delta_db >= MIN_EXPECTED_GAIN_DELTA_DB,
        "Expected Voice(gain: 2.0) to render >= {MIN_EXPECTED_GAIN_DELTA_DB:.1} dB louder than Voice(gain: 1.0), got {delta_db:.2} dB (db_one={db_one:.2}, db_two={db_two:.2})"
    );

    let graph_two = compile(script_gain_two)
        .graph
        .expect("Voice(gain: 2.0) compiles");
    let lead_sampler = graph_two
        .nodes
        .get("lead")
        .expect("root Sampler node `lead` exists");
    let sampler_gain = lead_sampler
        .params
        .get("gain")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(1.0);
    assert!(
        sampler_gain <= 1.0,
        "Sampler node `lead` must not receive out-of-port-range gain > 1.0 (got {sampler_gain}); gain > 1.0 belongs on a post-gain stage or rendered PCM"
    );
}

#[test]
fn voice_positive_decibel_gain_renders_louder_than_zero_db() {
    let script_zero_db = r#"
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, vowel: #aah, gain: 0db)
lead [C4@0.5:4 E4@0.5:4 G4@0.5:4 C5@0.5:4]
"#;
    let script_plus_six_db = r#"
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, vowel: #aah, gain: +6db)
lead [C4@0.5:4 E4@0.5:4 G4@0.5:4 C5@0.5:4]
"#;
    let db_zero = render_rms_db(script_zero_db);
    let db_plus_six = render_rms_db(script_plus_six_db);
    let delta_db = db_plus_six - db_zero;
    assert!(
        delta_db >= MIN_EXPECTED_GAIN_DELTA_DB,
        "Expected Voice(gain: +6db) to render >= {MIN_EXPECTED_GAIN_DELTA_DB:.1} dB louder than Voice(gain: 0db), got {delta_db:.2} dB"
    );
}

#[test]
fn voice_out_of_range_gain_and_vibrato_emit_compile_errors() {
    let bad_gain_high =
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, gain: 5.0)\nlead [C4:4 _ _ _]\n";
    let res_gain_high = compile(bad_gain_high);
    assert!(
        res_gain_high.graph.is_none()
            && res_gain_high
                .diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("gain")),
        "Expected out-of-range Voice(gain: 5.0) error diagnostic, got: {:?}",
        res_gain_high.diagnostics
    );

    let bad_gain_neg =
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, gain: -0.5)\nlead [C4:4 _ _ _]\n";
    let res_gain_neg = compile(bad_gain_neg);
    assert!(
        res_gain_neg.graph.is_none()
            && res_gain_neg
                .diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("gain")),
        "Expected negative unitless Voice(gain: -0.5) error diagnostic, got: {:?}",
        res_gain_neg.diagnostics
    );

    let bad_vib_high =
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, vibrato: 2.5)\nlead [C4:4 _ _ _]\n";
    let res_vib_high = compile(bad_vib_high);
    assert!(
        res_vib_high.graph.is_none()
            && res_vib_high
                .diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("vibrato")),
        "Expected Voice(vibrato: 2.5) > 2.0 semitones error diagnostic, got: {:?}",
        res_vib_high.diagnostics
    );

    let bad_vib_neg =
        "bpm: 120\nlead = Voice(voice: #nova, model: #formant, vibrato: -0.2)\nlead [C4:4 _ _ _]\n";
    let res_vib_neg = compile(bad_vib_neg);
    assert!(
        res_vib_neg.graph.is_none()
            && res_vib_neg
                .diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("vibrato")),
        "Expected negative Voice(vibrato: -0.2) error diagnostic, got: {:?}",
        res_vib_neg.diagnostics
    );
}
