//! Renders every standard-library instrument, drum kit, genre kit, FX chain and pattern macro
//! listed in the catalog and checks that each one compiles without diagnostics (errors or
//! warnings), passes `AudioAnalyzer::lint_graph`, and produces studio-grade audio: audible within
//! calibrated loudness bounds, finite, unclipped, balanced across L/R, mono-compatible,
//! velocity-sensitive, and free of DC offset or sample-step clicks.
//!
//! The test iterates `stdlib::catalog()`, so any newly added preset is covered automatically.

use tonalang::{
    analysis::{AudioAnalyzer, streaming::StreamingMasterMeter},
    compile,
    runtime::AudioRuntime,
    stdlib::{StdlibEntry, StdlibEntryKind, StdlibGroup, catalog, units},
};

const SAMPLE_RATE: f32 = 44_100.0;
/// Render length: the phrase (2 bars at 120 BPM = 4 s) plus release tail.
const RENDER_SECONDS: f32 = 4.5;
/// Single-note velocity probe duration in seconds.
const PROBE_SECONDS: f32 = 0.45;
/// Quietest acceptable linear RMS for any playing stdlib entry (about -50 dBFS).
const MIN_AUDIBLE_RMS: f32 = 0.003;
/// Tightest acceptable phrase RMS floor (dBFS) for stdlib instruments.
const MIN_INSTRUMENT_RMS_DBFS: f32 = -31.0;
/// Loudest acceptable phrase RMS ceiling (dBFS) for stdlib instruments.
const MAX_INSTRUMENT_RMS_DBFS: f32 = -10.0;
/// Presets must leave headroom: no sample may reach full scale.
const MAX_PEAK: f32 = 0.99;
/// Largest tolerated absolute mean of either channel.
const MAX_DC_OFFSET: f32 = 0.02;
/// Largest tolerated L/R channel RMS imbalance in decibels for instruments.
const MAX_INSTRUMENT_LR_IMBALANCE_DB: f32 = 1.6;
/// Largest tolerated L/R channel RMS imbalance in decibels for kits/FX.
const MAX_KIT_LR_IMBALANCE_DB: f32 = 2.5;
/// Minimum stereo phase correlation for polyphonic instruments.
const MIN_STEREO_CORRELATION: f32 = 0.15;
/// Minimum stereo phase correlation for bass instruments (mono-compatible low end).
const MIN_BASS_CORRELATION: f32 = 0.85;
/// Maximum sample-to-sample jump on raw single-note instrument probes (click guard).
const MAX_SINGLE_NOTE_STEP: f32 = 0.40;
/// Minimum dynamic ratio (`rms_loud / rms_soft`) between `vel: 0.95` and `vel: 0.25`.
const MIN_VELOCITY_DYNAMIC_RATIO: f32 = 1.40;

/// Phrase for pitched instruments: a low note, triplet groups and a high note cover bass, keys and leads.
const INSTRUMENT_PHRASE: &str =
    "inst ([C3:4 E3:4 [F3 A3 C4]:4 G3:4 | C4:4 [C4 E4 G4]:4 E4:4 C4:4].gate(0.9))";
/// Pattern using the voice names every drum kit shares.
const DRUM_PATTERN: &str = r#"kick  [X _ _ _  _ _ x _  X _ _ _  _ _ _ _]
  snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
  hat_c [x _ x _  x _ x _  x _ x _  x _ x _]"#;

fn instrument_script(name: &str) -> String {
    format!(
        r#"bpm: 120
inst = {name}
#audition 2bars {{
  {INSTRUMENT_PHRASE}
}}
"#
    )
}

fn instrument_velocity_probe_script(name: &str, note: &str, vel: f32) -> String {
    format!(
        r#"mastering: #raw
bpm: 120
inst = {name}
#probe 1bar {{
  inst ([{note}:8 _:8].gate(0.85).vel({vel:.2}))
}}
"#
    )
}

