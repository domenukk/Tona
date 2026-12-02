//! Empirical verification test suite for M3 Consolidated Milestone
//! (R2 sampler chop + R3 presets/stdlib + D3 deprecations + drum/slide dynamics).

use tonalang::{
    compile,
    types::{
        CompiledGraph,
        constants::{PARAM_CUTOFF, PARAM_RESONANCE, SEVERITY_ERROR, SEVERITY_WARNING},
    },
};
use tonalang_test_support::stdlib_preset_constructor;

fn compile_script(code: &str) -> (Option<CompiledGraph>, Vec<tonalang::types::Diagnostic>) {
    let res = compile(code);
    (res.graph, res.diagnostics)
}

fn compile_clean(code: &str) -> CompiledGraph {
    let (graph, diagnostics) = compile_script(code);
    let errors: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Unexpected compilation errors for script:\n{code}\nDiagnostics: {errors:?}"
    );
    graph.expect("Expected compiled graph")
}

fn stdlib_preset_root_param_canonical(name: &str, param: &str) -> f64 {
    let constructor = stdlib_preset_constructor(name);
    let graph = compile_clean(&format!(
        r#"preset_probe = {constructor}
preset_probe > master
"#
    ));
    graph.nodes["preset_probe"]
        .params
        .get(param)
        .and_then(|value| value.as_f64())
        .unwrap_or_else(|| {
            panic!(
                "stdlib preset `{name}` does not set numeric `{param}`: {:?}",
                graph.nodes["preset_probe"].params
            )
        })
}

// =========================================================================
// 1. R2 Sampler Chop Tests
// =========================================================================

#[test]
fn test_sampler_chop_slice_count_configuration() {
    let code = r#"
        s1 = Sample("drums.wav").slice(4)
        s2 = Sample("drums.wav").slice(8)
        s3 = Sample("drums.wav").slice()
        s1 > master
        s2 > master
        s3 > master
    "#;
    let graph = compile_clean(code);

    let node1 = graph.nodes.get("s1").expect("s1 node missing");
    assert_eq!(
        node1.params.get("slice_count").and_then(|v| v.as_u64()),
        Some(4)
    );

    let node2 = graph.nodes.get("s2").expect("s2 node missing");
    assert_eq!(
        node2.params.get("slice_count").and_then(|v| v.as_u64()),
        Some(8)
    );

    let node3 = graph.nodes.get("s3").expect("s3 node missing");
    assert_eq!(
        node3.params.get("slice_count").and_then(|v| v.as_u64()),
        Some(16)
    );
}

#[test]
fn test_sampler_chop_slice_playback_events() {
    let code = r#"
        brk = Sample("break.wav").slice(4)
        brk > master
        #s 1beat {
            brk [0 1 2 3]
        }
    "#;
    let graph = compile_clean(code);
    let brk_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "brk")
        .collect();

    assert_eq!(brk_events.len(), 4, "Expected 4 slice events for brk");

    for (idx, evt) in brk_events.iter().enumerate() {
        let note = evt
            .params
            .get("note")
            .and_then(|v| v.as_f64())
            .expect("Note parameter missing");
        let expected_note = 36.0 + idx as f64;
        assert_eq!(
            note, expected_note,
            "Slice index {idx} should map to MIDI note {expected_note}, got {note}"
        );

        let slice_idx = evt
            .params
            .get("slice_index")
            .and_then(|v| v.as_u64())
            .expect("slice_index missing");
        assert_eq!(slice_idx, idx as u64);
    }
}

#[test]
fn test_sampler_chop_slice_zero_is_hit_not_rest() {
    let code = r#"
        brk = Sample("break.wav").slice(4)
        brk > master
        #s 1bar {
            brk [0 _ _ _]
        }
    "#;
    let graph = compile_clean(code);
    let brk_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "brk")
        .collect();

    // A 1-beat pattern (four 1/16 steps) over a 1-bar section repeats 4 times: one slice-0 hit per beat.
    assert_eq!(
        brk_events.len(),
        4,
        "Slice 0 must be scheduled as a hit, not a rest"
    );
    for evt in brk_events {
        assert_eq!(
            evt.params.get("slice_index").and_then(|v| v.as_u64()),
            Some(0),
            "Slice index 0 hit expected"
        );
        assert_eq!(
            evt.params.get("note").and_then(|v| v.as_f64()),
            Some(36.0),
            "Slice 0 MIDI 36.0 expected"
        );
    }
}

