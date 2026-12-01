//! M41.9 Integration Gate — `DrumRackPadLens` Mute/Solo, `SamplerChop` Custom-Slice & Fade
//! Preservation, Multi-Bar `4`/`32`-Slice Patterns, `Slice to DrumRack`, `DrumPatternLens`
//! `euclidean_rotation`, and Multi-Line / Comment-Safe Surgical AST Rewrites.

use tonalang::{
    compile,
    formatter::tona_fmt,
    lens::{
        extract_document_lens, set_drum_rack_pad_mute_solo, set_drum_rack_pad_param,
        set_sample_slice_markers_in_source, set_sample_warp_mode_in_source,
        slice_sample_to_drum_rack_in_source, swap_track_generator_in_source,
        track_stems::params_sample::slice_sample_to_drum_pattern_in_source,
    },
    runtime::AudioRuntime,
};

#[test]
fn drum_rack_pad_mute_and_solo_persist_roundtrip_and_preserve_user_gain() {
    let base = "\
bpm: 128

rack = DrumRack(sample: \"analog_kick_909\", snare.gain: 0.88, hat_o.choke: 2)

#main 4bars {
    rack [x _ x _  x _ x _  x _ x _  x _ x _]
}
";
    let compiled_base = compile(base);
    assert!(
        compiled_base.diagnostics.is_empty(),
        "Expected 0 diagnostics on base DrumRack, got: {:?}",
        compiled_base.diagnostics
    );

    // 1. Mute Pad 2 (snare) -> muted=true, user gain 0.88 preserved in lens, DSP snare.gain=0
    let muted_res = set_drum_rack_pad_mute_solo(base, "rack", 2, Some(true), None)
        .expect("set_drum_rack_pad_mute_solo mute pad 2");
    assert!(
        muted_res.diagnostics.is_empty(),
        "Expected 0 diagnostics after pad mute, got: {:?}\nSource:\n{}",
        muted_res.diagnostics,
        muted_res.new_source
    );
    assert!(muted_res.new_source.contains("snare.gain: 0"));
    let lens_muted = extract_document_lens(&muted_res.new_source);
    assert_eq!(lens_muted.drum_racks.len(), 1);
    let pads_muted = &lens_muted.drum_racks[0].pads;
    assert!(pads_muted[2].muted);
    assert!(!pads_muted[2].soloed);
    assert!(
        (pads_muted[2].gain - 0.88).abs() < 0.01,
        "Pad 2 user gain must remain 0.88 while muted, got {}",
        pads_muted[2].gain
    );

    // 2. Solo Pad 1 (rim) -> non-soloed pads silenced in DSP while keeping pad 1 audible
    let solo_res = set_drum_rack_pad_mute_solo(&muted_res.new_source, "rack", 1, None, Some(true))
        .expect("set_drum_rack_pad_mute_solo solo pad 1");
    assert!(
        solo_res.diagnostics.is_empty(),
        "Expected 0 diagnostics after pad solo, got: {:?}",
        solo_res.diagnostics
    );
    assert!(solo_res.new_source.contains("kick.gain: 0"));
    assert!(!solo_res.new_source.contains("rim.gain: 0"));
    let lens_solo = extract_document_lens(&solo_res.new_source);
    assert!(lens_solo.drum_racks[0].pads[1].soloed);
    assert!(lens_solo.drum_racks[0].pads[2].muted);
    assert!((lens_solo.drum_racks[0].pads[2].gain - 0.88).abs() < 0.01);

    // 3. Clear solo on Pad 1 and unmute Pad 2 -> snare.gain: 0.88 restored, comment cleaned up
    let unsolo = set_drum_rack_pad_mute_solo(&solo_res.new_source, "rack", 1, None, Some(false))
        .expect("clear solo pad 1");
    let restored = set_drum_rack_pad_mute_solo(&unsolo.new_source, "rack", 2, Some(false), None)
        .expect("unmute pad 2");
    assert_eq!(restored.diagnostics, Vec::new());
    assert!(
        restored.new_source.contains("snare.gain: 0.88"),
        "Restored source must bring back snare.gain: 0.88:\n{}",
        restored.new_source
    );
    assert!(!restored.new_source.contains("// drum_rack_pads:"));

    // Verify tuning / pan still apply cleanly after restore
    let tuned = set_drum_rack_pad_param(
        &restored.new_source,
        "rack",
        13,
        None,
        Some(0.35),
        Some(0.75),
        None,
    )
    .expect("tune crash pad 13");
    assert_eq!(tuned.diagnostics, Vec::new());
    assert!(tuned.new_source.contains("crash.pan: 0.35"));
    assert!(tuned.new_source.contains("crash.pitch: 0.75"));
}

