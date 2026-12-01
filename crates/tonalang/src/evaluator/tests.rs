use alloc::string::ToString;

use super::*;

fn eval_script(source: &str) -> (Evaluator, Environment) {
    let tokens = crate::lexer::Lexer::new(source)
        .tokenize()
        .expect("tokenization failed");
    let mut parser = crate::parser::Parser::new(tokens);
    let program = parser.parse();
    let mut evaluator = Evaluator::new();
    let mut env = Environment::new();
    evaluator.init_builtins();
    for stmt in &program.body {
        evaluator.eval_statement(stmt, &mut env);
    }
    (evaluator, env)
}

#[test]
fn test_module_def_and_member_access() {
    let code = r"
            module Acid {
                let cutoff = 1200
                fn compute(x) { x * 2 }
            }
            let c = Acid.cutoff
            let doubled = Acid.compute(21)
        ";
    let (_eval, env) = eval_script(code);
    assert_eq!(env.get("c"), Some(&RuntimeValue::Number(1200.0)));
    assert_eq!(env.get("doubled"), Some(&RuntimeValue::Number(42.0)));
}

#[test]
fn test_nested_module_evaluation() {
    let code = r"
            module Outer {
                module Inner {
                    let base_freq = 440
                }
            }
            let f = Outer.Inner.base_freq
        ";
    let (_eval, env) = eval_script(code);
    assert_eq!(env.get("f"), Some(&RuntimeValue::Number(440.0)));
}

#[test]
fn test_module_wildcard_use() {
    let code = r"
            module SynthKit {
                let cutoff = 800
                let resonance = 0.7
            }
            use SynthKit
            let c = cutoff
            let r = resonance
        ";
    let (_eval, env) = eval_script(code);
    assert_eq!(env.get("c"), Some(&RuntimeValue::Number(800.0)));
    assert_eq!(env.get("r"), Some(&RuntimeValue::Number(0.7)));
}

#[test]
fn test_module_aliased_use() {
    let code = r"
            module AcidPackLongName {
                let val = 99
            }
            use AcidPackLongName as AP
            let result_val = AP.val
        ";
    let (_eval, env) = eval_script(code);
    assert_eq!(env.get("result_val"), Some(&RuntimeValue::Number(99.0)));
}

#[test]
fn test_module_selective_import_with_renaming() {
    let code = r"
            module Toolbox {
                let alpha = 10
                let beta = 20
                let gamma = 30
            }
            use { alpha as a, beta } from Toolbox
            let x = a
            let y = beta
        ";
    let (_eval, env) = eval_script(code);
    assert_eq!(env.get("x"), Some(&RuntimeValue::Number(10.0)));
    assert_eq!(env.get("y"), Some(&RuntimeValue::Number(20.0)));
    assert_eq!(env.get("alpha"), None);
    assert_eq!(env.get("gamma"), None);
}

#[test]
fn test_qualified_preset_instantiation_with_overrides() {
    let code = r"
            module Presets {
                preset AcidLead = > saw > lpf
            }
            let my_lead = Presets.AcidLead { cutoff: 1.5.khz }
        ";
    let (eval, env) = eval_script(code);
    assert!(env.contains("my_lead"));
    // Check node parameters in audio graph
    let has_cutoff = eval
        .nodes
        .values()
        .any(|n| n.params.get("cutoff").and_then(|v| v.as_f64()) == Some(1500.0));
    assert!(has_cutoff, "Preset override cutoff: 1.5.khz not applied");
}

#[test]
fn test_alias_directive_and_transitive_resolution() {
    let code = r"
            alias #techno = #club = #dance = #rave
            kit #rave
        ";
    let (eval, env) = eval_script(code);
    assert_eq!(env.resolve_symbol("#rave"), "techno");
    assert_eq!(env.resolve_symbol("#dance"), "techno");
    assert_eq!(env.resolve_symbol("#club"), "techno");
    // Check that kit was applied and master bus was created
    assert!(eval.nodes.contains_key("out"));
}

#[test]
fn test_use_sample_pack_directive() {
    let code = r#"
            use sample_pack "retro_909", from: "https://tona.io/packs/909.tar.gz"
        "#;
    let (_eval, env) = eval_script(code);
    assert_eq!(
        env.sample_packs().get("retro_909"),
        Some(&"https://tona.io/packs/909.tar.gz".to_string())
    );
}

