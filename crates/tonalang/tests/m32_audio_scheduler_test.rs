//! Comprehensive Gate R (Red-Before-Green) test suite for M3.2:
//! Wire `song { }` clips to real-time and offline audio schedulers
//! (`timeline.md` §2.2, `ML.10`, `TODO.md` M3.2).

use tonalang::{compile, runtime::AudioRuntime, types::constants::EVENT_NOTE_ON};

const SAMPLE_RATE: f32 = 44100.0;

fn max_amplitude(samples: &[f32]) -> f32 {
    let mut max_val = 0.0_f32;
    for &s in samples {
        let abs_val = s.abs();
        if abs_val > max_val {
            max_val = abs_val;
        }
    }
    max_val
}

#[test]
fn test_moving_kick_bar_1_to_bar_3_audio_and_events() {
    // 1. Kick placed at bar 1 (beats 0.0..8.0): plays during bars 1-2
    let script_bar1 = r"
bpm: 120
kick = Drum(#kick)
#verse 2bars {
    kick [X _ _ _  X _ _ _]
}
song {
    kick 1 #verse
}
";
    let res_b1 = compile(script_bar1);
    assert!(
        res_b1.diagnostics.is_empty(),
        "Bar 1 diagnostics: {:?}",
        res_b1.diagnostics
    );
    let graph_b1 = res_b1.graph.expect("Script bar 1 must compile");

    let count_b1_bars12 = graph_b1
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 8.0)
        .count();
    assert!(
        count_b1_bars12 > 0,
        "Kick at bar 1 must have note events during bars 1-2"
    );

    let mut rt_b1 = AudioRuntime::new(SAMPLE_RATE);
    rt_b1.load_graph(graph_b1, false);
    let (b1_l, b1_r) = rt_b1.render_offline(4.0); // 4.0s = 8 beats at 120 BPM
    assert!(
        max_amplitude(&b1_l) > 0.05,
        "Bar 1 kick must produce non-silent audio during bars 1-2"
    );
    assert!(
        max_amplitude(&b1_r) > 0.05,
        "Bar 1 kick must produce non-silent audio during bars 1-2"
    );

    // 2. Kick moved to bar 3 (beats 8.0..16.0): silence during bars 1-2, hits starting at bar 3
    let script_bar3 = r"
bpm: 120
kick = Drum(#kick)
#verse 2bars {
    kick [X _ _ _  X _ _ _]
}
song {
    kick 3 #verse dur: 2bars
}
";
    let res_b3 = compile(script_bar3);
    assert!(
        res_b3.diagnostics.is_empty(),
        "Bar 3 diagnostics: {:?}",
        res_b3.diagnostics
    );
    let graph_b3 = res_b3.graph.expect("Script bar 3 must compile");

    let count_b3_bars12 = graph_b3
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 8.0)
        .count();
    assert_eq!(
        count_b3_bars12, 0,
        "Kick moved to bar 3 must produce 0 events during bars 1-2"
    );

    let count_b3_bars34 = graph_b3
        .events
        .iter()
        .filter(|e| {
            e.target_id == "kick"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 8.0
                && e.time_in_beats < 16.0
        })
        .count();
    assert!(
        count_b3_bars34 > 0,
        "Kick moved to bar 3 must produce note hits starting at bar 3"
    );

    let mut rt_b3 = AudioRuntime::new(SAMPLE_RATE);
    rt_b3.load_graph(graph_b3, false);
    let (b3_l, b3_r) = rt_b3.render_offline(8.0); // 8.0s = 16 beats at 120 BPM
    let split_frame = (4.0 * SAMPLE_RATE) as usize;

    let max_bars12_l = max_amplitude(&b3_l[..split_frame]);
    let max_bars12_r = max_amplitude(&b3_r[..split_frame]);
    assert_eq!(
        max_bars12_l, 0.0,
        "Bars 1-2 left channel must be completely silent on kick"
    );
    assert_eq!(
        max_bars12_r, 0.0,
        "Bars 1-2 right channel must be completely silent on kick"
    );

    let max_bars34_l = max_amplitude(&b3_l[split_frame..]);
    let max_bars34_r = max_amplitude(&b3_r[split_frame..]);
    assert!(
        max_bars34_l > 0.05,
        "Bars 3-4 left channel must produce kick audio: got {max_bars34_l}"
    );
    assert!(
        max_bars34_r > 0.05,
        "Bars 3-4 right channel must produce kick audio: got {max_bars34_r}"
    );
}

