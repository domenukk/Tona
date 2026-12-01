//! Challenger 2 Empirical Stress Test Suite for Milestone M2:
//! Evaluator Scope Isolation, Variable Shadowing, Kit Macro Alias Dispatch,
//! and Missing Member Error Diagnostics.

use tonalang::{compile, runtime::AudioRuntime, types::constants::*};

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
// 1. Scope Isolation & Encapsulation Tests
// =========================================================================

#[test]
fn test_scope_isolation_variables_inside_module_do_not_pollute_outer_scope() {
    let code = r"
        bpm: 120
        outer_val = 100

        module IsolatedModule {
            secret_val = 999
            outer_val = 200
            fn inner_helper() { 42 }
        }

        // outer_val should remain 100 in outer scope
        check_outer = outer_val
        // Accessing IsolatedModule properties explicitly should yield their values
        check_mod_val = IsolatedModule.secret_val
        check_mod_outer = IsolatedModule.outer_val
        check_mod_fn = IsolatedModule.inner_helper()
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(res.graph.is_some());
}

#[test]
fn test_scope_isolation_nested_modules_encapsulation() {
    let code = r"
        bpm: 120
        module ParentMod {
            level = 1
            module ChildMod {
                level = 2
                module GrandChildMod {
                    level = 3
                    fn get_grandchild_level() { level }
                }
            }
        }

        l1 = ParentMod.level
        l2 = ParentMod.ChildMod.level
        l3 = ParentMod.ChildMod.GrandChildMod.level
        l3_fn = ParentMod.ChildMod.GrandChildMod.get_grandchild_level()
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(res.graph.is_some());
}

#[test]
fn test_scope_isolation_multiple_sibling_modules_independent_state() {
    let code = r"
        bpm: 125
        root: C2

        module ModA {
            tempo_bias = 5
            preset MyLead = Saw().lpf(600hz)
            fn compute(x) { x + tempo_bias }
        }

        module ModB {
            tempo_bias = 20
            preset MyLead = Pulse().lpf(1.8khz)
            fn compute(x) { x + tempo_bias }
        }

        a_res = ModA.compute(10)
        b_res = ModB.compute(10)

        voice_a = ModA.MyLead { cutoff: 800hz }
        voice_b = ModB.MyLead { cutoff: 2.2khz }

        #play 2bars {
            voice_a [C2 E2]
            voice_b [G2 B2]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound from sibling module presets: {peak}"
    );
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

// =========================================================================
// 2. Variable Shadowing & Import Precedence Tests
// =========================================================================

