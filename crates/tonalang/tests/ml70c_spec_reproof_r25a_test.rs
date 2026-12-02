//! `ML.70c` Round-25a Gate R regression suite covering `R25-F06` .. `R25-F10` and
//! `BUILTIN_CHAIN_METHOD_ALIASES`:
//! - `R25-F06`: `ModuleRegistry` SSOT `hold:` exemption (`Envelope`, `Arpeggiator`, `.arpeggiator`,
//!   and user `preset` formal `hold:` parameters compile cleanly, while `Saw(hold: 2)` and
//!   sequencing `hold:` still emit `DiagnosticCode::RemovedSpelling`).
//! - `R25-F07`: `ModuleRegistry` SSOT `"dur" -> "length"` translation across `Random`,
//!   `DjRemixDeck`, `TapeLoop`, `TuringMachine`, and `.tape_loop(...)`.
//! - `BUILTIN_CHAIN_METHOD_ALIASES`: Canonical pattern/array chain methods (`map`, `map_velocity`,
//!   `drop2`, `spread`, `fast`, `slow`, `octave`, `voice_lead`, etc.) inside `fn` bodies emit zero
//!   false-positive `Unknown chained method` errors.
//! - `R25-F08`: Unaliased `.tona` file imports (`use { sec_a } from "file_a.tona"`) export `#section`s
//!   into `file_env` with zero warnings and zero errors.
//! - `R25-F09`: `#section` symbolic `rr_mode` (`#no_repeat`) and `warp_mode` (`#texture`)
//!   assignments schedule section snaps instead of clobbering beat-`0` static config.
//! - `R25-F10`: `macro` target `min..max` endpoints enforce `ParameterDefinition` `[min, max]`
//!   bounds across all modules, and `Voice(slice: #<tag>)` validates symbolic slice tags while
//!   rejecting all-digit (`#0`, `#1`) and unknown tags.

use std::path::PathBuf;

use tonalang::{
    compile, compile_file,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_HALF_BAR_120BPM: usize = 48_000;
const FRAMES_ONE_BAR_120BPM: usize = 96_000;
const FRAMES_SHORT_BLOCK: usize = 4_096;
const PARAM_TOL: f32 = 1.0e-3;
const MIN_AUDIBLE_RMS: f32 = 1.0e-3;
const MIN_FN_CHAIN_NOTE_ONS: usize = 6;

const EXPECTED_ENV_HOLD_15MS_SECS: f32 = 0.015;
const EXPECTED_PRESET_HOLD_35MS_SECS: f32 = 0.035;
const EXPECTED_ARP_HOLD: f32 = 0.37;
const EXPECTED_CHAIN_ARP_HOLD: f32 = 0.42;

const EXPECTED_RANDOM_LEN_8: f32 = 8.0;
const EXPECTED_RANDOM_LEN_12: f32 = 12.0;
const EXPECTED_REMIX_LEN_04: f32 = 0.4;
const EXPECTED_REMIX_LEN_4: f32 = 4.0;
const EXPECTED_TAPE_LOOP_250MS: f32 = 250.0;
const EXPECTED_TAPE_LOOP_771_5MS: f32 = 771.5;
const EXPECTED_TURING_LEN_6: f32 = 6.0;

const RR_MODE_CYCLE_ID: f32 = 0.0;
const RR_MODE_NO_REPEAT_ID: f32 = 2.0;
const WARP_MODE_BEATS_ID: f32 = 0.0;
const WARP_MODE_TEXTURE_ID: f32 = 2.0;

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings, got: {issues:?}\n--- SOURCE ---\n{source}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

#[must_use]
fn has_error_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

#[must_use]
fn has_removed_spelling_error(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling))
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    let rms_ch = |samples: &[f32]| -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (sum_sq / (samples.len() as f64)).sqrt() as f32
    };
    rms_ch(&stereo.0).max(rms_ch(&stereo.1))
}

#[must_use]
fn read_node_param_by_id(rt: &AudioRuntime, id: audio_engine::graph::NodeId, param: &str) -> f32 {
    let dense = *rt
        .context
        .state
        .node_id_to_dense
        .get(&id)
        .unwrap_or_else(|| panic!("Missing dense slot for {id:?}"));
    let node = rt
        .context
        .state
        .nodes
        .get(dense)
        .and_then(Option::as_ref)
        .unwrap_or_else(|| panic!("Missing live node for {id:?}"));
    node.get_parameter(param)
        .and_then(|val| val.as_control())
        .unwrap_or(f32::NAN)
}