fn drum_kit_script(name: &str) -> String {
    format!(
        r#"bpm: 120
kit: #{name}
#audition 1bar {{
  {DRUM_PATTERN}
}}
"#
    )
}

fn genre_kit_script(name: &str) -> String {
    format!(
        r#"bpm: 120
kit: #{name}
#audition 1bar {{
  kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}}
"#
    )
}

fn fx_chain_script(name: &str) -> String {
    format!(
        r#"bpm: 120
inst = GrandPiano
inst.{name}()
#audition 2bars {{
  {INSTRUMENT_PHRASE}
}}
"#
    )
}

fn pattern_macro_script(name: &str) -> String {
    format!(
        r#"bpm: 120
kit: #club_drum_kit
#audition 1bar {{
  kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
  snare [{name}]
}}
"#
    )
}

/// Compiles `script`, failing with every diagnostic (errors and warnings) attached.
fn render_clean_with_duration(
    entry: &StdlibEntry,
    script: &str,
    secs: f32,
) -> (Vec<f32>, Vec<f32>) {
    let result = compile(script);
    assert!(
        result.diagnostics.is_empty(),
        "stdlib `{}` produced diagnostics (errors or warnings):\n{script}\n{:?}",
        entry.name,
        result.diagnostics
    );
    let graph = result
        .graph
        .unwrap_or_else(|| panic!("stdlib `{}` produced no graph", entry.name));
    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let lint_warnings = analyzer.lint_graph(&graph);
    assert!(
        lint_warnings.is_empty(),
        "stdlib `{}` produced graph lint warnings:\n{script}\n{lint_warnings:?}",
        entry.name
    );
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(secs)
}

fn render_clean(entry: &StdlibEntry, script: &str) -> (Vec<f32>, Vec<f32>) {
    render_clean_with_duration(entry, script, RENDER_SECONDS)
}

fn channel_rms(buf: &[f32]) -> f32 {
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len().max(1) as f32).sqrt()
}

fn assert_healthy_audio(entry: &StdlibEntry, left: &[f32], right: &[f32], max_lr_db: f32) {
    let name = &entry.name;
    assert!(
        left.iter().chain(right).all(|sample| sample.is_finite()),
        "stdlib `{name}` rendered NaN/inf samples"
    );
    let rms_l = channel_rms(left);
    let rms_r = channel_rms(right);
    let level = rms_l.max(rms_r);
    assert!(
        level > MIN_AUDIBLE_RMS,
        "stdlib `{name}` is inaudible (RMS {level})"
    );
    let lr_imbalance_db = 20.0 * (rms_r.max(1e-9) / rms_l.max(1e-9)).log10();
    assert!(
        lr_imbalance_db.abs() <= max_lr_db,
        "stdlib `{name}` has L/R imbalance {lr_imbalance_db:+.2} dB > {max_lr_db} dB (L={rms_l}, R={rms_r})"
    );
    let peak = left
        .iter()
        .chain(right)
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    assert!(peak < MAX_PEAK, "stdlib `{name}` clips (peak {peak})");
    let dc_l = left.iter().sum::<f32>() / left.len() as f32;
    let dc_r = right.iter().sum::<f32>() / right.len() as f32;
    assert!(
        dc_l.abs() < MAX_DC_OFFSET && dc_r.abs() < MAX_DC_OFFSET,
        "stdlib `{name}` has DC offset L={dc_l}, R={dc_r}"
    );
}

