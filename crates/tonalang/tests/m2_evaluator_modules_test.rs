//! Integration tests for Milestone M2: Evaluator Modules, Member Access & Transitive Aliases.

use tonalang::{compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 44100.0;

fn render_and_measure(script: &str, duration_secs: f32) -> (f32, f32, f32) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compilation failed for script:\n{}\nDiagnostics: {:?}",
        script,
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(duration_secs);

    assert!(
        !left.is_empty() && !right.is_empty(),
        "Render returned empty buffers"
    );

    let mut peak: f32 = 0.0;
    let mut sum_sq: f64 = 0.0;
    let mut dc_sum: f64 = 0.0;

    for (l, r) in left.iter().zip(right.iter()) {
        assert!(!l.is_nan() && !l.is_infinite(), "Left channel NaN/Inf");
        assert!(!r.is_nan() && !r.is_infinite(), "Right channel NaN/Inf");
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

#[test]
fn test_module_definition_and_qualified_preset_rendering() {
    let code = r"
        bpm: 130
        root: C2
        scale: #minor

        module MyInstruments {
            preset AcidSynth = Saw(cutoff: 800hz).overdrive(2.5)
        }

        bass = MyInstruments.AcidSynth { cutoff: 1200hz }

        #main 2bars {
            bass [C2 Eb2 G2 Bb2]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output from module preset: peak = {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS level: rms = {rms} dBFS");
}

#[test]
fn test_module_wildcard_use_and_rendering() {
    let code = r"
        bpm: 124
        root: A1
        scale: #dorian

        module SynthPack {
            preset LeadVoice = Saw().chorus(0.5hz).reverb(0.3)
        }

        use SynthPack

        lead = LeadVoice { cutoff: 2khz }

        #hook 2bars {
            lead [A3 C4 D4 E4]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output after wildcard use: peak = {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS level: rms = {rms} dBFS");
}

#[test]
fn test_module_selective_import_and_rendering() {
    let code = r"
        bpm: 128
        root: F1
        scale: #minor

        module SoundDesign {
            preset Pluck1 = Saw().lpf(1.2khz)
            preset Pluck2 = Triangle().lpf(1.2khz)
        }

        use { Pluck1 as ChosenVoice } from SoundDesign

        pluck_voice = ChosenVoice { cutoff: 1.5khz }

        #drop 2bars {
            pluck_voice [F2 Ab2 C3 Eb3]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output after selective import: peak = {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS level: rms = {rms} dBFS");
}

#[test]
fn test_module_aliased_import_and_rendering() {
    let code = r"
        bpm: 120
        root: E1
        scale: #phrygian

        module MassiveLibraryWithVeryLongName {
            preset DarkLead = Saw().lpf(900hz).overdrive(2.2)
        }

        use MassiveLibraryWithVeryLongName as Lib

        bass = Lib.DarkLead { cutoff: 600hz }

        #verse 2bars {
            bass [E2 F2 G2 B2]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output after aliased import: peak = {peak}"
    );
    assert!(rms > -50.0, "Expected healthy RMS level: rms = {rms} dBFS");
}

#[test]
fn test_nested_module_evaluation_and_member_functions() {
    let code = r"
        bpm: 125
        root: G2
        scale: #major

        module Studio {
            module Math {
                fn octave_up(freq) { freq * 2 }
            }
            preset SimpleSaw = Saw()
        }

        my_osc = Studio.SimpleSaw
        high_f = Studio.Math.octave_up(440)

        #solo 2bars {
            my_osc [G3 B3 D4 G4]
        }
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    assert!(res.graph.is_some());
}

#[test]
fn test_transitive_alias_directives_and_kit_macro() {
    let code = r"
        bpm: 128
        root: C2
        scale: #minor

        alias #techno = #club = #dance = #rave_party
        alias #rave_party = #berlin_underground

        kit: #berlin_underground

        kick_inst = Drum(#kick)
        #beat 2bars {
            kick_inst [X _ X _  X _ X _]
        }
    ";

    let (peak, _rms, _dc) = render_and_measure(code, 2.0);
    assert!(
        peak > 0.01,
        "Expected audible output with transitive kit alias: peak = {peak}"
    );
}

#[test]
fn test_use_sample_pack_directive_compilation() {
    let code = r#"
        use sample_pack "custom_808", from: "https://samples.example.com/808.tar.gz"
        bpm: 140
        root: F1
        scale: #minor
    "#;

    let res = compile(code);
    assert!(res.diagnostics.iter().all(|d| d.severity != "error"));
    assert!(res.graph.is_some());
}

#[test]
fn test_dotted_from_use_nested_module_resolution() {
    let code = r"
        bpm: 128
        root: C2
        scale: #minor

        module TopModule {
            module SubModule {
                preset SubKick = Saw().lpf(cutoff: 150hz)
                sub_bpm = 128
            }
        }

        use { SubKick as NestedKick, sub_bpm } from TopModule.SubModule

        kick = NestedKick { cutoff: 180hz }

        #beat 1bar {
            kick [C2 C2 C2 C2]
        }
    ";

    let (peak, rms, _dc) = render_and_measure(code, 1.0);
    assert!(
        peak > 0.01,
        "Expected audible output from dotted from import: {peak}"
    );
    assert!(rms > -50.0);
}

#[test]
fn test_bare_identifier_preset_instantiation() {
    let code = r"
        bpm: 120
        root: A2
        scale: #minor

        preset WarmLead = Saw().lpf(cutoff: 880hz)

        lead = WarmLead

        #play 1bar {
            lead [A2 C3 E3 G3]
        }
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    assert!(graph.nodes.contains_key("lead"));

    let (peak, rms, _dc) = render_and_measure(code, 1.0);
    assert!(peak > 0.01);
    assert!(rms > -50.0);
}

#[test]
fn test_scale_directive_hash_normalization() {
    let code = r"
        bpm: 120
        root: D2
        scale: #dorian

        lead = Saw()
        #test 1bar {
            lead [D2 F2 G2 A2]
        }
    ";

    let res = compile(code);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    assert_eq!(graph.scale, "dorian");
}
