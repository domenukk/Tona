//! Regression suite for `ML.83`: `<...>` chord-cluster & progression variables in `harmony`,
//! `.arp([...])` on chord clusters / variables / `.inv(...)` voicings, unbound chord symbol
//! preservation, and sung `Voice` lyric onset variable resolution & `LyricCountMismatch`
//! deduplication.

use std::collections::BTreeSet;

use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{EVENT_NOTE_ON, PARAM_NOTE, PARAM_VELOCITY},
    },
};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const RENDER_DURATION_SEC: f32 = 4.0;
const MIN_AUDIBLE_RMS_DBFS: f64 = -40.0;
const BEAT_EPSILON: f64 = 1e-4;

const A3_MIDI: u8 = 57;
const E4_MIDI: u8 = 64;
const CS5_MIDI: u8 = 73;

const D3_MIDI: u8 = 50;
const FS4_MIDI: u8 = 66;

const C4_MIDI: u8 = 60;
const G4_MIDI: u8 = 67;
const A4_MIDI: u8 = 69;
const B4_MIDI: u8 = 71;
const C5_MIDI: u8 = 72;
const E5_MIDI: u8 = 76;
const G5_MIDI: u8 = 79;

fn compile_zero_diagnostics(script: &str) -> CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    res.graph
        .expect("Clean compilation must produce a CompiledGraph")
}

fn note_pitches_in_window(
    graph: &CompiledGraph,
    target_id: &str,
    start_beat: f64,
    end_beat: f64,
) -> BTreeSet<u8> {
    graph
        .events
        .iter()
        .filter(|ev| {
            ev.target_id == target_id
                && ev.event_type == EVENT_NOTE_ON
                && ev.time_in_beats >= start_beat - BEAT_EPSILON
                && ev.time_in_beats < end_beat - BEAT_EPSILON
        })
        .map(|ev| {
            ev.params
                .get(PARAM_NOTE)
                .and_then(serde_json::Value::as_f64)
                .expect("note_on event must contain numeric note")
                .round() as u8
        })
        .collect()
}

fn chord_pitches_at_beat(graph: &CompiledGraph, target_id: &str, beat: f64) -> BTreeSet<u8> {
    let ev = graph
        .events
        .iter()
        .find(|e| {
            e.target_id == target_id
                && e.event_type == "play_chord"
                && (e.time_in_beats - beat).abs() < BEAT_EPSILON
        })
        .unwrap_or_else(|| {
            panic!(
                "Expected play_chord event on '{target_id}' at beat {beat}, events: {:?}",
                graph.events
            )
        });
    ev.params
        .get("notes")
        .and_then(serde_json::Value::as_array)
        .expect("play_chord must contain notes array")
        .iter()
        .map(|v| v.as_f64().expect("chord note f64").round() as u8)
        .collect()
}

fn render_rms_dbfs(graph: CompiledGraph, duration_sec: f32) -> f64 {
    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(duration_sec);
    let total_samples = (left.len() + right.len()).max(1) as f64;
    let energy: f64 = left
        .iter()
        .chain(right.iter())
        .map(|&s| {
            let v = f64::from(s);
            v * v
        })
        .sum();
    let rms = (energy / total_samples).sqrt();
    if rms <= 1e-12 {
        -120.0
    } else {
        20.0 * rms.log10()
    }
}

