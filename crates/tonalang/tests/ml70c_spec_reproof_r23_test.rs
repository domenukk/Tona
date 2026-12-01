//! `ML.70c` Round-23 Gate R regression suite covering `R23-F01` .. `R23-F06`:
//! - `R23-F01`: Dotted `<voice>.snappy` routes per-pad into `pad{idx}_snap` without clobbering
//!   other pads, and `Drum` `choke` preserves independent choke groups `0.0..=16.0` (with kit-wide
//!   broadcast when unscoped).
//! - `R23-F02`: `tona_fmt_fix` upgrades dotted Appendix B parameter aliases (`kick.vol:` ->
//!   `kick.gain:`, `snare.dec:` -> `snare.decay:`, `kick.resonance:` -> `res:`) and comma-delimited
//!   legacy `.` rests (`[C3, ., E3, G3]` -> `[C3 _ E3 G3]`) while preserving commas inside `(...)`.
//! - `R23-F03`: Multi-dot call kwargs (`Drum(a.b.c: 1)`), unbridged dotted `Drum` keys
//!   (`clap.rr_mode`, `kick.vel_curve`), and bogus `Drum(rr_mode: #bogus)` tags emit
//!   `SEVERITY_ERROR`.
//! - `R23-F04`: Selective `use { SubKit } from b` resolves module-internal chained `preset`s
//!   without false positives, and module-qualified `m.K(...)` calls run full named-arg validation.
//! - `R23-F05`: `Drum` `decay` rejects musical `bars`/`beats` units and unitless values `> 1.0`,
//!   and `#section` sweeps plus step locks enforce parameter unit and range bounds.
//! - `R23-F06`: Numeric `Voice` (`breath`, `gain`, `vibrato`, `formant`) and `VideoOut` (`bloom`)
//!   parameters reject `#tag` symbols while preserving valid symbolic `#tag` parameters.

use tonalang::{
    compile, format_script,
    formatter::tona_fmt_fix,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_ONE_SEC: usize = 48_000;
const PARAM_TOL: f32 = 1.0e-4;
const MIN_AUDIBLE_RMS: f32 = 2.5e-3;

const EXPECTED_KICK_SNAP: f32 = 0.85;
const EXPECTED_SNARE_SNAP: f32 = 0.15;
const EXPECTED_HAT_SNAP_DEFAULT: f32 = 0.0;

const CHOKE_GROUP_HATS: f32 = 1.0;
const CHOKE_GROUP_CYMBALS: f32 = 2.0;
const CHOKE_GROUP_KIT_BROADCAST: f32 = 3.0;

const EXPECTED_MOD_K_KICK_DECAY_RT: f32 = 0.20;
const EXPECTED_MOD_K_SNARE_DECAY_RT: f32 = 0.30;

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

#[must_use]
fn has_error_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

#[must_use]
fn has_removed_spelling_diagnostic(source: &str) -> bool {
    compile(source)
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling))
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

