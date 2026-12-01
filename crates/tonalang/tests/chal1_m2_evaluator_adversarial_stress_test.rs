//! Challenger 1 Adversarial Deep Stress Test Suite for Milestone M2:
//! Evaluator Runtime, Multi-Module Hierarchies, Dotted Imports, Transitive Alias Graphs,
//! Qualified Struct Overrides with Complex Expressions, and Bare Preset Instantiations.

use tonalang::{
    compile, evaluator::values::Environment, runtime::AudioRuntime, theory, types::constants::*,
};

const SAMPLE_RATE: f32 = 44100.0;

/// Renders a `Tona` program to audio offline and measures peak, RMS (in dBFS), and DC offset.
/// Ensures compilation is error-free, audio buffers are non-empty, and signals are finite without NaN/Inf.
fn render_and_measure(script: &str, duration_secs: f32) -> (f32, f32, f32) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "Compilation failed unexpectedly for script:\n{script}\nDiagnostics: {:?}",
        res.diagnostics
    );
    let graph = res
        .graph
        .expect("Expected compiled graph from valid `Tona`");
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(duration_secs);

    assert!(
        !left.is_empty() && !right.is_empty(),
        "Render returned empty audio buffers"
    );

    let mut peak: f32 = 0.0;
    let mut sum_sq: f64 = 0.0;
    let mut dc_sum: f64 = 0.0;

    for (l, r) in left.iter().zip(right.iter()) {
        assert!(
            !l.is_nan() && !l.is_infinite(),
            "Left channel NaN or Inf detected"
        );
        assert!(
            !r.is_nan() && !r.is_infinite(),
            "Right channel NaN or Inf detected"
        );
        let max_lr = l.abs().max(r.abs());
        if max_lr > peak {
            peak = max_lr;
        }
        sum_sq += (*l as f64) * (*l as f64) + (*r as f64) * (*r as f64);
        dc_sum += (*l + *r) as f64;
    }

    let n = (left.len() * 2) as f64;
    let rms = if sum_sq > 1e-20 {
        10.0 * (sum_sq / n).log10() as f32
    } else {
        -120.0
    };
    let dc = (dc_sum / n).abs() as f32;

    (peak, rms, dc)
}

// =========================================================================
// 1. Transitive Alias Graph Topology, Cycle Safety & Normalization Stress
// =========================================================================

#[test]
fn test_transitive_alias_tree_fan_in_and_mixed_prefixes() {
    let mut env = Environment::new();

    // Register fan-in alias tree with mixed ':' and '#' prefixes
    env.set_alias("#canonical_kit", ":synonym_a1");
    env.set_alias("#synonym_a1", "#synonym_a2");
    env.set_alias("#synonym_a2", ":leaf_a");

    env.set_alias(":canonical_kit", "#synonym_b1");
    env.set_alias(":synonym_b1", ":synonym_b2");
    env.set_alias("#synonym_b2", "#leaf_b");

    assert_eq!(env.resolve_symbol("leaf_a"), "canonical_kit");
    assert_eq!(env.resolve_symbol("#leaf_a"), "canonical_kit");
    assert_eq!(env.resolve_symbol(":leaf_a"), "canonical_kit");

    assert_eq!(env.resolve_symbol("leaf_b"), "canonical_kit");
    assert_eq!(env.resolve_symbol("#leaf_b"), "canonical_kit");
    assert_eq!(env.resolve_symbol(":leaf_b"), "canonical_kit");
}

#[test]
fn test_transitive_alias_case_insensitive_chained_resolution() {
    let mut env = Environment::new();
    env.set_alias("phrygian", "PHRYG_VIBE");
    env.set_alias("phryg_vibe", "DeepPhrygian");
    env.set_alias("deepphrygian", "UltraPhrygian");

    assert_eq!(env.resolve_symbol("ultraphrygian"), "phrygian");
    assert_eq!(env.resolve_symbol("UltraPhrygian"), "phrygian");
    assert_eq!(env.resolve_symbol("#ULTRAPHRYGIAN"), "phrygian");
}

#[test]
fn test_transitive_alias_dangling_unregistered_symbols_fallback() {
    let env = Environment::new();
    // Unregistered symbol should resolve to itself (clean)
    assert_eq!(
        env.resolve_symbol("#unregistered_mode"),
        "unregistered_mode"
    );
    assert_eq!(env.resolve_symbol(":some_custom_tag"), "some_custom_tag");
    assert_eq!(env.resolve_symbol("plain_tag"), "plain_tag");
}

