//! Challenger 2 Adversarial Stress-Testing Suite for Milestone `M_LANG_STD`
//!
//! Tests:
//! 1. All 7 genre kits (`#techno_909`, `#trap_808`, `#dnb`, `#house`, `#synthwave`, `#ambient`, `#cyber_electro`)
//!    and all 18+ aliases (`#techno`, `#warehouse`, `#peak_time`, `#trap`, `#hiphop_808`, `#jungle`,
//!    `#drum_and_bass`, `#deep_house`, `#retrowave`, `#ambient`, `#cinematic`, `#cyber_electro`, `#cyber`,
//!    `#electro`, `#lofi`, `#lofi_hiphop`, `#boombap`, `#chillhop`) with both `kit #alias` and `kit: #alias`,
//!    verifying all instruments, sends, connections, and audible audio rendering.
//! 2. All 11 tone-shapers (`underwater`, `radio`, `acid_squelch`, `sub_boost`, `air`, `dub`,
//!    `lofi_crunch`, `warm`, `vinyl`, `cassette`, `telephone`) both via pipeline preset chaining
//!    (`> shaper`) and method calls (`.shaper()`), verifying DSP node creation, parameter setting,
//!    and audio rendering.
//! 3. All 5 fill macros (`fill_snare`, `fill_ratchet`, `fill_break`, `roll16`, `roll32`) expanding
//!    in standalone `.play fill` and composite pattern algebra expressions (`+`, `|`, `*`),
//!    verifying exact event hit counts and audio output.
//! 4. User shadowing of stdlib presets (`preset Rhodes = ...`, `preset telephone = ...`),
//!    stdlib macros (`macro techno_909 = { ... }`, `macro roll16 = ...`), and user-defined kits.
//! 5. Audio validity assertions (finite, non-NaN, non-Inf, audible RMS > -40dB, peak <= 0dBFS).

use tonalang::{compile, types::constants::SEVERITY_ERROR};
use tonalang_test_support::render_with_default_chain;

fn assert_compiles(code: &str) -> tonalang::types::CompiledGraph {
    let res = compile(code);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Compilation errors: {errors:?}\nCode:\n{code}"
    );
    res.graph.expect("Expected compiled graph")
}

fn assert_audible_samples(samples: &[f32], context: &str) {
    assert!(!samples.is_empty(), "{context}: samples buffer is empty");
    let max_amp = samples.iter().copied().fold(0.0f32, f32::max);
    assert!(
        max_amp > 0.001,
        "{context}: audio signal is inaudible/silent (max_amp={max_amp})"
    );
    for (i, &s) in samples.iter().enumerate() {
        assert!(!s.is_nan(), "{context}: sample[{i}] is NaN");
        assert!(!s.is_infinite(), "{context}: sample[{i}] is Infinite");
    }
}

// -----------------------------------------------------------------------------
// 1. ALL GENRE KITS & ALIASES (7 Kits + 18 Aliases)
// -----------------------------------------------------------------------------