#[test]
fn slice_sample_to_drum_pattern_preserves_custom_markers_fades_and_exact_4_or_32_steps() {
    let custom_4_src = "\
bpm: 128

// sampler_bounds: brk loop=0.08..0.94 fade=0.04..0.09
brk = Sample(\"amen_break_168bpm.wav\")
    .slice([0, 0.21, 0.53, 0.79], start: 0.08, end: 0.94)
    .lpf(4.8khz, res: 0.4)

#main 2bars {
    brk [0 _ 1 _]
}
";
    let sliced_4 = slice_sample_to_drum_pattern_in_source(custom_4_src, "brk", 4);
    assert!(
        sliced_4.contains("[0, 0.21, 0.53, 0.79]"),
        "Custom .slice([...]) markers must NEVER be overwritten with uniform .slice(4):\n{sliced_4}"
    );
    assert!(
        sliced_4.contains("// sampler_bounds: brk loop=0.08..0.94 fade=0.04..0.09"),
        "Fade bounds must NEVER be reset to 0.0:\n{sliced_4}"
    );
    assert!(
        sliced_4.contains("brk [0 1 2 3]"),
        "4 slices must emit 4 steps [0 1 2 3], NOT clamped to 8 steps:\n{sliced_4}"
    );
    assert!(
        !sliced_4.contains("0 1 2 3  0 1 2 3"),
        "4 slices must not duplicate into 8 steps:\n{sliced_4}"
    );
    let c4 = compile(&sliced_4);
    assert!(
        c4.diagnostics.is_empty(),
        "Expected 0 diagnostics on 4-slice pattern, got: {:?}\n{sliced_4}",
        c4.diagnostics
    );
    assert_eq!(tona_fmt(&sliced_4), sliced_4);

    // 32-slice chop across 2 bars (`(32 + 15) / 16 == 2`) without truncating slices 16..31!
    let chop_32_src = "\
bpm: 140
amen32 = Sample(\"amen_break_168bpm.wav\").slice(32)

#drop 1bar {
    amen32 [0 1 2 3]
}
";
    let sliced_32 = slice_sample_to_drum_pattern_in_source(chop_32_src, "amen32", 32);
    assert!(
        sliced_32.contains("16") && sliced_32.contains("31"),
        "32-slice pattern must include slices 16..31 without truncating at 16:\n{sliced_32}"
    );
    assert!(
        sliced_32.contains('|'),
        "32-slice pattern must span 2 bars separated by '|':\n{sliced_32}"
    );
    assert!(
        sliced_32.contains("#drop 2bars"),
        "1-bar section should expand to 2bars so all 32 16th-note slices play:\n{sliced_32}"
    );
    let c32 = compile(&sliced_32);
    assert!(
        c32.diagnostics.is_empty(),
        "Expected 0 diagnostics on 32-slice multi-bar pattern, got: {:?}\n{sliced_32}",
        c32.diagnostics
    );

    // 1-slice chop (`1..32` spec) emits `.slice(1)` and `[0]` without clamping up to 2!
    let chop_1_src = "bpm: 128\none = Sample(\"amen_break_168bpm.wav\").slice(4)\n#main 1bar {\n    one [0 1 2 3]\n}\n";
    let sliced_1 = slice_sample_to_drum_pattern_in_source(chop_1_src, "one", 1);
    assert!(
        sliced_1.contains(".slice(1)"),
        "1-slice chop must emit .slice(1):\n{sliced_1}"
    );
    assert!(
        sliced_1.contains("one [0]"),
        "1-slice chop must emit one [0]:\n{sliced_1}"
    );
    let c1 = compile(&sliced_1);
    assert_eq!(c1.diagnostics, Vec::new());
}

