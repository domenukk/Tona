//! Integration tests for `ML.58`:
//! 1. Non-hardcoded chord/note/Roman numeral step locks, role-based `eval_follow_harmony`,
//!    and source-located `HarmonyLengthMismatch` / `HarmonicRhythmMismatch` diagnostics.
//! 2. Sweep assignment (`target.param = a -> b over dur`) scheduling ramps and canonical
//!    `examples/midnight_signal_vocal_anthem.tona` compilation.
//! 3. Per-bar `LyricCountMismatch` (including balanced multi-bar +1/-1 and mismatched line counts),
//!    glide (`C4->Eb4`) and scale-degree onset counting, `Voice(vibrato:)`, and `ModelNotInstalled`.
//! 4. Parameterized FX chain fragment presets (`preset name(params) = .fx(...)`) and bare track
//!    copy-with-overrides (`kick2 = kick { decay: 80ms }`).
//! 5. `loop = Looper(bars: 2)` + `loop [0 1 2 3]` disambiguation and `dmx.channel(1)` routing.
//! 6. Canonical `stdlib/**/*.tona` migration (`preset lofi`, value-bound `patterns/fills.tona`,
//!    and zero legacy/removed spellings across all embedded stdlib units).

use tonalang::{
    compile,
    stdlib::{StdlibEntryKind, StdlibGroup, catalog, units},
    types::{DiagnosticCode, constants::SEVERITY_ERROR},
};

#[test]
fn test_ml58_1_non_hardcoded_chord_locks_follow_harmony_roles_and_diagnostic_locations() {
    let script = r#"
bpm: 124
root: C2
scale: #minor
harmony [Cm:1bar  Abmaj7:1bar  Fm7:1bar  G7:1bar]

sub_line   = Sine(cutoff: 140hz)
reese_line = Saw(cutoff: 600hz)
lead_synth = Saw(cutoff: 2.4khz)

#verse 4bars {
    sub_line.follow(harmony, [1 ~ ~ ~  1 ~ ~ ~  1 ~ ~ ~  1 ~ ~ ~])
    reese_line.follow(harmony, [1 ~ ~ ~  1 ~ ~ ~  1 ~ ~ ~  1 ~ ~ ~])
    lead_synth [Cm:1bar | Abmaj7:1bar | Fm7:1bar | G7:1bar]
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Expected 0 errors, got: {errors:?}");
    let graph = res.graph.expect("compiled graph");

    let sub_note = graph
        .events
        .iter()
        .find(|e| e.target_id == "sub_line" && e.event_type == "note_on")
        .and_then(|e| e.params.get("note")?.as_f64())
        .expect("sub_line note_on");
    let reese_note = graph
        .events
        .iter()
        .find(|e| e.target_id == "reese_line" && e.event_type == "note_on")
        .and_then(|e| e.params.get("note")?.as_f64())
        .expect("reese_line note_on");
    assert_eq!(sub_note.round() as u8, 24, "Sub role should use C1 (24)");
    assert_eq!(
        reese_note.round() as u8,
        36,
        "Reese (Bass role) should use C2 (36)"
    );

    // Verify top-level HarmonyLengthMismatch reports the actual line of `harmony [...]` (line 4), not 1:1
    let bad_harmony = "\
bpm: 120
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar]
pad = Pad()
#verse 4bars {
    pad harmony
}
";
    let bad_res = compile(bad_harmony);
    let len_diag = bad_res
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::HarmonyLengthMismatch))
        .expect("Expected HarmonyLengthMismatch");
    assert_eq!(
        len_diag.line, 4,
        "Expected HarmonyLengthMismatch at line 4, got: {len_diag:?}"
    );
}

