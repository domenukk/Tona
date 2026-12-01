//! Comprehensive E2E Test Suite for `Tona` Modules, `use` Imports,
//! Aliases, `stdlib` Refactor, and Universal Sampler URI Resolution.

use tonalang::{compile, runtime::AudioRuntime};

#[test]
fn test_e2e_module_declaration_and_member_access() {
    let script = r"
        module SoundDesign {
            base_freq = 220
            fn make_cutoff(mult) {
                base_freq * mult
            }
            preset Acid = Saw(cutoff: 800hz, res: 0.85)
        }

        freq = SoundDesign.base_freq
        cut = SoundDesign.make_cutoff(4)
        lead = SoundDesign.Acid { cutoff: 1.2khz }

        #main 2bars {
            lead [A2 C3 D3 E3]
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph should exist");
    assert!(graph.nodes.contains_key("lead"));
    assert_ne!(graph.events.len(), 0);

    let mut runtime = AudioRuntime::new(44100.0);
    runtime.load_graph(graph, false);
    let (l, r) = runtime.render_offline(1.0);
    assert!(!l.is_empty() && !r.is_empty());
}

#[test]
fn test_e2e_multilevel_nested_modules_and_dotted_use() {
    let script = r"
        module Studio {
            module Synths {
                module Vintage {
                    sub_gain = 0.85
                    preset WarmJuno = Saw(voices: 6, cutoff: 2khz)
                }
            }
        }

        use { WarmJuno as Juno, sub_gain } from Studio.Synths.Vintage

        pad = Juno { cutoff: 3.5khz }

        #pad_sec 4bars {
            pad [Am7:2bars Cmaj7:2bars]
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph should exist");
    assert!(graph.nodes.contains_key("pad"));
}

#[test]
fn test_e2e_module_aliased_use_and_wildcard_use() {
    let script = r"
        module FXRack {
            delay_time = 0.25
            reverb_mix = 0.35
        }

        module DrumLibrary {
            preset TightKit = .lpf(8khz)
        }

        use FXRack as FX
        use DrumLibrary

        d_time = FX.delay_time
        r_mix = FX.reverb_mix

        #beat 2bars {
            kick [X _ X _]
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph should exist");
    assert_ne!(graph.events.len(), 0);
}

#[test]
fn test_e2e_alias_directives_transitive_and_std_vs_kits() {
    let script = r"
        // Custom multi-synonym alias directive
        alias #techno = #club_banger = #banger = #rave_drop

        bpm: 135
        kit: #banger

        #drop 4bars {
            kick  [X _ _ _] * 4
            snare [_ _ _ _  X _ _ _] * 2
            acid  [A1 A1 A2 G1]
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph should exist");
    assert!(graph.nodes.contains_key("out"));
    assert_ne!(graph.events.len(), 0);
}

#[test]
fn test_e2e_std_vs_genre_aliases() {
    let genres = [
        "boombap",
        "chillhop",
        "lofi_hiphop",
        "techno",
        "warehouse",
        "peak_time",
        "trap",
        "hiphop_trap",
        "jungle",
        "drum_and_bass",
        "deep_house",
        "retrowave",
        "cinematic",
        "cyber",
        "electro",
    ];

    for genre in genres {
        let script = format!(
            r"
            bpm: 120
            kit: #{genre}

            #test 1bar {{
                kick [X _ _ _]
            }}
            "
        );

        let res = compile(&script);
        assert!(
            res.diagnostics.iter().all(|d| d.severity != "error"),
            "Failed compiling kit #{genre}: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("CompiledGraph should exist");
        assert!(
            graph.nodes.contains_key("out"),
            "Missing out node for kit #{genre}"
        );
    }
}

#[test]
fn test_e2e_sample_pack_directive_and_uri_resolution() {
    let script = r#"
        use sample_pack "lofi_vault", from: "https://samples.tona.io/packs/lofi_vault"

        my_kick = Sample("@lofi_vault/kicks/punchy_01.wav")
        gh_snare = Sample("github:producer/pack@main/snares/snare_02.wav")
        user_chop = Sample("@user/vocal_hook.wav")

        #groove 2bars {
            my_kick  [x _ x _]
            gh_snare [_ x _ x]
        }
    "#;

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph should exist");
    assert!(graph.nodes.contains_key("my_kick"));
    assert!(graph.nodes.contains_key("gh_snare"));
    assert!(graph.nodes.contains_key("user_chop"));

    let kick_node = &graph.nodes["my_kick"];
    assert_eq!(
        kick_node.params.get("sample").and_then(|v| v.as_str()),
        Some("https://samples.tona.io/packs/lofi_vault/kicks/punchy_01.wav")
    );

    let snare_node = &graph.nodes["gh_snare"];
    assert_eq!(
        snare_node.params.get("sample").and_then(|v| v.as_str()),
        Some("https://raw.githubusercontent.com/producer/pack/main/snares/snare_02.wav")
    );

    let chop_node = &graph.nodes["user_chop"];
    assert_eq!(
        chop_node.params.get("sample").and_then(|v| v.as_str()),
        Some("user://vocal_hook.wav")
    );
}

#[test]
fn test_e2e_bare_preset_identifier_and_scope_isolation() {
    let script = r"
        preset FatSaw = Saw(voices: 4, cutoff: 1.5khz)

        lead1 = FatSaw
        lead2 = FatSaw { cutoff: 3khz }

        #sec1 2bars {
            lead1 [C3 E3 G3 B3]
            lead2 [C4 E4 G4 B4]
        }
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph should exist");
    assert!(graph.nodes.contains_key("lead1"));
    assert!(graph.nodes.contains_key("lead2"));
}

#[test]
fn test_extended_stdlib_genre_kits_and_archetypes() {
    let script = r"
        use #jazz
        use #orchestral
        use #rock
        use #pop

        p1 = GrandPiano
        u1 = UprightBass
        s1 = Strings
        b1 = Brass
        l1 = SingingLead

        fx1 = p1.telephone().underwater().radio().acid_squelch().sub_boost().air().dub().lofi_crunch().warm().vinyl().cassette().overdrive_amp().spatial_chorus()
    ";

    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Compile diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph should exist");
    assert!(
        graph.nodes.len() > 10,
        "Expected stdlib nodes to be registered"
    );
}