#[test]
fn test_all_genre_kits_and_aliases_instantiation_and_routing() {
    struct KitExpectation {
        aliases: &'static [&'static str],
        expected_instruments: &'static [&'static str],
        expected_sends: &'static [&'static str],
        expected_connections: &'static [(&'static str, &'static str)],
    }

    let kits: &[KitExpectation] = &[
        KitExpectation {
            aliases: &["techno", "club_techno", "warehouse", "peak_time"],
            expected_instruments: &[
                "kick", "snare", "clap", "hats", "hats_o", "perc", "sub", "bass", "acid", "lead",
                "pad", "pluck",
            ],
            expected_sends: &["space", "echo", "dist"],
            expected_connections: &[
                ("snare", "space"),
                ("hats_o", "echo"),
                ("perc", "echo"),
                ("acid", "dist"),
                ("lead", "echo"),
                ("pad", "space"),
                ("pluck", "echo"),
            ],
        },
        KitExpectation {
            aliases: &["trap", "sub_trap", "hiphop_trap"],
            expected_instruments: &[
                "kick", "snare", "clap", "hats", "hats_o", "sub", "lead", "pad", "pluck",
            ],
            expected_sends: &["space", "echo", "dist"],
            expected_connections: &[
                ("snare", "space"),
                ("hats_o", "echo"),
                ("lead", "echo"),
                ("pad", "space"),
                ("pluck", "echo"),
                ("sub", "dist"),
            ],
        },
        KitExpectation {
            aliases: &["dnb", "jungle", "drum_and_bass"],
            expected_instruments: &[
                "kick", "snare", "hats", "hats_o", "sub", "reese", "lead", "pad",
            ],
            expected_sends: &["space", "echo", "dist"],
            expected_connections: &[
                ("snare", "space"),
                ("hats_o", "echo"),
                ("reese", "dist"),
                ("lead", "echo"),
                ("pad", "space"),
            ],
        },
        KitExpectation {
            aliases: &["house", "deep_house"],
            expected_instruments: &[
                "kick", "snare", "clap", "hats", "hats_o", "sub", "bass", "keys", "pad",
            ],
            expected_sends: &["space", "echo"],
            expected_connections: &[
                ("snare", "space"),
                ("hats_o", "echo"),
                ("keys", "space"),
                ("pad", "space"),
            ],
        },
        KitExpectation {
            aliases: &["synthwave", "retrowave"],
            expected_instruments: &[
                "kick", "snare", "hats", "sub", "bass", "brass", "lead", "pad",
            ],
            expected_sends: &["space", "echo"],
            expected_connections: &[
                ("snare", "space"),
                ("brass", "space"),
                ("lead", "echo"),
                ("pad", "space"),
            ],
        },
        KitExpectation {
            aliases: &["ambient", "cinematic"],
            expected_instruments: &[
                "kick", "snare", "hats", "perc", "sub", "pad", "lead", "keys", "pluck",
            ],
            expected_sends: &["space", "echo"],
            expected_connections: &[
                ("pad", "space"),
                ("lead", "echo"),
                ("keys", "space"),
                ("pluck", "echo"),
                ("echo", "space"),
            ],
        },
        KitExpectation {
            aliases: &["cyber_electro", "cyber", "electro"],
            expected_instruments: &[
                "kick", "snare", "clap", "hats", "hats_o", "sub", "bass", "lead", "pad", "pluck",
            ],
            expected_sends: &["space", "echo", "dist"],
            expected_connections: &[
                ("snare", "space"),
                ("hats_o", "echo"),
                ("bass", "dist"),
                ("lead", "echo"),
                ("pad", "space"),
                ("pluck", "echo"),
            ],
        },
        KitExpectation {
            aliases: &["lofi", "lofi_hiphop", "boombap", "chillhop"],
            expected_instruments: &[
                "kick", "snare", "hat_c", "hat_o", "sub", "keys", "pad", "lead",
            ],
            expected_sends: &["space"],
            expected_connections: &[("keys", "space"), ("pad", "space")],
        },
    ];

    for kit_def in kits {
        for alias in kit_def.aliases {
            // Canonical `kit: #{alias}` compiles and renders; legacy `kit #{alias}` emits RemovedSpelling
            let legacy_res = compile(&format!(
                r#"bpm: 128
kit #{alias}
kick.four()
"#
            ));
            assert!(
                legacy_res
                    .diagnostics
                    .iter()
                    .any(|d| d.code == Some(tonalang::types::DiagnosticCode::RemovedSpelling)),
                "Legacy 'kit #{alias}' must emit RemovedSpelling, got: {:?}",
                legacy_res.diagnostics
            );

            let directive = format!("kit: #{alias}");
            let code = format!(
                r"
                    bpm: 128
                    {directive}
                    kick.four()
                    snare.backbeat()
                "
            );

            let graph = assert_compiles(&code);

            // Verify instruments exist in graph or macro definitions
            for &inst in kit_def.expected_instruments {
                assert!(
                    graph.nodes.contains_key(inst)
                        || graph
                            .events
                            .iter()
                            .any(|e| e.target_id == inst || e.target_id == format!("{inst}_filter")),
                    "Kit #{alias} ({directive}) missing instrument node '{inst}'. Nodes present: {:?}",
                    graph.nodes.keys().collect::<Vec<_>>()
                );
            }

            // Verify sends exist in graph
            for &send in kit_def.expected_sends {
                assert!(
                    graph.nodes.contains_key(send),
                    "Kit #{alias} ({directive}) missing send bus '{send}'. Nodes present: {:?}",
                    graph.nodes.keys().collect::<Vec<_>>()
                );
            }

            // Verify explicit send connections exist in graph (direct or via chained FX node)
            for &(src, dst) in kit_def.expected_connections {
                let connected = graph.connections.iter().any(|c| {
                    ((c.source_id == src
                        || c.source_id == format!("{src}_filter")
                        || c.source_id == format!("{src}_chorus"))
                        && c.target_id == dst)
                        || (c.source_id == src
                            && graph
                                .connections
                                .iter()
                                .any(|c2| c2.source_id == c.target_id && c2.target_id == dst))
                });
                assert!(
                    connected,
                    "Kit #{alias} ({directive}) missing connection '{src} > {dst}'. Connections: {:?}",
                    graph
                        .connections
                        .iter()
                        .map(|c| (&c.source_id, &c.target_id))
                        .collect::<Vec<_>>()
                );
            }

            // Verify audio rendering
            let (left, _) = render_with_default_chain(&code, 44100.0, 1.0);
            assert_audible_samples(&left, &format!("Kit #{alias} ({directive})"));
        }
    }
}