#[test]
fn harmony_bound_chord_cluster_vars_preserve_pitches_locks_and_arp_harmony() {
    let script = "\
bpm: 120
mastering: #raw
automix: false
pad = Saw(voices: 4, cutoff: 2400hz)
c1 = <A3 E4 C#5>
c2 = <D3 A3 F#4>

#sec 2bars {
    harmony [c1@0.8:1bar c2@0.6:1bar]
    pad.arp(harmony, 1/16)
}
";
    let graph = compile_zero_diagnostics(script);

    let bar1_pitches = note_pitches_in_window(&graph, "pad", 0.0, 4.0);
    let bar2_pitches = note_pitches_in_window(&graph, "pad", 4.0, 8.0);
    let expected_bar1 = BTreeSet::from([A3_MIDI, E4_MIDI, CS5_MIDI]);
    let expected_bar2 = BTreeSet::from([D3_MIDI, A3_MIDI, FS4_MIDI]);

    assert_eq!(
        bar1_pitches, expected_bar1,
        "Bar 1 `c1` must resolve to <A3 E4 C#5> {{57, 64, 73}}, never C-major {{60, 64, 67}}"
    );
    assert_eq!(
        bar2_pitches, expected_bar2,
        "Bar 2 `c2` must resolve to <D3 A3 F#4> {{50, 57, 66}}, never C-major {{60, 64, 67}}"
    );

    let vel_bar1 = graph
        .events
        .iter()
        .find(|e| e.target_id == "pad" && (e.time_in_beats - 0.0).abs() < BEAT_EPSILON)
        .and_then(|e| e.params.get(PARAM_VELOCITY))
        .and_then(serde_json::Value::as_f64)
        .expect("bar 1 downbeat arp note velocity");
    let vel_bar2 = graph
        .events
        .iter()
        .find(|e| e.target_id == "pad" && (e.time_in_beats - 4.0).abs() < BEAT_EPSILON)
        .and_then(|e| e.params.get(PARAM_VELOCITY))
        .and_then(serde_json::Value::as_f64)
        .expect("bar 2 downbeat arp note velocity");
    assert!(
        vel_bar1 > vel_bar2 + 0.05,
        "Expected outer `@0.8` > `@0.6` velocity lock on `c1@0.8:1bar c2@0.6:1bar`, got bar1={vel_bar1}, bar2={vel_bar2}"
    );
}

#[test]
fn harmony_non_note_vars_and_progression_array_var_render_audible_audio() {
    let inline_vars_script = "\
bpm: 120
mastering: #raw
automix: false
pad = Saw(voices: 4, cutoff: 2200hz)
x1 = <A3 E4 C#5>
x2 = <D3 A3 F#4>

#sec 2bars {
    harmony [x1@0.8:1bar x2@0.6:1bar]
    pad harmony
}
";
    let inline_graph = compile_zero_diagnostics(inline_vars_script);
    assert_eq!(
        chord_pitches_at_beat(&inline_graph, "pad", 0.0),
        BTreeSet::from([A3_MIDI, E4_MIDI, CS5_MIDI])
    );
    assert_eq!(
        chord_pitches_at_beat(&inline_graph, "pad", 4.0),
        BTreeSet::from([D3_MIDI, A3_MIDI, FS4_MIDI])
    );
    let inline_rms_db = render_rms_dbfs(inline_graph, RENDER_DURATION_SEC);
    assert!(
        inline_rms_db > MIN_AUDIBLE_RMS_DBFS,
        "Expected rendered audio > {MIN_AUDIBLE_RMS_DBFS} dBFS for `harmony [x1@0.8:1bar x2@0.6:1bar]`, got {inline_rms_db:.2} dBFS"
    );

    let prog_var_script = "\
bpm: 120
mastering: #raw
automix: false
pad = Saw(voices: 4, cutoff: 2200hz)
prog = [<A3 E4 C#5>:1bar <D3 A3 F#4>:1bar]

#sec 2bars {
    harmony prog
    pad harmony
}
";
    let prog_graph = compile_zero_diagnostics(prog_var_script);
    assert_eq!(
        chord_pitches_at_beat(&prog_graph, "pad", 0.0),
        BTreeSet::from([A3_MIDI, E4_MIDI, CS5_MIDI])
    );
    assert_eq!(
        chord_pitches_at_beat(&prog_graph, "pad", 4.0),
        BTreeSet::from([D3_MIDI, A3_MIDI, FS4_MIDI])
    );
    let prog_rms_db = render_rms_dbfs(prog_graph, RENDER_DURATION_SEC);
    assert!(
        prog_rms_db > MIN_AUDIBLE_RMS_DBFS,
        "Expected rendered audio > {MIN_AUDIBLE_RMS_DBFS} dBFS for `harmony prog`, got {prog_rms_db:.2} dBFS"
    );
}