#[test]
fn test_nested_drum_voice_step_resolves_gm_pad_notes() {
    let code = r"
            bpm(96);
            scale(A, #minor);
            synth bombo: DrumMachine { kit: #acoustic };
            synth tambores: DrumMachine { kit: #acoustic };
            synth guacharaca: DrumMachine { kit: #acoustic };
            bombo > master;
            tambores > master;
            guacharaca > master;

            bombo.kick.step([x...], dur: 1.bars);
            tambores.perc.step([.x..], dur: 1.bars);
            tambores.tom.step([..x.], dur: 1.bars);
            guacharaca.shaker.step([...x], dur: 1.bars);
        ";
    let (eval, _env) = eval_script(code);
    let note_for = |target: &str| -> Option<f64> {
        eval.events
            .iter()
            .find(|e| e.target_id == target && e.event_type == "note_on")
            .and_then(|e| e.params.get("note"))
            .and_then(serde_json::Value::as_f64)
    };
    assert_eq!(note_for("bombo"), Some(36.0));
    assert_eq!(note_for("guacharaca"), Some(42.0));
    let tambor_notes: alloc::vec::Vec<f64> = eval
        .events
        .iter()
        .filter(|e| e.target_id == "tambores" && e.event_type == "note_on")
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .collect();
    assert!(
        tambor_notes.contains(&41.0),
        "Expected perc GM note 41.0, got {tambor_notes:?}"
    );
    assert!(
        tambor_notes.contains(&45.0),
        "Expected tom GM note 45.0, got {tambor_notes:?}"
    );
}

#[test]
fn test_loop_inside_longer_section_preserves_section_duration() {
    let code = r#"
            bpm(96);
            synth lead: PolySynth { waveform: #sax };
            lead > master;

            section("El Paseo", bars: 8) {
                loop(4.bars) {
                    lead.melody([A4, C5, E5, A4], step: 1.bars);
                }
            }
        "#;
    let (eval, _env) = eval_script(code);
    let max_beat = eval
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == "note_on")
        .map(|e| e.time_in_beats)
        .fold(0.0_f64, f64::max);
    assert!(
        max_beat >= 28.0,
        "4-bar loop inside an 8-bar section should tile across all 8 bars (32 beats), max_beat={max_beat}"
    );
}

#[test]
fn test_section_timeline_and_stack_evaluation() {
    let res = crate::compile(
        "bpm: 138\nk = Drum(#kick)\n#intro 4bars {\n    k.four()\n}\n#drop 8bars {\n    k.four()\n}\n",
    );
    let g = res.graph.expect("compiled graph");
    assert_eq!(g.sections.get("intro").copied(), Some((0.0, 16.0)));
    assert_eq!(g.sections.get("drop").copied(), Some((16.0, 32.0)));
    assert!((g.loop_length_beats - 48.0).abs() < 1e-6);
}

#[test]
fn test_derived_section_preserves_inherited_patterns_outside_sub_windows() {
    let res = crate::compile(
        "bpm: 174\nkick = Drum(#kick)\nhats = Drum(#hat_closed)\narp = PolySynth(voices: 4, cutoff: 800hz)\n\
         #drop 4bars {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    hats [x x x x  x x x x  x x x x  x x x x]\n    arp.cutoff = 2.3khz\n}\n\
         #drop2 4bars < #drop {\n    arp.cutoff = 2.6khz\n    at(2bars, dur: 1bar) {\n        kick [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n        hats [_:16]\n    }\n}",
    );
    let g = res.graph.expect("compiled graph");
    let drop2_kicks = g
        .events
        .iter()
        .filter(|e| {
            e.target_id == "kick"
                && e.event_type == "note_on"
                && e.time_in_beats >= 16.0 - 1e-6
                && e.time_in_beats < 32.0 - 1e-6
        })
        .count();
    assert_eq!(drop2_kicks, 13);
    let drop2_arp_cutoffs: alloc::vec::Vec<f64> = g
        .events
        .iter()
        .filter(|e| {
            e.target_id == "arp"
                && e.event_type == "automate"
                && (e.time_in_beats - 16.0).abs() < 1e-6
        })
        .filter_map(|e| e.params.get("to").and_then(|v| v.as_f64()))
        .collect();
    assert_eq!(drop2_arp_cutoffs, alloc::vec![2600.0]);
}

#[test]
fn test_derived_section_inheritance_with_mute_and_pickup_does_not_desync_events() {
    let res = crate::compile(
        "bpm: 128\nkick = Drum(#kick)\nsnare = Drum(#snare)\nhats = Drum(#hat_closed)\nlead = Saw()\n\
         #drop 4bars {\n    kick.four()\n    snare [~ X ~ X  ~ X ~ X  ~ X ~ X  ~ X ~ X]\n    hats [x x x x  x x x x  x x x x  x x x x]\n    lead [C4:1bar E4:1bar G4:1bar B4:1bar]\n}\n\
         #drop_b 4bars < #drop {\n    hats [_ _ _ _]\n    last(1bar) {\n        snare.roll(4)\n    }\n    lead [A4:1bar F4:1bar D4:1bar E4:1bar]\n}",
    );
    let g = res.graph.expect("compiled graph");
    let drop_b_hats = g
        .events
        .iter()
        .filter(|e| {
            e.target_id == "hats"
                && e.event_type == "note_on"
                && e.time_in_beats >= 16.0 - 1e-6
                && e.time_in_beats < 32.0 - 1e-6
        })
        .count();
    assert_eq!(
        drop_b_hats, 0,
        "hats.mute() inside #drop_b must mute inherited hats in 16..32"
    );
    let drop_hats = g
        .events
        .iter()
        .filter(|e| {
            e.target_id == "hats"
                && e.event_type == "note_on"
                && e.time_in_beats >= 0.0
                && e.time_in_beats < 16.0 - 1e-6
        })
        .count();
    assert_eq!(
        drop_hats, 64,
        "hats in #drop (0..16, 4 bars * 16 steps) must remain intact when muted in #drop_b"
    );
    let drop_b_lead_notes: alloc::vec::Vec<f64> = g
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead"
                && e.event_type == "note_on"
                && e.time_in_beats >= 16.0 - 1e-6
                && e.time_in_beats < 32.0 - 1e-6
        })
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .collect();
    assert_eq!(
        drop_b_lead_notes,
        alloc::vec![69.0, 65.0, 62.0, 64.0],
        "Derived section lead override must supersede inherited #drop lead notes without losing events when hats.mute() and pickup() mutate events in-place"
    );
}
