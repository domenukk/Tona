//! Comprehensive integration test suite for Track Group 1 (`VS.1.1` through `VS.1.4`):
//! Direct-AST Surgical Span Lens & Bi-Directional Code Mutator (`crates/tonalang/src/lens/`).

use tonalang::{
    compile,
    lens::{
        DrumStepState, InCodeTokenKind, append_piano_roll_step, apply_tag_selection,
        apply_value_scrub, bake_punch_in_fx, duplicate_section, extract_document_lens,
        get_module_library_catalog, get_touch_completions, insert_effect_into_chain,
        remove_effect_from_chain, reorder_sections, resize_section_beats, set_drum_euclidean,
        set_drum_step_cell, spawn_instrument_in_script, transpose_melodic_sequence,
        update_piano_roll_step,
    },
};

#[test]
fn test_lens_extracts_in_code_numeric_and_tag_spans_with_module_metadata() {
    let source = r"// Studio live track with comments preserved
bpm: 138
root: D3
scale: #dorian

lead = PolySynth(waveform: #saw, cutoff: 420hz, res: 0.75)
lead -> out

#main 1bar {
    lead [D3 _ F3 A3].vel(0.8)
}
";

    let lens = extract_document_lens(source);
    assert!(
        lens.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        lens.diagnostics
    );
    assert_eq!(lens.bpm, 138.0);
    assert_eq!(lens.root, "D3");
    assert_eq!(lens.scale, "dorian");

    // Verify bpm: 138
    let bpm_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "bpm")
        .expect("Expected bpm InCodeValueLens");
    assert_eq!(bpm_lens.kind, InCodeTokenKind::NumberUnit);
    assert_eq!(bpm_lens.numeric_value, Some(138.0));
    assert_eq!(bpm_lens.min_value, 60.0);
    assert_eq!(bpm_lens.max_value, 220.0);

    // Verify cutoff: 420hz
    let cutoff_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "cutoff")
        .expect("Expected cutoff InCodeValueLens");
    assert_eq!(cutoff_lens.owner_id, "lead");
    assert_eq!(cutoff_lens.raw_text, "420hz");
    assert_eq!(cutoff_lens.numeric_value, Some(420.0));
    assert_eq!(cutoff_lens.unit.as_deref(), Some("hz"));
    assert!(cutoff_lens.max_value >= 10000.0);

    // Verify waveform: #saw
    let wave_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "waveform")
        .expect("Expected waveform InCodeValueLens");
    assert_eq!(wave_lens.kind, InCodeTokenKind::SymbolTag);
    assert_eq!(wave_lens.raw_text, "#saw");
    assert!(wave_lens.allowed_tags.contains(&"#supersaw".to_string()));

    // Surgically scrub 420hz -> 840hz and verify comments and compilation
    let scrubbed = apply_value_scrub(
        source,
        cutoff_lens.span.start_byte,
        cutoff_lens.span.end_byte,
        840.0,
        cutoff_lens.unit.as_deref(),
    )
    .expect("apply_value_scrub succeeded");

    assert!(
        scrubbed
            .new_source
            .contains("// Studio live track with comments preserved"),
        "Must preserve comments"
    );
    assert!(
        scrubbed.new_source.contains("cutoff: 840hz"),
        "Must surgically update 420hz to canonical 840hz: {}",
        scrubbed.new_source
    );
    assert!(
        scrubbed.diagnostics.is_empty(),
        "Scrubbed script must compile with 0 diagnostics: {:?}",
        scrubbed.diagnostics
    );

    // Surgically change #saw -> #pulse on the updated source
    let updated_lens = extract_document_lens(&scrubbed.new_source);
    let updated_wave = updated_lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "waveform")
        .expect("Expected waveform lens");
    let tag_edited = apply_tag_selection(
        &scrubbed.new_source,
        updated_wave.span.start_byte,
        updated_wave.span.end_byte,
        "#pulse",
    )
    .expect("apply_tag_selection succeeded");
    assert!(tag_edited.new_source.contains("waveform: #pulse"));
    assert!(tag_edited.diagnostics.is_empty(), "expected empty");
}

