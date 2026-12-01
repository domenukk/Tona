//! `ML.70c` Round-24 Gate R regression suite covering `R24-F01` .. `R24-F06`:
//! - `R24-F01`: Selective `module` and `.tona` file imports of chained `preset`s (`SubKit` ->
//!   `BaseKit` -> `Drum`) and `fn`s (`quad_val` -> `double_val`) preserve defining lexical scope
//!   at runtime and in strict diagnostics, provisioning real `DrumMachine` nodes.
//! - `R24-F02`: `Drum(rr_mode: #cycle | #seq | #random | #no_repeat)` and `Drum(round_robin: ...)`
//!   are accepted and bridged onto `DrumMachineNode`, while numeric `rr_mode` and dotted
//!   `<voice>.rr_mode` emit `SEVERITY_ERROR`.
//! - `R24-F03`: `tona_fmt_fix` preserves expression array literals (`[0, 0]`, `[1, 2]`) and quoted
//!   string literals (`"user@8"`, `"q?50%"`, `"keep [0, 0] and . untouched"`) while upgrading
//!   dotted aliases and legacy pattern rests.
//! - `R24-F04`: Canonical drum voices `#tom_hi`, `#tom_mid`, `#tom_lo`, `#hats_c`, and `#sub_kick`
//!   route to their dedicated pads (`pad8`, `pad9`, `pad10`, `pad2`, `pad0`) and accept dotted
//!   `<voice>.<param>` constructor and sweep selectors.
//! - `R24-F05`: `macro` target `min..max` endpoints enforce unit/range bounds, `Drum` `choke`
//!   enforces `0..=16`, and dimensionless parameters (`Fm` `op2_level`, `VideoOut` `bloom`/`zoom`)
//!   reject physical units (`hz`, `ms`, `db`).
//! - `R24-F06`: Symbolic `#tag` parameters on `Voice` and `VideoOut` reject raw numeric enum
//!   indices (`0`, `1`, `2`) and all-digit `#0`/`#1` tags.

use std::path::PathBuf;

