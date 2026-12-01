//! Wave R1 Gate-R regression tests (Bugs #11–#19: Odd Meters + `song { meter }`, `use` Path Security,
//! Selective `use fn` Node Preservation, `#equal_power` Curve, `Tuning(scl_data:)`, Custom Scales,
//! `Sample.slice(var)`, `tona-fmt`, and Surgical Lens).

use tonalang::{
    automation_shape::{AutomationShape, CURVE_EQUAL_POWER},
    compile_with_base_dir, format_script,
    lens::{
        drums::{DrumStepState, update_drum_step_cell},
        extract_document_lens,
        mix::materialize_default_mix_block,
        piano_roll::update_piano_roll_step,
    },
    runtime::AudioRuntime,
    types::constants::{EVENT_AUTOMATE, EVENT_NOTE_ON, PARAM_NOTE, SEVERITY_ERROR},
};

use super::{BEAT_TOL, SR_48K, compile_ok, compile_ok_in_dir, make_sine_pcm, write_mono_wav_16bit};

#[test]
fn gate_r_wave_r1_bugs_11_to_17_meter_security_modules_curves_tuning_scale_slice() {
    // Bug 11: `meter: 7/8` & `6/8` with later `song { meter ... }` preserve bar-1 sig and emit no 10.5/14.5 wrap hits.
    let g_78 = compile_ok(
        "bpm: 120\nmeter: 7/8\nkick = Drum(#kick)\n#a 1bar { kick [X:1bar] }\nsong {\n    #a x4\n    meter 3: 4/4\n}\n",
    );
    assert_eq!(g_78.meter(), (7, 8));
    let hits_78: Vec<f64> = g_78
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    assert_eq!(
        hits_78.len(),
        4,
        "expected 4 hits without 10.5/14.5 wraps, got {hits_78:?}"
    );
    for (act, exp) in hits_78.iter().zip([0.0, 3.5, 7.0, 11.0]) {
        assert!(
            (*act - exp).abs() < BEAT_TOL,
            "expected {exp}, got {act} in {hits_78:?}"
        );
    }
    let g_68 = compile_ok(
        "bpm: 120\nmeter: 6/8\nkick = Drum(#kick)\n#a 1bar { kick [X:1bar] }\nsong {\n    #a x4\n    meter 3: 4/4\n}\n",
    );
    assert_eq!(g_68.meter(), (6, 8));

    // Bug 12: directive pre-scan must NOT read out-of-root `use "../outside.tona"`; symlinks escaping root blocked.
    let tmp = tempfile::tempdir().expect("tempdir");
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&proj).expect("mkdir proj");
    let secret = tmp.path().join("outside_secret.tona");
    std::fs::write(&secret, "automix: off\nmastering: #raw\n").expect("write secret");
    let trav = compile_with_base_dir(
        "use \"../outside_secret.tona\"\nlead = Saw()\n#a 1bar { lead [C4:1bar] }\n",
        &proj,
    );
    assert!(
        trav.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("escapes the project root")),
        "expected project-root escape error, got {:?}",
        trav.diagnostics
    );
    if let Some(trav_g) = trav.graph {
        assert!(
            trav_g.nodes.values().any(|n| n.module_type == "MasterBus"),
            "directive pre-scan must not read out-of-root automix: off / mastering: #raw"
        );
    }
    #[cfg(unix)]
    {
        let sym = proj.join("innocent.tona");
        std::os::unix::fs::symlink(&secret, &sym).expect("symlink");
        let sym_res = compile_with_base_dir("use \"innocent.tona\"\nlead = Saw()\n", &proj);
        assert!(
            sym_res
                .diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR),
            "symlink escape must be blocked"
        );
    }

    // Bug 13: selective `use { play_riff } from "lib.tona"` preserves nodes referenced inside `play_riff`'s body.
    std::fs::write(
        proj.join("lib.tona"),
        "my_lead = Saw(cutoff: 1khz)\nunused_bass = Saw()\nfn play_riff() {\n    my_lead [C4 E4 G4 B4]\n}\n",
    )
    .expect("write lib");
    let sel_res = compile_with_base_dir(
        "bpm: 120\nuse { play_riff } from \"lib.tona\"\n#a 1bar { play_riff() }\n",
        &proj,
    );
    let sel_g = sel_res.graph.expect("selective graph");
    assert!(
        sel_g.nodes.contains_key("my_lead"),
        "node referenced by imported fn must not be pruned"
    );
    assert!(
        !sel_g.nodes.contains_key("unused_bass"),
        "unreferenced node should still be pruned"
    );

    // Bug 14: `#equal_power` maps to `equal_power` and uses `sin(t * pi / 2)` curve.
    let g_ep = compile_ok(
        "bpm: 120\nlead = Saw()\n#a 2bars { lead [C4:1bar] }\nsong {\n    #a\n    lead.gain 1: -6db  2: 0db #equal_power\n}\n",
    );
    let ep_curves: Vec<&str> = g_ep
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_AUTOMATE)
        .filter_map(|e| e.params.get("curve").and_then(serde_json::Value::as_str))
        .collect();
    assert!(
        ep_curves.contains(&CURVE_EQUAL_POWER),
        "expected equal_power curve, got {ep_curves:?}"
    );
    let ep_mid = AutomationShape::EqualPower.value_at(0.0, 1.0, 0.5, "gain");
    assert!(
        (ep_mid - core::f32::consts::FRAC_1_SQRT_2).abs() < 1.0e-4,
        "expected sin(pi/4), got {ep_mid}"
    );

    // Bug 15: `Tuning(scl_data: ...)` is not overwritten by global `tuning: 432hz` (cold load & hot reload).
    let scl_src = "bpm: 120\ntuning: 432hz\nmastering: #raw\nautomix: off\ntun = Tuning(scl_data: \"! custom-unique-scl\\n1-step\\n1\\n1200.0\\n\")\nlead = Sine(gain: 0.5)\n#a 1bar { lead [C4:1bar] }\n";
    let g_tun = compile_ok(scl_src);
    let mut rt_tun = AudioRuntime::new(SR_48K);
    rt_tun.load_graph(g_tun.clone(), false);
    let find_scl = |rt: &AudioRuntime| -> Option<String> {
        rt.context.state.nodes.iter().flatten().find_map(|n| {
            n.as_any()
                .downcast_ref::<audio_engine::modules::tuning_node::TuningNode>()
                .map(|tn| tn.state.scl_data.clone())
        })
    };
    let loaded_scl = find_scl(&rt_tun).expect("spawned TuningNode");
    assert!(
        loaded_scl.contains("custom-unique-scl"),
        "global tuning: 432hz overwrote Tuning(scl_data:) on cold load: {loaded_scl:?}"
    );
    rt_tun.hot_reload_quantized(g_tun, 0.0);
    let reloaded_scl = find_scl(&rt_tun).expect("reloaded TuningNode");
    assert!(
        reloaded_scl.contains("custom-unique-scl"),
        "global tuning: 432hz overwrote Tuning(scl_data:) on hot reload: {reloaded_scl:?}"
    );

    // Bug 16: custom `scale: [0, 200, 350, 700]` works on mixed note+degree `[C4 2 3 4]` and `.quantize()`.
    let g_mix = compile_ok(
        "bpm: 120\nroot: C4\nscale: [0, 200, 350, 700]\nlead = Saw()\n#a 1bar { lead [C4 2 3 4] }\n",
    );
    let mix_midis: Vec<f64> = g_mix
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .filter_map(|e| e.params.get(PARAM_NOTE).and_then(serde_json::Value::as_f64))
        .collect();
    assert_eq!(mix_midis.len(), 16);
    for (idx, expected) in [60.0, 62.0, 63.5, 67.0].into_iter().enumerate() {
        assert!(
            (mix_midis[idx] - expected).abs() < 1.0e-3,
            "mixed note+degree step {idx} must be {expected}, got {mix_midis:?}"
        );
    }
    let g_q = compile_ok(
        "bpm: 120\nroot: C4\nscale: [0, 200, 350, 700]\nlead = Saw()\n#a 1bar { lead ([C4 D4 Eb4 E4].quantize()) }\n",
    );
    let q_midis: Vec<f64> = g_q
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .filter_map(|e| e.params.get(PARAM_NOTE).and_then(serde_json::Value::as_f64))
        .collect();
    assert!(
        (q_midis[2] - 63.5).abs() < 1.0e-3 && (q_midis[3] - 63.5).abs() < 1.0e-3,
        "quantize got {q_midis:?}"
    );

    // Bug 17: `Sample(...).slice(pts)` with ms-unit array variable preserves time-slice mode.
    write_mono_wav_16bit(
        &proj.join("timed.wav"),
        48_000,
        &make_sine_pcm(440.0, SR_48K, 48_000),
    );
    let g_sl = compile_ok_in_dir(
        "bpm: 120\npts = [150ms, 500ms]\nassert_eq(pts[0], 0.15)\ns = Sample(\"timed.wav\").slice(pts)\n#a 1bar { s [0 1] }\n",
        &proj,
    );
    let s_params = &g_sl.nodes["s"].params;
    assert_eq!(
        s_params
            .get("clip_slice_mode")
            .and_then(serde_json::Value::as_str),
        Some("times")
    );
    let sl_times: Vec<f64> = s_params
        .get("clip_slice_times_secs")
        .and_then(serde_json::Value::as_array)
        .expect("times")
        .iter()
        .filter_map(serde_json::Value::as_f64)
        .collect();
    assert_eq!(sl_times, vec![0.15, 0.5]);
}