#[test]
fn every_stdlib_instrument_renders_healthy_audio() {
    let instruments: Vec<_> = catalog()
        .into_iter()
        .filter(|entry| entry.kind == StdlibEntryKind::Instrument)
        .collect();
    assert!(!instruments.is_empty(), "the stdlib must ship instruments");
    let mut failures = Vec::new();
    for entry in &instruments {
        let (left, right) = render_clean(entry, &instrument_script(&entry.name));
        let rms_l = channel_rms(&left);
        let rms_r = channel_rms(&right);
        let lr_imbalance_db = 20.0 * (rms_r.max(1e-9) / rms_l.max(1e-9)).log10();
        let peak = left
            .iter()
            .chain(&right)
            .fold(0.0_f32, |acc, s| acc.max(s.abs()));
        let dc_l = left.iter().sum::<f32>() / left.len() as f32;
        let dc_r = right.iter().sum::<f32>() / right.len() as f32;
        if !left.iter().chain(&right).all(|s| s.is_finite()) {
            failures.push(format!("stdlib `{}` rendered NaN/Inf", entry.name));
        }
        if rms_l.max(rms_r) <= MIN_AUDIBLE_RMS {
            failures.push(format!(
                "stdlib `{}` is inaudible (RMS {})",
                entry.name,
                rms_l.max(rms_r)
            ));
        }
        if lr_imbalance_db.abs() > MAX_INSTRUMENT_LR_IMBALANCE_DB {
            failures.push(format!(
                "stdlib `{}` has L/R imbalance {lr_imbalance_db:+.2} dB > {MAX_INSTRUMENT_LR_IMBALANCE_DB} dB",
                entry.name
            ));
        }
        if peak >= MAX_PEAK {
            failures.push(format!("stdlib `{}` clips (peak {peak:.3})", entry.name));
        }
        if dc_l.abs() >= MAX_DC_OFFSET || dc_r.abs() >= MAX_DC_OFFSET {
            failures.push(format!(
                "stdlib `{}` has DC offset L={dc_l}, R={dc_r}",
                entry.name
            ));
        }

        let mut meter = StreamingMasterMeter::new(SAMPLE_RATE);
        meter.push(&left, &right);
        let report = meter.report();
        if report.clipped_samples != 0 {
            failures.push(format!(
                "stdlib `{}` produced {} clipped samples",
                entry.name, report.clipped_samples
            ));
        }
        if !(MIN_INSTRUMENT_RMS_DBFS..=MAX_INSTRUMENT_RMS_DBFS).contains(&report.rms_dbfs) {
            failures.push(format!(
                "stdlib `{}` RMS {:.2} dBFS outside [{MIN_INSTRUMENT_RMS_DBFS}, {MAX_INSTRUMENT_RMS_DBFS}]",
                entry.name, report.rms_dbfs
            ));
        }
        let min_corr = if entry.topic == "bass" {
            MIN_BASS_CORRELATION
        } else {
            MIN_STEREO_CORRELATION
        };
        if report.stereo_correlation < min_corr {
            failures.push(format!(
                "stdlib `{}` (topic `{}`) stereo correlation {:.3} < {min_corr}",
                entry.name, entry.topic, report.stereo_correlation
            ));
        }
    }
    assert_eq!(
        failures,
        Vec::<String>::new(),
        "One or more stdlib instruments failed healthy audio checks"
    );
}

#[test]
fn every_stdlib_instrument_responds_to_velocity_and_is_click_free() {
    let instruments: Vec<_> = catalog()
        .into_iter()
        .filter(|entry| entry.kind == StdlibEntryKind::Instrument)
        .collect();
    let mut failures = Vec::new();
    for entry in &instruments {
        let probe_note = if entry.topic == "bass" { "C2" } else { "C4" };
        let (soft_l, soft_r) = render_clean_with_duration(
            entry,
            &instrument_velocity_probe_script(&entry.name, probe_note, 0.25),
            PROBE_SECONDS,
        );
        let (loud_l, loud_r) = render_clean_with_duration(
            entry,
            &instrument_velocity_probe_script(&entry.name, probe_note, 0.95),
            PROBE_SECONDS,
        );
        let mut probe_meter = StreamingMasterMeter::new(SAMPLE_RATE);
        probe_meter.push(&loud_l, &loud_r);
        let probe_report = probe_meter.report();
        if probe_report.max_sample_step > MAX_SINGLE_NOTE_STEP {
            failures.push(format!(
                "stdlib `{}` single-note probe has click / sample step {:.3} > {MAX_SINGLE_NOTE_STEP}",
                entry.name, probe_report.max_sample_step
            ));
        }
        let rms_soft = channel_rms(&soft_l).max(channel_rms(&soft_r));
        let rms_loud = channel_rms(&loud_l).max(channel_rms(&loud_r));
        if rms_loud <= rms_soft * MIN_VELOCITY_DYNAMIC_RATIO {
            failures.push(format!(
                "stdlib `{}` must respond to velocity: vel=0.95 RMS ({rms_loud:.5}) vs vel=0.25 RMS ({rms_soft:.5})",
                entry.name
            ));
        }
    }
    assert_eq!(
        failures,
        Vec::<String>::new(),
        "One or more stdlib instruments failed velocity or click-free checks"
    );
}

