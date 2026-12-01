//! Gate R regression tests for `Voice(...)` phrase hot-swapping, cold/warm/near-end seek,
//! pitched-legato loop continuity, sliced syllable cursor sync, and live RT safety checks
//! (`H2`, `H3`, `H5`, `M5`, `M6`, `M7`).

use tonalang::{
    compile,
    morph::MorphCurve,
    runtime::{AudioRuntime, LiveMorphOptions},
};

const SR_HZ: f32 = 44_100.0;

fn normalized_correlation(a: &[f32], b: &[f32]) -> (f64, f64) {
    let len = a.len().min(b.len());
    let mut dot = 0.0_f64;
    let mut ea = 0.0_f64;
    let mut eb = 0.0_f64;
    let mut ediff = 0.0_f64;
    for (&x, &y) in a[..len].iter().zip(&b[..len]) {
        let fx = f64::from(x);
        let fy = f64::from(y);
        dot += fx * fy;
        ea += fx * fx;
        eb += fy * fy;
        ediff += (fx - fy) * (fx - fy);
    }
    let corr = dot / (ea * eb).sqrt().max(1.0e-12);
    let rel_err = (ediff / ea.max(1.0e-12)).sqrt();
    (corr, rel_err)
}

#[test]
fn test_gate_r_voice_seek_to_beat_warm_has_zero_ghost_phrase_overlap() {
    let script = r#"
bpm: 120
automix: off

lead_vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.02, gain: 0.85)

#verse 4bars {
    lead_vox [C4@0.9:1bar | C4@0.9:1bar | C4@0.9:1bar | C4@0.9:1bar]
        """
        la
        la
        la
        la
        """
}

#chorus 4bars {
    lead_vox [G4@0.9:1bar | G4@0.9:1bar | G4@0.9:1bar | G4@0.9:1bar]
        """
        oh
        oh
        oh
        oh
        """
}

song {
    #verse
    #chorus
}
"#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled two-section vocal graph");

    let mut rt_full = AudioRuntime::new(SR_HZ);
    rt_full.load_graph(graph.clone(), false);
    let (full_l, _) = rt_full.render_offline(16.0);

    let mut rt_win = AudioRuntime::new(SR_HZ);
    rt_win.load_graph(graph, false);
    let (win_l, _) = rt_win.render_offline_window(16.0, 32.0, 4.0);

    let chorus_start = (8.0 * SR_HZ) as usize;
    let compare_len = ((6.0 * SR_HZ) as usize).min(win_l.len());
    let (corr, rel_err) = normalized_correlation(
        &full_l[chorus_start..chorus_start + compare_len],
        &win_l[..compare_len],
    );
    assert!(
        corr >= 0.99 && rel_err <= 0.08,
        "Windowed chorus render after warm pre-roll inside #verse leaked ghost #verse vocal underneath #chorus: corr={corr:.4}, rel_err={rel_err:.4}"
    );
}

#[test]
fn test_h2_cold_seek_to_beat_mid_phrase_plays_aligned_syllable_not_sample_zero() {
    // At 120 BPM, 1 beat = 0.5s, 1 bar (4 beats) = 2.0s.
    // Bar 1..2 (beats 0..8) sings low C3 (`130.8 Hz`); bar 3..4 (beats 8..16) sings high C5 (`523.25 Hz`).
    // Cold `seek_to_beat(8.0)` followed by live `process()` must play the beat-8.0 C5 second half
    // of the phrase, NEVER restarting the whole phrase from beat 0.0 (C3)!
    let script = r#"
bpm: 120
automix: off

lead_vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.01, gain: 0.85)

#verse 4bars {
    lead_vox [C3@0.9:1bar | C3@0.9:1bar | C5@0.9:1bar | C5@0.9:1bar]
        """
        low
        low
        high
        high
        """
}

song {
    #verse
}
"#;
    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("graph");

    let mut rt_full = AudioRuntime::new(SR_HZ);
    rt_full.load_graph(graph.clone(), false);
    let (full_l, _) = rt_full.render_offline(8.0);

    let mut rt_seek = AudioRuntime::new(SR_HZ);
    rt_seek.load_graph(graph, false);
    rt_seek.seek_to_beat(8.0);
    rt_seek.play();
    let frames_4s = (4.0 * SR_HZ) as usize;
    let mut seek_l = vec![0.0_f32; frames_4s];
    let mut seek_r = vec![0.0_f32; frames_4s];
    for pos in (0..frames_4s).step_by(256) {
        let end = (pos + 256).min(frames_4s);
        rt_seek.process(&mut seek_l[pos..end], &mut seek_r[pos..end]);
    }

    // Compare steady interior `[0.25s .. 3.5s]` after beat 8.0 (`4.0s` in full render)
    let off = (0.25 * SR_HZ) as usize;
    let span = (3.25 * SR_HZ) as usize;
    let full_mid = &full_l[(4.0 * SR_HZ) as usize + off..(4.0 * SR_HZ) as usize + off + span];
    let seek_mid = &seek_l[off..off + span];
    let (corr, _) = normalized_correlation(full_mid, seek_mid);
    assert!(
        corr >= 0.92,
        "Cold seek_to_beat(8.0) mid-phrase restarted vocal from sample 0 (C3) instead of beat 8.0 (C5): corr={corr:.4}"
    );
}

#[test]
fn test_h3_near_end_seek_and_pitched_legato_seek_preserve_phrase_boundaries() {
    // Part A (`H3a`): Vocal phrase spans beats `0.0..8.0` (`#verse 2bars`), followed by silent `#rest 2bars` (`8.0..16.0`).
    // Seeking to `7.97` (inside the final `0.05`-beat margin before `8.0`) must NOT let the spanning
    // note `4.0..8.0` re-fire the entire 8-beat vocal phrase across the silent `#rest` section!
    let script_a = r#"
bpm: 120
automix: off

lead_vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.01, gain: 0.85)