#[test]
fn gate_r_wave_r1_bugs_18_to_19_formatter_and_surgical_lens() {
    // Bug 18: Allman-brace `fn`, top-level `let ok = level > master`, and `'...'` single-quoted strings.
    let fmt_src = "fn check(level, master)\n{\n    let ok = f(level) > master\n    return ok\n}\nlet ok = level > master\na = '1500ms'\nb = 'Synth(gain: 0db, pan: 0)'\nc = 'a -> b curve: #smooth'\nd = '\"\"\"'\n";
    let formatted = format_script(fmt_src);
    for expected in [
        "f(level) > master",
        "let ok = level > master",
        "'1500ms'",
        "'Synth(gain: 0db, pan: 0)'",
        "'a -> b curve: #smooth'",
        "'\"\"\"'",
    ] {
        assert!(
            formatted.contains(expected),
            "formatter corrupted `{expected}`:\n{formatted}"
        );
    }

    // Bug 19a: Piano Roll preserves `D4^2` and `<C4 E4 G4>^1` as atomic steps when editing a neighbor.
    let bend_src = "bpm: 120\nlead = Saw()\n#a 1bar {\n    lead [D4^2 <C4 E4 G4>^1 E4 _]\n}\n";
    let bend_ed = update_piano_roll_step(bend_src, 0, 2, vec!["F4".to_string()], 0.8, 1.0, 1.0)
        .expect("edit bend neighbor");
    assert!(
        bend_ed.new_source.contains("D4^2")
            && bend_ed.new_source.contains("<C4 E4 G4>^1")
            && bend_ed.new_source.contains("F4"),
        "bend edit corrupted:\n{}",
        bend_ed.new_source
    );

    // Bug 19b: Drums lens handles `[x x]@0.8` and `kick(5, 8)` without orphan `@0.8` or broken Euclidean.
    let sub_src = "bpm: 120\nkick = Drum(#kick)\n#a 1bar {\n    kick [[x x]@0.8 _ x _]\n}\n";
    let sub_ed = update_drum_step_cell(sub_src, 0, 1, DrumStepState::Hit, 0.8, 1.0, 1)
        .expect("edit drum sub neighbor");
    assert!(
        sub_ed.new_source.contains("[x x]@0.8") && !sub_ed.new_source.contains("x@0.8"),
        "drum [x x]@0.8 corrupted:\n{}",
        sub_ed.new_source
    );
    let euc_src = "bpm: 120\nkick = Drum(#kick)\n#a 1bar {\n    kick [kick(5, 8)]\n}\n";
    let euc_ed = update_drum_step_cell(euc_src, 0, 1, DrumStepState::Hit, 0.8, 1.0, 1)
        .expect("edit kick(5,8)");
    assert!(
        !euc_ed.new_source.contains("kick(5, 8)"),
        "kick(5, 8) should expand cleanly:\n{}",
        euc_ed.new_source
    );

    // Bug 19c: Updating velocity on `C4?fill@0.7` and `x?fill@0.8` must not leave duplicate `@vel`.
    let pr_cond = "bpm: 120\nlead = Saw()\n#a 1bar {\n    lead [C4?fill@0.7 _ _ _]\n}\n";
    let pr_cond_ed = update_piano_roll_step(pr_cond, 0, 0, vec!["C4".to_string()], 0.5, 1.0, 1.0)
        .expect("edit C4?fill@0.7");
    assert!(
        !pr_cond_ed.new_source.contains("@0.7") && pr_cond_ed.new_source.contains("?fill"),
        "duplicate @vel in PR:\n{}",
        pr_cond_ed.new_source
    );
    let dr_cond = "bpm: 120\nkick = Drum(#kick)\n#a 1bar {\n    kick [x?fill@0.8 _ _ _]\n}\n";
    let dr_cond_ed = update_drum_step_cell(dr_cond, 0, 0, DrumStepState::Hit, 0.5, 1.0, 1)
        .expect("edit x?fill@0.8");
    assert!(
        !dr_cond_ed.new_source.contains("@0.8") && dr_cond_ed.new_source.contains("?fill"),
        "duplicate @vel in drums:\n{}",
        dr_cond_ed.new_source
    );

    // Bug 19d: `materialize_default_mix_block` must not mistake `#kick` inside multi-line `Drum(\n  #kick\n)` for a `#section`.
    let ml_drum = "bpm: 120\nkick = Drum(\n    #kick\n)\n#verse 1bar {\n    kick [X _ _ _]\n}\n";
    let ml_mat = materialize_default_mix_block(ml_drum, &extract_document_lens(ml_drum));
    let drum_close = ml_mat.find(')').expect("closing paren");
    let mix_pos = ml_mat.find("mix {").expect("mix block");
    let verse_pos = ml_mat.find("#verse").expect("#verse");
    assert!(
        drum_close < mix_pos && mix_pos < verse_pos,
        "mix inserted inside Drum():\n{ml_mat}"
    );
}