#[test]
fn r23_f01_dotted_snappy_pad_isolation_and_independent_choke_groups() {
    let iso_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        d = Drum(kick.punch: 0.85, snare.snappy: 0.15)\n\
        #s 1bar {\n    d [kick snare]\n}\n\
        song {\n    #s\n}\n";
    let g_iso = compile_clean_graph(iso_src);
    let mut rt_iso = AudioRuntime::new(SR_48K);
    rt_iso.load_graph(g_iso, false);
    let pad0_snap = read_runtime_node_param(&rt_iso, "d", "pad0_snap");
    let pad1_snap = read_runtime_node_param(&rt_iso, "d", "pad1_snap");
    let pad2_snap = read_runtime_node_param(&rt_iso, "d", "pad2_snap");
    assert!(
        (pad0_snap - EXPECTED_KICK_SNAP).abs() < PARAM_TOL
            && (pad1_snap - EXPECTED_SNARE_SNAP).abs() < PARAM_TOL
            && (pad2_snap - EXPECTED_HAT_SNAP_DEFAULT).abs() < PARAM_TOL,
        "Expected isolated pad0..2_snap=(0.85, 0.15, 0.0), got ({pad0_snap}, {pad1_snap}, {pad2_snap})"
    );

    let choke_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        d = Drum(hat_c.choke: 1, hat_o.choke: 1, crash.choke: 2, ride.choke: 2, hat_o.decay: 1.4s, crash.decay: 1.4s)\n\
        k = Drum(choke: 3)\n\
        #s 1bar {\n\
            d [hat_o crash hat_c ride]\n\
            k [x _ _ _]\n\
        }\n\
        song {\n    #s\n}\n";
    let g_choke = compile_clean_graph(choke_src);
    let mut rt_choke = AudioRuntime::new(SR_48K);
    rt_choke.load_graph(g_choke, false);
    let hat_c_choke = read_runtime_node_param(&rt_choke, "d", "pad2_choke");
    let hat_o_choke = read_runtime_node_param(&rt_choke, "d", "pad3_choke");
    let crash_choke = read_runtime_node_param(&rt_choke, "d", "pad5_choke");
    let ride_choke = read_runtime_node_param(&rt_choke, "d", "pad6_choke");
    let kit_pad0_choke = read_runtime_node_param(&rt_choke, "k", "pad0_choke");
    let kit_pad15_choke = read_runtime_node_param(&rt_choke, "k", "pad15_choke");
    assert!(
        (hat_c_choke - CHOKE_GROUP_HATS).abs() < PARAM_TOL
            && (hat_o_choke - CHOKE_GROUP_HATS).abs() < PARAM_TOL
            && (crash_choke - CHOKE_GROUP_CYMBALS).abs() < PARAM_TOL
            && (ride_choke - CHOKE_GROUP_CYMBALS).abs() < PARAM_TOL
            && (kit_pad0_choke - CHOKE_GROUP_KIT_BROADCAST).abs() < PARAM_TOL
            && (kit_pad15_choke - CHOKE_GROUP_KIT_BROADCAST).abs() < PARAM_TOL,
        "Expected independent choke groups (1, 1, 2, 2, 3, 3), got ({hat_c_choke}, {hat_o_choke}, {crash_choke}, {ride_choke}, {kit_pad0_choke}, {kit_pad15_choke})"
    );

    rt_choke.play();
    let (left, right) = rt_choke.process_block(FRAMES_ONE_SEC);
    assert!(
        left.iter().chain(right.iter()).all(|s| s.is_finite()),
        "Expected finite stereo PCM from independent Drum choke groups"
    );
    let rms = rms_slice(&left).max(rms_slice(&right));
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "Expected audible output from Drum choke group pattern, got rms={rms}"
    );
}

#[test]
fn r23_f02_tona_fmt_fix_rewrites_dotted_removed_spellings_and_comma_rests() {
    let legacy_script = "tempo: 122\n\
        mastering: raw\n\
        automix: off\n\
        let lead = Saw(cut: 1200.hz, resonance: 0.35) > Reverb(room_size: 0.4, mix: 0.2)\n\
        synth drums = DrumMachine(kick.vol: 0.8, snare.dec: 300.ms)\n\
        synth perc = DrumMachine(kick.resonance: 0.45)\n\
        section #main(1.bar) {\n\
            lead.play([C3(decay: 200.ms, gain: -3.db), ., E3, G3])\n\
            drums.step([kick, snare, kick, snare])\n\
            perc.step([x(3, 8), .])\n\
        }\n\
        arrangement {\n\
            #main\n\
        }\n";
    assert!(
        has_removed_spelling_diagnostic(legacy_script),
        "Unfixed Appendix B script must emit RemovedSpelling diagnostics"
    );

    let fixed = tona_fmt_fix(legacy_script);
    assert!(
        fixed.contains("kick.gain: 0.8") && fixed.contains("snare.decay: 300ms"),
        "Expected dotted `kick.vol` / `snare.dec` rewritten to `kick.gain` / `snare.decay`:\n{fixed}"
    );
    assert!(
        fixed.contains("Drum(res: 0.45)"),
        "Expected `kick.resonance:` rewritten to kit-level `res:`:\n{fixed}"
    );
    assert!(
        fixed.contains("C3(decay: 200ms, gain: -3db) _ E3 G3"),
        "Expected comma-delimited `.` rest rewritten to `_` while preserving lock commas:\n{fixed}"
    );
    assert!(
        fixed.contains("x(3, 8) _"),
        "Expected Euclidean commas preserved inside `x(3, 8)` while stripping step comma:\n{fixed}"
    );
    assert_eq!(
        format_script(&fixed),
        fixed,
        "Expected `tona_fmt_fix` output to satisfy `format_script` idempotence"
    );

    let graph = compile_clean_graph(&fixed);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let (left, right) = rt.process_block(FRAMES_ONE_SEC);
    let rms = rms_slice(&left).max(rms_slice(&right));
    assert!(
        rms > MIN_AUDIBLE_RMS,
        "Expected audible PCM after `tona_fmt_fix`, got rms={rms}"
    );
}

