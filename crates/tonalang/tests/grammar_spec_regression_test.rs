//! Regression and construct parity tests for `SPEC.md` and `GRAMMAR.md`.

use std::{fs, path::PathBuf};

use tonalang::{compile, runtime::AudioRuntime, types::constants::SEVERITY_ERROR};

fn get_spec_and_grammar_paths() -> (PathBuf, PathBuf) {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let spec_path = manifest_dir.join("SPEC.md");
    let grammar_path = manifest_dir.join("GRAMMAR.md");
    (spec_path, grammar_path)
}

#[test]
fn test_regression_guard_ml1_bus_silence() {
    let script = r#"bpm: 120
kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14db)
kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
hats  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "Bussed drum mix must compile without error: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    let sr = 48_000.0;
    let mut runtime = AudioRuntime::new(sr);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(2.0);
    let peak_of = |l: &[f32], r: &[f32]| {
        l.iter()
            .zip(r.iter())
            .fold(0.0f32, |acc, (&a, &b)| acc.max(a.abs()).max(b.abs()))
    };
    let max_peak = peak_of(&left, &right);
    assert!(
        max_peak > 0.05,
        "ML.1 Regression: Bussed drum mix must not render silence, max_peak = {max_peak}"
    );

    let ret_script = r#"bpm: 120
pad = Saw(cutoff: 1200hz)
space = Bus().reverb(room: 0.9)
mix {
    pad  0db  space: -6db
}
pad [C3 _ _ _  G3 _ _ _]
"#;
    let ret_res = compile(ret_script);
    assert!(
        ret_res
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Return Bus script must compile without error: {:?}",
        ret_res.diagnostics
    );
    let mut ret_runtime = AudioRuntime::new(sr);
    ret_runtime.load_graph(ret_res.graph.expect("graph"), false);
    let (ret_l, ret_r) = ret_runtime.render_offline(2.0);
    let ret_peak = peak_of(&ret_l, &ret_r);
    assert!(
        ret_peak > 0.05,
        "ML.1 Regression: Return Bus must produce audible output, ret_peak = {ret_peak}"
    );
}

#[test]
fn test_regression_guard_ml2_top_level_pattern_one_bar() {
    let script = r#"bpm: 120
kick = Drum(#kick)
kick [X _ _ _]
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "Top-level pattern must compile cleanly: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    // Must be 16.0 beats (4 bars), not 1 bar (4 beats)
    assert!(
        (graph.loop_length_beats - 16.0).abs() < 1e-6,
        "ML.2 Regression: Default top-level pattern loop length must be 16.0 beats, got {}",
        graph.loop_length_beats
    );

    let kick_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == "note_on")
        .collect();
    assert_eq!(
        kick_events.len(),
        16,
        "ML.2 Regression: Expected 16 kick events across 4 bars, got {}",
        kick_events.len()
    );

    // Verify events occur in all 4 bars
    for (bar_idx, start_beat) in [0.0, 4.0, 8.0, 12.0].into_iter().enumerate() {
        let count = kick_events
            .iter()
            .filter(|e| e.time_in_beats >= start_beat && e.time_in_beats < start_beat + 4.0)
            .count();
        assert_eq!(
            count,
            4,
            "ML.2 Regression: Bar {} must have 4 kick events, got {}",
            bar_idx + 1,
            count
        );
    }

    // Render 8.0 seconds (4 bars at 120 BPM) and assert bar 4 ([6.0s..8.0s]) is audible
    let sr = 48_000.0;
    let mut runtime = AudioRuntime::new(sr);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(8.0);
    let bar4_start = (6.0 * sr) as usize;
    let bar4_peak = left[bar4_start..]
        .iter()
        .zip(right[bar4_start..].iter())
        .fold(0.0f32, |acc, (&l, &r)| acc.max(l.abs()).max(r.abs()));
    assert!(
        bar4_peak > 0.05,
        "ML.2 Regression: Bar 4 of top-level pattern must be non-silent, got peak = {bar4_peak}"
    );
}

