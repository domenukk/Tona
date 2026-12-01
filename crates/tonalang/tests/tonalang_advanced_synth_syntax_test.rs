use tonalang::{
    analysis::AudioAnalyzer,
    compile,
    runtime::AudioRuntime,
    types::constants::{MODULE_LADDER_FILTER, PARAM_CUTOFF, PARAM_VOICES, SEVERITY_ERROR},
};

#[test]
fn test_custom_synth_voice_definition_and_instantiation() {
    let script = r"
bpm: 130
root: F#1
scale: #minor

preset AcidVoice(co = 800hz, res = 0.75, drive = 2.0) = PolySynth(voices: 1, waveform: #saw).lpf(co, res: res, type: #ladder).overdrive(drive: drive)

acid1 = AcidVoice(co: 1.2khz, res: 0.85, drive: 3.5)
acid1 [F#2 _ F#3 _  G2 _ F#2->A2 _]
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    assert!(graph.nodes.contains_key("acid1"));
    assert!(
        !graph.events.is_empty(),
        "Note events must be generated for custom synth"
    );

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(2.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 130.0);

    assert_eq!(report.nan_inf_count, 0, "No NaN or Inf in audio render");
    assert!(
        report.rms_db_l > -90.0,
        "Custom synth must produce audible energy (got {:.1} dBFS)",
        report.rms_db_l
    );
}

#[test]
fn test_overdrive_drive_below_unity_emits_severity_error() {
    let direct_chain_script = r"
bpm: 130
root: F#1
scale: #minor

acid = PolySynth(voices: 1, waveform: #saw).lpf(800hz, res: 0.75, type: #ladder).overdrive(drive: 0.3)
acid [F#2 _ F#3 _]
";
    let direct_res = compile(direct_chain_script);
    assert!(
        direct_res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_ERROR
                && d.message.contains("drive")
                && d.message.contains("1..=20")
        }),
        "Direct .overdrive(drive: 0.3) must emit SEVERITY_ERROR for [1.0, 20.0] bounds, got: {:?}",
        direct_res.diagnostics
    );

    let preset_stage_override_script = r"
bpm: 130
root: F#1
scale: #minor

preset AcidVoice(co = 800hz, res = 0.75, drive = 2.0) = PolySynth(voices: 1, waveform: #saw).lpf(co, res: res, type: #ladder).overdrive(drive: drive)

acid1 = AcidVoice(overdrive.drive: 0.3)
acid1 [F#2 _ F#3 _]
";
    let stage_res = compile(preset_stage_override_script);
    assert!(
        stage_res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_ERROR
                && d.message.contains("drive")
                && d.message.contains("1..=20")
        }),
        "Preset stage override AcidVoice(overdrive.drive: 0.3) must emit SEVERITY_ERROR for [1.0, 20.0] bounds, got: {:?}",
        stage_res.diagnostics
    );
}

/// Parameterized `preset` definition whose formal parameters (`co`, `res`) only feed its body's filter.
const ACID_VOICE_DEFINITION: &str = r"
preset AcidVoice(co = 800hz, res = 0.75) = PolySynth(voices: 1, waveform: #saw).lpf(co, res: res, type: #ladder)
";
/// Formal parameter of [`ACID_VOICE_DEFINITION`] that is not a parameter of any module.
const ACID_VOICE_FORMAL_PARAM: &str = "co";

/// Compiles [`ACID_VOICE_DEFINITION`] plus `instantiation` (binding `acid`) and asserts the formal
/// `co` bound the body's filter cutoff to `bound_cutoff_hz` without reaching the root module,
/// while the non-formal `voices` argument overrode the root with `root_voices`.
fn assert_formal_params_stay_in_the_body(
    instantiation: &str,
    bound_cutoff_hz: f64,
    root_voices: f64,
) {
    let script = format!("{ACID_VOICE_DEFINITION}\n{instantiation}\nacid [F#2 _ F#3 _]\n");
    let res = compile(&script);
    assert!(
        res.diagnostics.is_empty(),
        "`{instantiation}` diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let root = &graph.nodes["acid"].params;
    assert!(
        !root.contains_key(ACID_VOICE_FORMAL_PARAM),
        "`{instantiation}`: formal parameter leaked onto the root module: {root:?}"
    );
    assert_eq!(
        root.get(PARAM_VOICES).and_then(|v| v.as_f64()),
        Some(root_voices),
        "`{instantiation}`: a non-formal argument must override the root: {root:?}"
    );
    let filter_cutoff = graph
        .nodes
        .values()
        .find(|node| node.module_type == MODULE_LADDER_FILTER)
        .and_then(|node| node.params.get(PARAM_CUTOFF))
        .and_then(|v| v.as_f64());
    assert_eq!(
        filter_cutoff,
        Some(bound_cutoff_hz),
        "`{instantiation}`: the formal `co` must bind the body's filter cutoff"
    );
}

#[test]
fn test_custom_synth_call_form_keeps_formal_params_off_the_root_module() {
    assert_formal_params_stay_in_the_body("acid = AcidVoice(co: 1.2khz, voices: 3)", 1200.0, 3.0);
}

#[test]
fn test_custom_synth_brace_form_keeps_formal_params_off_the_root_module() {
    assert_formal_params_stay_in_the_body("acid = AcidVoice { co: 900hz, voices: 2 }", 900.0, 2.0);
}

#[test]
fn test_step_parameter_locks_and_audio_render() {
    let script = r"
bpm: 128
root: C2
scale: #minor

lead = PolySynth(voices: 2, waveform: #saw, cutoff: 1khz)

lead [C2@0.6(cutoff: 400hz) _ Eb2@0.95(cutoff: 2.4khz) _  G2@0.7(cutoff: 800hz) _ Bb2@1(cutoff: 4.5khz) _]
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    let p_locked_count = graph
        .events
        .iter()
        .filter(|e| e.params.contains_key("cutoff"))
        .count();

    assert!(
        p_locked_count >= 4,
        "Must have parameter-locked cutoff values"
    );

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(2.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 128.0);

    assert_eq!(report.nan_inf_count, 0);
    assert!(
        report.rms_db_l > -90.0,
        "P-locked notes must produce clean audio output (got {:.1} dBFS)",
        report.rms_db_l
    );
}

#[test]
fn test_closure_lambdas_and_pattern_transforms() {
    let script = r"
bpm: 120
root: D2
scale: #dorian

lead = PolySynth(voices: 4, waveform: #saw, cutoff: 2khz)

base_motif = [D2 F2 G2 A2 C3 D3]
filtered = base_motif.filter(n => n >= G2)
transformed = filtered.map_velocity((idx, vel) => vel * 0.8)

lead transformed
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    assert!(
        !graph.events.is_empty(),
        "Events should be generated from transformed motif"
    );

    for ev in &graph.events {
        if ev.event_type == "note_on" && ev.target_id == "lead" {
            let midi = ev
                .params
                .get("note")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            assert!(
                midi >= 43.0,
                "Filtered notes on lead must be >= G2 (MIDI 43), got {midi}"
            );
        }
    }
}

#[test]
fn test_stochastic_generative_notation_and_probabilistic_triggers() {
    let script = r"
bpm: 135
root: A1
scale: #minor

acid = PolySynth(voices: 1, waveform: #square, cutoff: 1.5khz)

gen_notes = [A1?0.9 _ C2?0.7 _  choose(D2, E2, G2) _ rand(55.0, 70.0) _]

acid gen_notes
";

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

    let (left, right) = runtime.render_offline(2.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    assert_eq!(report.nan_inf_count, 0);
    assert!(
        report.rms_db_l > -90.0,
        "Generative stochastic pattern must render audible sound"
    );
}

#[test]
fn test_polyphonic_pattern_stacking() {
    let script = r"
bpm: 124
root: G1
scale: #minor

synth_bus = PolySynth(voices: 8, waveform: #saw, cutoff: 3khz)

bass_line = [G1:2 _:2 Bb1:2 _:2]
lead_line = [G3:1 D3:1 F3:1 Bb3:1]
stacked = (bass_line | lead_line)

synth_bus stacked
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    // Both bass (MIDI 31/34) and lead (MIDI 55/58/62/67) events must be scheduled
    let midis: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .filter_map(|e| e.params.get("note").and_then(|v| v.as_f64()))
        .collect();

    assert!(
        midis.iter().any(|&m| m < 40.0),
        "Stack must contain bass notes < 40"
    );
    assert!(
        midis.iter().any(|&m| m > 50.0),
        "Stack must contain lead notes > 50"
    );
}

#[test]
fn test_sampler_slice_transforms() {
    let script = r#"
bpm: 140
drums = Sample("drum_break_120bpm.wav").slice(8)

drums [1 2(pitch: +5semitones) 3(pitch: -7semitones) 4.rev 5:2@0.8]
"#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    assert!(
        !graph.events.is_empty(),
        "Slice transform events must be generated"
    );
    let has_pitch_shifted = graph
        .events
        .iter()
        .any(|e| e.params.contains_key("pitch") || e.params.contains_key("pitch_shift"));
    let has_reversed = graph
        .events
        .iter()
        .any(|e| e.params.get("reverse").and_then(|v| v.as_bool()) == Some(true));

    assert!(
        has_pitch_shifted,
        "Pitch-shifted slice event must be scheduled"
    );
    assert!(has_reversed, "Reversed slice event must be scheduled");
}

#[test]
fn test_in_memory_resampling_workflow() {
    let script = r"
bpm: 120
root: C2
scale: #minor

sub_synth = PolySynth(voices: 2, waveform: #saw, cutoff: 1.8khz).delay(time: 3/16, feedback: 0.5)

#src 1bar {
    sub_synth [C2 _ Eb2 _  G2 _ C3 _]
}

frozen_loop = Sample(resample(sub_synth, section: #src, dur: 1bar), slices: 8)

#drop 1bar {
    frozen_loop [0 _ _ _  1 _ _ _]
}

song {
    #drop
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    // Must provision Sampler node for resampled buffer
    assert!(graph.nodes.contains_key("frozen_loop"));
    let sampler_node = graph.nodes.get("frozen_loop").unwrap();
    assert_eq!(sampler_node.module_type, "Sampler");
}

#[test]
fn test_shorthand_parameter_aliases_and_step_locks() {
    let script = r"
bpm: 130
root: F1
scale: #minor

kick       = Drum(#kick, decay: 380ms, punch: 0.95)
synth_lead = PolySynth(voices: 2, waveform: #saw, cutoff: 1.4khz, res: 0.7, decay: 250ms, attack: 10ms, sustain: 0.2, release: 180ms)

kick [x(decay: 450ms) _ x(decay: 120ms) x(decay: 300ms)]
synth_lead [F1(cutoff: 600hz, decay: 180ms) _ Ab1(cutoff: 2.8khz, decay: 400ms) _]
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    assert!(graph.nodes.contains_key("kick"));
    assert!(graph.nodes.contains_key("synth_lead"));

    let p_locked_count = graph
        .events
        .iter()
        .filter(|e| e.params.contains_key("decay") || e.params.contains_key("cutoff"))
        .count();

    assert!(
        p_locked_count >= 4,
        "Must have p-locked events with shorthand parameters"
    );

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(2.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 130.0);

    assert_eq!(report.nan_inf_count, 0);
    assert!(
        report.rms_db_l > -90.0,
        "Audio with shorthand parameter locks must render cleanly"
    );
}
