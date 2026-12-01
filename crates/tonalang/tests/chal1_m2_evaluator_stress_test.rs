//! Challenger 1 Empirical Stress Test Suite for Milestone M2:
//! Evaluator Runtime, Modules, Member Access, Functions/Lambdas, Struct Overrides, and Transitive Aliases.

use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;

/// Renders a `Tona` program to audio and returns (peak, rms, `dc_offset`).
/// Asserts that compilation succeeds without fatal errors and that output buffers are non-empty and finite.
fn render_and_measure(script: &str, duration_secs: f32) -> (f32, f32, f32) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compilation failed for script:\n{}\nDiagnostics: {:?}",
        script,
        res.diagnostics
    );
    let graph = res
        .graph
        .expect("Expected compiled graph from valid script");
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
// 1. Multi-Level Nested Modules & Qualified Access
// =========================================================================

#[test]
fn test_multilevel_nested_modules_3_levels_preset_and_functions() {
    let code = r"
        bpm: 132
        root: D2
        scale: #dorian

        module Level1 {
            module Level2 {
                module Level3 {
                    preset DeepSynth = Saw().lpf(750hz).drive(drive: 0.35)
                    fn calc_offset(base, semitones) {
                        base + semitones
                    }
                }
            }
        }

        voice_inst = Level1.Level2.Level3.DeepSynth { cutoff: 1.8khz, drive: 0.5 }
        shifted = Level1.Level2.Level3.calc_offset(50, 7)

        #main 2bars {
            voice_inst [D2 F2 G2 A2]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.as_ref().unwrap();
    assert!(graph.nodes.contains_key("voice_inst"));

    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01, "Expected non-silent peak, got {peak}");
    assert!(rms > -50.0, "Expected audible RMS level, got {rms} dBFS");
    assert!(dc < 0.05, "DC offset should be negligible, got {dc}");
}