#verse 2bars {
    lead_vox [C4@0.9:1bar | G4@0.9:1bar]
        """
        sing
        out
        """
}

#rest 2bars {
}

song {
    #verse
    #rest
}
"#;
    let graph_a = compile(script_a).graph.expect("graph_a");
    let mut rt_a = AudioRuntime::new(SR_HZ);
    rt_a.load_graph(graph_a, false);
    let (tail_l, _) = rt_a.render_offline_window(7.97, 14.0, 0.0);
    // After beat 8.20 (`0.23` beats = `0.115s` into `tail_l`), `#rest` must be completely silent!
    let silence_start = (0.25 * SR_HZ) as usize;
    let rms_rest = (tail_l[silence_start..]
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        / (tail_l.len() - silence_start) as f64)
        .sqrt();
    assert!(
        rms_rest <= 1.0e-3,
        "Near-phrase-end seek to beat 7.97 restarted full vocal phrase into silent #rest section: rms={rms_rest:.5}"
    );

    // Part B (`H3b`): Pitched-legato `Voice("""...""", bars: 2)` (`voice_base_midi > 0`, no `load_voice_phrase` events)
    // played across two consecutive `#hook` sections (`0..8` and `8..16`). Seeking to mid-phrase beat `6.0`
    // must anchor `active_until` to the true phrase start (`0.0 + 8.0 = 8.0`), NOT `4.0 + 8.0 = 12.0`
    // (which would suppress the cycle-2 phrase trigger at beat `8.0`!).
    let script_b = r#"
bpm: 120
automix: off

vox = Voice(phrase: """
hold the line
through the night
""", voice: #nova, model: #formant, legato: true, bars: 2, gain: 0.85)

#hook 2bars {
    vox [C4@0.9:1bar | E4@0.9:1bar]
}

song {
    #hook
    #hook
}
"#;
    let res_b = compile(script_b);
    assert!(res_b.diagnostics.is_empty(), "{:?}", res_b.diagnostics);
    let graph_b = res_b.graph.expect("graph_b");
    let mut rt_full_b = AudioRuntime::new(SR_HZ);
    rt_full_b.load_graph(graph_b.clone(), false);
    let (full_b, _) = rt_full_b.render_offline(8.0);

    let mut rt_win_b = AudioRuntime::new(SR_HZ);
    rt_win_b.load_graph(graph_b, false);
    let (win_b, _) = rt_win_b.render_offline_window(6.0, 16.0, 1.0);
    // Cycle 2 starts at beat 8.0 (`4.0s` in `full_b`, `1.0s` in `win_b`)
    let c2_full = &full_b[(4.1 * SR_HZ) as usize..(7.5 * SR_HZ) as usize];
    let c2_win = &win_b[(1.1 * SR_HZ) as usize..(4.5 * SR_HZ) as usize];
    let rms_c2_win = (c2_win
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        / c2_win.len() as f64)
        .sqrt();
    let (corr_b, _) = normalized_correlation(c2_full, c2_win);
    assert!(
        rms_c2_win > 0.01 && corr_b >= 0.95,
        "Pitched-legato mid-phrase seek shifted active_until window and suppressed/misaligned cycle 2 at beat 8.0: rms={rms_c2_win:.5}, corr={corr_b:.4}"
    );
}

#[test]
fn test_m5_and_h5_sliced_voice_cursor_seek_parity_and_rt_safety_preserved() {
    // 4 distinct vowel slices ("ee", "aah", "ooh", "oh" -> distinct formants) on 1-beat notes:
    // Seeking to beat 2.0 must play slice 2 ("ooh") and 3 ("oh"), matching continuous playback!
    let script = r#"
bpm: 120
automix: off

chop_vox = Voice(phrase: "ee aah ooh oh", voice: #nova, model: #formant, vibrato: 0.0, bars: 1, gain: 0.85)

#main 1bar {
    chop_vox [C4 Eb4 G4 C5]
}

song {
    #main
}
"#;
    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("sliced voice graph");
    let mut rt_full = AudioRuntime::new(SR_HZ);
    rt_full.load_graph(graph.clone(), false);
    let (full_l, _) = rt_full.render_offline(2.0);

    let mut rt_seek = AudioRuntime::new(SR_HZ);
    rt_seek.load_graph(graph, false);
    rt_seek.context.state.realtime_safety_checks = true;
    let (win_l, _) = rt_seek.render_offline_window(2.0, 4.0, 0.5);
    let beat2_full = &full_l[(1.02 * SR_HZ) as usize..(1.95 * SR_HZ) as usize];
    let beat2_win = &win_l[(0.02 * SR_HZ) as usize..(0.95 * SR_HZ) as usize];
    let (corr, _) = normalized_correlation(beat2_full, beat2_win);
    assert!(
        corr >= 0.98,
        "Sliced Voice syllable cursor desynced after seek to beat 2.0: corr={corr:.4}"
    );
}

#[test]
fn test_r1_and_n1_ffi_export_retrigger_after_zero_seek_and_beat_tiled_rt_safety() {
    let script = r#"
bpm: 120
automix: off

lead_vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.01, gain: 0.85)

#verse 2bars {
    lead_vox [C3@0.9:1bar | C3@0.9:1bar]
        """
        low
        low
        """
}

#chorus 2bars {
    lead_vox [C5@0.9:1bar | C5@0.9:1bar]
        """
        high
        high
        """
}

