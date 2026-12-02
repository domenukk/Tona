//! Integration tests for `ML.49` (`harmony [...]` Single Source of Truth), `ML.50`
//! (`ProgressionLoopsInSection` & `BarLineMisplaced`), `ML.52` (`Voice` lyric lines,
//! `LyricCountMismatch`, `LyricWithoutVoice`, `vowel:`, `RemovedSpelling`, `ModelNotInstalled`),
//! and `ML.54` (`track (expr)` pattern value transforms).

use tonalang::{compile, runtime::AudioRuntime, types::constants::SEVERITY_ERROR};

#[test]
fn test_ml49_harmony_timeline_single_source_of_truth_and_consumers() {
    let script = r#"
bpm: 120
root: F
scale: #minor

pad   = Pad()
choir = Voice(vowel: #aah, voice: #choir).pitch_lock(mode: #chord)
bass  = Bass()
arp   = Pluck()

#chorus 4bars {
    harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]
    pad   harmony
    choir harmony
    bass.follow(harmony, [1 ~ _ 1  _ _ 5 _  1 ~ _ 1  _ _ b7 _])
    arp.arp(harmony, 1/16, mode: #up, octaves: 2)
}
"#;

    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}"
    );
    let graph = res.graph.expect("CompiledGraph should be present");

    // `harmony` must NEVER create a node in the audio graph.
    assert!(
        !graph.nodes.contains_key("harmony"),
        "Graph must not contain a 'harmony' node, found: {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );

    // Check `pad` scheduled chords across the 4 bars: Fm (65,68,72), Db (61,65,68), Ab (68,72,75), Eb (63,67,70)
    let mut pad_chords: Vec<(f64, Vec<u8>)> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "pad" && e.event_type == "play_chord")
        .map(|e| {
            let notes: Vec<u8> = e
                .params
                .get("notes")
                .and_then(|v| v.as_array())
                .expect("play_chord event must carry notes array")
                .iter()
                .filter_map(|x| x.as_f64().map(|n| n.round() as u8))
                .collect();
            (e.time_in_beats, notes)
        })
        .collect();
    pad_chords.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(pad_chords.len(), 4);
    assert_eq!(pad_chords[0], (0.0, vec![65, 68, 72])); // Fm
    assert_eq!(pad_chords[1], (4.0, vec![61, 65, 68])); // Db
    assert_eq!(pad_chords[2], (8.0, vec![68, 72, 75])); // Ab
    assert_eq!(pad_chords[3], (12.0, vec![63, 67, 70])); // Eb

    // Check `bass.follow(harmony, ...)` downbeat roots at beats 0, 4, 8, 12 -> F2(41), Db2(37), Ab2(44), Eb2(39)
    let bass_downbeats: Vec<u8> = [0.0_f64, 4.0, 8.0, 12.0]
        .into_iter()
        .map(|beat| {
            graph
                .events
                .iter()
                .find(|e| {
                    e.target_id == "bass"
                        && e.event_type == "note_on"
                        && (e.time_in_beats - beat).abs() < 1e-4
                })
                .and_then(|e| e.params.get("note")?.as_f64())
                .map(|n| n.round() as u8)
                .expect("Expected bass note on bar downbeat")
        })
        .collect();
    assert_eq!(bass_downbeats, vec![41, 37, 44, 39]);

    // Check `arp.arp(harmony, 1/16, mode: #up, octaves: 2)` schedules 64 16th-note events
    let arp_event_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "arp" && e.event_type == "note_on")
        .count();
    assert_eq!(arp_event_count, 64);
}

#[test]
fn test_ml49_harmony_is_not_a_track_and_length_mismatch_diagnostics() {
    let assign_res = compile(
        r#"bpm: 120
harmony = Saw()
"#,
    );
    assert!(
        assign_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("HarmonyIsNotATrack")),
        "Expected HarmonyIsNotATrack on `harmony = Saw()`, got: {:?}",
        assign_res.diagnostics
    );

    let fx_res = compile(
        r#"bpm: 120
harmony.reverb(0.4)
"#,
    );
    assert!(
        fx_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("HarmonyIsNotATrack")),
        "Expected HarmonyIsNotATrack on `harmony.reverb(0.4)`, got: {:?}",
        fx_res.diagnostics
    );

    let mix_res = compile(
        r#"bpm: 120
pad = Pad()
mix {
    harmony -3db
}
"#,
    );
    assert!(
        mix_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("HarmonyIsNotATrack")),
        "Expected HarmonyIsNotATrack on `mix {{ harmony ... }}`, got: {:?}",
        mix_res.diagnostics
    );

    let mismatch_res = compile(
        r#"bpm: 120
root: F
scale: #minor
pad = Pad()
#verse 4bars {
    harmony [i:1bar bVI:1bar bIII:1bar]
    pad harmony
}
"#,
    );
    assert!(
        mismatch_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("HarmonyLengthMismatch")),
        "Expected HarmonyLengthMismatch for 3-bar harmony in 4-bar section, got: {:?}",
        mismatch_res.diagnostics
    );
}