#[test]
fn test_piano_roll_lens_extract_and_surgical_velocity_note_edit() {
    let source = r"
bpm: 132
root: D3
scale: #minor
lead = PolySynth(waveform: #saw)
lead -> out

#main 4bars {
    lead [D3 _ F3 A3]
}
";

    let lens = extract_document_lens(source);
    assert_eq!(lens.melodic_sequences.len(), 1);
    let seq = &lens.melodic_sequences[0];
    assert_eq!(seq.instrument_id, "lead");
    assert_eq!(seq.method_name, "play");
    assert_eq!(seq.section_name, "main");
    assert_eq!(seq.steps.len(), 4);
    assert_eq!(seq.steps[0].pitches[0].note_name, "D3");
    assert!(seq.steps[1].is_rest);
    assert_eq!(seq.steps[2].pitches[0].note_name, "F3");
    assert_eq!(seq.steps[3].pitches[0].note_name, "A3");

    // Surgically update step 1 (rest) to Eb3 with velocity 0.92, duration 2.0, probability 0.65
    let edit1 = update_piano_roll_step(source, 0, 1, vec!["Eb3".to_string()], 0.92, 2.0, 0.65)
        .expect("update_piano_roll_step succeeded");
    assert!(
        edit1.new_source.contains("Eb3:2@0.92?0.65"),
        "Expected Eb3:2@0.92?0.65 in: {}",
        edit1.new_source
    );
    assert!(
        edit1.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        edit1.diagnostics
    );

    // Append a step C4@0.95
    let edit2 = append_piano_roll_step(&edit1.new_source, 0, "C4", 0.95)
        .expect("append_piano_roll_step succeeded");
    assert!(edit2.new_source.contains("C4@0.95"));
    assert!(edit2.diagnostics.is_empty(), "expected empty");

    // Transpose entire sequence up +12 semitones (1 octave)
    let edit3 = transpose_melodic_sequence(&edit2.new_source, 0, 12)
        .expect("transpose_melodic_sequence succeeded");
    assert!(
        edit3.new_source.contains("D4") && edit3.new_source.contains("C5@0.95"),
        "Expected transposed notes in: {}",
        edit3.new_source
    );
    let compiled = compile(&edit3.new_source);
    assert!(compiled.diagnostics.is_empty(), "expected empty");
    let graph = compiled.graph.expect("CompiledGraph");
    assert!(
        graph.events.iter().any(|e| {
            e.params
                .get("velocity")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|v| (v - 0.95).abs() < 0.05)
        }),
        "Expected scheduled event with edited velocity 0.95"
    );
}