#[test]
fn every_stdlib_drum_kit_renders_the_shared_voices() {
    let kits: Vec<_> = catalog()
        .into_iter()
        .filter(|entry| entry.kind == StdlibEntryKind::Kit && entry.group == StdlibGroup::Drums)
        .collect();
    assert!(!kits.is_empty(), "the stdlib must ship drum kits");
    for entry in &kits {
        let (left, right) = render_clean(entry, &drum_kit_script(&entry.name));
        assert_healthy_audio(entry, &left, &right, MAX_KIT_LR_IMBALANCE_DB);
    }
}

#[test]
fn every_stdlib_genre_kit_loads_and_plays() {
    let kits: Vec<_> = catalog()
        .into_iter()
        .filter(|entry| entry.kind == StdlibEntryKind::Kit && entry.group == StdlibGroup::Kits)
        .collect();
    assert!(!kits.is_empty(), "the stdlib must ship genre kits");
    for entry in &kits {
        let (left, right) = render_clean(entry, &genre_kit_script(&entry.name));
        assert_healthy_audio(entry, &left, &right, MAX_KIT_LR_IMBALANCE_DB);
    }
}

#[test]
fn every_stdlib_fx_chain_renders_healthy_audio() {
    let fx_chains: Vec<_> = catalog()
        .into_iter()
        .filter(|entry| entry.kind == StdlibEntryKind::FxChain)
        .collect();
    assert!(!fx_chains.is_empty(), "the stdlib must ship FX chains");
    for entry in &fx_chains {
        let (left, right) = render_clean(entry, &fx_chain_script(&entry.name));
        assert_healthy_audio(entry, &left, &right, MAX_KIT_LR_IMBALANCE_DB);
    }
}

#[test]
fn every_stdlib_pattern_macro_renders_healthy_audio() {
    let patterns: Vec<_> = catalog()
        .into_iter()
        .filter(|entry| entry.kind == StdlibEntryKind::Pattern)
        .collect();
    assert!(!patterns.is_empty(), "the stdlib must ship pattern macros");
    for entry in &patterns {
        let (left, right) = render_clean(entry, &pattern_macro_script(&entry.name));
        assert_healthy_audio(entry, &left, &right, MAX_KIT_LR_IMBALANCE_DB);
    }
}

#[test]
fn unknown_preset_or_fx_parameter_emits_diagnostic() {
    let block_override = compile("inst = GrandPiano { nonexistent_param_xyz: 1.0 }");
    assert!(
        block_override
            .diagnostics
            .iter()
            .any(|d| d.message.contains("nonexistent_param_xyz")),
        "unknown brace-override parameter on a preset must emit a diagnostic, got: {:?}",
        block_override.diagnostics
    );

    let call_override = compile("inst = GrandPiano(nonexistent_param_xyz: 1.0)");
    assert!(
        call_override
            .diagnostics
            .iter()
            .any(|d| d.message.contains("nonexistent_param_xyz")),
        "unknown call-override parameter on a preset must emit a diagnostic, got: {:?}",
        call_override.diagnostics
    );

    let excess_pos = compile("inst = GrandPiano > gain(1.0, 0.0, 99.0)");
    assert!(
        excess_pos
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Too many positional arguments")),
        "excess positional arguments on an FX constructor must emit a diagnostic, got: {:?}",
        excess_pos.diagnostics
    );
}

