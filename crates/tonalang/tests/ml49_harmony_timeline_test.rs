//! Integration and unit tests for `M15.1` (`ML.49`) and `ML.50`:
//! - `HarmonyTimeline` & `HarmonyChordSpan` SSOT in `tonalang::theory`
//! - `resolve_harmony_symbol` & `resolve_chord_degree` (`1`, `3`, `5`, `7`, `b7`, `9`, `11`, `13`, `+1`, `-1`, etc.)
//! - `harmony [...]` top-level, section-override, and `< #base` section inheritance
//! - `track harmony` (`pad harmony`, `choir harmony`), `.follow(harmony, [...])`, `.arp(harmony, ...)`, `.pitch_lock(#chord | #scale)`
//! - `HarmonyIsNotATrack`, `HarmonyLengthMismatch`, and `ProgressionLoopsInSection` diagnostics

use tonalang::{
    compile,
    theory::{
        HarmonyChordSpan, HarmonyTimeline, infer_cluster_root_pc, resolve_chord_degree,
        resolve_harmony_symbol,
    },
    types::{DiagnosticCode, constants::SEVERITY_ERROR},
};

#[test]
fn test_theory_harmony_timeline_and_chord_degree_resolution() {
    // 1. Chord symbols, inversions (`Cm9^1`), and slash chords (`Abmaj7/C`)
    let (fm_pc, fm_notes) = resolve_harmony_symbol("Fm", "F3", "minor").expect("Fm resolves");
    assert_eq!(fm_pc, 5); // F
    assert_eq!(fm_notes, vec![65, 68, 72]);

    let (db_pc, db_notes) =
        resolve_harmony_symbol("Dbmaj7", "F3", "minor").expect("Dbmaj7 resolves");
    assert_eq!(db_pc, 1); // Db
    assert_eq!(db_notes, vec![61, 65, 68, 72]);

    let (cm9_pc, cm9_inv1) =
        resolve_harmony_symbol("Cm9^1", "C3", "minor").expect("Cm9^1 resolves");
    assert_eq!(cm9_pc, 0); // C root preserved under inversion
    assert_eq!(cm9_inv1[0], 63); // Eb4 in bass (first inversion)
    assert!(cm9_inv1.contains(&72)); // C5 raised an octave

    let (slash_pc, slash_notes) =
        resolve_harmony_symbol("Abmaj7/C", "F3", "minor").expect("Abmaj7/C resolves");
    assert_eq!(slash_pc, 8); // Ab harmonic root
    assert_eq!(slash_notes[0] % 12, 0); // C in the bass

    // 2. Roman numerals in F minor (`i`, `bVI`, `bIII`, `bVII`, `iv`, `V7`)
    let (i_pc, i_notes) = resolve_harmony_symbol("i", "F3", "minor").expect("i resolves");
    let (bvi_pc, bvi_notes) = resolve_harmony_symbol("bVI", "F3", "minor").expect("bVI resolves");
    let (biii_pc, biii_notes) =
        resolve_harmony_symbol("bIII", "F3", "minor").expect("bIII resolves");
    let (bvii_pc, bvii_notes) =
        resolve_harmony_symbol("bVII", "F3", "minor").expect("bVII resolves");
    let (iv_pc, _) = resolve_harmony_symbol("iv", "F3", "minor").expect("iv resolves");
    let (v7_pc, v7_notes) = resolve_harmony_symbol("V7", "F3", "minor").expect("V7 resolves");

    assert_eq!((i_pc, i_notes), (5, vec![65, 68, 72]));
    assert_eq!((bvi_pc, bvi_notes), (1, vec![61, 65, 68]));
    assert_eq!((biii_pc, biii_notes), (8, vec![68, 72, 75]));
    assert_eq!((bvii_pc, bvii_notes), (3, vec![63, 67, 70]));
    assert_eq!(iv_pc, 10); // Bb
    assert_eq!(v7_pc, 0); // C7
    assert_eq!(v7_notes, vec![60, 64, 67, 70]);

    // 3. Cluster root inference `<C3 Eb3 G3>`
    assert_eq!(infer_cluster_root_pc(&[48, 51, 55]), 0);

    // 4. `HarmonyTimeline::chord_at_beat` and `resolve_chord_degree`
    let timeline = HarmonyTimeline {
        spans: vec![
            HarmonyChordSpan {
                start_beat: 0.0,
                end_beat: 4.0,
                root_pc: 5,
                midi_notes: vec![65, 68, 72],
                symbol: "Fm".to_string(),
            },
            HarmonyChordSpan {
                start_beat: 4.0,
                end_beat: 8.0,
                root_pc: 1,
                midi_notes: vec![61, 65, 68, 72],
                symbol: "Dbmaj7".to_string(),
            },
        ],
        length_beats: 8.0,
        explicit_repeat: None,
    };

    let c0 = timeline.chord_at_beat(1.5).expect("chord at beat 1.5");
    assert_eq!(c0.symbol, "Fm");
    let c1 = timeline.chord_at_beat(5.25).expect("chord at beat 5.25");
    assert_eq!(c1.symbol, "Dbmaj7");

    // In octave 2 (target_octave_midi = 36): Fm root = F2 (41), 3rd = Ab2 (44), 5th = C3 (48), b7 = Eb3 (51), 9 = G3 (55)
    assert_eq!(resolve_chord_degree(c0, "1", None, 36), Some(41));
    assert_eq!(resolve_chord_degree(c0, "3", None, 36), Some(44));
    assert_eq!(resolve_chord_degree(c0, "5", None, 36), Some(48));
    assert_eq!(resolve_chord_degree(c0, "b7", None, 36), Some(51));
    assert_eq!(resolve_chord_degree(c0, "9", None, 36), Some(55));
    assert_eq!(resolve_chord_degree(c0, "11", None, 36), Some(58));
    assert_eq!(resolve_chord_degree(c0, "13", None, 36), Some(62));

    // Dbmaj7 in octave 2: root = Db2 (37), 3rd = F2 (41), 5th = Ab2 (44), 7th = C3 (48)
    assert_eq!(resolve_chord_degree(c1, "1", None, 36), Some(37));
    assert_eq!(resolve_chord_degree(c1, "3", None, 36), Some(41));
    assert_eq!(resolve_chord_degree(c1, "5", None, 36), Some(44));
    assert_eq!(resolve_chord_degree(c1, "7", None, 36), Some(48));

    // Signed chord-tone walks (`+1`, `-1`, `+2`, `-2`) on Fm (pitch classes F=5, Ab=8, C=0)
    let walk_up1 = resolve_chord_degree(c0, "+1", Some(41), 36); // from F2(41) -> Ab2(44)
    assert_eq!(walk_up1, Some(44));
    let walk_up2 = resolve_chord_degree(c0, "+1", walk_up1, 36); // from Ab2(44) -> C3(48)
    assert_eq!(walk_up2, Some(48));
    let walk_down1 = resolve_chord_degree(c0, "-1", walk_up2, 36); // from C3(48) -> Ab2(44)
    assert_eq!(walk_down1, Some(44));
    let walk_up_two = resolve_chord_degree(c0, "+2", Some(41), 36); // from F2(41) -> C3(48)
    assert_eq!(walk_up_two, Some(48));
}