#[test]
fn test_moving_kick_with_section_rest_audio_and_events() {
    let script = r"
bpm: 120
kick  = Drum(#kick)
snare = Drum(#snare)
#verse 2bars {
    kick  [X _ _ _  X _ _ _]
    snare [_ _ X _  _ _ X _]
}
song {
    #verse
    kick 1 _
    kick 3 #verse dur: 2bars
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Must compile graph");

    // Kick must be completely silent in bars 1-2 (beats 0.0..8.0) due to rest override
    let count_kick_bars12 = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 8.0)
        .count();
    assert_eq!(
        count_kick_bars12, 0,
        "Kick must have 0 events in bars 1-2 when rested"
    );

    // Kick must have hits starting at bar 3 (beats 8.0..16.0)
    let count_kick_bars34 = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "kick" && e.event_type == EVENT_NOTE_ON && e.time_in_beats >= 8.0
        })
        .count();
    assert!(
        count_kick_bars34 > 0,
        "Kick must have hits starting at bar 3"
    );

    // Snare must continue to play in bars 1-2
    let count_snare_bars12 = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "snare" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 8.0
        })
        .count();
    assert!(
        count_snare_bars12 > 0,
        "Snare must continue playing in bars 1-2"
    );

    // Assert zero MIDI 60 placeholder notes anywhere in the compiled graph
    let midi_60_count = graph
        .events
        .iter()
        .filter(|e| {
            e.params.get("note").and_then(|v| v.as_i64()) == Some(60)
                || e.params
                    .get("freq")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|f| (f - 261.63).abs() < 0.1)
        })
        .count();
    assert_eq!(
        midi_60_count, 0,
        "Must never inject MIDI 60 placeholder notes"
    );
}

#[test]
fn test_trim_clip_dur_affects_only_target_events_and_no_midi_60() {
    let script = r"
bpm: 120
kick = Drum(#kick)
#verse 2bars {
    kick [X _ _ _  X _ _ _]
}
song {
    kick 1 #verse dur: 1bar
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Must compile graph");

    // Clip trimmed to 1 bar (beats 0.0..4.0): notes only within [0.0, 4.0)
    let count_in_dur = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 4.0)
        .count();
    let count_after_dur = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "kick" && e.event_type == EVENT_NOTE_ON && e.time_in_beats >= 4.0
        })
        .count();

    assert!(
        count_in_dur > 0,
        "Kick must play during trimmed duration [0.0, 4.0)"
    );
    assert_eq!(
        count_after_dur, 0,
        "Kick must be silent past trimmed duration [4.0, 8.0)"
    );

    // Offline audio rendering verification of trimming
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(graph.clone(), false);
    let (rendered_l, rendered_r) = rt.render_offline(8.0);
    let bar1_frame = (2.0 * SAMPLE_RATE) as usize; // 2.0s = 4 beats = 1 bar at 120 BPM
    let bar3_frame = (4.0 * SAMPLE_RATE) as usize; // 4.0s = 8 beats = 2 bars at 120 BPM

    assert!(
        max_amplitude(&rendered_l[..bar1_frame]) > 0.05,
        "Bar 1 must produce audio"
    );
    // After voice decay of the last hit at beat 3 (1.5s), bars 3-4 (4.0s..8.0s) must be silent (< -80dB)
    assert!(
        max_amplitude(&rendered_l[bar3_frame..]) < 1e-4,
        "Bars 3-4 must be silent after trim"
    );
    assert!(
        max_amplitude(&rendered_r[bar3_frame..]) < 1e-4,
        "Bars 3-4 right channel must be silent after trim"
    );

    // Zero MIDI 60 placeholder notes
    for e in &graph.events {
        assert_ne!(e.params.get("note").and_then(|v| v.as_i64()), Some(60));
    }
}