#[test]
fn test_ml50_bar_line_misplaced_and_progression_loops_in_section() {
    let valid_bars = compile(
        r#"bpm: 120
pad = Pad()
#verse 4bars {
    pad [Fm:1bar | Db:1bar | Ab:1bar | Eb:1bar]
}
"#,
    );
    let valid_errors: Vec<_> = valid_bars
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        valid_errors.is_empty(),
        "Expected 0 errors for 4-beat bars separated by `|`, got: {valid_errors:?}"
    );

    let bad_bars = compile(
        r#"bpm: 120
pad = Pad()
pad [C4:3beats | D4:1bar]
"#,
    );
    assert!(
        bad_bars
            .diagnostics
            .iter()
            .any(|d| d.message.contains("BarLineMisplaced")),
        "Expected BarLineMisplaced when a bar before `|` has 3 beats, got: {:?}",
        bad_bars.diagnostics
    );

    let looping_prog = compile(
        r#"bpm: 120
pad = Pad()
#verse 4bars {
    pad [Fm:1beat Db:1beat Ab:1beat Eb:1beat]
}
"#,
    );
    assert!(
        looping_prog
            .diagnostics
            .iter()
            .any(|d| d.message.contains("ProgressionLoopsInSection")),
        "Expected ProgressionLoopsInSection when 1-bar chord progression loops in 4-bar section without `* 4`, got: {:?}",
        looping_prog.diagnostics
    );
}

#[test]
fn test_ml52_voice_lyric_lines_sung_by_construction_and_diagnostics() {
    let valid_vocal = r#"
bpm: 120
root: F
scale: #minor

lead = Voice(voice: #nova, model: #formant)

#verse 1bar {
    lead [Ab3:2 C4:2 C4:2 Bb3:2  Ab3:2 F3:2 Ab3:4]
         "Walk-ing through the ne-on rain"
}
"#;
    let res = compile(valid_vocal);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 errors for matching 7-syllable 7-note Voice lyric line, got: {errors:?}"
    );
    let graph = res.graph.expect("Expected compiled graph");
    let mut runtime = AudioRuntime::new(44_100.0);
    runtime.load_graph(graph, false);
    let (left, _right) = runtime.render_offline(4.0);
    let rms =
        (left.iter().map(|&s| f64::from(s * s)).sum::<f64>() / (left.len().max(1) as f64)).sqrt();
    assert!(
        rms > 1e-3,
        "Expected audible sung vocal phrase, got RMS={rms}"
    );

    let mismatch_res = compile(
        r#"
bpm: 120
lead = Voice(voice: #nova)
#verse 1bar {
    lead [Ab3:2 C4:2 C4:2 Bb3:2  Ab3:2 F3:2 Ab3:4]
         "Walk-ing through the rain"
}
"#,
    );
    assert!(
        mismatch_res.diagnostics.iter().any(|d| d
            .message
            .contains("LyricCountMismatch: bar 1: 5 syllables, 7 notes")),
        "Expected `LyricCountMismatch: bar 1: 5 syllables, 7 notes`, got: {:?}",
        mismatch_res.diagnostics
    );

    let non_voice_res = compile(
        r#"
bpm: 120
lead = Saw()
#verse 1bar {
    lead [Ab3:2 C4:2 C4:2 Bb3:2  Ab3:2 F3:2 Ab3:4]
         "Walk-ing through the ne-on rain"
}
"#,
    );
    assert!(
        non_voice_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("LyricWithoutVoice")),
        "Expected `LyricWithoutVoice` when lyric line is attached to Saw(), got: {:?}",
        non_voice_res.diagnostics
    );

    let removed_tts = compile(
        r#"bpm: 120
vox = Voice(voice: #nova, model: #tts)
"#,
    );
    assert!(
        removed_tts
            .diagnostics
            .iter()
            .any(|d| d.message.contains("RemovedSpelling")),
        "Expected `RemovedSpelling` on `model: #tts`, got: {:?}",
        removed_tts.diagnostics
    );
}

#[test]
fn test_ml54_bare_track_parenthesized_pattern_value_transforms() {
    let script = r#"
bpm: 124
root: F
scale: #minor

lead = Lead()
hats = Drum(#hat_closed)

riff = [F3 Ab3 C4 Eb4]
fill_hat = [x x x x  x x x x  x x x x  x*2 x*2 x*2 x*2]

#drop 4bars {
    lead (riff + 1octave).reverse().every(4, riff.fast(2))
    hats fill_hat
}
"#;
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 errors for `lead (riff + 1octave).reverse().every(4, riff.fast(2))` and `hats fill_hat`, got: {errors:?}"
    );
    let graph = res.graph.expect("Expected compiled graph");
    let has_lead_events = graph
        .events
        .iter()
        .any(|e| e.target_id == "lead" && e.event_type == "note_on");
    let hat_event_count = graph
        .events
        .iter()
        .filter(|e| e.target_id == "hats" && e.event_type == "note_on")
        .count();
    assert!(
        has_lead_events,
        "Expected scheduled lead events from transformed pattern expression"
    );
    assert!(
        hat_event_count >= 20,
        "Expected scheduled hats events from `hats fill_hat`, got {hat_event_count}"
    );
}