use tonalang::{
    compile, compile_file, format_script,
    formatter::tona_fmt_fix,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_TWO_SEC: usize = 96_000;
const FRAMES_SHORT_BLOCK: usize = 4_096;
const PARAM_TOL: f32 = 1.0e-4;
const MIN_AUDIBLE_RMS: f32 = 1.0e-2;

const EXPECTED_SUBKIT_KICK_DECAY: f32 = 0.15;
const EXPECTED_SUBKIT_KICK_SNAP: f32 = 0.80;
const EXPECTED_VOICE_DECAY_1800MS: f32 = 0.90;

const RR_MODE_CYCLE_ID: f32 = 0.0;
const RR_MODE_RANDOM_ID: f32 = 1.0;
const RR_MODE_NO_REPEAT_ID: f32 = 2.0;

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("L{}:C{} [{}]: {}", d.line, d.column, d.severity, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings, got: {issues:?}\n--- SOURCE ---\n{source}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

fn assert_compiles_cleanly(source: &str) {
    drop(compile_clean_graph(source));
}

#[must_use]
fn has_error_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

#[must_use]
fn rms_slice(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&sample| f64::from(sample) * f64::from(sample))
        .sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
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
    let dense = *rt
        .context
        .state
        .node_id_to_dense
        .get(&id)
        .unwrap_or_else(|| panic!("Missing dense slot for `{node_name}`"));
    let node = rt
        .context
        .state
        .nodes
        .get(dense)
        .and_then(Option::as_ref)
        .unwrap_or_else(|| panic!("Missing live node for `{node_name}`"));
    node.get_parameter(param)
        .and_then(|val| val.as_control())
        .unwrap_or(f32::NAN)
}

#[must_use]
fn r24_scratch_dir() -> PathBuf {
    std::env::temp_dir().join(format!("tona_r24_f01_{}", std::process::id()))
}

#[test]
fn r24_f01_selective_and_file_chained_preset_and_helper_fn_lexical_scope() {
    let src_selective = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module b {\n\
            preset BaseKit(p: 0.5) = Drum(punch: p)\n\
            preset SubKit(p: 0.7) = BaseKit(p: p)\n\
        }\n\
        use { SubKit } from b\n\
        drums_s = SubKit(p: 0.8, kick.decay: 300ms)\n\
        #s 1bar {\n    drums_s [kick snare kick snare]\n}\n\
        song {\n    #s\n}\n";
    let g_sel = compile_clean_graph(src_selective);
    let has_drum = g_sel
        .nodes
        .values()
        .any(|n| n.module_type.eq_ignore_ascii_case("DrumMachine"));
    assert!(
        has_drum,
        "Selective `use {{ SubKit }} from b` must instantiate `DrumMachine`, got: {:?}",
        g_sel.nodes.keys().collect::<Vec<_>>()
    );
    let mut rt_sel = AudioRuntime::new(SR_48K);
    rt_sel.load_graph(g_sel, false);
    rt_sel.play();
    let (l_sel, r_sel) = rt_sel.process_block(FRAMES_TWO_SEC);
    let rms_sel = rms_slice(&l_sel).max(rms_slice(&r_sel));
    let p0_dec = read_runtime_node_param(&rt_sel, "drums_s", "pad0_decay");
    let p0_snap = read_runtime_node_param(&rt_sel, "drums_s", "pad0_snap");
    assert!(
        rms_sel > MIN_AUDIBLE_RMS
            && (p0_dec - EXPECTED_SUBKIT_KICK_DECAY).abs() < PARAM_TOL
            && (p0_snap - EXPECTED_SUBKIT_KICK_SNAP).abs() < PARAM_TOL,
        "Expected audible DrumMachine (decay=0.15, snap=0.80), got rms={rms_sel}, dec={p0_dec}, snap={p0_snap}"
    );

    let dir = r24_scratch_dir();
    if let Err(err) = std::fs::create_dir_all(&dir) {
        panic!("Failed creating scratch dir {}: {err}", dir.display());
    }
    let lib_path = dir.join("chained_kit_lib.tona");
    let main_path = dir.join("chained_kit_main.tona");
    if let Err(err) = std::fs::write(
        &lib_path,
        "preset BaseKit(p: 0.5) = Drum(punch: p)\npreset SubKit(p: 0.7) = BaseKit(p: p)\n",
    ) {
        panic!("Failed writing lib file: {err}");
    }
    if let Err(err) = std::fs::write(
        &main_path,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         use { SubKit } from \"chained_kit_lib.tona\"\n\
         drums_f = SubKit(p: 0.8, kick.decay: 300ms)\n\
         #s 1bar {\n    drums_f [kick snare kick snare]\n}\n\
         song {\n    #s\n}\n",
    ) {
        panic!("Failed writing main file: {err}");
    }
    let file_res = compile_file(&main_path);
    if let Err(err) = std::fs::remove_dir_all(&dir) {
        panic!("Failed cleaning scratch dir {}: {err}", dir.display());
    }
    let file_issues: Vec<String> = file_res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("L{}:C{} {}", d.line, d.column, d.message))
        .collect();
    assert!(
        file_issues.is_empty(),
        "File-selective chained preset import emitted diagnostics: {file_issues:?}"
    );
    let g_file = file_res
        .graph
        .unwrap_or_else(|| panic!("Expected compiled graph from file import"));
    assert!(
        g_file
            .nodes
            .values()
            .any(|n| n.module_type.eq_ignore_ascii_case("DrumMachine")),
        "File-selective `use {{ SubKit }}` must instantiate `DrumMachine`"
    );

    let src_mod_fn = "module m_fn {\n\
            fn double_val(x) {\n        return x * 2\n    }\n\
            fn quad_val(x) {\n        return double_val(double_val(x))\n    }\n\
        }\n\
        use { quad_val } from m_fn\n\
        assert_eq(quad_val(3), 12)\n";
    assert_compiles_cleanly(src_mod_fn);
}

#[test]
fn r24_f02_drum_rr_mode_and_round_robin_kit_bridge_and_validation() {
    for (kw, tag, expected_id) in [
        ("rr_mode", "#cycle", RR_MODE_CYCLE_ID),
        ("rr_mode", "#seq", RR_MODE_CYCLE_ID),
        ("rr_mode", "#random", RR_MODE_RANDOM_ID),
        ("rr_mode", "#no_repeat", RR_MODE_NO_REPEAT_ID),
        ("round_robin", "#random", RR_MODE_RANDOM_ID),
    ] {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             d = Drum({kw}: {tag})\n\
             #s 1bar {{\n    d [x x x x]\n}}\n\
             song {{\n    #s\n}}\n"
        );
        let g = compile_clean_graph(&src);
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(g, false);
        let (l, r) = rt.process_block(FRAMES_SHORT_BLOCK);
        assert_eq!(l.len(), r.len());
        let got = read_runtime_node_param(&rt, "d", "rr_mode");
        assert!(
            (got - expected_id).abs() < PARAM_TOL,
            "`Drum({kw}: {tag})` bridged rr_mode={got}, expected {expected_id}"
        );
    }

    let qual_src = "bpm: 120\n\
        module b {\n\
            preset BaseKit(p: 0.5) = Drum(punch: p)\n\
            preset SubKit(p: 0.7) = BaseKit(p: p)\n\
        }\n\
        d = b.SubKit(p: 0.8, kick.decay: 300ms, rr_mode: #cycle)\n\
        #s 1bar {\n    d [x]\n}\n\
        song {\n    #s\n}\n";
    assert_compiles_cleanly(qual_src);

    for bad in [
        "d = Drum(rr_mode: #bogus)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        "d = Drum(rr_mode: 1)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        "d = Drum(round_robin: 0)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        "d = Drum(clap.rr_mode: #random)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
    ] {
        assert!(
            has_error_diagnostic(bad),
            "Expected error diagnostic on `{bad}`"
        );
    }
}

#[test]
fn r24_f03_tona_fmt_fix_preserves_expression_arrays_and_quoted_strings() {
    let array_and_str_src = "arr_zero = [0, 0]\n\
        arr_pair = [1, 2]\n\
        names = [\"a\", \"b\"]\n\
        tags = [\"user@8\", \"q?50%\"]\n\
        banner = \"keep [0, 0] and . untouched\"\n\
        assert_eq(arr_zero, [0, 0])\n\
        assert_eq(arr_pair, [1, 2])\n\
        assert_eq(names, [\"a\", \"b\"])\n\
        assert_eq(tags, [\"user@8\", \"q?50%\"])\n\
        assert_eq(banner, \"keep [0, 0] and . untouched\")\n";
    let fixed_arrays = tona_fmt_fix(array_and_str_src);
    assert!(
        fixed_arrays.contains("[0, 0]") || fixed_arrays.contains("[0 0]"),
        "`tona_fmt_fix` destroyed `[0, 0]` array literal:\n{fixed_arrays}"
    );
    assert!(
        !fixed_arrays.contains("user@0.8")
            && !fixed_arrays.contains("q?0.5")
            && !fixed_arrays.contains("keep 0@0"),
        "`tona_fmt_fix` mutated string literal contents:\n{fixed_arrays}"
    );
    assert_compiles_cleanly(&fixed_arrays);
    assert_eq!(format_script(&fixed_arrays), fixed_arrays);

    let pat_src = "bpm: 120\n\
        lead = Saw(cutoff: 1.5khz)\n\
        drums = Drum(kick.vol: 0.85, snare.dec: 220.ms, kick.resonance: 0.4)\n\
        #s 1.bar {\n\
            lead [<C3 E3 G3>, ., [D3, E3, F3]/3, C4(decay: 200.ms, vol: -3.db), E4]\n\
            drums [x(3, 8)]\n\
        }\n\
        song {\n    #s\n}\n";
    let fixed_pat = tona_fmt_fix(pat_src);
    assert!(
        fixed_pat.contains("kick.gain: 0.85")
            && fixed_pat.contains("snare.decay: 220ms")
            && fixed_pat.contains("res: 0.4")
            && fixed_pat.contains("<C3 E3 G3> _")
            && fixed_pat.contains("C4(decay: 200ms, gain: -3db) E4")
            && fixed_pat.contains("x(3, 8)"),
        "Unexpected pattern rewrite output:\n{fixed_pat}"
    );
    assert_compiles_cleanly(&fixed_pat);
    assert_eq!(format_script(&fixed_pat), fixed_pat);
}

#[test]
fn r24_f04_canonical_drum_voices_pad_routing_and_dotted_selectors() {
    for (voice_name, decay_param) in [
        ("tom_hi", "pad8_decay"),
        ("tom_mid", "pad9_decay"),
        ("tom_lo", "pad10_decay"),
        ("hats_c", "pad2_decay"),
        ("sub_kick", "pad0_decay"),
    ] {
        let single_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             d = Drum(#{voice_name}, decay: 1800ms)\n\
             #s 1bar {{\n    d [x]\n}}\n\
             song {{\n    #s\n}}\n"
        );
        let g = compile_clean_graph(&single_src);
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(g, false);
        let (l, r) = rt.process_block(FRAMES_SHORT_BLOCK);
        assert_eq!(l.len(), r.len());
        let got_dec = read_runtime_node_param(&rt, "d", decay_param);
        assert!(
            (got_dec - EXPECTED_VOICE_DECAY_1800MS).abs() < PARAM_TOL,
            "`Drum(#{voice_name}, decay: 1800ms)` wrote `{decay_param}`={got_dec}, expected 0.90"
        );

        let dotted_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             d = Drum({voice_name}.decay: 360ms)\n\
             #s 1bar {{\n    d.{voice_name}.decay -> 600ms over 1bar #lin\n    d [x]\n}}\n\
             song {{\n    #s\n}}\n"
        );
        assert_compiles_cleanly(&dotted_src);
    }
}

#[test]
fn r24_f05_macro_endpoint_bounds_drum_choke_range_and_dimensionless_unit_rejection() {
    let hdr = "bpm: 120\nmastering: #raw\nautomix: off\n\
        lead = Saw(cutoff: 800hz).lpf(cutoff: 1.2khz).reverb(room: 0.5, mix: 0.2)\n\
        drums = Drum(decay: 250ms, hat_c.choke: 16)\n\
        fm = Fm(algo: #cascade, op2_level: 0.3)\n";
    let valid_macro = format!(
        "{hdr}\
        macro energy = 0.5 {{\n\
            lead.lpf.cutoff: 300hz..4.2khz,\n\
            lead.reverb.mix: 0.1..0.75,\n\
            drums.kick.decay: 150ms..900ms,\n\
            drums.snare.gain: -12db..0db,\n\
            fm.op2_level: 0.2..0.9\n\
        }}\n\
        #s 1bar {{\n\
            energy -> 1.0 over 1bar #lin\n\
            lead [C4]\n\
            drums [x]\n\
            fm [C3]\n\
        }}\n\
        song {{\n    #s\n}}\n"
    );
    assert_compiles_cleanly(&valid_macro);

    for bad_target in [
        "lead.lpf.cutoff: -6db..999s",
        "lead.reverb.mix: 200hz..800hz",
        "drums.kick.decay: 100hz..800hz",
        "drums.kick.decay: 100ms..99s",
        "drums.kick.decay: 0.2..1.8",
        "drums.snare.gain: 200hz..800hz",
        "fm.op2_level: 50ms..500ms",
    ] {
        let src = format!(
            "{hdr}macro bad_m = 0.5 {{ {bad_target} }}\n\
             #s 1bar {{\n    bad_m -> 1.0 over 1bar\n    lead [C4]\n    drums [x]\n    fm [C3]\n}}\n\
             song {{\n    #s\n}}\n"
        );
        assert!(
            has_error_diagnostic(&src),
            "Expected error diagnostic on macro target `{bad_target}`"
        );
    }

    for bad_unit_or_range in [
        "d = Drum(hat_c.choke: -1)\n#s 1bar {\n    d [hat_c]\n}\nsong {\n    #s\n}\n",
        "d = Drum(hat_c.choke: 17)\n#s 1bar {\n    d [hat_c]\n}\nsong {\n    #s\n}\n",
        "d = Drum(hat_c.choke: 200ms)\n#s 1bar {\n    d [hat_c]\n}\nsong {\n    #s\n}\n",
        "fm = Fm(algo: #cascade, op2_level: 0.4)\n#s 1bar {\n    fm.op2_level -> 440hz over 1bar\n    fm [C3]\n}\nsong {\n    #s\n}\n",
        "fm = Fm(algo: #cascade, op2_level: 0.4)\n#s 1bar {\n    fm.op2_level -> 300ms over 1bar\n    fm [C3]\n}\nsong {\n    #s\n}\n",
        "lead = Saw()\nvis = VideoOut(scene: #cyberpunk, bloom: 440hz)\n#s 1bar {\n    lead [C4]\n}\nsong {\n    #s\n}\n",
        "lead = Saw()\nvis = VideoOut(scene: #cyberpunk, zoom: -3db)\n#s 1bar {\n    lead [C4]\n}\nsong {\n    #s\n}\n",
    ] {
        assert!(
            has_error_diagnostic(bad_unit_or_range),
            "Expected error diagnostic on `{bad_unit_or_range}`"
        );
    }
}

#[test]
fn r24_f06_voice_and_video_out_symbolic_tag_params_reject_numeric_indices_and_digit_tags() {
    let valid_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        vox = Voice(voice: #nova, model: #formant, vowel: #a, slice: #even, vibrato_depth: 0.4st, breath: 0.2, formant: -2st, gain: -3db)\n\
        phrase_vox = Voice(phrase: \"stamina\", voice: #robot, pitch: C3, bars: 2, slice: 4)\n\
        vis = VideoOut(scene: #cyberpunk, target_scene: #cyberpunk_spectrum, theme: #neon, transition: #crossfade, spectrum: #horizon_bars, scope: #lissajous, mirror: #quad, fps: 60, bloom: 0.45, zoom: 1.1)\n\
        #s 1bar {\n    vox [C4 D4 E4 G4]\n    \"la la la la\"\n    phrase_vox [0 1 2 3]\n}\n\
        song {\n    #s\n}\n";
    assert_compiles_cleanly(valid_src);

    for bad_vox_arg in [
        "Voice(model: #formant, voice: 0)",
        "Voice(model: 1)",
        "Voice(model: #formant, vowel: 2)",
        "Voice(model: #formant, slice: 0)",
    ] {
        let src = format!(
            "bpm: 120\nvox = {bad_vox_arg}\n#s 1bar {{\n    vox [C4]\n    \"la\"\n}}\nsong {{\n    #s\n}}\n"
        );
        assert!(
            has_error_diagnostic(&src),
            "Expected error diagnostic on `{bad_vox_arg}`"
        );
    }

    for bad_vid in [
        "VideoOut(0)",
        "VideoOut(scene: 0)",
        "VideoOut(target_scene: 1)",
        "VideoOut(theme: 1)",
        "VideoOut(transition: 0)",
        "VideoOut(spectrum: 1)",
        "VideoOut(scope: 1)",
        "VideoOut(mirror: 1)",
        "VideoOut(transition: #0)",
        "VideoOut(spectrum: #1)",
        "VideoOut(scope: #1)",
    ] {
        let src = format!(
            "bpm: 120\nlead = Saw()\nvis = {bad_vid}\n#s 1bar {{\n    lead [C4]\n}}\nsong {{\n    #s\n}}\n"
        );
        assert!(
            has_error_diagnostic(&src),
            "Expected error diagnostic on `{bad_vid}`"
        );
    }
}
