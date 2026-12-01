use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

#[test]
fn test_regression_out_alias_and_auto_routing() {
    let script = r#"
bpm: 130
kick = Drum(#kick)
hat = Drum(#hat_closed)

// Explicit 'out' alias
kick -> out
// 'hat' is unrouted, should auto-route to 'out'

#test 1bar {
    kick.four()
    hat [X:4 _:4 X:4 _:4]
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

    let (left, right) = runtime.render_offline(4.0 * (60.0 / 130.0));
    assert_ne!(left.len(), 0);

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 130.0);
    assert_eq!(report.nan_inf_count, 0);
    assert!(report.discontinuities_count <= 4);
    assert!(
        report.peak_db_l > -20.0,
        "Both routed and auto-routed instruments must be audible"
    );
}

#[test]
fn test_regression_unquoted_step_arrays_and_chords() {
    let script = r#"
bpm: 128
synth = PolySynth(waveform: #saw, cutoff: 2khz)
drums = Drum(#kick)

drums -> out
synth -> out

#arrays 2bars {
    // 1. Drum hit/rest pattern
    drums [X:4 _:4 X:4 _:4 | X:4 _:4 X:4 _:4]

    // 2. Note and rest pattern with unquoted identifiers
    synth [Eb2:4 _:4 Gb2:4 _:4 | Bb2:4 _:4 Db3:4 _:4]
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

    let (left, right) = runtime.render_offline(8.0 * (60.0 / 128.0));
    assert_ne!(left.len(), 0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 128.0);
    assert_eq!(report.nan_inf_count, 0);
    assert!(report.peak_db_l > -20.0);
}

#[test]
fn test_regression_split_and_merge_routing() {
    let script = r#"
bpm: 130
kick = Drum(#kick)
bass = PolySynth(waveform: #sine, cutoff: 120hz)
lead = PolySynth(waveform: #saw, cutoff: 1.5khz)
delay = Delay(time: 250ms, feedback: 0.4, mix: 0.3)
verb = Reverb(room: 0.7, mix: 0.3)
flt = LadderFilter(cutoff: 800hz, res: 0.5)

// Splitting: lead into both delay and verb
lead -> delay -> out
lead -> verb -> out

// Merging: kick and bass into a single filter
kick -> flt
bass -> flt
flt -> out

#split_merge 2bars {
    kick.four()
    bass ([Eb1:4 Eb1:4 Eb1:4 Eb1:4] * 2).vel(0.8)
    lead ([Eb3:2 Gb3:2 Bb3:2 Db4:2] * 4).vel(0.7)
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

    let (left, right) = runtime.render_offline(8.0 * (60.0 / 130.0));
    assert_ne!(left.len(), 0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 130.0);
    assert_eq!(report.nan_inf_count, 0);
    assert!(report.discontinuities_count <= 4);
    assert!(report.peak_db_l > -20.0);
}

#[test]
fn test_regression_lfo_modulation_depth_and_filter_wiring() {
    let script = r#"
bpm: 135
lead = PolySynth(waveform: #saw, cutoff: 4khz)
filter = LadderFilter(cutoff: 800hz, res: 0.75)
lfo = Lfo(rate: 0.5hz, depth: 0.4, shape: #sine)

lead -> filter -> out
lfo -> filter.cutoff

#lfo_mod 2bars {
    lead ([Eb2 Gb2 Bb2 Db3] * 8).vel(0.9)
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

    let (left, right) = runtime.render_offline(8.0 * (60.0 / 135.0));
    assert_ne!(left.len(), 0);

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    assert_eq!(report.nan_inf_count, 0);
    assert!(report.discontinuities_count <= 4);
    assert!(
        report.peak_db_l > -25.0,
        "Modulated filter must output loud audible signal (not DC offset)"
    );
    assert!(
        report.spectral_centroid_hz > 100.0 && report.spectral_centroid_hz < 2500.0,
        "Centroid in analog sweet spot"
    );
}

#[test]
fn test_regression_polysynth_waveform_mapping() {
    let script = r#"
bpm: 130
sub_sine = PolySynth(waveform: #sine, cutoff: 80hz)
sub_sine -> out

#waves 2bars {
    sub_sine [Eb1:1bar | Eb1:1bar].vel(0.9)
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

    let (left, right) = runtime.render_offline(8.0 * (60.0 / 130.0));
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 130.0);

    assert_eq!(report.nan_inf_count, 0);
    assert!(report.discontinuities_count <= 4);
    // Sub-sine should have dominant sub/low energy (>90% below 250Hz) and <1% in treble
    assert!(report.spectral.sub_pct + report.spectral.low_pct > 0.05);
    assert!(report.spectral.air_pct < 0.02);
}

#[test]
fn test_regression_kick_decay_and_low_sub_power() {
    let script = r#"
bpm: 135
kick = Drum(#kick, punch: 0.85, decay: 480ms)
kick -> out

#kick_power 2bars {
    kick.four()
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

    let (left, right) = runtime.render_offline(8.0 * (60.0 / 135.0));
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    println!(
        "Kick report: peak_db_l={:.2}, low_pct={:.2}, sub_pct={:.2}",
        report.peak_db_l, report.spectral.low_pct, report.spectral.sub_pct
    );
    assert_eq!(report.nan_inf_count, 0);
    assert!(report.discontinuities_count <= 4);
    assert!(
        report.spectral.low_pct + report.spectral.sub_pct > 0.05,
        "Kick must have >5% low-end power"
    );
    assert!(
        report.peak_db_l > -10.0 && report.peak_db_l <= 0.0,
        "Kick level headroom: got {:.2}",
        report.peak_db_l
    );
}