song {
    #verse
    #chorus
}
"#;
    let graph = compile(script).graph.expect("graph");

    let mut rt_full = AudioRuntime::new(SR_HZ);
    rt_full.load_graph(graph.clone(), false);
    let (full_l, _) = rt_full.render_offline(8.0);

    // 1. R1: FFI offline-export pattern (`seek_to_beat(0.0)` then `retrigger_spanning_clips_at(10.0)`)
    //    must load `#chorus`'s C5 phrase (`8.0..16.0`), NOT sing `#verse`'s C3 phrase!
    let mut rt_export = AudioRuntime::new(SR_HZ);
    rt_export.load_graph(graph.clone(), false);
    rt_export.seek_to_beat(0.0);
    rt_export.current_beat = 10.0;
    rt_export.next_event_idx = rt_export
        .sorted_events
        .partition_point(|ev| ev.time_in_beats < 10.0 - 1.0e-6);
    rt_export.retrigger_spanning_clips_at(10.0);
    rt_export.play();
    let frames_2s = (2.0 * SR_HZ) as usize;
    let mut exp_l = vec![0.0_f32; frames_2s];
    let mut exp_r = vec![0.0_f32; frames_2s];
    for pos in (0..frames_2s).step_by(256) {
        let end = (pos + 256).min(frames_2s);
        rt_export.process(&mut exp_l[pos..end], &mut exp_r[pos..end]);
    }
    let off = (0.15 * SR_HZ) as usize;
    let span = (1.50 * SR_HZ) as usize;
    let full_chorus_mid =
        &full_l[(5.0 * SR_HZ) as usize + off..(5.0 * SR_HZ) as usize + off + span];
    let (corr_r1, _) = normalized_correlation(full_chorus_mid, &exp_l[off..off + span]);
    assert!(
        corr_r1 >= 0.92,
        "R1 regression: retrigger_spanning_clips_at(10.0) after seek_to_beat(0.0) played stale #verse instead of #chorus: corr={corr_r1:.4}"
    );

    // 2. N1: `ensure_events_cover_duration` tiles `load_voice_phrase` to shifted beats (`> 16.0`);
    //    live `process()` with `realtime_safety_checks = true` must still hit `precomputed_voice_phrases` by `sample_ref`!
    let mut rt_tiled = AudioRuntime::new(SR_HZ);
    rt_tiled.load_graph(graph, false);
    rt_tiled.ensure_events_cover_duration(18.0);
    rt_tiled.context.state.realtime_safety_checks = true;
    rt_tiled.play();
    let frames_14s = (14.0 * SR_HZ) as usize;
    let mut tiled_l = vec![0.0_f32; 256];
    let mut tiled_r = vec![0.0_f32; 256];
    let mut post_tile_energy = 0.0_f64;
    for pos in (0..frames_14s).step_by(256) {
        rt_tiled.process(&mut tiled_l, &mut tiled_r);
        if pos >= (9.0 * SR_HZ) as usize {
            post_tile_energy += tiled_l
                .iter()
                .map(|&s| f64::from(s) * f64::from(s))
                .sum::<f64>();
        }
    }
    assert!(
        rt_tiled.context.state.realtime_safety_checks && post_tile_energy > 1.0,
        "N1 regression: beat-tiled load_voice_phrase events missed precomputed_voice_phrases under realtime_safety_checks (energy={post_tile_energy:.4})"
    );
}

#[test]
fn test_gate_r_section_preroll_leading_rest_seek_and_negative_nudge_safety() {
    // 1. Leading rest inside section (`bpm: 60`, `[_:8 C4@0.9:8]` = 2.0s rest + 2.0s `C4`) + warm seek at beat 1.0 (1.0s):
    //    `[1.0, 1.80)` beats (`0.0..0.80s`) MUST stay silent (rest), and `[2.15, 3.75)` beats (`1.15..2.75s`) MUST sing `C4`!
    let rest_script = r#"
bpm: 60
automix: off

lead_vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.01, gain: 0.85)

#verse 1bar {
    lead_vox [_:8 C4@0.9:8] "oh"
}

song {
    #verse
}
"#;
    let rest_graph = compile(rest_script).graph.expect("rest_graph");
    assert_eq!(
        rest_graph
            .sample_buffers
            .keys()
            .filter(|k| k.starts_with("@voice/"))
            .count(),
        1,
        "finalize_sung_voice_phrases must prune orphaned Pass-1 @voice/* buffers"
    );

    let mut rt_warm = AudioRuntime::new(SR_HZ);
    rt_warm.load_graph(rest_graph, false);
    let (warm_l, _) = rt_warm.render_offline_window(1.0, 4.0, 0.25);
    let rest_seg = &warm_l[..(0.80 * SR_HZ) as usize]; // beats 1.0..1.8 (inside leading rest!)
    let sung_seg = &warm_l[(1.15 * SR_HZ) as usize..(2.75 * SR_HZ) as usize]; // beats 2.15..3.75
    let rms_rest = (rest_seg.iter().map(|&s| s * s).sum::<f32>() / (rest_seg.len() as f32)).sqrt();
    let rms_sung = (sung_seg.iter().map(|&s| s * s).sum::<f32>() / (sung_seg.len() as f32)).sqrt();
    assert!(
        rms_rest <= 1.0e-3 && rms_sung >= 0.02,
        "Leading-rest seek played vocal early during rest or dropped note: rms_rest={rms_rest:.5}, rms_sung={rms_sung:.5}"
    );

    // 2. Section-boundary pre-roll (`#intro 1bar` -> `#verse 2bars`) + negative `.nudge(-12ms)`:
    //    Syllable 0 (`"sa"`) must NOT be dropped or HardStopped, and cold seek to beat 4.0 must match full render!
    let nudge_script = r#"