#[test]
fn slice_sample_to_drum_rack_emits_drum_rack_and_chromatic_midi_sequence() {
    let src = "\
bpm: 126
vox_chop = Sample(\"vocal_chop_1.wav\").slice([0, 0.14, 0.31, 0.48, 0.63, 0.75, 0.86, 0.93])

#hook 2bars {
    vox_chop [0 1 2 3 4 5 6 7]
}
";
    let res = slice_sample_to_drum_rack_in_source(src, "vox_chop", 8)
        .expect("slice_sample_to_drum_rack_in_source");
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics on Slice to DrumRack, got: {:?}\n{}",
        res.diagnostics,
        res.new_source
    );
    assert!(
        res.new_source
            .contains("[0, 0.14, 0.31, 0.48, 0.63, 0.75, 0.86, 0.93]"),
        "Original vox_chop custom slice markers must remain intact:\n{}",
        res.new_source
    );
    assert!(
        res.new_source.contains(
            "vox_chop_rack = Sample(\"vocal_chop_1.wav\").slice_to_drum_rack(8, choke_group: 1)"
        ),
        "Expected vox_chop_rack DrumRack declaration:\n{}",
        res.new_source
    );
    let lens = extract_document_lens(&res.new_source);
    assert!(
        lens.drum_racks
            .iter()
            .any(|r| r.instrument_id == "vox_chop_rack"),
        "extract_drum_racks must project vox_chop_rack"
    );
    let midi_seq = lens
        .melodic_sequences
        .iter()
        .find(|m| m.instrument_id == "vox_chop_rack")
        .expect("vox_chop_rack chromatic MIDI sequence must be projected");
    assert_eq!(midi_seq.steps.len(), 8);
    assert_eq!(midi_seq.steps[0].pitches[0].midi, 36); // C1
    assert_eq!(midi_seq.steps[7].pitches[0].midi, 43); // G1
}

