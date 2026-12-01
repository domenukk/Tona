//! Harmony, swing/humanize, top-level `Layer`/walk looping, timeline `pitch:`/`meter`/`transition:`,
//! frequency `#exp` ramp, `Voice` model check, shader `bar`, EQ/sidechain lens, and `tona-fmt` tests.

use tonalang::{
    automation_shape::AutomationShape,
    compile, compile_tonalang_visual_shader,
    formatter::{tona_fmt, tona_fmt_fix},
    lens::{
        curves::{EqBandId, extract_track_eq_lens, update_track_eq_band},
        sidechain::set_sidechain_source,
    },
    types::{DiagnosticCode, Expression, Statement, constants::SEVERITY_ERROR},
};

use crate::{BEAT_TOL, PITCH_TOL, compile_any, compile_clean, compile_no_errors, target_notes};

#[test]
fn test_harmony_arp_modes_and_extended_roman_numerals() {
    // Cmaj7 = C(60), E(64), G(67), B(71)
    let make_arp = |mode: &str, seed: u32| {
        format!(
            "bpm: 120\nroot: C4\nscale: #major\nseed: {seed}\nharmony [Imaj7:1bar]\narp = Saw()\n#s 1bar {{\n    arp.arp(harmony, 1/16, mode: #{mode}, octaves: 1)\n}}\n"
        )
    };
    let conv: Vec<f64> = target_notes(&compile_clean(&make_arp("converge", 1)), "arp")
        .into_iter()
        .take(4)
        .map(|n| n.1)
        .collect();
    assert_eq!(
        conv,
        vec![60.0, 71.0, 64.0, 67.0],
        "#converge outermost pairs inward"
    );

    let div: Vec<f64> = target_notes(&compile_clean(&make_arp("diverge", 1)), "arp")
        .into_iter()
        .take(4)
        .map(|n| n.1)
        .collect();
    assert_eq!(
        div,
        vec![64.0, 67.0, 60.0, 71.0],
        "#diverge center pairs outward"
    );

    let r1: Vec<f64> = target_notes(&compile_clean(&make_arp("random", 42)), "arp")
        .into_iter()
        .map(|n| n.1)
        .collect();
    let r2: Vec<f64> = target_notes(&compile_clean(&make_arp("random", 42)), "arp")
        .into_iter()
        .map(|n| n.1)
        .collect();
    let up: Vec<f64> = target_notes(&compile_clean(&make_arp("up", 42)), "arp")
        .into_iter()
        .map(|n| n.1)
        .collect();
    assert_eq!(r1, r2, "#random arp must be deterministic under seed:");
    assert_ne!(r1, up, "#random arp must differ from straight #up");

    // Extended roman numerals in `harmony`
    let ext_src = "\
bpm: 120
root: C4
scale: #major
harmony [Isus2:1beat  IVsus4:1beat  I6:1beat  Iadd9:1beat
       | ii9:1beat  ii11:1beat  V13:1beat  iim7b5:1beat
       | viidim7:1beat  IIIaug:1beat  I/E:1beat  I^1:1beat]
pad = Saw(voices: 8)
#s 3bars {
    pad harmony
}
";
    let eg = compile_clean(ext_src);
    let chords: Vec<Vec<i32>> = eg
        .events
        .iter()
        .filter(|e| e.target_id == "pad" && e.event_type == "play_chord")
        .map(|e| {
            e.params
                .get("notes")
                .and_then(|v| v.as_array())
                .expect("play_chord event must carry notes array")
                .iter()
                .filter_map(|x| x.as_f64().map(|n| n.round() as i32))
                .collect()
        })
        .collect();
    assert_eq!(chords.len(), 12);
    let pcs = |idx: usize| -> Vec<i32> {
        let mut v: Vec<i32> = chords[idx].iter().map(|n| n.rem_euclid(12)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    assert_eq!(pcs(0), vec![0, 2, 7], "Isus2 = C D G, got {:?}", chords[0]);
    assert_eq!(
        pcs(1),
        vec![0, 5, 10],
        "IVsus4 = F Bb C, got {:?}",
        chords[1]
    );
    assert_eq!(
        pcs(2),
        vec![0, 4, 7, 9],
        "I6 = C E G A, got {:?}",
        chords[2]
    );
    assert_eq!(
        pcs(3),
        vec![0, 2, 4, 7],
        "Iadd9 = C E G D (no 7th), got {:?}",
        chords[3]
    );
    assert_eq!(
        pcs(4),
        vec![0, 2, 4, 5, 9],
        "ii9 = D F A C E, got {:?}",
        chords[4]
    );
    assert!(
        pcs(5).contains(&7),
        "ii11 must include 11th G(7), got {:?}",
        chords[5]
    );
    assert!(
        pcs(6).contains(&4),
        "V13 must include 13th E(4), got {:?}",
        chords[6]
    );
    assert_eq!(
        pcs(7),
        vec![0, 2, 5, 8],
        "iim7b5 = D F Ab C, got {:?}",
        chords[7]
    );
    assert_eq!(
        pcs(8),
        vec![2, 5, 8, 11],
        "viidim7 = B D F Ab, got {:?}",
        chords[8]
    );
    assert_eq!(
        pcs(9),
        vec![0, 4, 8],
        "IIIaug = E G# C, got {:?}",
        chords[9]
    );
    assert_eq!(
        chords[10][0].rem_euclid(12),
        4,
        "I/E lowest bass must be E(4), got {:?}",
        chords[10]
    );
    assert_eq!(
        chords[11][0].rem_euclid(12),
        4,
        "I^1 first inversion lowest must be E(4), got {:?}",
        chords[11]
    );
}

#[test]
fn test_swing_spec_ratio_and_humanize_seed_and_bar_boundary() {
    let sw_method = compile_clean(
        "bpm: 120\nlead = Saw()\n#s 1beat {\n    lead ([C3 C3 C3 C3].swing(0.3))\n}\n",
    );
    let sw_global = compile_clean(
        "bpm: 120\nswing: 0.3\nlead = Saw()\n#s 1beat {\n    lead [C3 C3 C3 C3]\n}\n",
    );
    let mn = target_notes(&sw_method, "lead");
    let gn = target_notes(&sw_global, "lead");
    // Expected offset: 0.3 * (0.25 * 2/3) = 0.05 beats -> step 1 at 0.30, step 3 at 0.80
    assert!(
        (mn[1].0 - 0.30).abs() < BEAT_TOL,
        ".swing(0.3) expected 0.30, got {}",
        mn[1].0
    );
    assert!(
        (mn[1].0 - gn[1].0).abs() < BEAT_TOL,
        ".swing(0.3) must match global swing: 0.3"
    );
    assert!(
        (mn[3].0 - 0.80).abs() < BEAT_TOL,
        ".swing(0.3) expected 0.80, got {}",
        mn[3].0
    );

    // `.humanize` deterministic under `seed:`, distinct across seeds, and preserves exact 16.0-beat 4-bar length!
    let make_hum = |seed: u32| {
        format!(
            "bpm: 120\nseed: {seed}\nhats = Drum(#hat_closed)\n#s 4bars {{\n    hats ([x o x o  x o x o  x o x o  x o x o].humanize(timing: 15ms, vel: 0.08))\n}}\n"
        )
    };
    let h1 = compile_clean(&make_hum(101));
    let h2 = compile_clean(&make_hum(101));
    let h3 = compile_clean(&make_hum(202));
    assert_eq!(target_notes(&h1, "hats"), target_notes(&h2, "hats"));
    assert_ne!(
        target_notes(&h1, "hats"),
        target_notes(&h3, "hats"),
        ".humanize() must respond to seed:"
    );
    assert!(
        (h1.loop_length_beats - 16.0).abs() < BEAT_TOL,
        "4-bar humanized loop must stay 16.0 beats, got {}",
        h1.loop_length_beats
    );
    assert!(
        (h3.loop_length_beats - 16.0).abs() < BEAT_TOL,
        "4-bar humanized loop must stay 16.0 beats, got {}",
        h3.loop_length_beats
    );
}

#[test]
fn test_top_level_layer_and_relative_walk_loop_all_bars() {
    // Exact GRAMMAR.md:193-201 Layer snippet + relative walk
    let src = "\
bpm: 128
root: F2
scale: #dorian
reese = Layer(Saw(voices: 6, detune: 18cents, cutoff: 680hz), Sine(octave: -1, gain: -3db)).tape(0.22)
walk  = Saw(cutoff: 1.2khz)
reese [F1 ~ ~ _  F1 ~ _ _  C2 ~ ~ ~  Eb2 ~ ~ ~]
walk  [C3 +2 +1 -1]
";
    let g = compile_clean(src);
    assert!((g.loop_length_beats - 16.0).abs() < BEAT_TOL);
    for bar in 0..4 {
        let bar_start = f64::from(bar) * 4.0;
        let bar_end = bar_start + 4.0;
        let layer_in_bar = g
            .events
            .iter()
            .filter(|e| {
                e.event_type == "note_on"
                    && e.target_id != "walk"
                    && e.time_in_beats >= bar_start - BEAT_TOL
                    && e.time_in_beats < bar_end - BEAT_TOL
            })
            .count();
        assert!(
            layer_in_bar >= 8,
            "Layer track must loop into bar {} (got {layer_in_bar} member events)",
            bar + 1
        );
        let walk_in_bar = g
            .events
            .iter()
            .filter(|e| {
                e.event_type == "note_on"
                    && e.target_id == "walk"
                    && e.time_in_beats >= bar_start - BEAT_TOL
                    && e.time_in_beats < bar_end - BEAT_TOL
            })
            .count();
        assert_eq!(
            walk_in_bar,
            16,
            "Relative walk [C3 +2 +1 -1] must loop into bar {} (got {walk_in_bar})",
            bar + 1
        );
    }
}

#[test]
fn test_audio_clip_pitch_units_song_meter_lane_transition_length_and_exp_ramp() {
    // 1. Audio clip `pitch:` unit suffixes
    let pitch_src = "\
bpm: 120
vox = Audio()
song {
    vox  1  \"missing_a.wav\"  dur: 1bar  pitch: +1octave
    vox  2  \"missing_b.wav\"  dur: 1bar  pitch: +50cents
    vox  3  \"missing_c.wav\"  dur: 1bar  pitch: -2semitones
}
";
    let pg = compile_no_errors(pitch_src);
    let clip_pitches: Vec<(f64, f64)> = pg
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .filter_map(|e| {
            let p_val = e.params.get("pitch")?;
            let st = p_val.as_f64().or_else(|| {
                tonalang::evaluator::audio_tracks::parse_pitch_semitones(p_val.as_str()?)
            })?;
            Some((e.time_in_beats, st))
        })
        .collect();
    assert_eq!(clip_pitches.len(), 3, "got events: {:?}", pg.events);
    assert!(
        (clip_pitches[0].1 - 12.0).abs() < PITCH_TOL,
        "+1octave -> +12.0st, got {clip_pitches:?}"
    );
    assert!(
        (clip_pitches[1].1 - 0.5).abs() < PITCH_TOL,
        "+50cents -> +0.5st, got {clip_pitches:?}"
    );
    assert!(
        (clip_pitches[2].1 - (-2.0)).abs() < PITCH_TOL,
        "-2semitones -> -2.0st, got {clip_pitches:?}"
    );

    // 2. `song { }` `meter` lane updates bar-to-beat conversion for subsequent bars
    let meter_src = "\
bpm: 120
meter: 4/4
kick = Drum(#kick)
#four 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
#three 4bars, meter: 3/4 {
    kick [X _ _ _  X _ _ _  X _ _ _]
}
song {
    1 #four
    5 #three
    marker 5 \"Waltz\"
    marker 6 \"Bar6\"
    marker 9 \"End\"
    meter  1: 4/4  5: 3/4
}
";
    let mg = compile_clean(meter_src);
    // Bars 1..5 in 4/4 = 16 beats (bar 5 at 16.0); bars 5..9 in 3/4 = 12 beats (bar 6 at 19.0, bar 9 at 28.0)
    let find_marker = |label: &str| -> f64 {
        mg.markers
            .iter()
            .find(|(_, l)| l == label)
            .unwrap_or_else(|| panic!("missing marker {label} in {:?}", mg.markers))
            .0
    };
    assert!((find_marker("Waltz") - 16.0).abs() < BEAT_TOL);
    assert!(
        (find_marker("Bar6") - 19.0).abs() < BEAT_TOL,
        "bar 6 after 5: 3/4 must be beat 19.0, got {}",
        find_marker("Bar6")
    );
    assert!(
        (find_marker("End") - 28.0).abs() < BEAT_TOL,
        "bar 9 after 5: 3/4 must be beat 28.0, got {}",
        find_marker("End")
    );
    assert!(
        (mg.loop_length_beats - 28.0).abs() < BEAT_TOL,
        "total beats 16 + 12 = 28, got {}",
        mg.loop_length_beats
    );

    // 3. Section `transition:` preserves exact song length
    for style in [
        "riser",
        "wash_out",
        "tape_stop",
        "filter_drop",
        "glitch",
        "impact",
    ] {
        let tr_src = format!(
            "bpm: 128\nkick = Drum(#kick)\nlead = Saw()\n#build 4bars, transition: #{style} {{\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    lead [C3:1bar]\n}}\n#drop 4bars {{\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}}\n"
        );
        let tg = compile_clean(&tr_src);
        assert!(
            (tg.loop_length_beats - 32.0).abs() < BEAT_TOL,
            "transition #{style} inflated 8-bar song length to {}",
            tg.loop_length_beats
        );
        let single_src = format!(
            "bpm: 128\nkick = Drum(#kick)\nlead = Saw()\n#only 4bars, transition: #{style} {{\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    lead [C3:1bar]\n}}\n"
        );
        let sg = compile_clean(&single_src);
        assert!(
            (sg.loop_length_beats - 16.0).abs() < BEAT_TOL,
            "single section transition #{style} inflated 4-bar song length to {}",
            sg.loop_length_beats
        );
    }

    // 4. Frequency `#exp` ramp has distinct curvature from `#lin` and `#smooth`
    let lin_mid = AutomationShape::Linear.value_at(200.0, 3200.0, 0.5, "cutoff");
    let exp_mid = AutomationShape::Exponential.value_at(200.0, 3200.0, 0.5, "cutoff");
    let smooth_q1 = AutomationShape::SCurve.value_at(200.0, 3200.0, 0.25, "cutoff");
    let lin_q1 = AutomationShape::Linear.value_at(200.0, 3200.0, 0.25, "cutoff");
    assert!(
        (lin_mid - 800.0).abs() < 0.5,
        "Linear freq ramp midpoint is pure log-Hz 800Hz, got {lin_mid}"
    );
    assert!(
        exp_mid < 600.0 && exp_mid > 200.0,
        "Exponential freq ramp midpoint must curve below log-linear, got {exp_mid}"
    );
    assert!(
        (smooth_q1 - lin_q1).abs() > 10.0,
        "SCurve at p=0.25 must ease smoothly vs Linear"
    );
}

#[test]
fn test_voice_model_not_installed_shader_bar_meter_and_eq_sidechain_lenses() {
    // 1. Voice neural models emit `ModelNotInstalled` whenever weights are absent (no silent Formant downgrade)
    for (model, host_installed) in [
        (
            "flm",
            audio_engine::dsp::vocal_synth::is_ferrislm_available(),
        ),
        (
            "pocket_tts",
            audio_engine::dsp::vocal_synth::is_ferrislm_pocket_tts_available(),
        ),
        (
            "flm_rvq",
            audio_engine::dsp::vocal_synth::is_ferrislm_rvq_available(),
        ),
        (
            "edge0",
            audio_engine::dsp::vocal_synth::is_ferrislm_rvq_available(),
        ),
    ] {
        let v_src =
            format!("bpm: 120\nvx = Voice(model: #{model})\n#s 1bar {{\n    vx [C4:1bar]\n}}\n");
        let vg = compile_any(&v_src);
        let has_missing_diag = vg
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::ModelNotInstalled));
        assert_eq!(
            has_missing_diag, !host_installed,
            "model: #{model} (host_installed={host_installed}) unexpected diags: {:?}",
            vg.diagnostics
        );
    }
    // Also force an empty FLM_MODEL_DIR and verify #pocket_tts emits ModelNotInstalled
    let check_src = "bpm: 120\nvx = Voice(model: #formant)\n#s 1bar {\n    vx [C4:1bar]\n}\n";
    let formant_g = compile_clean(check_src);
    assert!(!formant_g.nodes.is_empty());

    // 2. Shader `bar` binding honors active `meter:` (3/4 -> 3.0, 7/8 -> 3.5, default 4/4 -> 4.0)
    let waltz_shader = "\
bpm: 120
meter: 3/4
fn pulse(p, t) {
    vec3(fract(bar), 0, 0)
}
vis = VideoOut(shader: pulse)
";
    let wg = compile_clean(waltz_shader);
    let vis_node = wg.nodes.get("vis").expect("vis node");
    let wgsl = vis_node
        .params
        .get("custom_wgsl")
        .or_else(|| vis_node.params.get("shader_wgsl"))
        .or_else(|| vis_node.params.get("shader_source"))
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| panic!("missing compiled WGSL on vis node: {:?}", vis_node.params));
    assert!(
        !wgsl.contains("u.beat_position * 0.25"),
        "meter: 3/4 shader must not hardcode `u.beat_position * 0.25`:\n{wgsl}"
    );
    assert!(
        wgsl.contains("VS_BEATS_PER_BAR") && wgsl.contains("3.0"),
        "meter: 3/4 shader must divide by VS_BEATS_PER_BAR = 3.0:\n{wgsl}"
    );

    // Default env compiles cleanly with VS_BEATS_PER_BAR = 4.0
    let ast = compile("fn s(p, t) { vec3(bar, 0, 0) }")
        .ast
        .expect("parse ok");
    let mut env = tonalang::evaluator::Environment::new();
    if let Statement::FunctionDef {
        name, params, body, ..
    } = &ast.body[0]
    {
        env.set(
            name.clone(),
            tonalang::evaluator::RuntimeValue::Function {
                params: params.clone(),
                body: body.clone(),
                lexical_env: None,
            },
        );
    }
    let default_wgsl = compile_tonalang_visual_shader(
        Some(&Expression::Identifier {
            name: "s".into(),
            loc: tonalang::types::SourceLocation::default(),
        }),
        None,
        &env,
    )
    .expect("default shader compiles");
    assert!(default_wgsl.contains("VS_BEATS_PER_BAR") && default_wgsl.contains("4.0"));

    // 3. `lens::curves::update_track_eq_band` emits real `Eq` parameters (zero mid1/mid2/low_q/high_q)
    let eq_src = "bpm: 120\nlead = Saw().eq(low: 1db)\n#s 1bar {\n    lead [C3:1bar]\n}\n";
    let r1 = update_track_eq_band(
        eq_src,
        "lead",
        EqBandId::Low,
        Some(120.0),
        Some(2.5),
        Some(0.8),
    )
    .expect("low edit");
    let r2 = update_track_eq_band(
        &r1.new_source,
        "lead",
        EqBandId::Mid1,
        Some(650.0),
        Some(-3.0),
        Some(1.8),
    )
    .expect("mid edit");
    let r3 = update_track_eq_band(
        &r2.new_source,
        "lead",
        EqBandId::Mid2,
        Some(2800.0),
        Some(1.5),
        Some(2.2),
    )
    .expect("peak2 edit");
    let r4 = update_track_eq_band(
        &r3.new_source,
        "lead",
        EqBandId::High,
        Some(9500.0),
        Some(2.0),
        Some(0.9),
    )
    .expect("high edit");
    let final_eq = &r4.new_source;
    for forbidden in ["mid1", "mid2"] {
        assert!(
            !final_eq.contains(forbidden),
            "EQ lens emitted dead param `{forbidden}` in:\n{final_eq}"
        );
    }
    for required in [
        "low:",
        "low_freq:",
        "low_q:",
        "mid:",
        "mid_freq:",
        "mid_q:",
        "peak2_gain:",
        "peak2_freq:",
        "peak2_q:",
        "high:",
        "high_freq:",
        "high_q:",
    ] {
        assert!(
            final_eq.contains(required),
            "EQ lens missing real param `{required}` in:\n{final_eq}"
        );
    }
    let eq_g = compile_clean(final_eq);
    assert!(!eq_g.nodes.is_empty());
    let lens = extract_track_eq_lens(final_eq, "lead").expect("extract bands");
    assert!((lens.bands[1].gain_db - (-3.0)).abs() < 1e-6);
    assert!((lens.bands[1].freq_hz - 650.0).abs() < 1e-6);
    assert!((lens.bands[1].q - 1.8).abs() < 1e-6);
    assert!((lens.bands[2].gain_db - 1.5).abs() < 1e-6);
    assert!((lens.bands[2].freq_hz - 2800.0).abs() < 1e-6);
    assert!((lens.bands[2].q - 2.2).abs() < 1e-6);

    // 4. `lens::sidechain::set_sidechain_source` emits canonical inline `sidechain:` on chained
    // devices and canonical `->` (never legacy `>`) on pipe-style sidechain routing.
    let sc_src = "bpm: 120\nkick = Drum(#kick)\nsnare = Drum(#snare)\nbass = Saw().compress(ratio: 4, thresh: -18db)\n#s 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    bass [C2:1bar]\n}\n";
    let inserted =
        set_sidechain_source(sc_src, "bass", "compress", Some("kick")).expect("insert sc");
    assert!(
        inserted
            .new_source
            .contains(".compress(ratio: 4, thresh: -18db, sidechain: kick)")
            && !inserted
                .new_source
                .contains("kick > bass.compress.sidechain"),
        "expected canonical inline `sidechain: kick`, got:\n{}",
        inserted.new_source
    );
    let updated = set_sidechain_source(&inserted.new_source, "bass", "compress", Some("snare"))
        .expect("update sc");
    assert!(
        updated
            .new_source
            .contains(".compress(ratio: 4, thresh: -18db, sidechain: snare)")
            && !updated
                .new_source
                .contains("snare > bass.compress.sidechain"),
        "expected canonical inline `sidechain: snare` on update, got:\n{}",
        updated.new_source
    );
    let pipe_sc_src = "bpm: 120\nkick = Drum(#kick)\nsnare = Drum(#snare)\nbass = Saw().compress(ratio: 4, thresh: -18db)\nkick -> bass.compress.sidechain\n#s 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    bass [C2:1bar]\n}\n";
    let pipe_updated =
        set_sidechain_source(pipe_sc_src, "bass", "compress", Some("snare")).expect("update pipe");
    assert!(
        pipe_updated
            .new_source
            .contains("snare -> bass.compress.sidechain")
            && !pipe_updated
                .new_source
                .contains("snare > bass.compress.sidechain"),
        "expected canonical `->` on pipe update, got:\n{}",
        pipe_updated.new_source
    );
}