#[test]
fn test_ml58_2_sweep_assignment_schedules_ramp_and_midnight_signal_compiles() {
    let script = r#"
bpm: 120
lead_vox = Saw(cutoff: 1.2khz, gain: 0.85)
#outro 4bars {
    lead_vox.gain = 0.85 -> 0.45 over 4bars
    lead_vox [C4:4 E4:4 G4:4 C5:4] * 4
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Expected 0 errors, got: {errors:?}");
    let graph = res.graph.expect("compiled graph");
    let has_gain_ramp = graph.events.iter().any(|e| {
        e.event_type == "automate"
            && e.target_id == "lead_vox"
            && e.params.get("parameter").and_then(|v| v.as_str()) == Some("gain")
            && e.params
                .get("from")
                .and_then(|v| v.as_f64())
                .is_some_and(|f| (f - 0.85).abs() < 1e-4)
            && e.params
                .get("to")
                .and_then(|v| v.as_f64())
                .is_some_and(|t| (t - 0.45).abs() < 1e-4)
    });
    assert!(
        has_gain_ramp,
        "Expected `lead_vox.gain = 0.85 -> 0.45 over 4bars` to schedule a 0.85 -> 0.45 ramp: {:?}",
        graph.events
    );

    let anthem_src = include_str!("../../../examples/midnight_signal_vocal_anthem.tona");
    assert!(
        !anthem_src
            .lines()
            .any(|line| line.contains(".gain =") && line.contains("->")),
        "midnight_signal_vocal_anthem.tona must use canonical `track.gain a -> b over dur` without `=`"
    );
    let anthem_res = compile(anthem_src);
    let non_flm_errors: Vec<_> = anthem_res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR && d.code != Some(DiagnosticCode::ModelNotInstalled)
        })
        .collect();
    assert!(
        non_flm_errors.is_empty(),
        "Expected 0 syntax/eval errors on midnight_signal_vocal_anthem.tona, got: {non_flm_errors:?}"
    );
}

#[test]
fn test_ml58_3_per_bar_lyric_mismatch_glide_onsets_scale_degrees_and_vibrato() {
    // 1. Glide (`C4->Eb4:4`) and scale degrees (`1`, `2`, `b3`, `5`) count as 1 note onset each
    let glide_and_deg = r#"
bpm: 120
root: C4
scale: #minor
vox = Voice(voice: #nova, model: #formant, vibrato: 0.35)
#verse 2bars {
    vox [C4->Eb4:4 G4:4 F4:4 Eb4:4 | 1:4 2:4 b3:4 5:4]
        """
        Glide through the night
        Sing in the scale
        """
}
"#;
    let res = compile(glide_and_deg);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 errors for glide + scale-degree Voice pattern, got: {errors:?}"
    );
    let graph = res.graph.expect("compiled graph");
    let vox_node = graph.nodes.get("vox").expect("vox node");
    let vib = vox_node
        .params
        .get("vibrato_depth")
        .or_else(|| vox_node.params.get("vibrato"))
        .and_then(|v| v.as_f64())
        .expect("vox node must store vibrato_depth param");
    assert!(
        (vib - 0.35).abs() < 1e-4,
        "Expected vibrato 0.35, got {vib}"
    );

    // 2. Balanced multi-bar mismatch (+1 syllable in bar 1, -1 syllable in bar 2 => total 8 == 8)
    // MUST still emit `LyricCountMismatch` on bar 1 and bar 2!
    let balanced_mismatch = r#"
bpm: 120
vox = Voice(voice: #nova, model: #formant)
#verse 2bars {
    vox [C4:4 D4:4 E4:4 G4:4 | C4:4 D4:4 E4:4 G4:4]
        """
        one two three four five
        six sev-en
        """
}
"#;
    let bad_res = compile(balanced_mismatch);
    assert!(
        bad_res.diagnostics.iter().any(|d| {
            d.code == Some(DiagnosticCode::LyricCountMismatch)
                && d.message.contains("bar 1: 5 syllables, 4 notes")
        }),
        "Expected bar 1 LyricCountMismatch on +1/-1 multi-bar lyric, got: {:?}",
        bad_res.diagnostics
    );
    assert!(
        bad_res.diagnostics.iter().any(|d| {
            d.code == Some(DiagnosticCode::LyricCountMismatch)
                && d.message.contains("bar 2: 3 syllables, 4 notes")
        }),
        "Expected bar 2 LyricCountMismatch on +1/-1 multi-bar lyric, got: {:?}",
        bad_res.diagnostics
    );

    // 3. Mismatched line count (1 lyric line for a 2-bar pattern) emits LyricCountMismatch on bar 2
    let missing_bar_line = r#"