#[test]
fn test_regression_guard_ml3_meter_bar_length() {
    let script = r"
bpm: 120
meter: 7/8
kick = Drum(#kick)
#a 4bars {
    kick [X _ x _  x _ _]
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "meter: 7/8 script must compile cleanly: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    // In 7/8 meter, 1 bar = 7 * (4 / 8) = 3.5 beats.
    // 4 bars = 14.0 beats.
    assert!(
        (graph.loop_length_beats - 14.0).abs() < 1e-6,
        "ML.3 Regression: 4 bars in 7/8 meter must equal 14.0 beats, got {}",
        graph.loop_length_beats
    );

    assert_eq!(
        graph.sections.get("a").copied(),
        Some((0.0, 14.0)),
        "ML.3 Regression: Section #a must span (0.0, 14.0) beats, got {:?}",
        graph.sections.get("a")
    );
}

#[test]
fn test_ml19_spec_zero_stale_planned_or_broken_and_line_budget() {
    let (spec_path, _) = get_spec_and_grammar_paths();
    let content = fs::read_to_string(&spec_path).expect("read SPEC.md");
    let line_count = content.lines().count();
    assert!(
        line_count <= 1199,
        "SPEC.md must stay <= 1,199 lines, got {line_count}"
    );
    assert!(
        !content.contains("(planned)") && !content.contains("(broken)"),
        "SPEC.md must not contain stale (planned) or (broken) annotations"
    );
}

#[test]
fn test_spec_has_no_copies() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let canonical_spec = manifest_dir.join("SPEC.md");
    assert!(
        canonical_spec.is_file(),
        "Canonical SPEC.md must exist at {canonical_spec:?}"
    );
    let content = fs::read_to_string(&canonical_spec).expect("read canonical SPEC.md");
    assert!(
        !content.trim().is_empty(),
        "Canonical SPEC.md must be non-empty"
    );

    let repo_root = manifest_dir
        .parent()
        .and_then(std::path::Path::parent)
        .expect("workspace root");
    let duplicate_docs_spec = repo_root.join("docs/SPEC.md");
    let duplicate_spec_proposal = repo_root.join("docs/design/spec_proposal.md");
    assert!(
        !duplicate_docs_spec.exists(),
        "Duplicate SPEC copy must not exist at {duplicate_docs_spec:?}; crates/tonalang/SPEC.md is the sole SPEC file"
    );
    assert!(
        !duplicate_spec_proposal.exists(),
        "Duplicate SPEC copy must not exist at {duplicate_spec_proposal:?}; crates/tonalang/SPEC.md is the sole SPEC file"
    );

    // Every repository document path referenced in SPEC.md Appendix C must exist on disk.
    let appendix_c_paths = [
        "docs/design/invisible_code_and_integrated_tona_editor.md",
        "crates/tonalang/GRAMMAR.md",
        "docs/reference/modules.md",
        "docs/design/aaa_tonalang_expressive_dsl_and_bridge.md",
        "docs/design/adaptive_multi_form_factor_ui_and_live_play_sync.md",
        "docs/reference/diagnostics.md",
        "engine_architecture.md",
        "docs/archive",
        "docs/design/gpu_video_rendering_and_external_signals.md",
        "docs/design/sample_manipulation_warping_and_timeline_audio_clips.md",
        "docs/reference/shader_builtins.md",
    ];
    for rel in &appendix_c_paths {
        assert!(
            content.contains(rel),
            "SPEC.md Appendix C must reference '{rel}'"
        );
        let target = repo_root.join(rel);
        assert!(
            target.exists(),
            "SPEC.md Appendix C references '{rel}', which does not exist at {target:?}"
        );
    }
}

#[test]
fn test_m14_8_ffi_studio_events_lane_workspace_and_device_intent_unification() {
    use tonalang::{
        ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
        ffi_studio_state::StudioDomainEvent,
    };

    let dir = std::env::temp_dir().join("tona_m14_8_ffi_studio_events_unification");
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", dir.display()),
    }
    let inst = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("studio instance");

    let resp = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::RenameTrack {
            track_id: String::from("warm_bass"),
            new_name: String::from("sub_bass"),
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        code,
        studio_state: Some(studio_state),
        ..
    } = resp
    else {
        panic!("Expected DocumentUpdated after RenameTrack, got {resp:?}");
    };
    assert!(code.contains("sub_bass = PolySynth"));
    assert!(
        studio_state
            .workspace_files
            .contains_key("tracks/sub_bass.tona")
    );
    assert!(
        !studio_state
            .workspace_files
            .contains_key("tracks/warm_bass.tona")
    );
    assert!(
        studio_state
            .changed_files
            .contains(&String::from("tracks/sub_bass.tona"))
    );

    let resp_mix = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SetTrackMix {
            track_id: String::from("sub_bass"),
            volume_db: Some(-4.5),
            pan: Some(0.25),
            muted: None,
            soloed: None,
            armed: None,
            send_reverb: None,
            send_delay: None,
            output_bus: None,
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(st_mix),
        ..
    } = resp_mix
    else {
        panic!("Expected DocumentUpdated after SetTrackMix");
    };
    assert!(
        st_mix
            .changed_files
            .contains(&String::from("tracks/sub_bass.tona"))
    );
    assert!(
        !st_mix
            .changed_files
            .contains(&String::from("tracks/lead.tona"))
    );

    let resp_del = inst.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::DeleteTrack {
            track_id: String::from("rim"),
        },
    });
    let StudioBridgeResponse::DocumentUpdated {
        studio_state: Some(st_del),
        ..
    } = resp_del
    else {
        panic!("Expected DocumentUpdated after DeleteTrack");
    };
    assert!(!st_del.workspace_files.contains_key("tracks/rim.tona"));
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", dir.display()),
    }
}

