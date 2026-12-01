//! Gate R Integration Tests for M4.7: Per-device modulators (`Lfo`, `EnvFollow`)
//! and `macro` controls (`SPEC.md` §11, `ML.14`).

use tonalang::{
    compile,
    lens::modulators::{
        ModulatorKind, add_modulation_cable, add_modulator_declaration, attach_modulator_to_param,
        extract_modulation_routes, extract_modulators, extract_track_modulators,
        remove_modulation_cable, remove_modulator, remove_modulator_declaration,
        set_modulation_depth,
    },
};

const TEST_SOURCE_BASS: &str = r#"bpm: 128
bass = Saw().lpf(cutoff: 2khz)
bass [C2 C2]
"#;

const TEST_SOURCE_LEAD: &str = r#"bpm: 128
lead = Saw().lpf(cutoff: 1khz)
lead [C4 G4]
"#;

#[test]
fn test_attach_lfo_modulator_writes_declaration_and_route() {
    let res = attach_modulator_to_param(
        TEST_SOURCE_BASS,
        "wobble",
        "Lfo(rate: 1/4)",
        "bass.lpf.cutoff",
        "1.5khz",
    )
    .expect("Failed to attach LFO modulator to bass.lpf.cutoff");

    assert!(
        res.new_source
            .contains("wobble = Lfo(rate: 1/4, shape: #triangle)"),
        "Expected canonical LFO declaration in source, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source
            .contains("wobble * 1.5khz -> bass.lpf.cutoff"),
        "Expected modulation route in source, got:\n{}",
        res.new_source
    );

    let comp = compile(&res.new_source);
    assert!(
        !comp
            .diagnostics
            .iter()
            .any(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR),
        "Unexpected compiler errors after attaching LFO: {:?}",
        comp.diagnostics
    );

    let lens = extract_modulators(&res.new_source);
    assert_eq!(lens.declarations.len(), 1);
    assert_eq!(lens.declarations[0].name, "wobble");
    assert_eq!(lens.declarations[0].kind, ModulatorKind::Lfo);
    assert_eq!(lens.routes.len(), 1);
    assert_eq!(lens.routes[0].mod_name, "wobble");
    assert_eq!(lens.routes[0].target_path, "bass.lpf.cutoff");
    assert_eq!(lens.routes[0].depth_text, "1.5khz");
}

#[test]
fn test_modifying_modulation_depth_updates_multiplier() {
    let initial = attach_modulator_to_param(
        TEST_SOURCE_BASS,
        "wobble",
        "Lfo(rate: 1/4)",
        "bass.lpf.cutoff",
        "1.5khz",
    )
    .expect("Initial attach failed");

    let updated = set_modulation_depth(&initial.new_source, "wobble", "bass.lpf.cutoff", "2khz")
        .expect("Failed to update modulation depth");

    assert!(
        updated
            .new_source
            .contains("wobble * 2khz -> bass.lpf.cutoff"),
        "Expected updated route with '* 2khz', got:\n{}",
        updated.new_source
    );
    assert!(
        !updated.new_source.contains("1.5khz"),
        "Previous depth '1.5khz' should have been replaced in source:\n{}",
        updated.new_source
    );

    let lens = extract_modulators(&updated.new_source);
    assert_eq!(lens.routes.len(), 1);
    assert_eq!(lens.routes[0].depth_text, "2khz");
}