bpm: 120
vox = Voice(voice: #nova, model: #formant)
#verse 2bars {
    vox [C4:4 D4:4 E4:4 G4:4 | C4:4 D4:4 E4:4 G4:4]
        """
        one two three four
        """
}
"#;
    let missing_res = compile(missing_bar_line);
    assert!(
        missing_res.diagnostics.iter().any(|d| {
            d.code == Some(DiagnosticCode::LyricCountMismatch)
                && d.message.contains("bar 2: 0 syllables, 4 notes")
        }),
        "Expected bar 2 LyricCountMismatch when bar 2 lyric line is missing, got: {:?}",
        missing_res.diagnostics
    );
}

#[test]
fn test_ml58_4_parameterized_fx_fragment_presets_and_bare_track_copy_with_overrides() {
    let script = r#"
bpm: 124
preset custom_phaser(rate = 0.4, depth = 0.5, mix = 0.3) = .phaser(rate, depth, 0.3, 6.0, mix).saturate(0.15)

lead = Saw(cutoff: 2.2khz).custom_phaser(rate: 0.85, depth: 0.74)
pad  = Pad(cutoff: 1.8khz).vintage_phaser(0.92, 0.66, 0.45)

kick  = Drum(#kick, punch: 0.9, decay: 220ms).lpf(5khz)
kick2 = kick { decay: 80ms }

#groove 1bar {
    lead  [C4 _ E4 G4]
    pad   [C3:1bar]
    kick  [X _ _ _  X _ _ _]
    kick2 [_ _ x _  _ _ x _]
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Expected 0 errors, got: {errors:?}");
    let graph = res.graph.expect("compiled graph");

    let has_lead_phaser = graph.nodes.values().any(|n| {
        n.module_type == "Phaser"
            && n.params
                .get("rate")
                .and_then(|v| v.as_f64())
                .is_some_and(|r| (r - 0.85).abs() < 1e-4)
            && n.params
                .get("depth")
                .and_then(|v| v.as_f64())
                .is_some_and(|d| (d - 0.74).abs() < 1e-4)
    });
    assert!(
        has_lead_phaser,
        "Expected `lead.custom_phaser(rate: 0.85, depth: 0.74)` to bind preset params onto Phaser node: {:?}",
        graph.nodes
    );

    let has_pad_phaser = graph.nodes.values().any(|n| {
        n.module_type == "Phaser"
            && n.params
                .get("rate")
                .and_then(|v| v.as_f64())
                .is_some_and(|r| (r - 0.92).abs() < 1e-4)
            && n.params
                .get("depth")
                .and_then(|v| v.as_f64())
                .is_some_and(|d| (d - 0.66).abs() < 1e-4)
            && n.params
                .get("mix")
                .and_then(|v| v.as_f64())
                .is_some_and(|m| (m - 0.45).abs() < 1e-4)
    });
    assert!(
        has_pad_phaser,
        "Expected `pad.vintage_phaser(0.92, 0.66, 0.45)` to bind positional args onto stdlib Phaser node: {:?}",
        graph.nodes
    );

    let kick2_node = graph.nodes.get("kick2").expect("kick2 node must exist");
    assert_eq!(kick2_node.module_type, "DrumMachine");
    assert_eq!(
        kick2_node.params.get("punch").and_then(|v| v.as_f64()),
        Some(0.9),
        "kick2 must inherit punch: 0.9 from kick"
    );
    let kick2_decay = kick2_node
        .params
        .get("decay")
        .and_then(|v| v.as_f64())
        .expect("kick2 decay");
    assert!(
        (kick2_decay - 0.08).abs() < 1e-4,
        "kick2 must override decay to 80ms (0.08s), got {kick2_decay}"
    );
    let kick_fx_conn = graph
        .connections
        .iter()
        .find(|c| c.source_id == "kick" && !c.is_modulation)
        .expect("kick must connect to its .lpf(5khz) FX node");
    let kick2_fx_conn = graph
        .connections
        .iter()
        .find(|c| {
            c.source_id == "kick2" && !c.is_modulation && c.target_id.starts_with("kick2_")
        })
        .unwrap_or_else(|| {
            panic!(
                "kick2 must clone kick's chained .lpf(5khz) FX node onto a `kick2_*` node, connections: {:?}",
                graph.connections
            )
        });
    assert_ne!(
        kick2_fx_conn.target_id, kick_fx_conn.target_id,
        "kick2's cloned filter node must be distinct from kick's filter node"
    );
    let kick2_fx_node = graph
        .nodes
        .get(&kick2_fx_conn.target_id)
        .expect("cloned kick2 FX node must exist in graph.nodes");
    assert!(
        matches!(
            kick2_fx_node.module_type.as_str(),
            "LowPass" | "LadderFilter"
        ),
        "cloned kick2 FX node must be LowPass or LadderFilter, got {kick2_fx_node:?}"
    );
    let kick2_cutoff = kick2_fx_node
        .params
        .get("cutoff")
        .and_then(|v| v.as_f64())
        .expect("cloned kick2 filter node must preserve cutoff parameter");
    assert!(
        (kick2_cutoff - 5000.0).abs() < 1e-4,
        "cloned kick2 filter node must preserve 5000.0 Hz cutoff, got {kick2_cutoff}"
    );
}

#[test]
fn test_ml58_5_looper_track_name_loop_and_dmx_channel_routing() {
    let script = r#"
bpm: 124
kick = Drum(#kick, punch: 0.9)
loop = Looper(bars: 2, overdub: 0.85)
dmx  = DmxOut("127.0.0.1:6454", universe: 0)

kick.env(release: 90ms) -> dmx.channel(1)

#jam 2bars {
    kick [X _ _ _  X _ _ _] * 2
    loop [0 1 2 3]
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Expected 0 errors, got: {errors:?}");
    let graph = res.graph.expect("compiled graph");
    assert!(
        graph.nodes.contains_key("loop"),
        "Expected `loop` Looper node in graph"
    );
    assert!(
        graph.connections.iter().any(|c| {
            c.target_id == "dmx"
                && c.is_modulation
                && c.target_param.as_deref() == Some("channel_1")
        }),
        "Expected `kick.env(release: 90ms) -> dmx.channel(1)` to route to `channel_1`: {:?}",
        graph.connections
    );
}

#[test]
fn test_ml58_6_stdlib_canonical_migration_and_catalog_entries() {
    let entries = catalog();
    assert!(
        entries.iter().any(|e| e.name == "lofi"
            && e.kind == StdlibEntryKind::FxChain
            && e.group == StdlibGroup::Fx),
        "Expected `preset lofi` in stdlib/fx/tone_shapers.tona catalog"
    );
    assert!(
        entries.iter().any(|e| e.name == "lofi"
            && e.kind == StdlibEntryKind::Kit
            && e.group == StdlibGroup::Kits),
        "Expected `kit lofi` in stdlib/kits/genres.tona catalog"
    );
    for fill_name in [
        "fill_snare",
        "fill_ratchet",
        "fill_break",
        "roll16",
        "roll32",
    ] {
        assert!(
            entries.iter().any(|e| {
                e.name == fill_name
                    && e.kind == StdlibEntryKind::Pattern
                    && e.group == StdlibGroup::Patterns
            }),
            "Expected pattern value `{fill_name}` in stdlib catalog"
        );
    }

    for unit in units() {
        for (line_idx, line) in unit.source.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for banned in [
                ".ladder(",
                ".drive(",
                ".ping_pong_delay(",
                "resonance:",
                "threshold:",
                "room_size:",
                "damping:",
                "low_gain:",
                "high_gain:",
            ] {
                assert!(
                    !code.contains(banned),
                    "stdlib/{}:{} contains non-canonical `{banned}`: {line}",
                    unit.path,
                    line_idx + 1
                );
            }
        }
    }

    let archtop_res = tonalang::compile(
        "use \"stdlib/instruments/guitars.tona\"\nbpm: 120\ngtr = ArchtopJazzGuitar()\ngtr [C3]\n",
    );
    assert!(
        archtop_res.diagnostics.is_empty(),
        "Expected zero diagnostics for ArchtopJazzGuitar Waveguide(damp: ...), got: {:?}",
        archtop_res.diagnostics
    );
    let archtop_graph = archtop_res.graph.expect("ArchtopJazzGuitar compiled graph");
    let (archtop_ser, _) = tonalang::compile_to_serialized_graph(&archtop_graph);
    let wg_node = archtop_ser
        .nodes
        .values()
        .find(|n| n.module_type == "Waveguide")
        .expect("Waveguide node from ArchtopJazzGuitar");
    let wg_damping = wg_node
        .parameters
        .get("damping")
        .copied()
        .expect("Waveguide damping parameter");
    assert!(
        (wg_damping - 0.56).abs() < 1e-5,
        "Expected Waveguide(damp: 0.56) to translate to damping=0.56, got {wg_damping}"
    );
}