#[test]
fn test_sampler_chop_reverse_slice_transform() {
    let code = r#"
        brk = Sample("break.wav").slice(4)
        brk > master
        #s 0.5beats {
            brk [0.rev 1]
        }
    "#;
    let graph = compile_clean(code);
    let brk_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "brk")
        .collect();

    assert_eq!(brk_events.len(), 2);
    assert_eq!(
        brk_events[0]
            .params
            .get("reverse")
            .and_then(|v| v.as_bool()),
        Some(true),
        "0.rev should have reverse = true"
    );
    assert_ne!(
        brk_events[1]
            .params
            .get("reverse")
            .and_then(|v| v.as_bool()),
        Some(true),
        "Normal slice should have reverse = false"
    );
}

// =========================================================================
// 2. R3 Presets / stdlib Tests
// =========================================================================

/// Asserts that the stdlib preset instantiated as `node_id` carries the same `params` as its
/// definition written out by hand, so retuning a preset can never leave stale expectations.
fn assert_preset_params_match_definition(
    graph: &CompiledGraph,
    node_id: &str,
    preset: &str,
    params: &[&str],
) {
    for param in params {
        assert_eq!(
            graph.nodes[node_id]
                .params
                .get(*param)
                .and_then(|v| v.as_f64()),
            Some(stdlib_preset_root_param_canonical(preset, param)),
            "{preset}() must carry `{param}` from its stdlib definition"
        );
    }
}

#[test]
fn test_std_vs_presets_instantiation() {
    let code = r"
        rh = TinePiano()
        sub = SubBass()
        acid = AcidBass()
        rh > master
        sub > master
        acid > master
    ";
    let graph = compile_clean(code);

    assert!(graph.nodes.contains_key("rh"));
    assert!(graph.nodes.contains_key("sub"));
    assert!(graph.nodes.contains_key("acid"));

    assert_preset_params_match_definition(&graph, "sub", "SubBass", &[PARAM_CUTOFF]);
    assert_preset_params_match_definition(
        &graph,
        "acid",
        "AcidBass",
        &[PARAM_RESONANCE, PARAM_CUTOFF],
    );

    // TinePiano preset is a PolySynth(…).chorus(…).reverb(…) chain.
    let rh_node = &graph.nodes["rh"];
    assert!(rh_node.params.get("mix").is_some() || rh_node.params.get("voices").is_some());
}

#[test]
fn test_std_vs_preset_shadowing() {
    let code = r"
        preset SubBass = Saw(cutoff: 199hz)
        sub = SubBass()
        sub > master
    ";
    let graph = compile_clean(code);
    let sub_node = &graph.nodes["sub"];
    assert_eq!(
        sub_node.params.get("cutoff").and_then(|v| v.as_f64()),
        Some(199.0),
        "User preset must shadow stdlib SubBass cutoff"
    );
}

#[test]
fn test_std_vs_lofi_kit_and_nicknames() {
    for kit_name in &["lofi", "lofi_hiphop", "boombap", "chillhop"] {
        let code = format!(
            r"
            kit: #{kit_name}
            #groove 1bar {{
                kick.four()
            }}
            "
        );
        let graph = compile_clean(&code);
        assert!(
            graph.nodes.contains_key("kick"),
            "Kit nickname #{kit_name} failed to instantiate kick voice"
        );
        assert!(
            graph.nodes.contains_key("sub"),
            "Kit nickname #{kit_name} failed to instantiate sub voice"
        );
    }
}

// =========================================================================
// 3. D3 Deprecations Tests
// =========================================================================