#[test]
fn test_drum_pattern_lens_step_toggle_velocity_and_euclidean_rewrite() {
    let source = r"
bpm: 130
kick = Drum(#kick)
hat = Drum(#hat_closed)
kick -> out
hat -> out

#groove 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    hat [x(3, 8)]
}
";

    let lens = extract_document_lens(source);
    assert_eq!(lens.drum_patterns.len(), 2);
    assert_eq!(lens.drum_patterns[0].instrument_id, "kick");
    assert_eq!(lens.drum_patterns[0].cells.len(), 16);
    assert_eq!(lens.drum_patterns[0].cells[0].state, DrumStepState::Hit);
    assert_eq!(lens.drum_patterns[0].cells[2].state, DrumStepState::Off);
    assert_eq!(lens.drum_patterns[1].instrument_id, "hat");
    assert_eq!(lens.drum_patterns[1].euclidean_hits, Some(3));
    assert_eq!(lens.drum_patterns[1].euclidean_steps, Some(8));

    // Toggle step 2 on kick to Accent with velocity 0.96
    let edit1 = set_drum_step_cell(source, 0, 2, DrumStepState::Accent, 0.96)
        .expect("set_drum_step_cell succeeded");
    assert!(
        edit1.new_source.contains("X@0.96"),
        "Expected accented step X@0.96 in: {}",
        edit1.new_source
    );
    assert!(edit1.diagnostics.is_empty(), "expected empty");

    // Update hat Euclidean rhythm to (5, 8)
    let edit2 =
        set_drum_euclidean(&edit1.new_source, 1, 5, 8).expect("set_drum_euclidean succeeded");
    // SPEC §5.2 / Appendix B: the canonical Euclidean step is `[x(k, n)]` (`.euclid` is removed).
    assert!(
        edit2.new_source.contains("hat [x(5, 8)]"),
        "{}",
        edit2.new_source
    );
    assert!(edit2.diagnostics.is_empty(), "expected empty");
}

#[test]
fn test_arrangement_reorder_resize_duplicate_and_live_fx_chain_insertion() {
    let source = r"
bpm: 128
lead = PolySynth(waveform: #saw)
lead -> out

#intro 8bars {
    lead [C3 _ Eb3 _]
}

#drop 16bars {
    lead [C4 G3 Eb4 C4]
}
";

    let lens = extract_document_lens(source);
    assert_eq!(lens.sections.len(), 2);
    assert_eq!(lens.sections[0].name, "intro");
    assert_eq!(lens.sections[0].duration_beats, 32.0);
    assert_eq!(lens.sections[1].name, "drop");
    assert_eq!(lens.sections[1].duration_beats, 64.0);

    // 1. Reorder sections (swap intro and drop)
    let reordered = reorder_sections(source, 0, 1).expect("reorder_sections succeeded");
    assert!(reordered.diagnostics.is_empty(), "expected empty");
    let lens_reordered = extract_document_lens(&reordered.new_source);
    assert_eq!(lens_reordered.sections[0].name, "drop");
    assert_eq!(lens_reordered.sections[1].name, "intro");

    // 2. Resize section 1 ("intro") to 16 beats (4bars)
    let resized = resize_section_beats(&reordered.new_source, 1, 16.0)
        .expect("resize_section_beats succeeded");
    assert!(
        resized.new_source.contains("#intro 4bars"),
        "{}",
        resized.new_source
    );
    assert!(resized.diagnostics.is_empty(), "expected empty");

    // 3. Duplicate section 0 ("drop") as "Drop_VIP"
    let duplicated =
        duplicate_section(&resized.new_source, 0, "Drop_VIP").expect("duplicate_section succeeded");
    assert!(duplicated.diagnostics.is_empty(), "expected empty");
    let lens_dup = extract_document_lens(&duplicated.new_source);
    assert_eq!(lens_dup.sections.len(), 3);
    // Section tags are `lower_snake_case` (SPEC §3 / §12 `#drop_b`), so "Drop_VIP" becomes `drop_vip`.
    assert_eq!(lens_dup.sections[1].name, "drop_vip");

    // 4. Insert Chorus effect into lead's routing chain
    let fx_added = insert_effect_into_chain(&duplicated.new_source, "lead", "Chorus")
        .expect("insert_effect_into_chain succeeded");
    assert!(
        fx_added.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        fx_added.diagnostics
    );
    let lens_fx = extract_document_lens(&fx_added.new_source);
    let lead_routing = lens_fx
        .instruments
        .iter()
        .find(|i| i.instrument_id == "lead")
        .expect("lead routing lens");
    assert_eq!(lead_routing.effects.len(), 1);
    let inserted_fx_id = lead_routing.effects[0].effect_id.clone();

    // 5. Remove the effect from lead's routing chain
    let fx_removed = remove_effect_from_chain(&fx_added.new_source, "lead", &inserted_fx_id)
        .expect("remove_effect_from_chain succeeded");
    assert!(fx_removed.diagnostics.is_empty(), "expected empty");
    let lens_after_rm = extract_document_lens(&fx_removed.new_source);
    let lead_after_rm = lens_after_rm
        .instruments
        .iter()
        .find(|i| i.instrument_id == "lead")
        .expect("lead routing lens");
    assert!(lead_after_rm.effects.is_empty(), "expected empty");

    // 6. Spawn a new instrument and bake a punch-in FX
    let spawned = spawn_instrument_in_script(&fx_removed.new_source, "acid", "PolySynth")
        .expect("spawn_instrument_in_script succeeded");
    assert!(spawned.diagnostics.is_empty(), "expected empty");
    let baked = bake_punch_in_fx(
        &spawned.new_source,
        "master",
        "stutter",
        "1/16, dur: 1bar",
        Some(0),
    )
    .expect("bake_punch_in_fx succeeded");
    assert!(baked.diagnostics.is_empty(), "expected empty");

    // 7. Verify full audio_engine module catalog and touch completions
    let catalog = get_module_library_catalog();
    assert!(
        catalog.len() >= 120,
        "Expected full audio_engine module catalog, got {}",
        catalog.len()
    );
    assert!(catalog.iter().any(|m| m.canonical_name == "PolySynth"));
    assert!(catalog.iter().any(|m| m.canonical_name == "Chorus"));
    let poly_entry = catalog
        .iter()
        .find(|m| m.canonical_name == "PolySynth")
        .expect("PolySynth in catalog");
    assert!(
        poly_entry
            .parameters
            .iter()
            .any(|p| p.name == "timbre" && p.aliases.iter().any(|a| a == "drive")),
        "PolySynth timbre parameter must expose musical alias 'drive'"
    );
    let reverb_entry = catalog
        .iter()
        .find(|m| m.canonical_name == "Reverb")
        .expect("Reverb in catalog");
    assert!(
        reverb_entry
            .parameters
            .iter()
            .any(|p| p.name == "decay" && p.aliases.iter().any(|a| a == "room")),
        "Reverb decay parameter must expose musical alias 'room'"
    );
    let completions = get_touch_completions(&baked.new_source, 10);
    assert!(!completions.is_empty(), "expected non-empty");
}