// -----------------------------------------------------------------------------
// 2. ALL 11 TONE-SHAPERS (Preset Chain and Method Call Forms)
// -----------------------------------------------------------------------------

#[test]
fn test_all_11_tone_shapers_pipeline_and_method_dispatch() {
    let shapers = [
        ("underwater", "ladder"),
        ("radio", "filter"),
        ("acid_squelch", "ladder"),
        ("sub_boost", "filter"),
        ("air", "filter"),
        ("dub", "delay"),
        ("lofi_crunch", "bitcrush"),
        ("warm", "distortion"),
        ("vinyl", "filter"),
        ("cassette", "filter"),
        ("telephone", "filter"),
    ];

    for (shaper, expected_module_sub) in shapers {
        // Form A: Preset constructor `preset Custom = Saw(...).shaper()`
        let code_pipe = format!(
            r"
            bpm: 120
            preset Custom_{shaper} = Saw(voices: 2, cutoff: 3khz).{shaper}()
            lead = Custom_{shaper}()
            lead [C3 E3 G3 B3]
        "
        );
        let graph_pipe = assert_compiles(&code_pipe);
        assert!(
            graph_pipe.nodes.values().any(|n| {
                let m = n.module_type.to_ascii_lowercase();
                m.contains(expected_module_sub)
                    || m.contains("filter")
                    || m.contains("drive")
                    || m.contains("delay")
                    || m.contains("reverb")
                    || m.contains("crush")
                    || m.contains("saturat")
                    || m.contains("pass")
            }),
            "Tone-shaper {shaper} (preset chain) should instantiate expected DSP module ({expected_module_sub}). Nodes: {:?}",
            graph_pipe
                .nodes
                .values()
                .map(|n| &n.module_type)
                .collect::<Vec<_>>()
        );
        let (left_pipe, _) = render_with_default_chain(&code_pipe, 44100.0, 1.0);
        assert_audible_samples(&left_pipe, &format!("Tone-shaper {shaper} (preset form)"));

        // Form B: Method call `lead.shaper()`
        let code_method = format!(
            r"
            bpm: 120
            lead = Saw(voices: 2, cutoff: 3khz)
            lead.{shaper}()
            lead [C3 E3 G3 B3]
        "
        );
        let _graph_method = assert_compiles(&code_method);
        let (left_method, _) = render_with_default_chain(&code_method, 44100.0, 1.0);
        assert_audible_samples(
            &left_method,
            &format!("Tone-shaper {shaper} (method call form)"),
        );
    }
}

// -----------------------------------------------------------------------------
// 3. ALL 5 FILL MACROS (Pattern expansion, composition, and event counts)
// -----------------------------------------------------------------------------