#[test]
fn test_d3_quoted_step_string_deprecation_warning() {
    let code = r#"
        hat = Drum(#hat_closed)
        hat > master
        #groove 1bar {
            hat.play("x _ x _")
        }
    "#;
    let (_, diagnostics) = compile_script(code);

    let has_d3_warning = diagnostics.iter().any(|d| {
        d.severity == SEVERITY_WARNING
            && d.message
                .contains("quoted step-string is deprecated (SPEC §0.2 D3)")
    });

    assert!(
        has_d3_warning,
        "Quoted step-string must emit D3 deprecation warning. Diagnostics: {diagnostics:?}"
    );
}

#[test]
fn test_unquoted_step_string_no_deprecation_warning() {
    let code = r"
        hat = Drum(#hat_closed)
        hat > master
        #groove 1bar {
            hat [x _ x _]
        }
    ";
    let (_, diagnostics) = compile_script(code);

    assert!(
        diagnostics.is_empty(),
        "Canonical bracket pattern must NOT emit diagnostics, got: {diagnostics:?}"
    );
}

#[test]
fn test_glyph_on_melodic_voice_warning() {
    let code = r"
        lead = PolySynth(waveform: #saw)
        lead > master
        #groove 1bar {
            lead [X x o _]
        }
    ";
    let (_, diagnostics) = compile_script(code);

    let has_glyph_diag = diagnostics.iter().any(|d| {
        d.severity == SEVERITY_ERROR
            && d.message
                .contains("accent/ghost glyphs `X`/`x`/`o` are drum-only")
    });

    assert!(
        has_glyph_diag,
        "Accent/ghost glyphs on melodic voice must emit drum-only error diagnostic. Diagnostics: {diagnostics:?}"
    );
}

// =========================================================================
// 4. Drum & Slide Dynamics Tests
// =========================================================================

#[test]
fn test_drum_dynamics_velocities() {
    let code = r"
        hat = Drum(#hat_closed)
        hat > master
        #s 1beat {
            hat [X x o _]
        }
    ";
    let graph = compile_clean(code);
    let hat_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "hat")
        .collect();

    assert_eq!(
        hat_events.len(),
        3,
        "X x o _ should produce 3 events (rest _ produces 0)"
    );

    let vel_accent = hat_events[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let vel_normal = hat_events[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let vel_ghost = hat_events[2]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();

    // Default method velocity is 0.85:
    // Accent X = 0.85 * 1.0 = 0.85
    // Hit x    = 0.85 * 0.8 = 0.68
    // Ghost o  = 0.85 * 0.35 = 0.2975
    assert!(
        (vel_accent - 0.85).abs() < 1e-4,
        "Accent X velocity expected 0.85, got {vel_accent}"
    );
    assert!(
        (vel_normal - 0.68).abs() < 1e-4,
        "Hit x velocity expected 0.68, got {vel_normal}"
    );
    assert!(
        (vel_ghost - 0.2975).abs() < 1e-4,
        "Ghost o velocity expected 0.2975, got {vel_ghost}"
    );
}

#[test]
fn test_slide_dynamics_pitch_slide_events() {
    let code = r"
        acid = PolySynth(voices: 1, waveform: #saw)
        acid > master
        #s 1bar {
            acid [D2:4->G2]
        }
    ";
    let graph = compile_clean(code);
    let acid_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "acid")
        .collect();

    assert!(
        acid_events.len() >= 2,
        "Slide D2->G2 should produce at least 2 note events (primary D2 + target G2)"
    );

    let ev0 = &acid_events[0];
    assert_eq!(ev0.params.get("note").and_then(|v| v.as_f64()), Some(38.0));
    assert_eq!(
        ev0.params.get("slide").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        ev0.params.get("target_note").and_then(|v| v.as_f64()),
        Some(43.0)
    );

    let ev1 = &acid_events[1];
    assert_eq!(
        ev1.params.get("note").and_then(|v| v.as_f64()),
        Some(43.0),
        "Secondary slide note should be G2 (MIDI 43)"
    );
    assert!(
        ev1.time_in_beats > ev0.time_in_beats,
        "Slide target note time should be after primary note start"
    );
}