bpm: 120
automix: off

lead_vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.02, gain: 0.85)

#intro 1bar {
}

#verse 2bars {
    lead_vox ([C4@0.9:1bar | G4@0.9:1bar].nudge(-12ms))
        """
        sa
        so
        """
}

song {
    #intro
    #verse
}
"#;
    let nudge_res = compile(nudge_script);
    assert!(
        nudge_res.diagnostics.is_empty(),
        "{:?}",
        nudge_res.diagnostics
    );
    let nudge_graph = nudge_res.graph.expect("nudge_graph");
    let first_note_on_beat = nudge_graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == "lead_vox")
        .map(|e| e.time_in_beats)
        .fold(f64::INFINITY, f64::min);
    assert!(
        first_note_on_beat < 3.99,
        "Array .nudge(-12ms) on Voice lyric pattern must shift NoteOn before beat 4.0, got {first_note_on_beat:.4}"
    );
    assert_eq!(
        nudge_graph
            .sample_buffers
            .keys()
            .filter(|k| k.starts_with("@voice/"))
            .count(),
        1,
        "Opening nudged Voice phrase must update node sample and prune Pass-1 @voice/* buffer"
    );

    let mut rt_full = AudioRuntime::new(SR_HZ);
    rt_full.load_graph(nudge_graph.clone(), false);
    let (full_l, _) = rt_full.render_offline(6.0);
    // Bar 2 (`beats 4.0..8.0` = `2.0s..4.0s`) must have strong audible Syllable 0 (`"sa"` on `C4`)!
    let bar2 = &full_l[(2.15 * SR_HZ) as usize..(3.75 * SR_HZ) as usize];
    let rms_bar2 = (bar2.iter().map(|&s| s * s).sum::<f32>() / (bar2.len() as f32)).sqrt();
    assert!(
        rms_bar2 >= 0.02,
        "Negative .nudge(-12ms) on section downbeat dropped or HardStopped Syllable 0: rms_bar2={rms_bar2:.5}"
    );

    let mut rt_seek = AudioRuntime::new(SR_HZ);
    rt_seek.load_graph(nudge_graph, false);
    rt_seek.seek_to_beat(4.0);
    rt_seek.play();
    let frames_3s = (3.5 * SR_HZ) as usize;
    let mut seek_l = vec![0.0_f32; frames_3s];
    let mut seek_r = vec![0.0_f32; frames_3s];
    for pos in (0..frames_3s).step_by(256) {
        let end = (pos + 256).min(frames_3s);
        rt_seek.process(&mut seek_l[pos..end], &mut seek_r[pos..end]);
    }
    let off = (0.20 * SR_HZ) as usize;
    let span = (3.00 * SR_HZ) as usize;
    let (corr_seek, _) = normalized_correlation(
        &full_l[(2.0 * SR_HZ) as usize + off..(2.0 * SR_HZ) as usize + off + span],
        &seek_l[off..off + span],
    );
    assert!(
        corr_seek >= 0.94,
        "Cold seek_to_beat(4.0) across section pre-roll drifted from full render: corr={corr_seek:.4}"
    );

    // 3. Repeated vocal sections (`song { #hook; #hook }`) with a final eighth-note at the section end
    //    must NOT bleed syllables across instances or chop Instance 1's final 64 ms, and `resample(..., section: #hook)`
    //    after `#intro` must align with direct section playback without +64 ms pre-roll lag!
    let repeat_and_resample_script = r#"
bpm: 120
automix: off

lead_vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.01, gain: 0.85)

#intro 1bar {
}

#hook 1bar {
    lead_vox [C4@0.9:14 G4@0.9:2] "la ti"
}

song {
    #intro
    #hook
    #hook
}

bounced = Sample(resample(lead_vox, section: #hook, bars: 1, normalize: false), gain: 1.0)
"#;
    let rep_res = compile(repeat_and_resample_script);
    assert!(rep_res.diagnostics.is_empty(), "{:?}", rep_res.diagnostics);
    let rep_graph = rep_res.graph.expect("rep_graph");
    let mut rt_rep = AudioRuntime::new(SR_HZ);
    rt_rep.load_graph(rep_graph.clone(), false);
    let (rep_l, _) = rt_rep.render_offline(6.0);
    // Instance 1 runs `2.0s..4.0s` (beats `4..8`), Instance 2 runs `4.0s..6.0s` (beats `8..12`);
    // their steady interior (`+0.15s..+1.96s`, including the final `G4:2` eighth-note at `+1.75s..+1.96s`) must match!
    let inst1 = &rep_l[(2.15 * SR_HZ) as usize..(3.96 * SR_HZ) as usize];
    let inst2 = &rep_l[(4.15 * SR_HZ) as usize..(5.96 * SR_HZ) as usize];
    let (corr_rep, _) = normalized_correlation(inst1, inst2);
    assert!(
        corr_rep >= 0.96,
        "Repeated vocal section (#hook; #hook) bled syllables or chopped Instance 1 tail: corr={corr_rep:.4}"
    );
    let bounced_buf = rep_graph
        .sample_buffers
        .iter()
        .find(|(k, _)| k.starts_with("@resample/resample_"))
        .map(|(_, v)| v)
        .expect("bounced resample buffer");
    let bounced_mono: Vec<f32> = bounced_buf
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| c[0])
        .collect();
    let cmp_n =
        ((1.70 * SR_HZ) as usize).min(bounced_mono.len().saturating_sub((0.15 * SR_HZ) as usize));
    let (corr_bounced, _) = normalized_correlation(
        &rep_l[(2.15 * SR_HZ) as usize..(2.15 * SR_HZ) as usize + cmp_n],
        &bounced_mono[(0.15 * SR_HZ) as usize..(0.15 * SR_HZ) as usize + cmp_n],
    );
    assert!(
        corr_bounced >= 0.94,
        "resample(lead_vox, section: #hook) lagged by section pre-roll offset: corr={corr_bounced:.4}"
    );
}