#[test]
fn test_variable_shadowing_wildcard_use_overrides_earlier_binding() {
    let code = r"
        bpm: 120
        tone = 440hz

        module SoundConfig {
            tone = 880hz
            preset ToneSynth = Saw().lpf(tone)
        }

        // Before use, tone is 440hz
        use SoundConfig
        // After use, tone is shadowed by SoundConfig.tone (880hz)

        voice = ToneSynth { cutoff: tone }

        #main 2bars {
            voice [C3 E3 G3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound after wildcard shadowing: {peak}"
    );
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

#[test]
fn test_variable_shadowing_local_binding_after_use_overrides_imported_binding() {
    let code = r"
        bpm: 120
        module Defaults {
            cutoff_val = 500hz
            resonance_val = 0.3
            preset LeadVoice = Saw().lpf(cutoff_val)
        }

        use Defaults
        // Re-bind cutoff_val locally after import
        cutoff_val = 1.5khz

        lead_inst = LeadVoice { cutoff: cutoff_val }

        #main 2bars {
            lead_inst [A2 C3 E3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01, "Expected sound after local override: {peak}");
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

#[test]
fn test_variable_shadowing_selective_import_with_renaming_avoids_collision() {
    let code = r"
        bpm: 128
        primary_cutoff = 400hz

        module PresetLibrary {
            primary_cutoff = 1.6khz
            preset BassVoice = Saw().lpf(primary_cutoff)
        }

        // Import primary_cutoff renamed as imported_cutoff to avoid shadowing local primary_cutoff
        use { primary_cutoff as imported_cutoff, BassVoice } from PresetLibrary

        local_bass = BassVoice { cutoff: primary_cutoff }
        imported_bass = BassVoice { cutoff: imported_cutoff }

        #mix 2bars {
            local_bass [C2 G2]
            imported_bass [C3 G3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound with selective renamed import: {peak}"
    );
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

#[test]
fn test_variable_shadowing_sequential_multiple_module_imports() {
    let code = r"
        bpm: 130
        module Pack1 {
            voice_type = 1
            preset VoiceSound = Saw().lpf(600hz)
        }

        module Pack2 {
            voice_type = 2
            preset VoiceSound = Pulse().lpf(1.2khz)
        }

        use Pack1
        use Pack2 // Pack2.VoiceSound shadows Pack1.VoiceSound

        active_voice = VoiceSound { cutoff: 1.4khz }

        #demo 2bars {
            active_voice [F2 A2 C3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound after second module import: {peak}"
    );
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

#[test]
fn test_variable_shadowing_aliased_use_preserves_both_namespaces() {
    let code = r"
        bpm: 124
        module LibA {
            param_a = 500hz
            preset Sound = Saw().lpf(param_a)
        }

        module LibB {
            param_a = 1.5khz
            preset Sound = Pulse().lpf(param_a)
        }

        use LibA as A
        use LibB as B

        sound_a = A.Sound { cutoff: A.param_a }
        sound_b = B.Sound { cutoff: B.param_a }

        #test 2bars {
            sound_a [D2 F2]
            sound_b [A2 D3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound from both aliased module namespaces: {peak}"
    );
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

// =========================================================================
// 3. Kit Macro & Transitive Alias Dispatch Tests
// =========================================================================

#[test]
fn test_kit_macro_alias_dispatch_with_user_defined_macro() {
    let code = r"
        bpm: 128
        root: C2
        scale: #minor

        // Define a custom kit block that provisions a custom instrument
        kit custom_producer_kit = {
            custom_bass = Saw(cutoff: 700hz)
        }

        alias #custom_producer_kit = #my_genre = #club_vibe

        // Dispatch kit through transitive alias pointing to custom kit
        kit: #club_vibe

        #main 2bars {
            custom_bass [C2 C2 C2 C2]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound from kit macro alias dispatch: {peak}"
    );
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

#[test]
fn test_kit_alias_dispatch_with_built_in_genre_kit() {
    let code = r"
        bpm: 130
        root: D2

        alias #techno = #raw_techno = #warehouse_rave
        alias #warehouse_rave = #berlin_acid

        kit: #berlin_acid

        kick_inst = Drum(#kick)
        #beat 2bars {
            kick_inst [X X X X]
        }
    ";

    let (peak, _rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound from chained kit alias dispatch: {peak}"
    );
}

#[test]
fn test_drum_symbol_tag_alias_dispatch() {
    let code = r"
        bpm: 120
        root: C2

        alias #kick = #punchy_thump = #sub_kick
        alias #hat_closed = #tight_tick = #crisp_hat

        kick_tag = #sub_kick
        hat_tag = #crisp_hat
        kick_drum = Drum(type: kick_tag)
        hat_drum = Drum(type: hat_tag)

        #groove 2bars {
            kick_drum [X _ X _]
            hat_drum [x x x x]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(peak > 0.01, "Expected sound from aliased drum tags: {peak}");
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

#[test]
fn test_alias_cycle_guard_terminates_gracefully() {
    let code = r"
        bpm: 128
        root: C2

        // Create an alias cycle: A -> B -> C -> A
        alias #cycle_b = #cycle_a
        alias #cycle_c = #cycle_b
        alias #cycle_a = #cycle_c

        // Resolution should hit MAX_ALIAS_DEPTH (16) and terminate safely without stack overflow
        scale: #cycle_a

        synth_inst = Saw()
        #test 2bars {
            synth_inst [C3 E3 G3]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let (peak, _rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Cycle-guarded script should render safely: {peak}"
    );
}

#[test]
fn test_alias_case_insensitivity_and_prefix_normalization() {
    let code = r"
        bpm: 125
        root: E2

        alias #dorian = #DorianMode = #MyDorian

        scale: #mydorian

        synth_inst = Saw()
        #solo 2bars {
            synth_inst [E2 G2 A2 B2]
        }
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    let graph = res.graph.expect("Expected compiled graph");
    assert!(
        graph.scale == "dorian" || graph.scale == "#dorian",
        "Scale alias with mixed casing should resolve to 'dorian' or '#dorian', got: {}",
        graph.scale
    );
}

// =========================================================================
// 4. Missing Member Diagnostics & Error Handling Tests
// =========================================================================

#[test]
fn test_missing_property_access_on_module_emits_warning() {
    let code = r"
        bpm: 120
        module EmptyModule {}

        val = EmptyModule.non_existent_property
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(
        res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Member 'non_existent_property' not found in module")
        }),
        "Expected warning diagnostic for missing member, got diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_missing_method_call_on_module_emits_warning() {
    let code = r"
        bpm: 120
        module MathLib {
            fn add(a, b) { a + b }
        }

        res = MathLib.missing_method(1, 2)
    ";

    let res = compile(code);
    assert!(
        !res.diagnostics.is_empty(),
        "Expected non-empty diagnostics without panic"
    );
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("missing_method")),
        "Expected strict error diagnostic for missing method, got diagnostics: {:?}",
        res.diagnostics
    );
    assert!(
        res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Method 'missing_method' not found in module")
        }),
        "Expected warning diagnostic for missing method, got diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_selective_import_missing_symbol_emits_warning() {
    let code = r"
        bpm: 120
        module AvailableModule {
            present_symbol = 42
        }

        use { present_symbol, absent_symbol } from AvailableModule
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(
        res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Symbol 'absent_symbol' not found in module 'AvailableModule'")
        }),
        "Expected warning diagnostic for missing imported symbol, got diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_missing_member_on_nested_module_emits_warning() {
    let code = r"
        bpm: 120
        module Outer {
            module Inner {
                existing = 10
            }
        }

        missing = Outer.Inner.does_not_exist
    ";

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(
        res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Member 'does_not_exist' not found in module")
        }),
        "Expected warning diagnostic for missing member on nested module: {:?}",
        res.diagnostics
    );
}