#[test]
fn test_spec_sections_3_to_16_construct_parity() {
    let res = compile(
        r#"
bpm: 124
seed: 42
bpm -> 140 over 4bars
bpm 140 -> 128
riff = [C3 E3 G3 B3 C4 B3 G3 E3]
sliced = ((riff + 1octave))[0..4]
rev_sliced = riff.reverse().filter(n => n >= C3)[0..2]
eighth_pat = [C3 ~ E3 G3]/8
triplet_pat = [C3 E3 G3]/8t
d1 = Drum(#kick, decay: 180ms, punch: 0.8)
d1_copy = d1 { decay: 80ms }
lead = Saw(cutoff: 2khz).bpf(1.2khz, res: 0.4).notch(800hz).de_ess(threshold: -14db)
macro energy = 0.5 { lead.cutoff: 400hz..4khz }
energy = 0.75
#groove 4bars, root: D2, scale: #dorian {
    lead.bpf.cutoff = 1.5khz
    brk [0 1 2 3  0 1 6.rev 7]
    d1_copy [X _ _ _]
    lead (sliced + rev_sliced + eighth_pat + triplet_pat)
}
"#,
    );
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let d1_copy_node = graph.nodes.get("d1_copy").expect("d1_copy node");
    assert_eq!(d1_copy_node.module_type, "DrumMachine");
    assert_eq!(
        d1_copy_node
            .params
            .get("decay")
            .and_then(serde_json::Value::as_f64),
        Some(0.08)
    );
    let lead_node = graph.nodes.get("lead").expect("lead node");
    assert!(!lead_node.params.contains_key("bpf.cutoff"));
    for (ft, expected_cutoff) in [(2.0, 1500.0), (3.0, 800.0)] {
        let stage = graph
            .nodes
            .values()
            .find(|n| {
                n.module_type == "ZdfFilter"
                    && n.params.get("filter_type") == Some(&serde_json::json!(ft))
            })
            .expect("filter stage");
        assert_eq!(
            stage
                .params
                .get("cutoff")
                .and_then(serde_json::Value::as_f64),
            Some(expected_cutoff)
        );
    }
    let collision = compile(
        r#"bpm: 120
#neon_tunnel 4bars { }
"#,
    );
    assert!(
        collision
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR
                && d.message.contains("collides with built-in VideoOut scene"))
    );
    let odd_meter_res = compile(
        r#"bpm: 120
meter: 3/4
lead = Saw()
#waltz 1bar {
    lead [C3 E3 G3]/8
}
"#,
    );
    assert!(
        odd_meter_res.diagnostics.is_empty(),
        "{:?}",
        odd_meter_res.diagnostics
    );
    let odd_times: Vec<f64> = odd_meter_res
        .graph
        .expect("3/4 graph")
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .map(|e| e.time_in_beats)
        .collect();
    assert_eq!(odd_times, vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5]);
    let fixed = tonalang::formatter::fix::apply_legacy_fixes(
        r#"let d = DrumMachine(decay: 80.ms)
fx r = Reverb(mix: 0.3)
d.step([x . . x])
"#,
    );
    assert_eq!(
        fixed,
        r#"d = Drum(decay: 80ms)
r = Reverb(mix: 0.3)
d [x _ _ x]
"#
    );
    let dep_res = compile(
        r#"bpm: 120
let a = Saw()
d = DrumMachine(decay: 80.ms)
#s 1.bar { a [C3 _ _ _]; d [x _ _ _] }
"#,
    );
    assert!(
        dep_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR
                && d.message.contains("'let' declaration prefix is removed"))
    );
    assert!(
        dep_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("'DrumMachine' is removed"))
    );
}