#[test]
fn test_gate_r_r3_adversarial_section_origin_transitions_modules_and_trimmed_pickups() {
    // 1. `compile()` without `song {}` must strip internal `__section_origin`, clamp negative `time_in_beats`
    //    to `>= 0.0`, keep subsequent sung syllables aligned (no +0.25-beat drift), and prevent beat-0 duration bleed.
    let beat0_nudge = r#"
bpm: 60
automix: off

vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.01, gain: 0.85)
lead = PolySynth(voices: 2, gain: 0.5)

#intro 1bar {
    vox ([C4@0.9:8 G4@0.9:8].nudge(-0.25)) "la da"
    lead [E4:1bar]
    lead.nudge(-0.25)
}
"#;
    let res0 = compile(beat0_nudge);
    assert!(res0.diagnostics.is_empty(), "{:?}", res0.diagnostics);
    let g0 = res0.graph.expect("beat0_nudge graph");
    for ev in &g0.events {
        assert!(
            !ev.params.contains_key("__section_origin"),
            "compile() leaked __section_origin on event {ev:?}"
        );
        assert!(
            ev.time_in_beats >= 0.0,
            "compile() emitted negative time_in_beats on event {ev:?}"
        );
        if ev.target_id == "lead" && ev.event_type == "note_on" {
            let dur = ev
                .params
                .get("duration_beats")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            assert!(
                ev.time_in_beats + dur <= 4.0 + 1.0e-5,
                "clamped beat-0 pickup bled past bar end (4.0): start={}, dur={dur}",
                ev.time_in_beats
            );
        }
    }
    // Check that Syllable 1 (`"da"` on `G4` scheduled at beat `1.75` = `1.75s` at 60 BPM) already plays `G4` inside `[1.80s, 1.95s]`,
    // rather than drifting late to `2.00s`!
    let mut rt0 = AudioRuntime::new(SR_HZ);
    rt0.load_graph(g0, false);
    let (pcm0, _) = rt0.render_offline(4.0);
    let g4_early_win = &pcm0[(1.80 * SR_HZ) as usize..(1.95 * SR_HZ) as usize];
    let rms_g4 =
        (g4_early_win.iter().map(|&s| s * s).sum::<f32>() / (g4_early_win.len() as f32)).sqrt();
    assert!(
        rms_g4 >= 0.015,
        "Syllable 1 after negative beat-0 nudge drifted late or went silent at 1.80..1.95s: rms={rms_g4:.5}"
    );

    // 2. `#a 4bars (transition: #break)` must NEVER panic out-of-bounds when `#break` shrinks `events`,
    //    section extensions with `transition(#break)` (shrinking `events`) + `.vel(0.5)` + `bass.nudge(-0.25)`
    //    must both scale first-block velocities (`R4-1`) AND keep section ownership,
    //    and `#b2 < #b` inheritance must deduplicate overridden negative-nudged pickups.
    let ext_trans_inherit = r#"
bpm: 120
automix: off

lead = PolySynth(voices: 4, gain: 0.5)
pad = PolySynth(voices: 4, gain: 0.4)
bass = SubBass(gain: 0.5)

#a 4bars, transition: #riser {
    bass [C2 E2 G2 B2]
    lead [C4 E4 G4 B4]
}

#b 4bars {
    lead [D4 F4 A4 C5]
    pad [C3:4bars]@0.8
}

#b {
    last(3bars) {
        lead [D4:3bars]
    }
    pad.vel(0.5)
    bass [C2:1bar _ _ _]
    bass.nudge(-0.25)
}

#b2 4bars < #b {
    bass [G2:1bar _ _ _]
}

song {
    #a
    #b
    #b2
}
"#;
    let res_ext = compile(ext_trans_inherit);
    assert!(res_ext.diagnostics.is_empty(), "{:?}", res_ext.diagnostics);
    let g_ext = res_ext.graph.expect("ext_trans_inherit graph");
    let pad_vel = g_ext
        .events
        .iter()
        .find(|e| {
            e.target_id == "pad"
                && e.event_type == "note_on"
                && (e.time_in_beats - 16.0).abs() < 1.0e-3
        })
        .and_then(|e| e.params.get("velocity"))
        .and_then(serde_json::Value::as_f64)
        .expect("pad note in #b");
    assert!(
        (pad_vel - 0.4).abs() < 1.0e-2,
        "R4-1 regression: #b extension pad.vel(0.5) ignored first-block event (got velocity={pad_vel:.4}, expected ~0.4)"
    );
    let bass_notes: Vec<(f64, u64)> = g_ext
        .events
        .iter()
        .filter(|e| e.target_id == "bass" && e.event_type == "note_on")
        .map(|e| {
            (
                e.time_in_beats,
                e.params
                    .get("note")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0)
                    .round() as u64,
            )
        })
        .collect();
    assert!(
        bass_notes
            .iter()
            .any(|&(t, n)| (t - 15.75).abs() < 1.0e-3 && n == 36),
        "#b's nudged bass pickup at 15.75 (C2=36) was stolen by #a after transition(#break) extension: {bass_notes:?}"
    );
    assert!(
        !bass_notes
            .iter()
            .any(|&(t, n)| (t - 31.75).abs() < 1.0e-3 && n == 36),
        "#b2 < #b failed to deduplicate inherited negative-nudged C2 pickup at 31.75: {bass_notes:?}"
    );
    assert!(
        bass_notes
            .iter()
            .any(|&(t, n)| (t - 32.0).abs() < 1.0e-3 && n == 43),
        "#b2 < #b must play overriding G2=43 at 32.0: {bass_notes:?}"
    );

    // 3. PascalCase `module Act1 { #Chorus ... }` must namespace `PARAM_SECTION_ORIGIN` case-insensitively
    //    without corrupting outer `#Intro`, trimmed `from: 1bar` clips must NOT resurrect bar-1 pickups,
    //    and `loop: 1bar` clips shorter than `orig_dur` must NOT fold bars 3..4 onto bar 2 (`R4-2`)!
    let mod_and_trim = r#"