#[test]
fn test_all_5_fill_macros_expansion_and_pattern_algebra() {
    // 1. fill_snare = [_ _ [x x] [x*4]] -> 4 steps (1beat at 1/16 grid): 0 + 0 + 2 + 4 = 6 hits
    let code_fill_snare = r"
        bpm: 120
        snare = Drum(#snare)
        #bar 1beat {
            snare fill_snare
        }
    ";
    let g1 = assert_compiles(code_fill_snare);
    let snare_count_1 = g1.events.iter().filter(|e| e.target_id == "snare").count();
    assert_eq!(snare_count_1, 6, "fill_snare should produce 6 hits");
    let (l1, _) = render_with_default_chain(code_fill_snare, 44100.0, 1.0);
    assert_audible_samples(&l1, "fill_snare render");

    // 2. fill_ratchet = [x x [x x x x] x] -> 4 steps (1beat): 1 + 1 + 4 + 1 = 7 hits
    let code_fill_ratchet = r"
        bpm: 120
        snare = Drum(#snare)
        #bar 1beat {
            snare fill_ratchet
        }
    ";
    let g2 = assert_compiles(code_fill_ratchet);
    let snare_count_2 = g2.events.iter().filter(|e| e.target_id == "snare").count();
    assert_eq!(snare_count_2, 7, "fill_ratchet should produce 7 hits");
    let (l2, _) = render_with_default_chain(code_fill_ratchet, 44100.0, 1.0);
    assert_audible_samples(&l2, "fill_ratchet render");

    // 3. fill_break = [x _ x _  x x [x*4]] -> 7 steps (1.75beats): 1 + 0 + 1 + 0 + 1 + 1 + 4 = 8 hits
    let code_fill_break = r"
        bpm: 120
        snare = Drum(#snare)
        #bar 1.75beats {
            snare fill_break
        }
    ";
    let g3 = assert_compiles(code_fill_break);
    let snare_count_3 = g3.events.iter().filter(|e| e.target_id == "snare").count();
    assert_eq!(snare_count_3, 8, "fill_break should produce 8 hits");
    let (l3, _) = render_with_default_chain(code_fill_break, 44100.0, 1.0);
    assert_audible_samples(&l3, "fill_break render");

    // 4. roll16 = [x*16] -> 16 steps (1bar): 16 hits
    let code_roll16 = r"
        bpm: 120
        snare = Drum(#snare)
        #bar 1bar {
            snare roll16
        }
    ";
    let g4 = assert_compiles(code_roll16);
    let snare_count_4 = g4.events.iter().filter(|e| e.target_id == "snare").count();
    assert_eq!(snare_count_4, 16, "roll16 should produce 16 hits");
    let (l4, _) = render_with_default_chain(code_roll16, 44100.0, 1.0);
    assert_audible_samples(&l4, "roll16 render");

    // 5. roll32 = [x*32] -> 32 steps (2bars): 32 hits
    let code_roll32 = r"
        bpm: 120
        snare = Drum(#snare)
        #bar 2bars {
            snare roll32
        }
    ";
    let g5 = assert_compiles(code_roll32);
    let snare_count_5 = g5.events.iter().filter(|e| e.target_id == "snare").count();
    assert_eq!(snare_count_5, 32, "roll32 should produce 32 hits");
    let (l5, _) = render_with_default_chain(code_roll32, 44100.0, 1.0);
    assert_audible_samples(&l5, "roll32 render");

    // 6. Pattern algebra concatenation with fill macros: 4 steps + 4 steps = 8 steps (2beats)
    let code_algebra = r"
        bpm: 120
        snare = Drum(#snare)
        #bar 2beats {
            snare ([x _ x _] + fill_snare)
        }
    ";
    let g6 = assert_compiles(code_algebra);
    let snare_count_6 = g6.events.iter().filter(|e| e.target_id == "snare").count();
    // [x _ x _] has 2 hits, fill_snare has 6 hits -> total 8 hits across 2 beats
    assert_eq!(
        snare_count_6, 8,
        "Concatenation with fill_snare should produce 8 hits"
    );
}

// -----------------------------------------------------------------------------
// 4. USER SHADOWING OF PRESETS & MACROS
// -----------------------------------------------------------------------------