#[must_use]
fn read_runtime_node_param(rt: &AudioRuntime, node_name: &str, param: &str) -> f32 {
    let id = rt
        .name_to_node_id
        .get(node_name)
        .copied()
        .or_else(|| {
            rt.name_to_node_id
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(node_name))
                .map(|(_, &nid)| nid)
        })
        .unwrap_or_else(|| panic!("Missing node id for `{node_name}`"));
    read_node_param_by_id(rt, id, param)
}

#[must_use]
fn read_first_node_param_containing(rt: &AudioRuntime, needle: &str, param: &str) -> f32 {
    let (_, &id) = rt
        .name_to_node_id
        .iter()
        .find(|(k, _)| k.contains(needle))
        .unwrap_or_else(|| panic!("Missing node containing `{needle}`"));
    read_node_param_by_id(rt, id, param)
}

#[must_use]
fn r25a_scratch_dir() -> PathBuf {
    std::env::temp_dir()
        .join("tona_r25a_scratch")
        .join(format!("f08_{}", std::process::id()))
}

#[test]
fn r25_f06_hold_ssot() {
    let src = r#"bpm: 120
mastering: #raw
automix: off
preset HoldEnv(hold: 25ms) = Envelope(attack: 5ms, hold: hold, decay: 100ms, sustain: 0.5, release: 150ms)
env_mod = Envelope(attack: 5ms, hold: 15ms, decay: 120ms, sustain: 0.5, release: 200ms)
preset_env = HoldEnv(hold: 35ms)
arp_mod = Arpeggiator(hold: 0.37)
lead = Saw(cutoff: 1400hz).arpeggiator(hold: 0.42)
env_mod * 600 -> lead.cutoff
preset_env * 200 -> lead.cutoff
arp_mod -> lead
#main 1bar {
    lead [C3 E3 G3 C4]
}
song {
    #main
}
"#;
    let graph = compile_clean_graph(src);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    drop(rt.process_block(FRAMES_SHORT_BLOCK));

    let env_hold = read_runtime_node_param(&rt, "env_mod", "hold");
    let preset_hold = read_runtime_node_param(&rt, "preset_env", "hold");
    let arp_hold = read_runtime_node_param(&rt, "arp_mod", "hold");
    let chain_arp_hold = read_first_node_param_containing(&rt, "_arpeggiator_", "hold");
    assert!((env_hold - EXPECTED_ENV_HOLD_15MS_SECS).abs() < PARAM_TOL);
    assert!((preset_hold - EXPECTED_PRESET_HOLD_35MS_SECS).abs() < PARAM_TOL);
    assert!((arp_hold - EXPECTED_ARP_HOLD).abs() < PARAM_TOL);
    assert!((chain_arp_hold - EXPECTED_CHAIN_ARP_HOLD).abs() < PARAM_TOL);

    assert!(has_removed_spelling_error(
        r#"bpm: 120
lead = Noise(hold: 2)
lead [C3 _ _ _]
"#
    ));
    assert!(has_removed_spelling_error(
        r#"bpm: 120
lead = Saw()
lead [[C3, hold: 2]]
"#
    ));
    assert!(has_removed_spelling_error(
        r#"bpm: 120
lead = Saw()
lead.arp(hold: 2)
"#
    ));
}