#[test]
fn arp_method_on_chord_clusters_vars_and_inversions_arpeggiates_real_pitches() {
    let var_arp_script = "\
bpm: 120
pad = Saw(voices: 4, cutoff: 2400hz)
c1 = <A3 E4 C#5>
c2 = <D3 A3 F#4>

#sec 2bars {
    pad.arp([c1 c2], 1/16)
}
";
    let var_graph = compile_zero_diagnostics(var_arp_script);
    assert_eq!(
        note_pitches_in_window(&var_graph, "pad", 0.0, 4.0),
        BTreeSet::from([A3_MIDI, E4_MIDI, CS5_MIDI]),
        "`pad.arp([c1 c2], 1/16)` bar 1 must arpeggiate <A3 E4 C#5>, not monotone C4"
    );
    assert_eq!(
        note_pitches_in_window(&var_graph, "pad", 4.0, 8.0),
        BTreeSet::from([D3_MIDI, A3_MIDI, FS4_MIDI]),
        "`pad.arp([c1 c2], 1/16)` bar 2 must arpeggiate <D3 A3 F#4>, not monotone C4"
    );

    let cluster_arp_script = "\
bpm: 120
pad = Saw(voices: 4, cutoff: 2400hz)

#sec 2bars {
    pad.arp([<A3 E4 C#5> <D3 A3 F#4>], 1/16)
}
";
    let cluster_graph = compile_zero_diagnostics(cluster_arp_script);
    assert_eq!(
        note_pitches_in_window(&cluster_graph, "pad", 0.0, 4.0),
        BTreeSet::from([A3_MIDI, E4_MIDI, CS5_MIDI])
    );
    assert_eq!(
        note_pitches_in_window(&cluster_graph, "pad", 4.0, 8.0),
        BTreeSet::from([D3_MIDI, A3_MIDI, FS4_MIDI])
    );

    let inv_arp_script = "\
bpm: 120
pad = Saw(voices: 4, cutoff: 2400hz)

#sec 2bars {
    pad.arp([Dm9.inv(1) G7.inv(2)], 1/16)
}
";
    let inv_graph = compile_zero_diagnostics(inv_arp_script);
    let dm9_bar = note_pitches_in_window(&inv_graph, "pad", 0.0, 4.0);
    let g7_bar = note_pitches_in_window(&inv_graph, "pad", 4.0, 8.0);
    assert!(
        dm9_bar.len() >= 4 && dm9_bar != BTreeSet::from([C4_MIDI]),
        "`pad.arp([Dm9.inv(1) G7.inv(2)], 1/16)` bar 1 must arpeggiate Dm9.inv(1), got {dm9_bar:?}"
    );
    assert!(
        g7_bar.len() >= 4 && g7_bar != BTreeSet::from([C4_MIDI]) && g7_bar != dm9_bar,
        "`pad.arp([Dm9.inv(1) G7.inv(2)], 1/16)` bar 2 must arpeggiate G7.inv(2), got {g7_bar:?}"
    );
}

#[test]
fn harmony_unbound_chord_symbols_continue_working_identically() {
    let script = "\
bpm: 120
pad = Saw(voices: 4, cutoff: 2200hz)
arp_lead = Saw(cutoff: 2600hz)

#sec 2bars {
    harmony [Cmaj7:1bar Am7:1bar]
    pad harmony
    arp_lead.arp(harmony, 1/16)
}
";
    let graph = compile_zero_diagnostics(script);
    let expected_cmaj7 = BTreeSet::from([C4_MIDI, E4_MIDI, G4_MIDI, B4_MIDI]);
    let expected_am7 = BTreeSet::from([A4_MIDI, C5_MIDI, E5_MIDI, G5_MIDI]);

    assert_eq!(chord_pitches_at_beat(&graph, "pad", 0.0), expected_cmaj7);
    assert_eq!(chord_pitches_at_beat(&graph, "pad", 4.0), expected_am7);
    assert_eq!(
        note_pitches_in_window(&graph, "arp_lead", 0.0, 4.0),
        expected_cmaj7
    );
    assert_eq!(
        note_pitches_in_window(&graph, "arp_lead", 4.0, 8.0),
        expected_am7
    );
}