#[test]
fn test_transitive_alias_intertwined_multi_cycles_safety() {
    let code = r"
        bpm: 128
        root: C2

        // Cycle 1: A -> B -> C -> A
        alias #cyc_a = #cyc_b
        alias #cyc_b = #cyc_c
        alias #cyc_c = #cyc_a

        // Branch from Cycle 1 to Cycle 2: C -> D -> E -> D
        alias #cyc_d = #cyc_e
        alias #cyc_e = #cyc_d
        alias #cyc_c = #cyc_d

        scale: #cyc_e

        synth_voice = Saw().lpf(1khz)
        #main 2bars {
            synth_voice [C2 E2 G2 B2]
        }
    ";

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound from cycle-resilient script: {peak}"
    );
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

#[test]
fn test_transitive_alias_chained_scale_and_kit_dispatch() {
    let code = r"
        bpm: 130
        root: D2

        alias #dorian = #d1 = #d2 = #d3 = #d4 = #target_scale
        alias #techno = #k1 = #k2 = #k3 = #target_kit

        scale: #target_scale
        kit: #target_kit

        kick_voice = Drum(#kick)
        lead_voice = Saw().lpf(1.2khz)

        #play 2bars {
            kick_voice [X _ X _]
            lead_voice [D3 F3 G3 A3]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR));
    let graph = res.graph.expect("Expected compiled graph");
    assert_eq!(graph.scale.trim_start_matches('#'), "dorian");

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

// =========================================================================
// 2. Multi-Level Deep Module Hierarchy & Scope Isolation
// =========================================================================

#[test]
fn test_deep_module_nesting_6_levels_hierarchy() {
    let code = r"
        bpm: 124
        root: C2
        scale: #minor

        module L1 {
            val_1 = 100
            module L2 {
                val_2 = 200
                module L3 {
                    val_3 = 300
                    module L4 {
                        val_4 = 400
                        module L5 {
                            val_5 = 500
                            module L6 {
                                preset UltimateLead(cutoff = 1.5khz) = Saw().lpf(cutoff)
                                fn get_sum() {
                                    val_5 + 100
                                }
                            }
                        }
                    }
                }
            }
        }

        lead = L1.L2.L3.L4.L5.L6.UltimateLead { cutoff: 2.5khz }
        total = L1.L2.L3.L4.L5.L6.get_sum()

        #main 2bars {
            lead [C3 Eb3 G3 Bb3]
        }
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "test_deep_module_nesting_6_levels_hierarchy failed with diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("lead"));
    let lead_lpf_id = graph
        .connections
        .iter()
        .find(|c| c.source_id == "lead" && !c.is_modulation)
        .map(|c| c.target_id.as_str())
        .expect("Expected LowPass stage wired from lead");
    assert_eq!(
        graph.nodes[lead_lpf_id].params.get("cutoff"),
        Some(&serde_json::json!(2500.0))
    );

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

#[test]
fn test_dotted_from_deep_module_selective_import_multiple_renames() {
    let code = r"
        bpm: 128
        root: G2
        scale: #minor

        module System {
            module SoundDesign {
                module Synths {
                    preset SubBass(cutoff = 300hz) = Saw().lpf(cutoff)
                    preset PluckLead(cutoff = 2khz) = Triangle().lpf(cutoff)
                    fn octave_shift(note) { note + 12 }
                }
            }
        }

        use { SubBass as BassVoice, PluckLead as LeadVoice, octave_shift as UpOctave } from System.SoundDesign.Synths

        bass = BassVoice { cutoff: 250hz }
        lead = LeadVoice { cutoff: 3.5khz }
        high_note = UpOctave(67)

        #groove 2bars {
            bass [G2 G2 D2 D2]
            lead [G3 Bb3 D4 high_note]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("bass"));
    assert!(graph.nodes.contains_key("lead"));
    let bass_lpf_id = graph
        .connections
        .iter()
        .find(|c| c.source_id == "bass" && !c.is_modulation)
        .map(|c| c.target_id.as_str())
        .expect("Expected LowPass stage wired from bass");
    let lead_lpf_id = graph
        .connections
        .iter()
        .find(|c| c.source_id == "lead" && !c.is_modulation)
        .map(|c| c.target_id.as_str())
        .expect("Expected LowPass stage wired from lead");
    assert_eq!(
        graph.nodes[bass_lpf_id].params.get("cutoff"),
        Some(&serde_json::json!(250.0))
    );
    assert_eq!(
        graph.nodes[lead_lpf_id].params.get("cutoff"),
        Some(&serde_json::json!(3500.0))
    );

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