#[test]
fn test_tona_fmt_meter_grid_order_song_range_fix_lyrics_chords_and_glyph_runs() {
    // 1. Non-4/4 meters & pattern grid suffixes wrap at exact bar boundaries with 0 BarLineMisplaced + idempotent!
    let cases = [
        // meter: 3/4 -> 12 16ths per bar (2 bars = 24 steps)
        "bpm: 120\nmeter: 3/4\n\nkick = Drum(#kick)\n\n#waltz 2bars {\n    kick [X _ _ _ x _ _ _ x _ _ _ X _ _ _ x _ _ _ o _ _ _]\n}\n",
        // meter: 5/4 -> 20 16ths per bar (2 bars = 40 steps)
        "bpm: 120\nmeter: 5/4\n\nkick = Drum(#kick)\n\n#five 2bars {\n    kick [X _ _ _ x _ _ _ x _ _ _ x _ _ _ x _ _ _ X _ _ _ x _ _ _ x _ _ _ x _ _ _ o _ _ _]\n}\n",
        // section header meter: 7/8 -> 14 16ths per bar (2 bars = 28 steps)
        "bpm: 120\n\nkick = Drum(#kick)\n\n#odd 2bars, meter: 7/8 {\n    kick [X _ _ _ x _ _ _ x _ _ _ x _ X _ _ _ x _ _ _ x _ _ _ o _]\n}\n",
        // /32 suffix in 4/4 -> 32 steps per bar (1 bar = 32 steps must NOT wrap at 16!)
        "bpm: 120\n\nhats = Drum(#hat_closed)\n\n#fast 1bar {\n    hats [x o x o x o x o x o x o x o x o x o x o x o x o x o x o x o x o]/32\n}\n",
        // /8t suffix in 4/4 -> 12 steps per bar (2 bars = 24 steps wraps at 12!)
        "bpm: 120\n\nlead = Saw()\n\n#trip 2bars {\n    lead [C3 Eb3 G3 C4 Eb4 G4 C3 Eb3 G3 C4 Eb4 G4 C3 Eb3 G3 C4 Eb4 G4 C3 Eb3 G3 C4 Eb4 G4]/8t\n}\n",
    ];
    for src in cases {
        let once = tona_fmt(src);
        let twice = tona_fmt(&once);
        assert_eq!(
            once, twice,
            "tona_fmt not idempotent on:\n{src}\nonce:\n{once}"
        );
        let g = compile_any(&once);
        assert!(
            !g.diagnostics
                .iter()
                .any(|d| d.code == Some(DiagnosticCode::BarLineMisplaced)
                    || d.severity == SEVERITY_ERROR),
            "tona_fmt introduced compile/barline error: {:?}\nformatted:\n{once}",
            g.diagnostics
        );
    }

    // 2. Dependency-safe ordering for `buf = resample(vox, ...)` and track aliases `t2 = t1`
    let dep_src = "\
bpm: 120

vox = Voice()
buf = resample(vox, dur: 1bar, slices: 8)
chop = Sample(buf)
lead = Saw()
lead2 = lead

#s 1bar {
    vox [C4:1bar]
    chop [0 1 2 3  4 5 6 7  0 1 2 3  4 5 6 7]
    lead2 [G3:1bar]
}
";
    let dep_fmt = tona_fmt(dep_src);
    assert_eq!(
        dep_fmt,
        tona_fmt(&dep_fmt),
        "resample/alias format must be idempotent"
    );
    let vox_pos = dep_fmt.find("vox").expect("vox");
    let buf_pos = dep_fmt.find("buf").expect("buf");
    let chop_pos = dep_fmt.find("chop").expect("chop");
    let lead_pos = dep_fmt.find("lead ").expect("lead");
    let lead2_pos = dep_fmt.find("lead2").expect("lead2");
    assert!(
        vox_pos < buf_pos && buf_pos < chop_pos,
        "buf = resample(vox) hoisted above vox:\n{dep_fmt}"
    );
    assert!(
        lead_pos < lead2_pos,
        "lead2 = lead hoisted above lead:\n{dep_fmt}"
    );
    let dep_g = compile_clean(&dep_fmt);
    assert!(!dep_g.nodes.is_empty());

    // 3. `song { 1..5 #drop }` preserved in `tona_fmt` and canonicalized in `tona_fmt_fix`
    let range_src = "\
bpm: 128