#[test]
fn test_ml49_song_and_section_harmony_inheritance_and_override() {
    let script = r#"
bpm: 124
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]

bass  = Saw(cutoff: 320hz, decay: 200ms)
pad   = Saw(voices: 6, attack: 40ms, release: 400ms)
arp   = Pulse(decay: 160ms).delay(time: 3/16, mix: 0.2)
choir = Voice(voice: #choir, vowel: #ooh).pitch_lock(#chord, spread: 0.6)

#verse 4bars {
    pad   harmony
    choir harmony
    bass.follow(harmony, [1 ~ _ 1  _ _ 5 _  1 ~ _ 1  _ _ b7 _])
    arp.arp(harmony, 1/16, mode: #up, octaves: 2)
}

#chorus 4bars < #verse {
}

#bridge 4bars {
    harmony [iv:2bars  V7:2bars]
    pad   harmony
    bass.follow(harmony, [1 ~ ~ ~  _ _ 1 _  5 ~ ~ ~  _ _ 1 _])
}
"#;

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics on SPEC §7 song, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    assert!(!graph.nodes.contains_key("harmony"));

    // `#verse` (beats 0..16) and `#chorus < #verse` (beats 16..32) play Fm, Db, Ab, Eb;
    // `#bridge` (beats 32..48) overrides harmony with iv (Bbm: 70,73,77) and V7 (C7: 60,64,67,70).
    let bridge_pad: Vec<(f64, Vec<u8>)> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "pad" && e.event_type == "play_chord" && e.time_in_beats >= 32.0)
        .map(|e| {
            let notes: Vec<u8> = e.params["notes"]
                .as_array()
                .expect("notes array")
                .iter()
                .filter_map(|v| v.as_f64().map(|n| n.round() as u8))
                .collect();
            (e.time_in_beats, notes)
        })
        .collect();
    assert_eq!(bridge_pad.len(), 2);
    assert_eq!(bridge_pad[0], (32.0, vec![70, 73, 77])); // iv = Bbm
    assert_eq!(bridge_pad[1], (40.0, vec![60, 64, 67, 70])); // V7 = C7

    // Check PitchLock node received play_chord events
    let pl_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id.contains("pitch_lock") && e.event_type == "play_chord")
        .collect();
    assert!(
        pl_events.len() >= 4,
        "Expected PitchLock node to receive chord events from harmony, got {}",
        pl_events.len()
    );
}