#[test]
fn test_mute_clip_silences_only_target_events_and_no_midi_60() {
    let script = r"
bpm: 120
kick  = Drum(#kick)
snare = Drum(#snare)
#verse 2bars {
    kick  [X _ _ _  X _ _ _]
    snare [_ _ X _  _ _ X _]
}
song {
    kick  1 #verse mute
    snare 1 #verse
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Must compile graph");

    let count_kick = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON)
        .count();
    let count_snare = graph
        .events
        .iter()
        .filter(|e| e.target_id == "snare" && e.event_type == EVENT_NOTE_ON)
        .count();

    assert_eq!(
        count_kick, 0,
        "Muted kick clip must produce 0 note_on events"
    );
    assert!(
        count_snare > 0,
        "Unmuted snare clip must produce note_on events"
    );

    // Assert zero MIDI 60 placeholder notes anywhere in the graph
    for e in &graph.events {
        assert_ne!(e.params.get("note").and_then(|v| v.as_i64()), Some(60));
    }
}

#[test]
fn test_empty_clip_window_produces_zero_midi_60_placeholder_notes() {
    let script = r"
bpm: 120
kick = Drum(#kick)
#empty 2bars {
    kick [_ _ _ _  _ _ _ _]
}
song {
    kick 1 #empty dur: 2bars
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Must compile graph");

    let count_kick = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .count();
    assert_eq!(
        count_kick, 0,
        "Empty clip window must produce 0 events on kick"
    );

    // Verify zero events have note == 60 or freq == 261.63
    let midi_60_blips = graph
        .events
        .iter()
        .filter(|e| {
            e.params.get("note").and_then(|v| v.as_i64()) == Some(60)
                || e.params
                    .get("freq")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|f| (f - 261.63).abs() < 0.1)
        })
        .count();
    assert_eq!(
        midi_60_blips, 0,
        "Zero MIDI 60 placeholder notes must be produced for empty clip"
    );
}

#[test]
fn test_legacy_clip_methods_produce_clean_warnings_and_no_midi_60() {
    let script = r"
bpm: 120
kick = Drum(#kick)
kick.clip(at: 0.0, dur: 4.0)
kick.clip_slip(offset: 0.5)
kick.clip_fade(in: 0.1, out: 0.1)
kick.clip_gain(db: -3.0)
kick.clip_mute(muted: true)
";
    let res = compile(script);
    // Removed .clip* calls emit RemovedSpelling errors per SPEC.md Appendix B (ML.69b)
    let removed_count = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == "error"
                && d.code == Some(tonalang::DiagnosticCode::RemovedSpelling)
                && d.message.contains(".clip")
        })
        .count();
    assert_eq!(
        removed_count, 5,
        "Expected 5 RemovedSpelling diagnostics for 5 removed .clip* calls, got: {:?}",
        res.diagnostics
    );
    assert!(
        res.graph.is_none(),
        "Removed .clip* calls must reject compilation without emitting a graph"
    );

    let prog = tonalang::parse_script(script).expect("parse legacy .clip* AST");
    let mut eval = tonalang::evaluator::Evaluator::new();
    let graph = eval.compile(&prog);
    assert!(
        graph.events.is_empty(),
        "Dead legacy clip calls must not inject fake events"
    );

    // Verify kick node parameters are not corrupted with unused clip_* keys
    let kick_node = graph.nodes.get("kick").expect("kick node must exist");
    assert!(!kick_node.params.contains_key("clip_at"));
    assert!(!kick_node.params.contains_key("clip_dur"));
    assert!(!kick_node.params.contains_key("clip_gain_db"));
    assert!(!kick_node.params.contains_key("clip_muted"));
    assert!(!kick_node.params.contains_key("clip_offset"));
}