#[test]
fn r25_f07_dur_to_length_ssot() {
    let src = r#"bpm: 120
mastering: #raw
automix: off
rnd = Random(dur: 8)
deck_norm = DjRemixDeck(dur: 0.4)
deck_raw = DjRemixDeck(dur: 4)
tl_ms = TapeLoop(dur: 250ms)
tl_sec = TapeLoop(dur: 0.25)
tm = TuringMachine(dur: 6)
lead = Saw(cutoff: 1200hz).tape_loop(dur: 771.5ms)
rnd * 200 -> lead.cutoff
tm -> lead
deck_norm > tl_ms > out
deck_raw > tl_sec > out
#s1 1bar {
    lead [C3 E3 G3 C4]
}
#s2 1bar {
    rnd.dur = 12
    lead [C3 E3 G3 C4]
}
song {
    #s1
    #s2
}
"#;
    let graph = compile_clean_graph(src);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    drop(rt.process_block(FRAMES_SHORT_BLOCK));

    assert!(
        (read_runtime_node_param(&rt, "rnd", "length") - EXPECTED_RANDOM_LEN_8).abs() < PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, "deck_norm", "length") - EXPECTED_REMIX_LEN_04).abs()
            < PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, "deck_raw", "length") - EXPECTED_REMIX_LEN_4).abs()
            < PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, "tl_ms", "length") - EXPECTED_TAPE_LOOP_250MS).abs()
            < PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, "tl_sec", "length") - EXPECTED_TAPE_LOOP_250MS).abs()
            < PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, "tm", "length") - EXPECTED_TURING_LEN_6).abs() < PARAM_TOL
    );
    assert!(
        (read_first_node_param_containing(&rt, "_tape_loop_", "length")
            - EXPECTED_TAPE_LOOP_771_5MS)
            .abs()
            < PARAM_TOL
    );

    drop(rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(
        (read_runtime_node_param(&rt, "rnd", "length") - EXPECTED_RANDOM_LEN_12).abs() < PARAM_TOL
    );
    assert!(has_removed_spelling_error(
        r#"bpm: 120
r = Random(length: 8)
s = Saw()
r * 100 -> s.cutoff
s [C3 _ _ _]
"#
    ));
}

#[test]
fn r25a_builtin_chain_pattern_methods() {
    let src = r#"bpm: 120
root: C
scale: #minor
mastering: #raw
automix: off
lead = Saw(cutoff: 1600hz)
pad = Saw(cutoff: 1200hz)
fn shift_and_shape(pat, shift) {
return pat.filter(n => n > 0).map((n, i) => n + shift).fast(2).slow(2).octave(1)
}
fn voice_chords(prog, vel_scale) {
return prog.drop2().voice_lead().map_velocity(v => v * vel_scale)
}
fn spread_voicing(ch) {
return ch.spread()
}
#main 1bar {
lead shift_and_shape([60, 0, 63, 67], 2)
pad voice_chords([Cm7.spread(), Fm7, G7, Cm7], 0.8)
}
song {
    #main
}
"#;
    let graph = compile_clean_graph(src);
    let note_ons = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .count();
    assert!(note_ons >= MIN_FN_CHAIN_NOTE_ONS);

    let bad_fn_src = r#"bpm: 120
lead = Saw()
fn broken_chain(pat) {
    return pat.totally_nonexistent_chain_xyz(1)
}
#main 1bar {
    lead broken_chain([C3, E3, G3, C4])
}
song {
    #main
}
"#;
    assert!(has_error_diagnostic(bad_fn_src));
}

#[test]
fn r25_f08_unaliased_file_import_sections() {
    let dir = r25a_scratch_dir();
    if let Err(err) = std::fs::create_dir_all(&dir) {
        panic!("create_dir_all failed: {err}");
    }
    let file_a = dir.join("file_a.tona");
    let file_b = dir.join("file_b.tona");
    let main_vs = dir.join("main.tona");
    let bad_vs = dir.join("bad.tona");

    if let Err(err) = std::fs::write(
        &file_a,
        r#"lead_a = Saw(cutoff: 1500hz)
#sec_a 1bar {
    lead_a [C4 E4 G4 C5]
}
"#,
    ) {
        panic!("write file_a failed: {err}");
    }
    if let Err(err) = std::fs::write(
        &file_b,
        r#"lead_b = Square(cutoff: 1100hz)
#sec_b 1bar {
    lead_b [G3 B3 D4 G4]
}
"#,
    ) {
        panic!("write file_b failed: {err}");
    }
    if let Err(err) = std::fs::write(
        &main_vs,
        r#"bpm: 120
mastering: #raw
automix: off
use { sec_a } from "file_a.tona"
use { sec_b } from "file_b.tona"
song {
    #sec_a
    #sec_b
}
"#,
    ) {
        panic!("write main.tona failed: {err}");
    }
    if let Err(err) = std::fs::write(
        &bad_vs,
        r#"bpm: 120
use { nonexistent_sec } from "file_a.tona"
lead = Saw()
lead [C3 _ _ _]
"#,
    ) {
        panic!("write bad.tona failed: {err}");
    }

    let res = compile_file(&main_vs);
    let bad_res = compile_file(&bad_vs);
    if let Err(err) = std::fs::remove_dir_all(&dir) {
        panic!("remove_dir_all failed: {err}");
    }

    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("L{}:C{} [{}]: {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Unexpected file import issues: {issues:?}"
    );
    let graph = res
        .graph
        .unwrap_or_else(|| panic!("Expected compiled graph from main.tona"));
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let bar1 = rt.process_block(FRAMES_ONE_BAR_120BPM);
    let bar2 = rt.process_block(FRAMES_ONE_BAR_120BPM);
    assert!(stereo_rms(&bar1) > MIN_AUDIBLE_RMS && stereo_rms(&bar2) > MIN_AUDIBLE_RMS);
    assert!(
        bad_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("nonexistent_sec"))
    );
}