#[test]
fn test_remove_modulator_cleans_up_both_declaration_and_route() {
    let attached = attach_modulator_to_param(
        TEST_SOURCE_BASS,
        "wobble",
        "Lfo(rate: 1/4)",
        "bass.lpf.cutoff",
        "1.5khz",
    )
    .expect("Attach failed");

    let removed =
        remove_modulator(&attached.new_source, "wobble").expect("Failed to remove modulator");

    assert!(
        !removed.new_source.contains("wobble"),
        "Removed source still contains modulator name 'wobble':\n{}",
        removed.new_source
    );
    assert!(
        !removed.new_source.contains("Lfo"),
        "Removed source still contains 'Lfo':\n{}",
        removed.new_source
    );
    assert!(
        !removed.new_source.contains("->"),
        "Removed source still contains route '->':\n{}",
        removed.new_source
    );

    let comp = compile(&removed.new_source);
    assert!(
        !comp
            .diagnostics
            .iter()
            .any(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR),
        "Unexpected compiler errors after removing modulator: {:?}",
        comp.diagnostics
    );

    let lens = extract_modulators(&removed.new_source);
    assert!(lens.declarations.is_empty(), "expected empty");
    assert!(lens.routes.is_empty(), "expected empty");
}

#[test]
fn test_attach_env_follow_modulator() {
    let res = attach_modulator_to_param(
        TEST_SOURCE_BASS,
        "side_env",
        "EnvFollow",
        "bass.lpf.cutoff",
        "800hz",
    )
    .expect("Failed to attach EnvFollow");

    assert!(
        res.new_source
            .contains("side_env = EnvFollow(attack: 10ms, release: 100ms)"),
        "Expected canonical EnvFollow declaration, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source
            .contains("side_env * 800hz -> bass.lpf.cutoff"),
        "Expected EnvFollow modulation route, got:\n{}",
        res.new_source
    );

    let lens = extract_modulators(&res.new_source);
    assert_eq!(lens.declarations.len(), 1);
    assert_eq!(lens.declarations[0].name, "side_env");
    assert_eq!(lens.declarations[0].kind, ModulatorKind::EnvFollow);
}

#[test]
fn test_attach_macro_writes_macro_binding() {
    let res = attach_modulator_to_param(
        TEST_SOURCE_LEAD,
        "energy",
        "macro",
        "lead.lpf.cutoff",
        "400hz..6khz",
    )
    .expect("Failed to attach macro");

    assert!(
        res.new_source
            .contains("macro energy = 0.5 { lead.lpf.cutoff: 400hz..6khz }"),
        "Expected macro binding, got:\n{}",
        res.new_source
    );

    let comp = compile(&res.new_source);
    assert!(
        !comp
            .diagnostics
            .iter()
            .any(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR),
        "Unexpected compiler errors after attaching macro: {:?}",
        comp.diagnostics
    );

    let lens = extract_modulators(&res.new_source);
    assert_eq!(lens.declarations.len(), 1);
    assert_eq!(lens.declarations[0].name, "energy");
    assert_eq!(lens.declarations[0].kind, ModulatorKind::Macro);
    assert_eq!(lens.routes.len(), 1);
    assert_eq!(lens.routes[0].mod_name, "energy");
    assert_eq!(lens.routes[0].target_path, "lead.lpf.cutoff");
    assert_eq!(lens.routes[0].depth_text, "400hz..6khz");
}

#[test]
fn test_add_modulator_declaration_and_add_modulation_cable() {
    let decl_res = add_modulator_declaration(
        TEST_SOURCE_BASS,
        "wobble",
        "Lfo",
        "rate: 1/4, shape: #triangle",
    )
    .expect("add_modulator_declaration should succeed");

    assert!(
        decl_res
            .new_source
            .contains("wobble = Lfo(rate: 1/4, shape: #triangle)"),
        "Expected LFO declaration, got:\n{}",
        decl_res.new_source
    );

    let cable_res =
        add_modulation_cable(&decl_res.new_source, "wobble", "1.5khz", "bass.lpf.cutoff")
            .expect("add_modulation_cable should succeed");

    assert!(
        cable_res
            .new_source
            .contains("wobble * 1.5khz -> bass.lpf.cutoff"),
        "Expected cable statement, got:\n{}",
        cable_res.new_source
    );

    let comp = compile(&cable_res.new_source);
    assert!(
        !comp
            .diagnostics
            .iter()
            .any(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR),
        "Compilation error: {:?}",
        comp.diagnostics
    );
}