#[test]
fn test_module_scope_variable_shadowing_deep_stress() {
    let code = r"
        bpm: 120
        cutoff = 400hz

        module Tier1 {
            cutoff = 800hz
            module Tier2 {
                cutoff = 1.6khz
                module Tier3 {
                    cutoff = 3.2khz
                    preset Voice(cutoff_hz = cutoff) = Saw().lpf(cutoff_hz)
                }
            }
        }

        v_global = Saw().lpf(cutoff)
        v_t3 = Tier1.Tier2.Tier3.Voice

        #compare 2bars {
            v_global [C2 E2]
            v_t3 [G2 B2]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("v_global"));
    assert!(graph.nodes.contains_key("v_t3"));

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

// =========================================================================
// 3. Qualified Struct Overrides with Complex Expressions & Parameter Sweeps
// =========================================================================

#[test]
fn test_qualified_preset_overrides_with_arithmetic_and_note_coercion() {
    let code = r"
        bpm: 130
        root: C2
        scale: #major

        module FXLab {
            base_cutoff = 500
            preset LeadVoice(cutoff = 1khz, drive = 0.2, res = 0.3) = PolySynth(cutoff: cutoff, drive: drive, res: res)
        }

        lead1 = FXLab.LeadVoice { cutoff: base_cutoff * 3 + 200, drive: 0.6 }
        lead2 = FXLab.LeadVoice { cutoff: C4, res: 0.85 }

        #jam 2bars {
            lead1 [C3 E3 G3 C4]
            lead2 [G3 B3 D4 G4]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR));
    let graph = res.graph.expect("Expected compiled graph");

    let node1 = &graph.nodes["lead1"];
    let node2 = &graph.nodes["lead2"];

    assert_eq!(node1.params.get("cutoff"), Some(&serde_json::json!(1700.0)));
    assert_eq!(node1.params.get("drive"), Some(&serde_json::json!(0.6)));

    // C4 is midi 60 -> freq ~ 261.625565
    let c4_freq = theory::midi_to_freq(60.0);
    let cutoff2 = node2.params.get("cutoff").unwrap().as_f64().unwrap();
    assert!(
        (cutoff2 - c4_freq).abs() < 0.1,
        "Expected cutoff coerced from C4 note to freq {c4_freq}, got {cutoff2}"
    );

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

#[test]
fn test_qualified_preset_with_parameter_sweep_and_automation() {
    let code = r"
        bpm: 132
        root: F2
        scale: #phrygian

        module SoundSuite {
            preset AcidSynth(cutoff = 600hz, res = 0.8) = Saw().lpf(cutoff, res: res).drive(drive: 0.4)
        }

        acid = SoundSuite.AcidSynth { cutoff: 500hz, res: 0.9 }

        #build 2bars {
            acid.cutoff 300hz -> 4khz over 2bars #exp
            acid [F2 F2 Ab2 C3]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("acid"));

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

#[test]
fn test_eight_independent_instances_from_nested_module_presets() {
    let code = r"
        bpm: 125
        root: C2
        scale: #major

        module Studio {
            module PresetRack {
                preset Voice(cutoff = 1khz, pan = 0.0) = PolySynth(cutoff: cutoff, pan: pan)
            }
        }

        inst_1 = Studio.PresetRack.Voice { cutoff: 200hz, pan: -0.8 }
        inst_2 = Studio.PresetRack.Voice { cutoff: 400hz, pan: -0.6 }
        inst_3 = Studio.PresetRack.Voice { cutoff: 600hz, pan: -0.4 }
        inst_4 = Studio.PresetRack.Voice { cutoff: 800hz, pan: -0.2 }
        inst_5 = Studio.PresetRack.Voice { cutoff: 1.2khz, pan: 0.2 }
        inst_6 = Studio.PresetRack.Voice { cutoff: 1.6khz, pan: 0.4 }
        inst_7 = Studio.PresetRack.Voice { cutoff: 2.4khz, pan: 0.6 }
        inst_8 = Studio.PresetRack.Voice { cutoff: 3.2khz, pan: 0.8 }

        #orchestra 2bars {
            inst_1 [C2]
            inst_2 [E2]
            inst_3 [G2]
            inst_4 [B2]
            inst_5 [C3]
            inst_6 [E3]
            inst_7 [G3]
            inst_8 [B3]
        }
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR),
        "test_eight_independent_instances_from_nested_module_presets failed with diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let cutoffs = [200.0, 400.0, 600.0, 800.0, 1200.0, 1600.0, 2400.0, 3200.0];
    let pans = [-0.8, -0.6, -0.4, -0.2, 0.2, 0.4, 0.6, 0.8];

    for idx in 1..=8 {
        let name = format!("inst_{idx}");
        assert!(graph.nodes.contains_key(&name), "Missing node {name}");
        let node = &graph.nodes[&name];
        assert_eq!(
            node.params.get("cutoff"),
            Some(&serde_json::json!(cutoffs[idx - 1]))
        );
        assert_eq!(
            node.params.get("pan"),
            Some(&serde_json::json!(pans[idx - 1]))
        );
    }

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