bpm: 120
automix: off

kick = Drum(#kick, gain: 0.7)

#Intro 1bar {
    kick [X _ _ _]
}

module Act1 {
    lead = PolySynth(voices: 2, gain: 0.5)
    #Chorus 4bars {
        lead [C4:1bar | _:4 E4:12 | _:4 G4:12 | _:4 B4:12]
        lead.nudge(-0.25)
    }
}

use Act1

song {
    #Intro
    #Chorus
    Act1__lead 6 #Chorus dur: 3bars from: 1bar
    Act1__lead 9 #Chorus dur: 2bars from: 1bar loop: 1bar
}
"#;
    let res_mod = compile(mod_and_trim);
    assert!(res_mod.diagnostics.is_empty(), "{:?}", res_mod.diagnostics);
    let g_mod = res_mod.graph.expect("mod_and_trim graph");
    let lead_times: Vec<(f64, u64)> = g_mod
        .events
        .iter()
        .filter(|e| e.target_id.ends_with("lead") && e.event_type == "note_on")
        .map(|e| {
            (
                e.time_in_beats,
                e.params
                    .get("note")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0)
                    .round() as u64,
            )
        })
        .collect();
    // Full `#Chorus` (`beats 4..20`) MUST include its C4 (60) pickup at `3.75`:
    assert!(
        lead_times
            .iter()
            .any(|&(t, n)| (t - 3.75).abs() < 1.0e-3 && n == 60),
        "PascalCase module Act1 / #Chorus lost negative-nudged C4 pickup at beat 3.75: {lead_times:?}"
    );
    // Neither `6.1..9.1 (from: 1bar)` (`beats 20..32`) nor `9.1..11.1 (from: 1bar, loop: 1bar)` (`beats 32..40`, looping bar 2 `[4.0, 8.0)` with `E4=64` at `4.75`)
    // may resurrect bar 1 (`C4=60`) OR fold bars 3..4 (`G4=67` at `8.75`, `B4=71` at `12.75`) into `beats 32..40`!
    assert!(
        !lead_times.iter().any(|&(t, n)| t > 20.0 && n == 60),
        "Trimmed (from: 1bar) clip resurrected phantom bar-1 C4 pickup: {lead_times:?}"
    );
    assert!(
        !lead_times
            .iter()
            .any(|&(t, n)| t >= 32.0 && (n == 67 || n == 71)),
        "R4-2 regression: (from: 1bar, loop: 1bar) folded bars 3..4 (G4/B4) into bar-2 loop: {lead_times:?}"
    );
    assert_eq!(
        lead_times
            .iter()
            .filter(|&&(t, n)| t >= 32.0 && n == 64)
            .count(),
        2,
        "(from: 1bar, loop: 1bar) over 2 bars must play bar 2 (E4=64) exactly twice: {lead_times:?}"
    );
}

fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|&s| s * s).sum::<f32>() / (samples.len() as f32)).sqrt()
}

fn live_control_param(rt: &AudioRuntime, node_name: &str, param: &str) -> f32 {
    let id = *rt
        .name_to_node_id
        .get(node_name)
        .unwrap_or_else(|| panic!("missing live NodeId for `{node_name}`"));
    let dense = *rt
        .context
        .state
        .node_id_to_dense
        .get(&id)
        .unwrap_or_else(|| panic!("missing dense index for `{node_name}`"));
    let node = rt
        .context
        .state
        .nodes
        .get(dense)
        .and_then(Option::as_ref)
        .unwrap_or_else(|| panic!("missing GraphNode instance for `{node_name}`"));
    node.get_parameter(param)
        .and_then(|v| v.as_control())
        .unwrap_or(f32::NAN)
}

#[test]
fn test_f3_reordered_bare_intro_before_sung_verse_preserves_intro_and_lyrics() {
    let script = r#"
bpm: 120
automix: off
vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.02, gain: 0.85).pitch_lock(#melody, speed: 1.0)
#verse 1bar {
    vox [C4@0.9:8 G4@0.9:8] "one two"
}
#intro 1bar {
    vox [C4@0.9:8 E4@0.9:8]
}
song {
    #intro
    #verse
}
"#;
    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("reordered intro+verse graph");
    let vox_node = graph.nodes.get("vox").expect("vox node");
    let init_sample = vox_node
        .params
        .get("sample")
        .and_then(serde_json::Value::as_str)
        .expect("vox initial sample");
    assert!(
        init_sample.starts_with("@voice/")
            && !init_sample.contains("_sung_")
            && graph.sample_buffers.contains_key(init_sample),
        "vox must restore to a materialized non-sung @voice/ buffer, got {init_sample}"
    );
    let pl_ref_hz = graph
        .nodes
        .values()
        .find(|n| n.module_type == "PitchLock")
        .and_then(|n| n.params.get("reference_pitch"))
        .and_then(serde_json::Value::as_f64)
        .expect("PitchLock reference_pitch");
    assert!(
        pl_ref_hz > 100.0,
        "PitchLock reference_pitch must restore to initial Hz for #intro, got {pl_ref_hz}"
    );

    let mut rt = AudioRuntime::new(SR_HZ);
    rt.load_graph(graph, false);
    let (pcm_l, _) = rt.render_offline(4.0);
    let rms_intro = slice_rms(&pcm_l[(0.05 * SR_HZ) as usize..(1.85 * SR_HZ) as usize]);
    let rms_verse = slice_rms(&pcm_l[(2.10 * SR_HZ) as usize..(3.85 * SR_HZ) as usize]);
    assert!(
        rms_intro >= 0.01 && rms_verse >= 0.015,
        "Reordered #intro and #verse must both be audible: intro={rms_intro:.5}, verse={rms_verse:.5}"
    );

    let legato_script = r#"