#[test]
fn r25_f09_section_symbolic_rr_mode_snap() {
    let src = r#"bpm: 120
mastering: #raw
automix: off
d = Drum(rr_mode: #cycle)
warper = Warp(warp_mode: #beats)
d > warper > out
#s1 1bar {
    d [x _ x _]
}
#s2 1bar {
    d.rr_mode = #no_repeat
    warper.warp_mode = #texture
    d [x _ x _]
}
song {
    #s1
    #s2
}
"#;
    let graph = compile_clean_graph(src);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();

    drop(rt.process_block(FRAMES_HALF_BAR_120BPM));
    assert!((read_runtime_node_param(&rt, "d", "rr_mode") - RR_MODE_CYCLE_ID).abs() < PARAM_TOL);
    assert!(
        (read_runtime_node_param(&rt, "warper", "warp_mode") - WARP_MODE_BEATS_ID).abs()
            < PARAM_TOL
    );

    drop(rt.process_block(FRAMES_ONE_BAR_120BPM));
    assert!(
        (read_runtime_node_param(&rt, "d", "rr_mode") - RR_MODE_NO_REPEAT_ID).abs() < PARAM_TOL
    );
    assert!(
        (read_runtime_node_param(&rt, "warper", "warp_mode") - WARP_MODE_TEXTURE_ID).abs()
            < PARAM_TOL
    );
}

#[test]
fn r25_f10_macro_bounds_and_voice_slice_tags() {
    let valid_src = r#"bpm: 120
mastering: #raw
automix: off
lead = Saw(cutoff: 800hz).lpf(cutoff: 1200hz, res: 0.3).reverb(mix: 0.2)
fm = Fm(algo: 2, op2_level: 0.4)
vox = Voice(model: #formant, slice: #syllable)
vox_line = Voice(model: #formant, slice: #line)
vox_legato = Voice(model: #formant, slice: #legato)
macro morph = 0.5 {
lead.lpf.cutoff: 200hz..8000hz,
lead.lpf.res: 0.1..0.8,
lead.reverb.mix: 0.1..0.7,
fm.op2_level: 0.0..0.9
}
#main 1bar {
lead [C3 E3 G3 C4]
fm [C4 _ G4 _]
vox [C4 E4]
"la la"
vox_line [G4 C5]
"oh yeah"
vox_legato [E4 G4]
"stay here"
}
song {
    #main
}
"#;
    drop(compile_clean_graph(valid_src));

    for target in [
        "lead.lpf.cutoff: -200hz..999999hz",
        "lead.reverb.mix: -2.0..50.0",
        "fm.op2_level: -1.5..99.0",
    ] {
        let src = format!(
            r#"bpm: 120
lead = Saw().lpf(cutoff: 1000hz).reverb(mix: 0.2)
fm = Fm(algo: 2)
macro bad_m = 0.5 {{ {target} }}
lead [C3 _ _ _]
fm [C4 _ _ _]
"#
        );
        assert!(has_error_diagnostic(&src), "Expected error on `{target}`");
    }

    for ctor in [
        "Voice(model: #formant, slice: #0)",
        "Voice(model: #formant, slice: #1)",
        "Voice(model: #formant, slice: #bogus_slice_mode)",
        "Voice(model: #formant, slices: #bogus_slice_mode)",
    ] {
        let src = format!(
            r#"bpm: 120
v = {ctor}
v [C4 E4]
"la la"
"#
        );
        assert!(has_error_diagnostic(&src), "Expected error on `{ctor}`");
    }
}