#[test]
fn canonical_dot_fx_fragment_preset_and_named_args_apply_to_graph() {
    let script = "\
bpm: 120
preset custom_lpf = .hpf(180hz).lpf(cutoff: 420hz, res: 0.72)
lead = Saw().custom_lpf()
#a 1bar {
    lead [C4 _ E4 G4]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "canonical `.fx(...)` fragment preset with named args must compile cleanly: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let has_custom_lpf = graph.nodes.values().any(|n| {
        let cutoff = n.params.get("cutoff").and_then(serde_json::Value::as_f64);
        let res_val = n
            .params
            .get("resonance")
            .or_else(|| n.params.get("res"))
            .and_then(serde_json::Value::as_f64);
        cutoff.is_some_and(|c| (c - 420.0).abs() < 1.0)
            && res_val.is_some_and(|r| (r - 0.72).abs() < 1e-3)
    });
    assert!(
        has_custom_lpf,
        "named arguments in `.lpf(cutoff: 420hz, res: 0.72)` fragment preset must populate the filter node: {:?}",
        graph.nodes
    );
}

#[test]
fn deep_house_presets_and_canonical_fill_rests_are_present() {
    let fills_unit = units()
        .iter()
        .find(|u| u.path == "patterns/fills.tona")
        .expect("patterns/fills.tona must be in stdlib units");
    for (idx, line) in fills_unit.source.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        assert!(
            !code.contains('.'),
            "patterns/fills.tona line {} must use canonical `_` rests instead of deprecated `.` rests: {line}",
            idx + 1
        );
    }

    let entries = catalog();
    for (preset_name, expected_topic) in [
        ("DeepHouseBass", "bass"),
        ("DeepHouseChords", "keys"),
        ("DubChordThrow", "keys"),
        ("DeepHouseMotifLead", "leads"),
        ("SoulVocalOoh", "pads"),
    ] {
        let entry = entries
            .iter()
            .find(|e| e.name == preset_name)
            .unwrap_or_else(|| panic!("missing stdlib Deep House preset `{preset_name}`"));
        assert_eq!(entry.kind, StdlibEntryKind::Instrument);
        assert_eq!(entry.topic, expected_topic);
    }

    let house_kit = entries
        .iter()
        .find(|e| e.name == "house" && e.kind == StdlibEntryKind::Kit)
        .expect("missing `house` genre kit in catalog");
    assert!(
        house_kit.aliases.iter().any(|a| a == "deep_house"),
        "`house` kit must alias `#deep_house`, got: {:?}",
        house_kit.aliases
    );

    let deep_house_script = "\
bpm: 124
kit: #deep_house
#groove 1bar {
  kick   [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
  clap   [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
  hat_c  [x _ _ x  x _ _ x  x _ _ x  x _ _ _]
  hat_o  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
  shaker [_ x _ _  _ x _ _  _ x _ _  _ x _ _]
  rim    [_ _ _ _  _ _ _ x  _ _ _ _  _ x _ _]
  sub    [_ _ F1 ~  _ _ _ F1  _ _ F1 ~  _ _ F1 ~]
  bass   [_ _ F2 ~  _ _ F2 Ab2  _ _ C3 ~  _ _ Eb2 ~]
  chords [_ _ <Ab3 C4 Eb4 Ab4> ~  _ _ _ <Ab3 C4 Eb4 Ab4>  _ _ <Ab3 C4 Eb4 Ab4> ~  _ _ _ _]
  pad    ([<C5 Eb5 Ab5>:1bar].gate(0.95))
}
";
    let (left, right) = render_clean(house_kit, deep_house_script);
    assert_healthy_audio(house_kit, &left, &right, MAX_KIT_LR_IMBALANCE_DB);
}