bpm: 120
automix: off
vox = Voice(phrase: "hello world", voice: #nova, model: #formant, legato: true, bars: 1, gain: 0.85)
#verse 1bar {
    vox [C4@0.9:8 G4@0.9:8] "one two"
}
#intro 1bar {
    vox [C4@0.9:8 E4@0.9:8]
}
song {
    #intro
    #verse
}
"#;
    let leg_graph = compile(legato_script).graph.expect("legato restore graph");
    let leg_vox = leg_graph.nodes.get("vox").expect("legato vox node");
    assert_eq!(
        leg_vox
            .params
            .get("voice_phrase_legato")
            .and_then(serde_json::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        leg_vox
            .params
            .get("voice_syllables")
            .and_then(serde_json::Value::as_bool),
        Some(false)
    );
}

#[test]
fn test_f5_resample_idle_vocoder_voice_and_phrase_slice_clone_preserve_slices() {
    let script = r#"
bpm: 120
automix: off
car = PolySynth(waveform: #saw, voices: 4, gain: 0.9)
voc = Voice(voice: #robot, model: #formant, vibrato: 0.3, gain: 0.95)
    .vocoder(carrier: car, bands: 16, mix: 1.0)
bounced = Sample(resample(voc, dur: 1bar), gain: 0.9)
base_vox = Voice(phrase: "hello world", voice: #nova, model: #formant, bars: 1, slice: 8, gain: 0.85)
clone_vox = base_vox { voice: #echo, formant: +3semitones, vibrato: 0.2 }
line_vox = Voice(phrase: """
one two
three four
""", voice: #nova, model: #formant, bars: 2, slice: #line, gain: 0.85)
line_clone = line_vox { voice: #onyx }
#main 1bar {
    bounced [C4:1bar]
    clone_vox [0 1 2 3 4 5 6 7]/8
    line_clone [0:8 1:8]
}
song {
    #main
}
"#;
    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("vocoder resample + phrase clone graph");
    assert!(
        graph
            .nodes
            .values()
            .all(|n| !n.params.contains_key("__voice_vibrato_explicit")),
        "compiled graph leaked __voice_vibrato_explicit"
    );
    let bounced_buf = graph
        .sample_buffers
        .iter()
        .find(|(k, _)| k.starts_with("@resample/resample_"))
        .map(|(_, sb)| sb)
        .expect("bounced vocoder resample buffer");
    assert!(
        slice_rms(&bounced_buf.data) >= 0.01,
        "resample(voc, 1bar) with idle deferred Voice modulator must be audible"
    );

    let clone_node = graph.nodes.get("clone_vox").expect("clone_vox node");
    assert_eq!(
        clone_node
            .params
            .get("slice_count")
            .and_then(serde_json::Value::as_u64),
        Some(8),
        "Brace-override clone of Voice(phrase: \"hello world\", slice: 8) must keep slice_count == 8"
    );
    let clone_sample = clone_node
        .params
        .get("sample")
        .and_then(serde_json::Value::as_str)
        .expect("clone_vox sample key");
    assert_eq!(
        graph.sample_buffers[clone_sample].slices.len(),
        8,
        "Materialized clone_vox buffer must preserve 8 even phrase slices"
    );

    let line_sample = graph.nodes["line_clone"]
        .params
        .get("sample")
        .and_then(serde_json::Value::as_str)
        .expect("line_clone sample key");
    assert_eq!(graph.sample_buffers[line_sample].slices.len(), 2);
}

#[test]
fn test_f6_pitched_legato_late_bar_eighth_notes_seek_preserves_bar_window() {
    let script = r#"
bpm: 120
automix: off
vox = Voice(phrase: "hello world", voice: #nova, model: #formant, legato: true, bars: 1, gain: 0.85)
#bar 1bar {
    vox [C4 D4 E4 F4 G4 A4 B4 C5]/8
}
song {
    #bar
    #bar
}
"#;
    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let mut graph = res.graph.expect("pitched legato 8th-note graph");
    for ev in &mut graph.events {
        if ev.target_id == "vox" && ev.event_type == "note_on" {
            ev.params.insert(
                String::from("duration_beats"),
                serde_json::Value::from(0.45),
            );
        } else if ev.target_id == "vox" && ev.event_type == "note_off" {
            ev.time_in_beats -= 0.05;
        }
    }

    let mut rt_full = AudioRuntime::new(SR_HZ);
    rt_full.load_graph(graph.clone(), false);
    let (full_l, _) = rt_full.render_offline(4.0);
    let full_bar2 = &full_l[(2.08 * SR_HZ) as usize..(3.75 * SR_HZ) as usize];

    let mut rt_cold = AudioRuntime::new(SR_HZ);
    rt_cold.load_graph(graph.clone(), false);
    rt_cold.seek_to_beat(3.6);
    rt_cold.context.state.realtime_safety_checks = true;
    rt_cold.play();
    let frames = (2.2 * SR_HZ) as usize;
    let (mut cold_l, mut cold_r) = (vec![0.0_f32; frames], vec![0.0_f32; frames]);
    for pos in (0..frames).step_by(256) {
        let end = (pos + 256).min(frames);
        rt_cold.process(&mut cold_l[pos..end], &mut cold_r[pos..end]);
    }
    let cold_bar2 = &cold_l[(0.28 * SR_HZ) as usize..(1.95 * SR_HZ) as usize];
    let (corr_cold, _) = normalized_correlation(full_bar2, cold_bar2);
    assert!(
        slice_rms(cold_bar2) >= 0.01 && corr_cold >= 0.94,
        "Cold seek_to_beat(3.6) broke bar-2 legato trigger at 4.0: corr={corr_cold:.4}"
    );

    let mut rt_warm = AudioRuntime::new(SR_HZ);
    rt_warm.load_graph(graph, false);
    let (warm_l, _) = rt_warm.render_offline_window(3.6, 8.0, 0.0);
    let warm_bar2 = &warm_l[(0.28 * SR_HZ) as usize..(1.95 * SR_HZ) as usize];
    let (corr_warm, _) = normalized_correlation(full_bar2, warm_bar2);
    assert!(
        slice_rms(warm_bar2) >= 0.01 && corr_warm >= 0.94,
        "Warm seek to 3.6 suppressed bar-2 legato trigger at 4.0: corr={corr_warm:.4}"
    );
}

#[test]
fn test_f8_and_f9_entry_beat_pitch_lock_sync_and_immediate_exact_beat_morph() {
    let entry_script = r#"
bpm: 120
automix: off
vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.02, gain: 0.85)
    .pitch_lock(#melody, speed: 1.0)
#intro 1bar {
    vox [C4@0.9:8 E4@0.9:4 _:4]
}
#verse 1bar {
    vox [G4@0.9:1bar] "sing"
}
song {
    #intro
    #verse
    marker 2 "entry"
}
"#;
    let entry_res = compile(entry_script);
    assert!(
        entry_res.diagnostics.is_empty(),
        "{:?}",
        entry_res.diagnostics
    );
    let entry_graph = entry_res.graph.expect("entry_beat vocal graph");
    let pl_name = entry_graph
        .nodes
        .iter()
        .find_map(|(id, n)| (n.module_type == "PitchLock").then(|| id.clone()))
        .expect("downstream PitchLock node");

    let mut rt_entry = AudioRuntime::new(SR_HZ);
    rt_entry.load_graph(entry_graph, false);
    let synced_ref = live_control_param(&rt_entry, &pl_name, "reference_pitch");
    assert!(
        (synced_ref - (-1.0)).abs() < 1.0e-4,
        "load_graph at entry_beat=4.0 must sync PitchLock reference_pitch to -1.0, got {synced_ref}"
    );
    rt_entry.context.state.realtime_safety_checks = true;
    rt_entry.play();
    let entry_frames = (1.8 * SR_HZ) as usize;
    let (mut entry_l, mut entry_r) = (vec![0.0_f32; entry_frames], vec![0.0_f32; entry_frames]);
    rt_entry.process(&mut entry_l, &mut entry_r);
    assert!(slice_rms(&entry_l[(0.10 * SR_HZ) as usize..(1.70 * SR_HZ) as usize]) >= 0.015);

    let morph_script = r#"
bpm: 120
automix: off
kick = Drum(#kick, gain: 0.5)
vox = Voice(voice: #nova, model: #formant, vibrato: 0.0, breath: 0.02, gain: 0.85)
#intro 2bars {
    kick [X _ _ _ | X _ _ _]/4
}
#setup 1bar {
    vox [C4@0.9:1bar] "one"
}
#chorus 1bar {
    vox [G4@0.9:1bar] "shine"
}
song {
    #intro
    #setup
    #chorus
}
"#;
    let morph_res = compile(morph_script);
    assert!(
        morph_res.diagnostics.is_empty(),
        "{:?}",
        morph_res.diagnostics
    );
    let morph_graph = morph_res.graph.expect("morph graph");
    let mut rt_morph = AudioRuntime::new(SR_HZ);
    rt_morph.load_graph(morph_graph, false);
    rt_morph.play();
    let pre_n = (2.0 * SR_HZ) as usize;
    let (mut pre_l, mut pre_r) = (vec![0.0_f32; pre_n], vec![0.0_f32; pre_n]);
    rt_morph.process(&mut pre_l, &mut pre_r);
    rt_morph.next_event_idx = rt_morph
        .sorted_events
        .partition_point(|ev| ev.time_in_beats <= 4.0);

    let span = rt_morph
        .morph_to_section(
            "#chorus",
            LiveMorphOptions {
                morph_bars: 0.5,
                curve: MorphCurve::Linear,
                quantize_beats: 0.0,
            },
        )
        .expect("immediate exact-beat morph at 4.0");
    assert!((span.start_beat - 4.0).abs() < 1.0e-5);

    rt_morph.context.state.realtime_safety_checks = true;
    let post_n = (1.9 * SR_HZ) as usize;
    let (mut post_l, mut post_r) = (vec![0.0_f32; post_n], vec![0.0_f32; post_n]);
    rt_morph.process(&mut post_l, &mut post_r);
    let incoming_vox_rms = slice_rms(&post_l[(0.15 * SR_HZ) as usize..(1.80 * SR_HZ) as usize]);
    assert!(
        incoming_vox_rms >= 0.015,
        "Immediate morph_to_section(quantize_beats: 0.0) at beat 4.0 left incoming vocal silent: rms={incoming_vox_rms:.5}"
    );
}