// =========================================================================
// 4. Bare Preset Identifier Instantiation vs Overrides
// =========================================================================

#[test]
fn test_bare_preset_top_level_and_module_qualified_coexistence() {
    let code = r"
        bpm: 126
        root: A2
        scale: #minor

        preset GlobalBass = Saw().lpf(350hz)

        module SoundPack {
            preset ModuleLead = Saw().lpf(2.5khz)
        }

        // Bare instantiation without parentheses or braces
        bass = GlobalBass
        lead = SoundPack.ModuleLead

        #mix 2bars {
            bass [A2 C3 D3 E3]
            lead [A3 C4 E4 G4]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("bass"));
    assert!(graph.nodes.contains_key("lead"));

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound from bare preset instantiations: {peak}"
    );
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

#[test]
fn test_selective_imported_bare_preset_instantiation() {
    let code = r"
        bpm: 120
        root: C2
        scale: #major

        module Collection {
            module Keys {
                preset RhodesPiano = Triangle().lpf(1.8khz).chorus(0.4hz)
            }
        }

        use { RhodesPiano as ElectricKeys } from Collection.Keys

        piano1 = ElectricKeys
        piano2 = ElectricKeys { cutoff: 2.2khz }

        #track 2bars {
            piano1 [C3 E3 G3]
            piano2 [E4 G4 C5]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != SEVERITY_ERROR));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("piano1"));
    assert!(graph.nodes.contains_key("piano2"));

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
    assert!(dc < 0.05);
}

// =========================================================================
// 5. Complex Audio Composition & Cross-Feature Full Integration
// =========================================================================

#[test]
fn test_full_complex_modular_system_with_aliases_overrides_and_sections() {
    let code = r"
        bpm: 134
        root: E2
        scale: #minor

        alias #minor = #m_alias1 = #m_alias2 = #dark_scale
        alias #techno = #raw_kit = #peak_kit

        scale: #dark_scale
        kit: #peak_kit

        module SynthLab {
            preset Acid303(cutoff = 800hz, res = 0.85) = Saw().lpf(cutoff, res: res).drive(drive: 0.45)
            preset DreamPad(cutoff = 1.8khz) = Sine().chorus(0.5hz).reverb(0.4)
            fn transpose_note(n, delta) { n + delta }
        }

        module DrumLab {
            preset SubThump(decay = 400ms) = Sine().lpf(100hz)
        }

        use SynthLab
        use { SubThump as PunchySub } from DrumLab

        acid_inst = Acid303 { cutoff: 1.2khz, res: 0.9 }
        pad_inst = DreamPad
        sub_inst = PunchySub

        #intro 2bars {
            pad_inst [E3 G3 B3 D4]
        }

        #drop 4bars {
            sub_inst [E1 _ E1 _]
            acid_inst.cutoff 400hz -> 3khz over 4bars #exp
            acid_inst [E2 E2 G2 A2]
            pad_inst [E3 G3 B3 D4]
        }
    ";

    let (peak, rms, dc) = render_and_measure(code, 6.0);
    assert!(peak > 0.01, "Expected robust audio render: {peak}");
    assert!(rms > -45.0, "Expected clear loudness: {rms} dBFS");
    assert!(dc < 0.05, "DC offset negligible: {dc}");
}