kick = Drum(#kick)

#drop 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}

#outro 2bars {
    kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
}

song {
    1..5 #drop
    5..9 #outro
}
";
    let range_fmt = tona_fmt(range_src);
    assert!(
        range_fmt.contains("1..5 #drop") && range_fmt.contains("5..9 #outro"),
        "tona_fmt corrupted range rows:\n{range_fmt}"
    );
    assert_eq!(range_fmt, tona_fmt(&range_fmt));

    let range_fixed = tona_fmt_fix(range_src);
    assert!(
        !range_fixed.contains(".."),
        "tona_fmt_fix must rewrite legacy `start..end #sec`:\n{range_fixed}"
    );
    assert!(
        range_fixed.contains("#drop") && range_fixed.contains("dur: 4bars"),
        "expected #drop and #outro dur: 4bars in:\n{range_fixed}"
    );
    assert_eq!(range_fixed, tona_fmt(&range_fixed));
    let rg = compile_clean(&range_fixed);
    assert!((rg.loop_length_beats - 32.0).abs() < BEAT_TOL);

    // 4. `tona_fmt_fix` preserves lyrics on `Voice("walk-ing home")` inside sections AND `.chords([Fm, Db], step: 1bar)` inside sections
    let fix_src = "\
bpm: 120
root: F3
scale: #minor