#[test]
fn test_ml49_harmony_diagnostics_and_explicit_repeat() {
    // 1. Explicit `* 2` repeat on a 2-bar harmony inside a 4-bar section is valid
    let valid_repeat = compile(
        r#"
bpm: 120
root: F3
scale: #minor
pad = Saw()
#verse 4bars {
    harmony [i:1bar  bVI:1bar] * 2
    pad harmony
}
"#,
    );
    let errors: Vec<_> = valid_repeat
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 errors when `harmony [i:1bar bVI:1bar] * 2` fills 4bars, got: {errors:?}"
    );

    // 2. Without `* 2`, a 2-bar harmony inside a 4-bar section emits `HarmonyLengthMismatch`
    let missing_repeat = compile(
        r#"
bpm: 120
root: F3
scale: #minor
pad = Saw()
#verse 4bars {
    harmony [i:1bar  bVI:1bar]
    pad harmony
}
"#,
    );
    assert!(
        missing_repeat
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::HarmonyLengthMismatch)),
        "Expected DiagnosticCode::HarmonyLengthMismatch when `* 2` is omitted, got: {:?}",
        missing_repeat.diagnostics
    );

    // 3. `HarmonyIsNotATrack` on declaration, assignment, pipe, mix, and method call
    for snippet in [
        "bpm: 120\nharmony = Saw()\n",
        "bpm: 120\nbus = Bus()\nharmony > bus\n",
        "bpm: 120\nharmony.reverb(0.2)\n",
        "bpm: 120\npad = Saw()\nmix {\n    harmony -3db\n}\n",
    ] {
        let res = compile(snippet);
        assert!(
            res.diagnostics
                .iter()
                .any(|d| d.code == Some(DiagnosticCode::HarmonyIsNotATrack)),
            "Expected DiagnosticCode::HarmonyIsNotATrack for `{snippet}`, got: {:?}",
            res.diagnostics
        );
    }

    // 4. `ProgressionLoopsInSection` on chord progression shorter than section without `* n`
    let looping_chords = compile(
        r#"
bpm: 120
pad = Saw()
#verse 4bars {
    pad [Fm:1bar  Db:1bar]
}
"#,
    );
    assert!(
        looping_chords
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::ProgressionLoopsInSection)),
        "Expected DiagnosticCode::ProgressionLoopsInSection, got: {:?}",
        looping_chords.diagnostics
    );

    let explicit_chords = compile(
        r#"
bpm: 120
pad = Saw()
#verse 4bars {
    pad [Fm:1beat  Db:1beat  Ab:1beat  Eb:1beat] * 4
}
"#,
    );
    let explicit_errors: Vec<_> = explicit_chords
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        explicit_errors.is_empty(),
        "Expected 0 errors when `* 4` is written out, got: {explicit_errors:?}"
    );
}