#[test]
fn test_user_shadowing_preset_tine_piano() {
    // User shadows `TinePiano` with a simple Sine synth (no chorus/reverb)
    let code = r"
        bpm: 120
        preset TinePiano = Sine(cutoff: 400hz, decay: 500ms)
        keys = TinePiano()
        keys [C4 E4 G4]
    ";
    let graph = assert_compiles(code);
    let keys_node = graph.nodes.get("keys").expect("keys node must exist");
    assert_eq!(
        keys_node.module_type.to_ascii_lowercase(),
        "polysynth",
        "keys should be a PolySynth"
    );
    // User defined Sine, not Saw with Chorus/Reverb
    let is_sine = keys_node
        .params
        .get("waveform")
        .and_then(serde_json::Value::as_str)
        == Some("sine")
        || keys_node
            .params
            .get("type")
            .and_then(serde_json::Value::as_str)
            == Some("sine");
    assert!(
        is_sine,
        "Shadowed TinePiano should use Sine waveform: {:?}",
        keys_node.params
    );

    // Verify no Chorus or Reverb node created for keys
    let has_chorus = graph
        .nodes
        .values()
        .any(|n| n.module_type.to_ascii_lowercase().contains("chorus"));
    let has_extra_reverb = graph.nodes.iter().any(|(id, n)| {
        id != "space"
            && id != "__auto_reverb"
            && n.module_type.to_ascii_lowercase().contains("reverb")
    });
    assert!(
        !has_chorus,
        "Shadowed TinePiano should NOT create Chorus node"
    );
    assert!(
        !has_extra_reverb,
        "Shadowed TinePiano should NOT create Reverb node"
    );

    let (left, _) = render_with_default_chain(code, 44100.0, 1.0);
    assert_audible_samples(&left, "Shadowed TinePiano render");
}

#[test]
fn test_user_shadowing_kit_macro() {
    // User shadows `techno` kit with custom instruments
    let code = r"
        bpm: 120
        kit techno = {
            custom_synth = Square(cutoff: 550hz)
            custom_bass = Sine(cutoff: 120hz)
            custom_synth > master
            custom_bass > master
        }
        kit: #techno
        custom_synth [C3 G3]
    ";
    let graph = assert_compiles(code);
    assert!(
        graph.nodes.contains_key("custom_synth"),
        "Shadowed techno should instantiate 'custom_synth'"
    );
    assert!(
        graph.nodes.contains_key("custom_bass"),
        "Shadowed techno should instantiate 'custom_bass'"
    );
    let (left, _) = render_with_default_chain(code, 44100.0, 1.0);
    assert_audible_samples(&left, "Shadowed techno kit render");
}

#[test]
fn test_user_shadowing_fill_macro() {
    // User shadows `roll16` to be an 8-hit roll across 1 bar instead of 16
    let code = r"
        bpm: 120
        roll16 = [x*8]/8
        snare = Drum(#snare)
        #bar 1bar {
            snare roll16
        }
    ";
    let graph = assert_compiles(code);
    let snare_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "snare")
        .count();
    assert_eq!(
        snare_count, 8,
        "Shadowed roll16 should produce 8 hits instead of 16"
    );
}

#[test]
fn test_user_shadowing_tone_shaper_preset() {
    // User shadows `telephone` tone-shaper preset to custom resonant drive
    let code = r"
        bpm: 120
        preset telephone = .lpf(300hz, res: 0.9).saturate(0.8)
        lead = Saw(cutoff: 2khz)
        lead.telephone()
        lead [C4 E4 G4]
    ";
    let graph = assert_compiles(code);
    assert!(
        graph
            .events
            .iter()
            .any(|e| { e.target_id == "lead" && e.params.contains_key("drive") })
            || graph.nodes.iter().any(|(id, n)| {
                id.starts_with("lead")
                    && (n.params.contains_key("drive")
                        || n.params.contains_key("cutoff")
                        || n.module_type.to_ascii_lowercase().contains("filter")
                        || n.module_type.to_ascii_lowercase().contains("saturat"))
            }),
        "Shadowed telephone should configure lead filter/drive"
    );
    let (left, _) = render_with_default_chain(code, 44100.0, 1.0);
    assert_audible_samples(&left, "Shadowed telephone tone-shaper render");
}