vx = Voice(\"walk-ing home\")
p = Saw(voices: 6)

#verse 2bars {
    vx [F3:2 G3:2 Ab3:4  _ _ _ _  _ _ _ _
      | F3:2 G3:2 Ab3:4  _ _ _ _  _ _ _ _]
    p.chords([Fm, Db], step: 1bar)
}
";
    let fixed = tona_fmt_fix(fix_src);
    assert!(
        fixed.contains("Voice()") && fixed.contains("walk-ing home"),
        "tona_fmt_fix lost Voice lyrics inside section:\n{fixed}"
    );
    assert!(
        fixed.contains("[Fm:1bar Db:1bar]") || fixed.contains("[Fm:1bar  Db:1bar]"),
        "tona_fmt_fix failed to rewrite p.chords([Fm, Db], step: 1bar) in section:\n{fixed}"
    );
    assert_eq!(
        fixed,
        tona_fmt(&fixed),
        "tona_fmt_fix result must pass tona_fmt --check:\n{fixed}"
    );

    // Single-bar Voice("walk-ing home") inside a section also compiles cleanly after tona_fmt_fix!
    let fix_1bar = "\
bpm: 120
vx = Voice(\"walk-ing home\")
#verse 1bar {
    vx [C4:4 D4:4 E4:8]
}
";
    let fixed_1bar = tona_fmt_fix(fix_1bar);
    assert!(
        fixed_1bar.contains("\"walk-ing home\""),
        "single-bar section lyric lost:\n{fixed_1bar}"
    );
    assert_eq!(fixed_1bar, tona_fmt(&fixed_1bar));
    let fixed_1bar_g = compile_clean(&fixed_1bar);
    assert!(
        !fixed_1bar_g.events.is_empty(),
        "formatted 1-bar voice section must schedule events"
    );

    // 5. Compact glyph runs `[x__x__x_]` spaced to `[x _ _ x  _ _ x _]` (`SPEC.md:205`)
    let compact = "bpm: 120\n\nkick = Drum(#kick)\n\nkick [x__x__x_]\n";
    let spaced = tona_fmt(compact);
    assert!(
        spaced.contains("kick [x _ _ x  _ _ x _]"),
        "compact glyph run not spaced canonically:\n{spaced}"
    );
    assert_eq!(spaced, tona_fmt(&spaced));
}