#[test]
fn test_extract_track_modulators_and_routes() {
    let script = r#"bpm: 128
wobble = Lfo(rate: 1/4, shape: #triangle)
side_env = EnvFollow(attack: 10ms, release: 100ms)
bass = Saw().lpf(cutoff: 2khz)
wobble * 1.5khz -> bass.lpf.cutoff
side_env * 500hz -> bass.lpf.cutoff
lead = Saw()
"#;

    let bass_mods = extract_track_modulators(script, "bass");
    assert_eq!(bass_mods.len(), 2);
    assert!(
        bass_mods
            .iter()
            .any(|m| m.name == "wobble" && m.depth_text.as_deref() == Some("1.5khz"))
    );
    assert!(
        bass_mods
            .iter()
            .any(|m| m.name == "side_env" && m.depth_text.as_deref() == Some("500hz"))
    );

    let lead_mods = extract_track_modulators(script, "lead");
    assert!(lead_mods.is_empty(), "expected empty");

    let all_routes = extract_modulation_routes(script);
    assert_eq!(all_routes.len(), 2);
    assert_eq!(all_routes[0].target_path, "bass.lpf.cutoff");
    assert_eq!(all_routes[1].target_path, "bass.lpf.cutoff");
}

#[test]
fn test_remove_cable_and_declaration_separately() {
    let script = r#"bpm: 128
wobble = Lfo(rate: 1/4, shape: #triangle)
bass = Saw().lpf(cutoff: 2khz)
wobble * 1.5khz -> bass.lpf.cutoff
"#;

    let without_cable = remove_modulation_cable(script, "wobble", "bass.lpf.cutoff")
        .expect("remove_modulation_cable should succeed");
    assert!(!without_cable.new_source.contains("->"));
    assert!(without_cable.new_source.contains("wobble = Lfo"));

    let without_decl = remove_modulator_declaration(&without_cable.new_source, "wobble")
        .expect("remove_modulator_declaration should succeed");
    assert!(!without_decl.new_source.contains("wobble"));
    assert!(without_decl.new_source.contains("bass = Saw()"));
}

#[test]
fn test_extract_modulators_uses_ast_for_multiline_lfo_and_ignores_comments_and_strings() {
    let script = r#"bpm: 124
sub = Saw().lpf(cutoff: 800hz)
// lead.cutoff.lfo(rate: 4hz, depth: 0.9)
msg = "fake.cutoff.lfo(depth: 0.9)"
sub.cutoff.lfo(
  shape: #env_follow,
  rate: 2hz,
  depth: 0.75
)
"#;

    let system = extract_modulators(script);
    assert_eq!(system.declarations.len(), 1);
    assert_eq!(system.declarations[0].name, "sub_cutoff_lfo");
    assert_eq!(system.declarations[0].kind, ModulatorKind::EnvFollow);

    assert_eq!(system.routes.len(), 1);
    assert_eq!(system.routes[0].mod_name, "sub_cutoff_lfo");
    assert_eq!(system.routes[0].target_path, "sub.cutoff");
    assert_eq!(system.routes[0].depth_text, "0.75");

    let sub_mods = extract_track_modulators(script, "sub");
    assert_eq!(sub_mods.len(), 1);
    assert_eq!(sub_mods[0].name, "sub_cutoff_lfo");
    assert_eq!(sub_mods[0].kind, ModulatorKind::EnvFollow);
    assert_eq!(sub_mods[0].target_param.as_deref(), Some("sub.cutoff"));
    assert_eq!(sub_mods[0].depth_text.as_deref(), Some("0.75"));

    let lead_mods = extract_track_modulators(script, "lead");
    assert!(
        lead_mods.is_empty(),
        "Commented-out lead modulator must not be extracted"
    );

    let fake_mods = extract_track_modulators(script, "fake");
    assert!(
        fake_mods.is_empty(),
        "String literal fake modulator must not be extracted"
    );
}