#[test]
fn drum_pattern_lens_exposes_euclidean_rotation_across_inline_and_method_forms() {
    let lane_src = "\
bpm: 130
perc = Drum(#conga_hi)
rim  = Drum(#rim)
kick = Drum(#kick)

#groove 4bars {
    perc [x(5, 16, 3)]
    rim.euclid(7, 16, 5)
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";
    let lens = extract_document_lens(lane_src);
    assert_eq!(lens.drum_patterns.len(), 3);
    assert_eq!(lens.drum_patterns[0].instrument_id, "perc");
    assert_eq!(lens.drum_patterns[0].euclidean_hits, Some(5));
    assert_eq!(lens.drum_patterns[0].euclidean_steps, Some(16));
    assert_eq!(lens.drum_patterns[0].euclidean_rotation, Some(3));

    assert_eq!(lens.drum_patterns[1].instrument_id, "rim");
    assert_eq!(lens.drum_patterns[1].euclidean_hits, Some(7));
    assert_eq!(lens.drum_patterns[1].euclidean_steps, Some(16));
    assert_eq!(lens.drum_patterns[1].euclidean_rotation, Some(5));

    assert_eq!(lens.drum_patterns[2].instrument_id, "kick");
    assert_eq!(lens.drum_patterns[2].euclidean_rotation, None);

    let json = serde_json::to_value(&lens).expect("serialize TonaDocumentLens");
    assert_eq!(json["drum_patterns"][0]["euclidean_rotation"], 3);
    assert_eq!(json["drum_patterns"][1]["euclidean_rotation"], 5);
}

#[test]
fn surgical_ast_rewrites_handle_multiline_vibe_fmt_sampler_comments_and_video_out() {
    let multiline = "\
bpm: 124
// lead = PolySynth(waveform: #square, cutoff: 9999hz)
lead = PolySynth(
    waveform: #saw,
    cutoff: 1.8khz,
    res: 0.35
)
    .lpf(900hz, res: 0.4)
    .reverb(mix: 0.25)

chop = Sample(
    \"drum_break_120bpm.wav\",
    cutoff: 4.2khz
)
    .lpf(3.2khz, res: 0.3)

// VideoOut(scene: #minimal_scope, bloom: 0.99)
stage = VideoOut(
    scene: #synthwave_canyon,
    color_theme: #outrun,
    bloom: 0.72,
    kaleidoscope: 0.4,
    zoom: 1.5,
    strobe: 0.12
)

#main 4bars {
    lead [C4 _ Eb4 _]
    chop [0 1 2 3]
}
";
    // 1. Multi-line generator swap preserves .lpf(...) and .reverb(...) and ignores commented lead
    let swapped = swap_track_generator_in_source(multiline, "lead", "ModalSynth")
        .expect("swap multiline lead to ModalSynth");
    assert!(
        swapped.diagnostics.is_empty(),
        "Expected 0 diagnostics after ModalSynth swap: {:?}\n{}",
        swapped.diagnostics,
        swapped.new_source
    );
    assert!(
        swapped
            .new_source
            .contains("lead = ModalSynth(cutoff: 1.8khz, res: 0.35)")
    );
    assert!(swapped.new_source.contains(".lpf(900hz, res: 0.4)"));
    assert!(swapped.new_source.contains(".reverb(mix: 0.25)"));
    assert!(
        swapped
            .new_source
            .contains("// lead = PolySynth(waveform: #square, cutoff: 9999hz)")
    );

    // 2. Custom slice markers + warp mode on multi-line Sample(...) AND legacy Sampler(...)
    let legacy_sampler = "bpm: 124\nchop = Sampler(\n    \"drum_break_120bpm.wav\"\n)\n#main 1bar {\n    chop [0 1 2 3]\n}\n";
    let upgraded_legacy =
        set_sample_slice_markers_in_source(legacy_sampler, "chop", &[0.0, 0.25, 0.5, 0.75])
            .expect("set custom slice markers on legacy Sampler(...)");
    assert!(
        upgraded_legacy.diagnostics.is_empty(),
        "Upgraded legacy Sampler(...) must compile with 0 diagnostics: {:?}",
        upgraded_legacy.diagnostics
    );
    assert!(upgraded_legacy.new_source.contains("Sample("));
    assert!(
        upgraded_legacy
            .new_source
            .contains(".slice([0, 0.25, 0.5, 0.75])")
    );

    let with_markers =
        set_sample_slice_markers_in_source(&swapped.new_source, "chop", &[0.0, 0.24, 0.51, 0.78])
            .expect("set custom slice markers on Sample(...)");
    assert_eq!(with_markers.diagnostics, Vec::new());
    assert!(
        with_markers
            .new_source
            .contains(".slice([0, 0.24, 0.51, 0.78])")
    );
    assert!(with_markers.new_source.contains(".lpf(3.2khz, res: 0.3)"));

    let with_warp =
        set_sample_warp_mode_in_source(&with_markers.new_source, "chop", "#complex_pro")
            .expect("set warp mode on multiline Sampler(...)");
    assert_eq!(with_warp.diagnostics, Vec::new());
    assert!(with_warp.new_source.contains("warp: #complex_pro"));

    // 3. VideoStageLens ignores commented VideoOut and projects full macro fields
    let lens = extract_document_lens(&with_warp.new_source);
    let chops = lens.sample_chops();
    assert_eq!(chops.len(), 1);
    assert_eq!(chops[0].instrument_id, "chop");
    assert_eq!(
        chops[0].custom_slice_markers.as_deref(),
        Some(&[0.0, 0.24, 0.51, 0.78][..])
    );
    assert_eq!(chops[0].warp_mode.as_deref(), Some("complex_pro"));
    let lens_json =
        serde_json::to_value(&lens).expect("serialize TonaDocumentLens with sample_chops");
    assert_eq!(lens_json["sample_chops"][0]["instrument_id"], "chop");
    assert_eq!(lens_json["sample_chops"][0]["warp_mode"], "complex_pro");

    let vs = lens.video_stage.expect("video_stage projected");
    assert_eq!(vs.scene.as_deref(), Some("synthwave_canyon"));
    assert_eq!(vs.color_theme.as_deref(), Some("outrun"));
    assert_eq!(vs.bloom, Some(0.72));
    assert_eq!(vs.kaleidoscope, Some(0.4));
    assert_eq!(vs.zoom, Some(1.5));
    assert_eq!(vs.strobe, Some(0.12));
}

fn render_rms(source: &str) -> f32 {
    let compiled = compile(source);
    assert_eq!(compiled.diagnostics, Vec::new());
    let graph = compiled.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(48_000.0);
    rt.enable_spectrum = false;
    rt.load_graph(graph, false);
    rt.play();
    let (left, right) = rt.process_block(4096);
    let energy: f32 = left
        .iter()
        .zip(right.iter())
        .map(|(l, r)| f32::midpoint(l * l, r * r))
        .sum();
    (energy / (left.len() as f32)).sqrt()
}

#[test]
fn slice_to_drum_rack_applies_per_pad_kwargs_and_mute_solo_silences_rendered_pcm() {
    let kwarg_src = "\
bpm: 128
rack = Sample(\"amen.wav\").slice_to_drum_rack(4, choke_group: 1, kick.gain: 0.45, rim.pan: -0.6, snare.pitch: 0.8, clap.choke: 2)
rack > out
#main 1bar {
    rack [C1:1bar]
}
";
    let compiled_kw = compile(kwarg_src);
    assert_eq!(compiled_kw.diagnostics, Vec::new());
    let graph_kw = compiled_kw.graph.expect("graph_kw");
    let rack_params = &graph_kw.nodes["rack"].params;
    assert_eq!(
        rack_params.get("pad_36_gain").and_then(|v| v.as_f64()),
        Some(0.45)
    );
    assert_eq!(
        rack_params.get("pad_37_pan").and_then(|v| v.as_f64()),
        Some(-0.6)
    );
    assert_eq!(
        rack_params.get("pad_38_pitch").and_then(|v| v.as_f64()),
        Some(0.8)
    );
    assert_eq!(
        rack_params.get("pad_39_choke").and_then(|v| v.as_f64()),
        Some(2.0)
    );

    // Unmuted MIDI 36 (`C2`, sliced pad 0 = kick) produces audible sliced PCM
    let base_pad0 = "\
bpm: 128
rack = Sample(\"amen.wav\").slice_to_drum_rack(4, choke_group: 1)
rack > out
#main 1bar {
    rack [C2:1bar]
}
";
    let unmuted_rms = render_rms(base_pad0);
    assert!(
        unmuted_rms > 1e-4,
        "Unmuted sliced DrumRack pad 0 (MIDI 36 / C2) must be audible, got rms={unmuted_rms}"
    );

    // Muting pad 0 (kick) silences MIDI 36 (`C2`) rendered PCM completely
    let muted_pad0 = set_drum_rack_pad_mute_solo(base_pad0, "rack", 0, Some(true), None)
        .expect("mute pad 0 on sliced DrumRack");
    let muted_rms = render_rms(&muted_pad0.new_source);
    assert!(
        muted_rms < 1e-6,
        "Muted sliced DrumRack pad 0 (MIDI 36 / C2) must render silence, got rms={muted_rms}"
    );

    // Soloing pad 1 (MIDI 37 / C#2 / rim) silences non-soloed pad 0 (C2) while keeping pad 1 (C#2) audible
    let solo_pad1_on_c2 = set_drum_rack_pad_mute_solo(base_pad0, "rack", 1, None, Some(true))
        .expect("solo pad 1 on sliced DrumRack playing C2");
    let non_soloed_c2_rms = render_rms(&solo_pad1_on_c2.new_source);
    assert!(
        non_soloed_c2_rms < 1e-6,
        "Non-soloed pad 0 (C2) must render silence when pad 1 is soloed, got rms={non_soloed_c2_rms}"
    );

    let solo_pad1_on_cs2 = solo_pad1_on_c2.new_source.replace("C2:1bar", "C#2:1bar");
    let soloed_cs2_rms = render_rms(&solo_pad1_on_cs2);
    assert!(
        soloed_cs2_rms > 1e-4,
        "Soloed pad 1 (MIDI 37 / C#2) must remain audible, got rms={soloed_cs2_rms}"
    );
}