#[test]
fn sung_voice_lyric_onset_counting_with_bound_vars_and_single_mismatch_diagnostic() {
    let matching_script = "\
bpm: 120
mastering: #raw
automix: false
vox = Voice(voice: #nova, model: #formant)
c1 = <A3 E4 C#5>
grp = [C4 E4]

#sec 1bar {
    vox [c1:8 grp:8]
        \"one two three\"
}
";
    let graph = compile_zero_diagnostics(matching_script);
    assert_eq!(
        note_pitches_in_window(&graph, "vox", 0.0, 2.0),
        BTreeSet::from([A3_MIDI, E4_MIDI, CS5_MIDI]),
        "Bound cluster `c1` in Voice lyric pattern must emit <A3 E4 C#5>, not C1 (24)"
    );
    assert_eq!(
        note_pitches_in_window(&graph, "vox", 2.0, 4.0),
        BTreeSet::from([C4_MIDI, E4_MIDI]),
        "Bound 2-note group `grp` in Voice lyric pattern must emit C4 and E4"
    );
    let vox_rms_db = render_rms_dbfs(graph, 2.0);
    assert!(
        vox_rms_db > MIN_AUDIBLE_RMS_DBFS,
        "Expected audible sung vocal phrase > {MIN_AUDIBLE_RMS_DBFS} dBFS, got {vox_rms_db:.2} dBFS"
    );

    let non_note_var_script = "\
bpm: 120
vox = Voice(voice: #nova, model: #formant)
x1 = <A3 E4 C#5>
x2 = <D3 A3 F#4>

#sec 1bar {
    vox [x1:8 x2:8]
        \"hel-lo\"
}
";
    let non_note_graph = compile_zero_diagnostics(non_note_var_script);
    assert_eq!(
        note_pitches_in_window(&non_note_graph, "vox", 0.0, 2.0),
        BTreeSet::from([A3_MIDI, E4_MIDI, CS5_MIDI])
    );
    assert_eq!(
        note_pitches_in_window(&non_note_graph, "vox", 2.0, 4.0),
        BTreeSet::from([D3_MIDI, A3_MIDI, FS4_MIDI])
    );

    let mismatch_script = "\
bpm: 120
vox = Voice(voice: #nova, model: #formant)
c1 = <A3 E4 C#5>
c2 = <D3 A3 F#4>

#sec 1bar {
    vox [c1:8 c2:8]
        \"one two three\"
}
";
    let bad_res = compile(mismatch_script);
    assert!(
        bad_res.graph.is_none(),
        "Mismatched syllable/note count must fail compilation"
    );
    let mismatch_diags: Vec<_> = bad_res
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(DiagnosticCode::LyricCountMismatch))
        .collect();
    assert_eq!(
        mismatch_diags.len(),
        1,
        "Expected strictly 1 non-duplicated LyricCountMismatch diagnostic for bound-var bar 1, got {}: {mismatch_diags:?}",
        mismatch_diags.len()
    );

    let literal_mismatch_script = "\
bpm: 120
vox = Voice(voice: #nova, model: #formant)

#sec 1bar {
    vox [C4:8 E4:8]
        \"one two three\"
}
";
    let bad_lit_res = compile(literal_mismatch_script);
    let lit_mismatch_diags: Vec<_> = bad_lit_res
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(DiagnosticCode::LyricCountMismatch))
        .collect();
    assert_eq!(
        lit_mismatch_diags.len(),
        1,
        "Expected strictly 1 non-duplicated LyricCountMismatch diagnostic for literal bar 1, got {}: {lit_mismatch_diags:?}",
        lit_mismatch_diags.len()
    );
}