/// A song-long top-level `harmony [...] * N` must be read through the current section's window:
/// `pad harmony` inside a 4-bar section at song beat 32 plays only the 4 chords of beats 32..48,
/// and never schedules the remaining song-long progression past the section (which used to
/// stretch an 80-bar song to 156 bars).
#[test]
fn test_track_harmony_reads_song_long_harmony_through_section_window() {
    const BEATS_PER_SECTION: f64 = 16.0;
    const SECTION_COUNT: f64 = 3.0;
    const PAD_SECTION_START_BEAT: f64 = 32.0;
    const CHORD_SPAN_BEATS: f64 = 4.0;

    let res = compile(
        r#"
bpm: 138
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar] * 3
kick = Drum(#kick)
pad = PolySynth(waveform: #pad)
#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
#groove 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
#breakdown 4bars {
    pad harmony
}
"#,
    );
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Expected 0 errors, got: {errors:?}");
    let graph = res.graph.expect("compiled graph");

    let pad_chords: Vec<(f64, f64, Vec<u8>)> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "pad" && e.event_type == "play_chord")
        .map(|e| {
            let notes: Vec<u8> = e.params["notes"]
                .as_array()
                .expect("notes array")
                .iter()
                .filter_map(|v| v.as_f64().map(|n| n.round() as u8))
                .collect();
            let duration = e.params["duration_beats"].as_f64().expect("duration_beats");
            (e.time_in_beats, duration, notes)
        })
        .collect();

    assert_eq!(
        pad_chords,
        vec![
            (PAD_SECTION_START_BEAT, CHORD_SPAN_BEATS, vec![65, 68, 72]), // i = Fm
            (
                PAD_SECTION_START_BEAT + 4.0,
                CHORD_SPAN_BEATS,
                vec![61, 65, 68]
            ), // bVI = Db
            (
                PAD_SECTION_START_BEAT + 8.0,
                CHORD_SPAN_BEATS,
                vec![68, 72, 75]
            ), // bIII = Ab
            (
                PAD_SECTION_START_BEAT + 12.0,
                CHORD_SPAN_BEATS,
                vec![63, 67, 70]
            ), // bVII = Eb
        ],
        "`pad harmony` must play exactly the section's slice of the song harmony"
    );
    let last_event_beat = graph
        .events
        .iter()
        .map(|e| e.time_in_beats)
        .fold(0.0_f64, f64::max);
    assert!(
        last_event_beat < BEATS_PER_SECTION * SECTION_COUNT,
        "No event may be scheduled past the song end, last event at beat {last_event_beat}"
    );
}

#[test]
fn test_multi_hop_section_inheritance_preserves_ancestors_and_overrides() {
    let res = compile(
        r#"
bpm: 138
root: F3
scale: #minor
kick = Drum(#kick)
acid = Saw()
pad = PolySynth(waveform: #pad)
vox = Sine()

#drop 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    acid [F2 _ _ _  F2 _ _ _  F2 _ _ _  F2 _ _ _]
}
#drop_2 4bars < #drop {
    pad [F3 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
#final_drop 4bars < #drop_2 {
    acid [C3 _ _ _  C3 _ _ _  C3 _ _ _  C3 _ _ _]
}
#final_vox 4bars < #final_drop {
    vox [F4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
"#,
    );
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "Expected 0 errors, got: {errors:?}");
    let graph = res.graph.expect("compiled graph");

    // `#final_vox` runs on beats 48..64 and must inherit `kick` from `#drop`, `pad` from `#drop_2`,
    // overridden `acid` (C3 = 48) from `#final_drop`, and add `vox` (F4 = 65).
    let final_vox_events: Vec<&tonalang::types::ScheduledEvent> = graph
        .events
        .iter()
        .filter(|e| e.time_in_beats >= 48.0 && e.time_in_beats < 64.0 && e.event_type == "note_on")
        .collect();
    assert!(
        final_vox_events.iter().any(|e| e.target_id == "kick"),
        "Expected `#final_vox` to inherit `kick` from ancestor `#drop`"
    );
    assert!(
        final_vox_events.iter().any(|e| e.target_id == "pad"),
        "Expected `#final_vox` to inherit `pad` from ancestor `#drop_2`"
    );
    assert!(
        final_vox_events.iter().any(|e| e.target_id == "vox"),
        "Expected `#final_vox` to include its own `vox` events"
    );
    let acid_notes: Vec<u8> = final_vox_events
        .iter()
        .filter(|e| e.target_id == "acid")
        .filter_map(|e| {
            e.params
                .get("note")
                .and_then(|v| v.as_f64())
                .map(|n| n.round() as u8)
        })
        .collect();
    assert!(
        !acid_notes.is_empty() && acid_notes.iter().all(|&n| n == 48),
        "Expected `#final_vox` to inherit overridden `acid` (C3=48) from `#final_drop`, got {acid_notes:?}"
    );
}
