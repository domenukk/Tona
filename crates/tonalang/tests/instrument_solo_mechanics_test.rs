use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};
use tonalang_test_support as common;

#[test]
fn test_solo_kick_mechanics_and_sub_weight() {
    let script = r"
bpm: 135
kick = Drum(#kick, punch: 0.85, decay: 450ms)
kick_tape = Distortion(#tape, drive: 0.25)
kick -> kick_tape -> out

#kick_solo 4bars {
    kick.four()
}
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

    let (left, right) = runtime.render_offline(4.0 * (60.0 / 135.0) * 4.0); // 4 bars = 7.11s
    assert_ne!(left.len(), 0);

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    println!("\n--- SOLO KICK AUDIT ---");
    println!(
        "Peak: {:.2} dBFS | True Peak: {:.2} dBFS",
        report.peak_db_l, report.true_peak_db_l
    );
    println!(
        "Spectral Low (60-250Hz): {:.1}%",
        report.spectral.low_pct * 100.0
    );
    println!(
        "Spectral Sub (20-60Hz): {:.1}%",
        report.spectral.sub_pct * 100.0
    );
    println!("Discontinuities: {}", report.discontinuities_count);

    assert_eq!(report.nan_inf_count, 0, "No NaNs");
    assert!(
        report.discontinuities_count <= 4,
        "Too many clicks: {}",
        report.discontinuities_count
    );
    assert!(
        report.peak_db_l > -12.0 && report.peak_db_l <= 0.0,
        "Kick level optimal for headroom"
    );
    assert!(
        report.spectral.sub_pct + report.spectral.low_pct > 0.05,
        "Kick must have low-end power"
    );
}

#[test]
fn test_solo_sub_rumble_spectral_cleanliness() {
    let script = r"
bpm: 135
sub_rumble = PolySynth(waveform: #sine, cutoff: 85hz, attack: 5ms, decay: 180ms, sustain: 0.85, release: 60ms)
sub_rumble -> out

#sub_solo 4bars {
    sub_rumble [Eb1:4 Eb1:4 Eb1:4 Eb1:4].vel(1.0)
}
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

    let (left, right) = runtime.render_offline(4.0 * (60.0 / 135.0) * 4.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    println!("\n--- SOLO SUB RUMBLE AUDIT ---");
    println!("Peak: {:.2} dBFS", report.peak_db_l);
    println!(
        "Sub (20-60Hz): {:.1}% | Low (60-250Hz): {:.1}%",
        report.spectral.sub_pct * 100.0,
        report.spectral.low_pct * 100.0
    );
    println!(
        "High (1-4kHz): {:.1}% | Air (10-20kHz): {:.1}%",
        report.spectral.high_pct * 100.0,
        report.spectral.air_pct * 100.0
    );

    assert_eq!(report.nan_inf_count, 0);
    assert_eq!(report.discontinuities_count, 0);
    // Sub-bass should have virtually 0 energy in the high treble (no ringtone buzz)
    assert!(
        report.spectral.air_pct < 0.05,
        "Sub must not contain high-frequency noise"
    );
}

#[test]
fn test_solo_acid_303_filter_resonance_and_lfo() {
    let script = r"
bpm: 135
acid = PolySynth(waveform: #saw, cutoff: 4khz, attack: 2ms, decay: 140ms, sustain: 0.1, release: 50ms)
moog = LadderFilter(cutoff: 900hz, res: 0.78, drive: 0.28)
lfo = Lfo(rate: 0.25hz, depth: 0.35, shape: #sine)

acid -> moog -> out
lfo -> moog.cutoff

#acid_solo 4bars {
    acid [Eb2 Eb2 Gb2 Eb2  Bb2 Db3 C3 Bb2].vel(0.9)
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let mut graph = res.graph.expect("Compiled graph");
    // Measure the acid filter/LFO spectral behavior on the DRY (pre-M2) topology:
    // the default reverb/delay sends otherwise shift the spectral centroid.
    common::strip_default_chain(&mut graph);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0 * (60.0 / 135.0) * 4.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    println!("\n--- SOLO ACID 303 AUDIT ---");
    println!(
        "Peak: {:.2} dBFS | Centroid: {:.1} Hz",
        report.peak_db_l, report.spectral_centroid_hz
    );
    println!(
        "Mid (250-1000Hz): {:.1}% | High-Mid (1-4kHz): {:.1}%",
        report.spectral.mid_pct * 100.0,
        report.spectral.high_pct * 100.0
    );

    assert_eq!(report.nan_inf_count, 0);
    assert_eq!(report.discontinuities_count, 0);
    assert!(
        report.spectral_centroid_hz > 100.0 && report.spectral_centroid_hz < 2500.0,
        "Acid cutoff sweet spot"
    );
}

#[test]
fn test_solo_dub_chords_space_and_delays() {
    let script = r"
bpm: 135
dub_stab = PolySynth(waveform: #saw, cutoff: 850hz, res: 0.5, attack: 6ms, decay: 150ms, sustain: 0.05, release: 120ms)
tape_echo = Delay(time: 333ms, feedback: 0.45, mix: 0.3)
dark_space = Reverb(room: 0.85, damp: 0.55, mix: 0.35)

dub_stab -> tape_echo -> dark_space -> out

#dub_chords_solo 4bars {
    dub_stab ([_ _ Ebm9 _  _ Ebm9 _ _  | _ _ Bbm9 _  _ Cbmaj7 _ _]/8 * 2).vel(0.85)
}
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

    let (left, right) = runtime.render_offline(4.0 * (60.0 / 135.0) * 4.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    println!("\n--- SOLO DUB CHORDS AUDIT ---");
    println!(
        "Peak: {:.2} dBFS | Stereo Width: {:.2}",
        report.peak_db_l, report.stereo_width
    );

    assert_eq!(report.nan_inf_count, 0);
    assert_eq!(report.discontinuities_count, 0);
    assert!(
        report.peak_db_l > -30.0,
        "Dub chords must produce audible output"
    );
}

#[test]
fn test_solo_percussion_and_hats_dynamics() {
    let script = r"
bpm: 135
clap = Drum(#clap, spread: 0.85, decay: 220ms)
hat_c = Drum(#hat_closed, brightness: 10.5khz, decay: 45ms)
hat_o = Drum(#hat_open, brightness: 11.5khz, decay: 260ms)
ride = Drum(#ride, brightness: 12.5khz, decay: 450ms)
perc_rim = Drum(#perc, punch: 0.75)

clap -> out
hat_c -> out
hat_o -> out
ride -> out
perc_rim -> out

#percussion_solo 4bars {
    clap.on(2, 4)
    hat_c [x x x _  x x x _  x x x _  x x x _].vel(0.75)
    hat_o.off()
    ride [_:1bar x:1bar _:1bar x:1bar].vel(0.8)
    perc_rim [_:6beats x:2beats  |  _:4beats x:2beats _:2beats].vel(0.7)
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let mut graph = res.graph.expect("Compiled graph");
    common::strip_default_chain(&mut graph);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0 * (60.0 / 135.0) * 4.0);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 135.0);

    println!("\n--- SOLO PERCUSSION AUDIT ---");
    println!(
        "Peak: {:.2} dBFS | Air (10-20kHz): {:.1}%",
        report.peak_db_l,
        report.spectral.air_pct * 100.0
    );

    assert_eq!(report.nan_inf_count, 0);
    assert_eq!(report.discontinuities_count, 0);
    assert!(
        report.spectral.air_pct > 0.05,
        "Hats must provide crisp high end energy"
    );
}