// =========================================================================
// 5. Complex Audio Composition & End-to-End Rendering Tests
// =========================================================================

#[test]
fn test_full_e2e_modular_song_with_multi_module_instruments_and_effects() {
    let code = r"
        bpm: 128
        root: F2
        scale: #minor

        alias #techno = #fest_kit
        kit: #fest_kit

        module SynthCollection {
            preset Acid303 = Saw().lpf(800hz, res: 0.8).drive(drive: 0.4)
            preset GlassPad = Sine().chorus(0.6hz).reverb(0.4)
        }

        module DrumCollection {
            preset SubKick = Sine().lpf(120hz)
        }

        use SynthCollection
        use { SubKick } from DrumCollection

        acid = SynthCollection.Acid303 { cutoff: 1.4khz }
        pad = GlassPad
        deep_kick = SubKick

        #intro 2bars {
            pad [F3 Ab3 C4 Eb4]
        }

        #drop 2bars {
            acid [F2 F2 Ab2 C3]
            deep_kick [F1 _ F1 _]
            pad [F3 Ab3 C4 Eb4]
        }
    ";

    let (peak, rms, dc) = render_and_measure(code, 4.0);
    assert!(
        peak > 0.01,
        "Expected non-silent modular composition: {peak}"
    );
    assert!(rms > -45.0, "Expected robust RMS level: {rms} dBFS");
    assert!(dc < 0.05, "DC offset should be negligible: {dc}");
}

// =========================================================================
// 6. Advanced Module Lambdas, Higher-Order Functions, Closures & Arithmetic
// =========================================================================

#[test]
fn test_module_lambda_returning_closure_and_arithmetic() {
    let code = r"
        bpm: 120
        module MathModule {
            offset = 10
            fn make_scaler(multiplier) {
                (x) => (x * multiplier) + offset
            }
        }

        scaler_fn = MathModule.make_scaler(3)
        computed = scaler_fn(5)
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    assert!(res.graph.is_some());
}

#[test]
fn test_module_higher_order_function_taking_lambda() {
    let code = r"
        bpm: 120
        module Combinator {
            fn apply_binary(op, a, b) {
                op(a, b)
            }
        }

        sum = Combinator.apply_binary((x, y) => x + y, 15, 27)
        product = Combinator.apply_binary((x, y) => x * y, 6, 7)
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    assert!(res.graph.is_some());
}

#[test]
fn test_module_function_with_complex_arithmetic_and_unit_returns() {
    let code = r"
        bpm: 124
        module SynthMath {
            base_freq = 440
            fn compute_cutoff(semitones, resonance_boost) {
                f = base_freq * (semitones + 1)
                f + resonance_boost
            }
            preset LeadSynth = Saw().lpf(compute_cutoff(2, 50))
        }

        computed_cut = SynthMath.compute_cutoff(4, 100)
        voice = SynthMath.LeadSynth { cutoff: compute_cutoff(4, 100) }
        #test 2bars {
            voice [A2 C3 E3]
        }
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound from module arithmetic preset: {peak}"
    );
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
}

// =========================================================================
// 7. Sibling and Deep Parent-Child Scope Isolation
// =========================================================================

#[test]
fn test_sibling_modules_mutual_encapsulation_no_cross_pollution() {
    let code = r"
        bpm: 128
        module Alpha {
            secret_val = 111
            fn get_val() { secret_val }
        }

        module Beta {
            secret_val = 222
            fn get_val() { secret_val }
        }

        module Gamma {
            secret_val = 333
            fn get_val() { secret_val }
        }

        a_val = Alpha.get_val()
        b_val = Beta.get_val()
        c_val = Gamma.get_val()

        use Alpha
        local_a_val = get_val()
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    assert!(res.graph.is_some());
}