#[test]
fn test_canonical_spec_bus_layer_lens_and_context_completions() {
    use tonalang::completion::get_completions_at;

    let source = r"bpm: 126
root: F#1
scale: #minor

kick = Drum(#kick, punch: 0.9).tape(0.28)
snare = Drum(#snare, snap: 0.7).reverb(0.18)
drums = Bus(kick, snare).compress(-16db, ratio: 4.0).tape(0.22)
reese = Layer(Saw(detune: 14cents), Sine(octave: -1)).lpf(820hz, res: 0.35, type: #ladder)

#drop 16bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    reese [F#1:2 ~ A1:1 C#2:1]
}
";

    let lens = extract_document_lens(source);
    assert!(
        lens.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        lens.diagnostics
    );

    // 1. Verify 14cents detune lens
    let detune_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.unit.as_deref() == Some("cents"))
        .expect("Expected 14cents InCodeValueLens");
    assert_eq!(detune_lens.owner_id, "reese");
    assert_eq!(detune_lens.param_name, "detune");
    assert_eq!(detune_lens.numeric_value, Some(14.0));

    // 2. Verify chained .lpf(820hz) resolves owner_id to "reese" (not ")") and param_name to "cutoff"
    let cutoff_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.raw_text == "820hz")
        .expect("Expected 820hz InCodeValueLens");
    assert_eq!(cutoff_lens.owner_id, "reese");
    assert_eq!(cutoff_lens.param_name, "cutoff");

    // 3. Verify chained .compress(-16db) resolves owner_id to "drums" and param_name to Compressor's first parameter ("thresh")
    let thresh_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.raw_text == "-16db")
        .expect("Expected -16db InCodeValueLens");
    assert_eq!(thresh_lens.owner_id, "drums");
    assert_eq!(thresh_lens.param_name, "thresh");

    // 4. Verify Bus and Layer appear in lens.instruments with chained FX
    assert!(
        lens.instruments
            .iter()
            .any(|i| i.instrument_id == "drums" && !i.effects.is_empty())
    );
    assert!(
        lens.instruments
            .iter()
            .any(|i| i.instrument_id == "reese" && !i.effects.is_empty())
    );

    // 5. Verify drum bracket completions prioritize step glyphs (`x`, `X`, `o`, `_`, `x(3, 8)`)
    let drum_bracket = get_completions_at(
        r#"kick = Drum(#kick)
kick ["#,
        2,
        6,
    );
    assert_eq!(drum_bracket[0].label, "x");
    assert!(drum_bracket.iter().any(|c| c.label == "x(3, 8)"));

    // 6. Verify Bus(...) completion suggests in-scope tracks (`kick`, `snare`)
    let bus_args = get_completions_at(
        r#"kick = Drum(#kick)
snare = Drum(#snare)
drums = Bus("#,
        3,
        12,
    );
    assert!(bus_args.iter().any(|c| c.label == "kick"));
    assert!(bus_args.iter().any(|c| c.label == "snare"));

    // 7. Verify Layer(...) completion prioritizes synth constructors (`Saw`, `Sine`)
    let layer_args = get_completions_at("reese = Layer(", 1, 14);
    assert_eq!(layer_args[0].label, "Saw");
    assert_eq!(layer_args[1].label, "Sine");

    // 8. Verify numeric dot (`820.`) suggests physical units (`hz`, `khz`, `cents`, `db`, `bars`)
    let unit_items = get_completions_at("reese.lpf(820.", 1, 14);
    assert!(
        unit_items
            .iter()
            .any(|c| c.label == "hz" && c.kind == "unit")
    );
    assert!(
        unit_items
            .iter()
            .any(|c| c.label == "cents" && c.kind == "unit")
    );
}

#[test]
fn test_browser_display_labels_and_leading_digit_spawn_compile_cleanly() {
    let base = r#"bpm: 128
lead = PolySynth(waveform: #saw)
lead -> out
lead [C3]
"#;
    let with_fx = insert_effect_into_chain(base, "lead", "Space Reverb")
        .expect("Space Reverb display label should resolve cleanly");
    assert!(
        with_fx.diagnostics.is_empty(),
        "Expected 0 diagnostics after inserting 'Space Reverb', got {:?}",
        with_fx.diagnostics
    );
    assert!(
        // SPEC §9 / §19: the display label resolves to `Reverb`, inserted as `.reverb()` in the chain.
        with_fx
            .new_source
            .contains("lead = PolySynth(waveform: #saw).reverb()"),
        "{}",
        with_fx.new_source
    );

    let with_sub_drum =
        spawn_instrument_in_script(&with_fx.new_source, "4x4 Sub Drum", "Sub Drum Core")
            .expect("Sub Drum Core should sanitize leading digit and resolve to DrumMachine");
    assert!(
        with_sub_drum.diagnostics.is_empty(),
        "Expected 0 diagnostics after spawning 'Sub Drum Core', got {:?}",
        with_sub_drum.diagnostics
    );
    assert!(
        with_sub_drum
            .new_source
            // SPEC §8.1 / Appendix B: `Drum(#kick, ...)` (brace constructors are removed spellings).
            .contains("inst_4x4_sub_drum = Drum(#kick"),
        "{}",
        with_sub_drum.new_source
    );
    assert!(
        !with_sub_drum.new_source.contains("inst_4x4_sub_drum ["),
        "spawned track should start with a clean empty lane:\n{}",
        with_sub_drum.new_source
    );
}

#[test]
fn test_stdlib_instrument_presets_extracted_into_lens_instruments() {
    let source = r#"
use "stdlib/instruments/pads.tona"
use "stdlib/instruments/strings.tona"
choir_vox = AngelicChoir(vibrato: 0.16, gain: 0.2).eq(high: 2.0db)
strings_bed = Strings(attack: 250ms)
pizz = Pizzicato(gain: 0.8)
phaser_str = PhaserStringEnsemble(gain: 0.5)
"#;
    let lens = extract_document_lens(source);
    let ids: Vec<&str> = lens
        .instruments
        .iter()
        .map(|i| i.instrument_id.as_str())
        .collect();
    for expected in ["choir_vox", "strings_bed", "pizz", "phaser_str"] {
        assert!(
            ids.contains(&expected),
            "expected stdlib preset instrument `{expected}` in lens.instruments, got {ids:?}"
        );
    }
    let choir = lens
        .instruments
        .iter()
        .find(|i| i.instrument_id == "choir_vox")
        .expect("choir_vox lens entry");
    assert_eq!(choir.effects.len(), 1);
}

#[test]
fn test_user_preset_definitions_excluded_and_instances_extracted() {
    let source = r#"
preset HardBass = PolySynth(voices: 1, waveform: #saw, cutoff: 1.2khz)
    .lpf(5khz)
preset WarmStrip(cut = 4khz) = .lpf(cut)

kick_tail = HardBass(pitch_env_amount: 24).mono_maker(120hz)
bass = HardBass().mono_maker(120hz)
"#;
    let lens = extract_document_lens(source);
    let ids: Vec<&str> = lens
        .instruments
        .iter()
        .map(|i| i.instrument_id.as_str())
        .collect();
    assert!(
        !ids.contains(&"HardBass"),
        "preset template `HardBass` must not appear as a live instrument track, got {ids:?}"
    );
    assert!(
        !ids.contains(&"WarmStrip"),
        "FX preset template `WarmStrip` must not appear as a live instrument track, got {ids:?}"
    );
    for expected in ["kick_tail", "bass"] {
        let entry = lens
            .instruments
            .iter()
            .find(|i| i.instrument_id == expected)
            .unwrap_or_else(|| {
                panic!(
                    "expected user preset instance `{expected}` in lens.instruments, got {ids:?}"
                )
            });
        assert_eq!(entry.module_type, "PolySynth");
        assert_eq!(entry.effects.len(), 1);
    }
}