#[test]
fn r23_f03_multi_dot_kwargs_dotted_rr_mode_and_drum_rr_tag_validation() {
    let invalid_cases = [
        (
            "triple_dot_kwarg",
            "d = Drum(a.b.c: 1)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "quad_dot_kwarg",
            "d = Drum(kick.snare.hat.decay: 200ms)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "dotted_clap_rr_mode",
            "d = Drum(clap.rr_mode: #random)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "dotted_kick_vel_curve",
            "d = Drum(kick.vel_curve: 0.25)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "kit_rr_mode_bogus_tag",
            "d = Drum(rr_mode: #totally_bogus_rr)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
    ];
    for (label, script) in invalid_cases {
        assert!(
            has_error_diagnostic(script),
            "Expected SEVERITY_ERROR for `{label}`, got 0 errors"
        );
    }

    let valid_rr = "bpm: 120\nmastering: #raw\nautomix: off\n\
        s = Sample(\"kick.wav\", rr_mode: #random)\n\
        d = Drum(kick.decay: 250ms)\n\
        #s 1bar {\n\
            s [C3]\n\
            d [x]\n\
        }\n\
        song {\n    #s\n}\n";
    let g_valid = compile_clean_graph(valid_rr);
    assert!(
        !g_valid.nodes.is_empty(),
        "Expected non-empty compiled graph for valid round-robin configuration"
    );
}

#[test]
fn r23_f04_selective_module_chained_preset_and_module_qualified_ctor_validation() {
    let valid_selective_chained = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module b {\n\
            preset BaseKit(punch_v: 0.5) = Drum(punch: punch_v, decay: 500ms)\n\
            preset SubKit(snap_v: 0.3) = BaseKit(punch_v: 0.7)\n\
        }\n\
        use { SubKit } from b\n\
        drums_sub = SubKit(snap_v: 0.6, kick.decay: 300ms)\n\
        #s1 1bar {\n    drums_sub [kick snare kick snare]\n}\n\
        song {\n    #s1\n}\n";
    let g_sub = compile_clean_graph(valid_selective_chained);
    assert!(
        !g_sub.nodes.is_empty(),
        "Expected non-empty graph for selective `SubKit` chained preset"
    );

    let valid_mod_qualified = "bpm: 120\nmastering: #raw\nautomix: off\n\
        module m {\n\
            preset K(p: 0.5) = Drum(punch: p, decay: 400ms)\n\
        }\n\
        drums_k = m.K(p: 0.75, snare.decay: 600ms)\n\
        drums_fx = m.K(p: 0.75, snare.decay: 600ms).lpf(2khz)\n\
        #s1 1bar {\n\
            drums_k [kick snare]\n\
            drums_fx [kick snare]\n\
        }\n\
        song {\n    #s1\n}\n";
    let g_qual = compile_clean_graph(valid_mod_qualified);
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g_qual, false);
    let kick_dec = read_runtime_node_param(&rt, "drums_k", "pad0_decay");
    let snare_dec = read_runtime_node_param(&rt, "drums_k", "pad1_decay");
    assert!(
        (kick_dec - EXPECTED_MOD_K_KICK_DECAY_RT).abs() < PARAM_TOL
            && (snare_dec - EXPECTED_MOD_K_SNARE_DECAY_RT).abs() < PARAM_TOL,
        "Expected `m.K(...)` pad0_decay=0.20 and pad1_decay=0.30, got ({kick_dec}, {snare_dec})"
    );

    let invalid_cases = [
        (
            "mod_qual_unknown_kw",
            "module m {\n    preset K(p: 0.5) = Drum(punch: p)\n}\ndrums_k = m.K(nonexistent_kw: 1.0)\n#s 1bar {\n    drums_k [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "mod_qual_chained_fx_unknown_kw",
            "module m {\n    preset K(p: 0.5) = Drum(punch: p)\n}\ndrums_k = m.K(nonexistent_kw: 1.0).lpf(1.2khz)\n#s 1bar {\n    drums_k [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "selective_chained_unknown_kw",
            "module b {\n    preset BaseKit(punch_v: 0.5) = Drum(punch: punch_v)\n    preset SubKit(snap_v: 0.3) = BaseKit(punch_v: 0.7)\n}\nuse { SubKit } from b\ndrums_sub = SubKit(totally_bogus: 1.0)\n#s 1bar {\n    drums_sub [x]\n}\nsong {\n    #s\n}\n",
        ),
    ];
    for (label, script) in invalid_cases {
        assert!(
            has_error_diagnostic(script),
            "Expected SEVERITY_ERROR for `{label}`, got 0 errors"
        );
    }

    let mod_qual_removed = "module m {\n    preset K(p: 0.5) = Drum(punch: p)\n}\ndrums_k = m.K(kick.vol: 0.5)\n#s 1bar {\n    drums_k [x]\n}\nsong {\n    #s\n}\n";
    assert!(
        has_removed_spelling_diagnostic(mod_qual_removed),
        "Expected DiagnosticCode::RemovedSpelling on `m.K(kick.vol: 0.5)`"
    );
}

#[test]
fn r23_f05_drum_decay_bars_beats_unitless_and_section_ramp_step_lock_bounds() {
    let invalid_cases = [
        (
            "ctor_decay_2bars",
            "d = Drum(#kick, decay: 2bars)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "ctor_decay_2beats",
            "d = Drum(decay: 2beats)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "ctor_decay_unitless_1_5",
            "d = Drum(kick.decay: 1.5)\n#s 1bar {\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "section_sweep_hz",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d.kick.decay -> 440hz over 1bar\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "section_sweep_2bars",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d.kick.decay -> 2bars over 1bar\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "section_sweep_99s",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d.kick.decay -> 99s over 1bar\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "section_sweep_neg_5ms",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d.kick.decay -> -5ms over 1bar\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "section_sweep_unitless_1_5",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d.kick.decay -> 1.5 over 1bar\n    d [x]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "step_lock_hz",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d [x(decay: 440hz)]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "step_lock_2beats",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d [x(decay: 2beats)]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "step_lock_99s",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d [x(decay: 99s)]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "step_lock_neg_5ms",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d [x(decay: -5ms)]\n}\nsong {\n    #s\n}\n",
        ),
        (
            "step_lock_unitless_1_5",
            "d = Drum(decay: 200ms)\n#s 1bar {\n    d [x(decay: 1.5)]\n}\nsong {\n    #s\n}\n",
        ),
    ];
    for (label, script) in invalid_cases {
        assert!(
            has_error_diagnostic(script),
            "Expected SEVERITY_ERROR for `{label}`, got 0 errors"
        );
    }

    let valid_src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        d = Drum(decay: 0.5)\n\
        s = Saw(cutoff: 1.2khz).delay(time: 2beats, feedback: 0.25, mix: 0.2)\n\
        #s 1bar {\n\
            d.kick.decay -> 900ms over 1bar #lin\n\
            s.cutoff -> 3.6khz over 1bar #lin\n\
            d [x(decay: 700ms) snare(decay: 0.4)]\n\
            s [C3(cutoff: 800hz) E3(res: 0.5)]\n\
        }\n\
        song {\n    #s\n}\n";
    let graph = compile_clean_graph(valid_src);
    assert!(
        !graph.nodes.is_empty(),
        "Expected valid normalized/SI Drum decay and tempo-synced Delay to compile cleanly"
    );
}

#[test]
fn r23_f06_voice_and_video_out_numeric_params_reject_symbol_tags() {
    let invalid_cases = [
        (
            "voice_breath_bogus_tag",
            "vox = Voice(model: #formant, breath: #bogus_tag)\n#s 1bar {\n    vox [C4]\n    \"la\"\n}\nsong {\n    #s\n}\n",
        ),
        (
            "voice_gain_bogus_tag",
            "vox = Voice(model: #formant, gain: #bogus_tag)\n#s 1bar {\n    vox [C4]\n    \"la\"\n}\nsong {\n    #s\n}\n",
        ),
        (
            "voice_vibrato_bogus_tag",
            "vox = Voice(model: #formant, vibrato: #bogus_tag)\n#s 1bar {\n    vox [C4]\n    \"la\"\n}\nsong {\n    #s\n}\n",
        ),
        (
            "voice_formant_bogus_tag",
            "vox = Voice(model: #formant, formant: #bogus_tag)\n#s 1bar {\n    vox [C4]\n    \"la\"\n}\nsong {\n    #s\n}\n",
        ),
        (
            "video_out_bloom_bogus_tag",
            "vis = VideoOut(scene: #cyberpunk_spectrum, bloom: #bogus_tag)\nlead = Saw()\n#s 1bar {\n    lead [C3]\n}\nsong {\n    #s\n}\n",
        ),
    ];
    for (label, script) in invalid_cases {
        assert!(
            has_error_diagnostic(script),
            "Expected SEVERITY_ERROR for `{label}`, got 0 errors"
        );
    }

    let valid_symbolic = "bpm: 120\nmastering: #raw\nautomix: off\n\
        vis = VideoOut(scene: #cyberpunk_spectrum, theme: #auto, spectrum: #off, scope: #off, bloom: 0.8)\n\
        vox = Voice(voice: #soprano, model: #formant, vowel: #a, breath: 0.04, gain: 0.85)\n\
        #s 1bar {\n\
            vox [C4]\n\
            \"la\"\n\
        }\n\
        song {\n    #s\n}\n";
    let graph = compile_clean_graph(valid_symbolic);
    assert!(
        !graph.nodes.is_empty(),
        "Expected valid symbolic Voice and VideoOut tags to compile cleanly"
    );
}