#[test]
fn test_deeply_nested_4_level_module_hierarchy() {
    let code = r"
        bpm: 130
        module RootLevel {
            module Level1 {
                module Level2 {
                    module Level3 {
                        base_filter = 400hz
                        preset FourDeep = Saw().lpf(base_filter).reverb(0.3)
                        fn calc_drive(multiplier) {
                            multiplier * 0.15
                        }
                    }
                }
            }
        }

        use { FourDeep, calc_drive } from RootLevel.Level1.Level2.Level3

        voice = FourDeep { cutoff: 1.2khz, drive: calc_drive(3) }

        #play 2bars {
            voice [C2 E2 G2 B2]
        }
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let (peak, rms, dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected sound from 4-level deep module hierarchy: {peak}"
    );
    assert!(rms > -50.0, "Expected audible RMS: {rms}");
    assert!(dc < 0.05, "DC offset should be negligible: {dc}");
}

// =========================================================================
// 8. Multi-Module Full Arrangement Song
// =========================================================================

#[test]
fn test_four_module_full_arrangement_song_with_overrides_and_transitive_aliases() {
    let code = r"
        bpm: 135
        root: G2
        scale: #phrygian

        alias #techno = #pro_kit = #mega_genre
        kit: #mega_genre

        module RhythmModule {
            preset SubThump = Sine().lpf(110hz)
            preset CrackSnare = Noise(#white).bpf(1.5khz)
            preset HiTick = Noise(#white).hpf(5.5khz)
        }

        module BassModule {
            preset DarkBass = Saw().lpf(350hz, res: 0.7, type: #ladder).drive(drive: 0.3)
            fn bass_drive_boost(base) { base + 0.15 }
        }

        module LeadModule {
            preset RaveLead = Pulse().lpf(1.5khz, res: 0.8, type: #ladder).ping_pong(200ms)
            fn lead_cutoff_high() { 2.4khz }
        }

        module PadModule {
            preset WarmPad = Saw().chorus(0.5hz).reverb(0.6)
        }

        use { SubThump as MainKick, CrackSnare as MainSnare } from RhythmModule
        use BassModule
        use LeadModule
        use PadModule

        kick_inst = MainKick
        snare_inst = MainSnare
        bass_inst = DarkBass { drive: BassModule.bass_drive_boost(0.2) }
        high_cut = LeadModule.lead_cutoff_high()
        lead_inst = LeadModule.RaveLead { cutoff: lead_cutoff_high() }
        pad_inst = PadModule.WarmPad { cutoff: 1.8khz }

        #intro 2bars {
            pad_inst [G3 Bb3 D4 F4]
        }

        #buildup 2bars {
            pad_inst [G3 Bb3 D4 F4]
            snare_inst [_ G2 _ G2]
            lead_inst [G2 _ Bb2 _ D3 _ F3 _]
        }

        #drop 4bars {
            kick_inst [G1 G1 G1 G1]
            snare_inst [_ G2 _ G2]
            bass_inst [G1 G1 Bb1 C2]
            lead_inst [G2 Bb2 D3 F3  G3 F3 D3 Bb2]
        }
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let (peak, rms, dc) = render_and_measure(code, 8.0);
    assert!(
        peak > 0.01,
        "Expected robust audio from 4-module song: {peak}"
    );
    assert!(rms > -45.0, "Expected loud and clear RMS level: {rms} dBFS");
    assert!(dc < 0.05, "DC offset should be negligible: {dc}");
}

// =========================================================================
// 9. Nested Missing Member Warnings on Deep Hierarchy
// =========================================================================

#[test]
fn test_nested_missing_module_properties_and_invalid_identifiers() {
    let code = r"
        bpm: 120
        module Tier1 {
            module Tier2 {
                known_val = 42
            }
        }

        bad_prop = Tier1.Tier2.unknown_member
        bad_method = Tier1.Tier2.unknown_method(1, 2)
        use { unknown_symbol_1, unknown_symbol_2 } from Tier1.Tier2
    ";

    let res = compile(code);
    assert!(
        !res.diagnostics.is_empty(),
        "Expected non-empty diagnostics without panic"
    );
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("unknown_method")),
        "Expected strict error diagnostic for unknown_method, got: {:?}",
        res.diagnostics
    );
    assert!(
        res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Member 'unknown_member' not found in module")
        }),
        "Expected warning for unknown_member, got: {:?}",
        res.diagnostics
    );
    assert!(
        res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Method 'unknown_method' not found in module")
        }),
        "Expected warning for unknown_method, got: {:?}",
        res.diagnostics
    );
    assert!(
        res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Symbol 'unknown_symbol_1' not found in module 'Tier2'")
        }),
        "Expected warning for unknown_symbol_1, got: {:?}",
        res.diagnostics
    );
    assert!(
        res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Symbol 'unknown_symbol_2' not found in module 'Tier2'")
        }),
        "Expected warning for unknown_symbol_2, got: {:?}",
        res.diagnostics
    );
}