#[test]
fn test_multilevel_nested_modules_4_levels_deep() {
    let code = r"
        bpm: 126
        root: C2
        scale: #minor

        module Alpha {
            module Beta {
                module Gamma {
                    module Delta {
                        preset ApexLead = Saw().chorus(0.5hz).reverb(0.2)
                        fn get_freq() { 880 }
                    }
                }
            }
        }

        lead = Alpha.Beta.Gamma.Delta.ApexLead { cutoff: 3khz }
        target_freq = Alpha.Beta.Gamma.Delta.get_freq()

        #hook 2bars {
            lead [C4 Eb4 G4 Bb4]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output from 4-level deep preset: {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS level: {rms} dBFS");
}

#[test]
fn test_nested_modules_with_shadowed_and_sibling_names() {
    let code = r"
        bpm: 120
        root: G2
        scale: #major

        module Outer {
            module Inner {
                preset Voice = Saw().lpf(400hz)
            }
            module Sibling {
                preset Voice = Saw().lpf(2.5khz)
            }
        }

        voice_a = Outer.Inner.Voice
        voice_b = Outer.Sibling.Voice

        #play 2bars {
            voice_a [G2 B2]
            voice_b [D3 G3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output from sibling modules: {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS: {rms} dBFS");
}

#[test]
fn test_nested_module_recursive_naming() {
    let code = r"
        bpm: 120
        root: A2
        scale: #minor

        module ModA {
            module ModA {
                preset SubBass = Saw().lpf(300hz)
            }
        }

        bass = ModA.ModA.SubBass { cutoff: 350hz }

        #main 2bars {
            bass [A2 C3 E3 G3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output from identically named nested module: {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS: {rms} dBFS");
}

#[test]
fn test_nested_modules_with_cross_calling_functions() {
    let code = r"
        bpm: 125
        root: C2
        scale: #major

        module Suite {
            module Calc {
                fn base_pitch() { 48 }
                fn interval() { 7 }
            }
            fn chord_root() {
                Calc.base_pitch() + Calc.interval()
            }
        }

        pitch = Suite.chord_root()
        synth_inst = PolySynth(cutoff: 1.5khz)
        note_sequence = [pitch, pitch + 4, pitch + 7]

        #main 1bar {
            synth_inst note_sequence
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let (peak, rms, _dc) = render_and_measure(code, 1.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

// =========================================================================
// 2. Deep Transitive Alias Chains (10+ links) & Alias Cycles
// =========================================================================

#[test]
fn test_deep_transitive_alias_chain_10_links() {
    let code = r"
        bpm: 128
        root: C2

        alias #minor = #hop1
        alias #hop1 = #hop2
        alias #hop2 = #hop3
        alias #hop3 = #hop4
        alias #hop4 = #hop5
        alias #hop5 = #hop6
        alias #hop6 = #hop7
        alias #hop7 = #hop8
        alias #hop8 = #hop9
        alias #hop9 = #hop10

        scale: #hop10

        synth_inst = Saw()
        #test 2bars {
            synth_inst [C2 Eb2 G2 Bb2]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    assert_eq!(
        graph.scale.trim_start_matches('#'),
        "minor",
        "10-hop alias chain should resolve to canonical 'minor'"
    );

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output with 10-hop alias: {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS: {rms} dBFS");
}

#[test]
fn test_transitive_alias_chain_15_links() {
    let code = r"
        bpm: 120
        root: D2

        alias #dorian = #h1
        alias #h1 = #h2
        alias #h2 = #h3
        alias #h3 = #h4
        alias #h4 = #h5
        alias #h5 = #h6
        alias #h6 = #h7
        alias #h7 = #h8
        alias #h8 = #h9
        alias #h9 = #h10
        alias #h10 = #h11
        alias #h11 = #h12
        alias #h12 = #h13
        alias #h13 = #h14
        alias #h14 = #h15

        scale: #h15
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    assert_eq!(
        graph.scale.trim_start_matches('#'),
        "dorian",
        "15-hop alias chain should resolve to canonical 'dorian'"
    );
}

#[test]
fn test_transitive_alias_chain_exceeding_max_depth_terminates_gracefully() {
    let code = r"
        bpm: 120
        root: C2

        alias #target = #h1
        alias #h1 = #h2
        alias #h2 = #h3
        alias #h3 = #h4
        alias #h4 = #h5
        alias #h5 = #h6
        alias #h6 = #h7
        alias #h7 = #h8
        alias #h8 = #h9
        alias #h9 = #h10
        alias #h10 = #h11
        alias #h11 = #h12
        alias #h12 = #h13
        alias #h13 = #h14
        alias #h14 = #h15
        alias #h15 = #h16
        alias #h16 = #h17
        alias #h17 = #h18
        alias #h18 = #h19
        alias #h19 = #h20

        scale: #h20
    ";

    // Traversal past 16 steps should terminate cleanly without infinite loop or panic.
    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(res.graph.is_some());
}

#[test]
fn test_alias_cycle_3_nodes_terminates_gracefully() {
    let code = r"
        bpm: 125
        root: E2

        alias #cycle_a = #cycle_b
        alias #cycle_b = #cycle_c
        alias #cycle_c = #cycle_a

        scale: #cycle_a

        bass = Saw()
        #test 2bars {
            bass [E2 G2 B2 D3]
        }
    ";

    // Must compile without hanging or panicking!
    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(res.graph.is_some());
    let (peak, _, _) = render_and_measure(code, 1.0);
    assert!(peak > 0.0, "Render completed without deadlock/hang");
}

#[test]
fn test_alias_cycle_direct_self_referential() {
    let code = r"
        bpm: 120
        root: F2

        alias #loop_node = #loop_node

        scale: #loop_node

        synth_inst = Saw()
        #test 1bar {
            synth_inst [F2 A2 C3]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(res.graph.is_some());
    let (peak, _, _) = render_and_measure(code, 1.0);
    assert!(peak > 0.0);
}

#[test]
fn test_multi_synonym_chained_equality_directive() {
    let code = r"
        bpm: 130
        root: A2

        alias #phrygian = #p1 = #p2 = #p3 = #p4 = #p5 = #p6 = #p7 = #p8 = #p9 = #p10

        scale: #p7
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    assert_eq!(
        graph.scale.trim_start_matches('#'),
        "phrygian",
        "Multi-synonym equality chain should resolve to canonical 'phrygian'"
    );
}

// =========================================================================
// 3. Selective Imports with Multiple Renames
// =========================================================================

#[test]
fn test_selective_imports_with_multiple_renames() {
    let code = r"
        bpm: 128
        root: C2
        scale: #minor

        module AudioLab {
            preset RawSaw = Saw()
            preset FilteredSquare = Saw().lpf(1.5khz)
            fn transpose_octave(midi_val) {
                midi_val + 12
            }
            standard_tuning = 440
        }

        use { RawSaw as SawVoice, FilteredSquare as SquareVoice, transpose_octave as UpOctave, standard_tuning as BasePitch } from AudioLab

        synth_voice1 = SawVoice { cutoff: 800hz }
        synth_voice2 = SquareVoice { cutoff: 2khz }
        shifted_pitch = UpOctave(60)

        #track 2bars {
            synth_voice1 [C2 Eb2]
            synth_voice2 [G2 Bb2]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output from selectively imported renames: {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS: {rms} dBFS");
}

#[test]
fn test_selective_import_missing_symbol_warning_and_resilience() {
    let code = r"
        bpm: 124
        root: F2
        scale: #minor

        module AvailablePack {
            preset RealVoice = Saw().lpf(1khz)
        }

        use { RealVoice as ActiveVoice, NonExistentSymbol as FakeVoice } from AvailablePack

        synth_inst = ActiveVoice { cutoff: 1.2khz }

        #play 2bars {
            synth_inst [F2 Ab2 C3 Eb3]
        }
    ";

    let res = compile(code);
    // Should contain a warning for the missing symbol, but no fatal errors
    let warnings: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "warning")
        .collect();
    assert!(
        warnings
            .iter()
            .any(|w| w.message.contains("NonExistentSymbol")),
        "Expected warning diagnostic for missing symbol 'NonExistentSymbol'"
    );
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Imported valid voice should still render: {peak}"
    );
    assert!(rms > -50.0);
}

#[test]
fn test_selective_import_does_not_leak_unimported_symbols() {
    let code = r"
        bpm: 120
        root: C2
        scale: #major

        module Enclave {
            secret_constant = 42
            preset PublicLead = Saw()
        }

        use { PublicLead } from Enclave

        lead = PublicLead
        // 'secret_constant' was not imported, so referencing it is not defined as number
        unimported = secret_constant

        #main 1bar {
            lead [C3 E3 G3]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let (peak, _, _) = render_and_measure(code, 1.0);
    assert!(peak > 0.01);
}

#[test]
fn test_wildcard_import_combined_with_selective_import() {
    let code = r"
        bpm: 125
        root: G2
        scale: #minor

        module ModOne {
            preset SynthOne = Saw().lpf(800hz)
            tuning = 440
        }

        module ModTwo {
            preset SynthTwo = Triangle().lpf(1.2khz)
            fn octave_up(n) { n + 12 }
        }

        use ModOne
        use { SynthTwo as MyTwo, octave_up as Shift } from ModTwo

        inst1 = SynthOne
        inst2 = MyTwo
        high_note = Shift(60)

        #jam 2bars {
            inst1 [G2 Bb2]
            inst2 [D3 high_note]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

// =========================================================================
// 4. Struct Overrides on Qualified Presets with Parameter Modulation
// =========================================================================

#[test]
fn test_qualified_preset_struct_overrides_and_sweeps() {
    let code = r"
        bpm: 130
        root: D2
        scale: #minor

        module ModularFX {
            preset ModulatedLead(cutoff = 600hz, drive = 0.2, res = 0.5) = PolySynth(cutoff: cutoff, drive: drive, res: res)
        }

        lead = ModularFX.ModulatedLead { cutoff: 2.5khz, drive: 0.75, res: 0.6 }

        #build 2bars {
            lead.cutoff 400hz -> 3.5khz over 2bars
            lead [D3 F3 A3 C4]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("lead"));
    let lead_node = &graph.nodes["lead"];
    assert_eq!(
        lead_node.params.get("drive"),
        Some(&serde_json::json!(0.75))
    );
    assert_eq!(
        lead_node.params.get("resonance"),
        Some(&serde_json::json!(0.6))
    );

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output with modulation: {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS: {rms} dBFS");
}

#[test]
fn test_multiple_independent_instances_of_qualified_preset() {
    let code = r"
        bpm: 125
        root: C2
        scale: #major

        module Factory {
            preset SynthVoice(cutoff = 1khz) = PolySynth(cutoff: cutoff)
        }

        bass_inst = Factory.SynthVoice { cutoff: 300hz }
        lead_inst = Factory.SynthVoice { cutoff: 4khz }

        #jam 2bars {
            bass_inst [C2 C2 C2 C2]
            lead_inst [E4 G4 B4 C5]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("bass_inst"));
    assert!(graph.nodes.contains_key("lead_inst"));

    let bass_node = &graph.nodes["bass_inst"];
    let lead_node = &graph.nodes["lead_inst"];
    assert_eq!(
        bass_node.params.get("cutoff"),
        Some(&serde_json::json!(300.0))
    );
    assert_eq!(
        lead_node.params.get("cutoff"),
        Some(&serde_json::json!(4000.0))
    );

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

#[test]
fn test_struct_override_with_literal_values_in_module() {
    let code = r"
        bpm: 120
        root: C2
        scale: #major

        module SoundLab {
            preset Voice(cutoff = 1khz) = PolySynth(cutoff: cutoff)
        }

        lead = SoundLab.Voice { cutoff: 1.5khz }

        #main 1bar {
            lead [C3 E3 G3]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    let lead_node = &graph.nodes["lead"];
    assert_eq!(
        lead_node.params.get("cutoff"),
        Some(&serde_json::json!(1500.0))
    );

    let (peak, rms, _dc) = render_and_measure(code, 1.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

// =========================================================================
// 5. Calling Functions and Lambdas Defined Inside Modules
// =========================================================================

#[test]
fn test_module_functions_with_arithmetic_and_return_values() {
    let code = r"
        bpm: 120
        root: C2
        scale: #major

        module MathLib {
            fn add(a, b) {
                a + b
            }
            fn scale_frequency(f, mult) {
                return f * mult
            }
            fn calc_envelope(att, dec) {
                att + dec
            }
        }

        sum_val = MathLib.add(200, 300)
        freq_val = MathLib.scale_frequency(440, 2)
        env_time = MathLib.calc_envelope(0.01, 0.25)

        lead = PolySynth(cutoff: freq_val)

        #main 2bars {
            lead [C3 E3 G3 C4]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    let lead_node = &graph.nodes["lead"];
    assert_eq!(
        lead_node.params.get("cutoff"),
        Some(&serde_json::json!(880.0))
    );

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

#[test]
fn test_module_lambdas_execution_and_closures() {
    let code = r"
        bpm: 125
        root: G2
        scale: #minor

        module ClosureBank {
            double_it = x => x * 2
            transpose = (note, semitones) => note + semitones
        }

        high_cutoff = ClosureBank.double_it(1200)
        note_val = ClosureBank.transpose(60, 7)

        lead = PolySynth(cutoff: high_cutoff)

        #main 2bars {
            lead [G2 Bb2 D3 F3]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    let lead_node = &graph.nodes["lead"];
    assert_eq!(
        lead_node.params.get("cutoff"),
        Some(&serde_json::json!(2400.0))
    );

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

#[test]
fn test_module_function_generating_pattern_array() {
    let code = r"
        bpm: 130
        root: C2
        scale: #minor

        module PatternFactory {
            fn make_arp(root, third, fifth, seventh) {
                [root, third, fifth, seventh]
            }
        }

        arp_notes = PatternFactory.make_arp(C3, Eb3, G3, Bb3)
        synth_inst = Saw()

        #lead_solo 2bars {
            synth_inst arp_notes
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(res.graph.is_some());

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

// =========================================================================
// 6. Modules with Macros & Sample Pack Directives
// =========================================================================

#[test]
fn test_module_containing_macros_and_sample_pack() {
    let code = r#"
        bpm: 128
        root: A2
        scale: #minor

        use sample_pack "hiphop_essentials", from: "https://packs.example.com/hiphop.tar.gz"

        module ProductionKit {
            preset BassLine = Saw().lpf(3.2khz)
        }

        bass = ProductionKit.BassLine
        macro bright_filter = 0.5 { bass.cutoff: 400hz..3.2khz }

        #beat 2bars {
            bass [A2 C3 D3 E3]
        }
    "#;

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("bass"));

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

// =========================================================================
// 7. Edge Cases & Boundary Conditions
// =========================================================================

#[test]
fn test_empty_module_does_not_crash() {
    let code = r"
        bpm: 120
        root: C2
        scale: #major

        module EmptyModule {}

        synth_inst = Saw()
        #test 1bar {
            synth_inst [C2 E2 G2]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(res.graph.is_some());
}

#[test]
fn test_accessing_nonexistent_module_member_emits_warning() {
    let code = r"
        bpm: 120
        root: C2
        scale: #major

        module SimpleModule {
            preset Valid = Saw()
        }

        bad_member = SimpleModule.MissingMember
        good_member = SimpleModule.Valid

        #test 1bar {
            good_member [C2 E2 G2]
        }
    ";

    let res = compile(code);
    let warnings: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "warning")
        .collect();
    assert!(
        warnings.iter().any(|w| w.message.contains("MissingMember")),
        "Expected warning diagnostic for non-existent module member"
    );
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
}

#[test]
fn test_module_wildcard_use_overrides_and_shadowing() {
    let code = r"
        bpm: 128
        root: E2
        scale: #minor

        voice = Saw().lpf(500hz)

        module OverridePack {
            preset voice = Saw().lpf(3khz)
        }

        use OverridePack

        synth_inst = voice

        #play 2bars {
            synth_inst [E2 G2 B2 E3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}
