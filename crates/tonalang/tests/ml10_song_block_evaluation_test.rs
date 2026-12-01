//! Comprehensive test suite for ML.10:
//! Authoritative `song { }` timeline arrangement evaluation into audio/video clip schedule
//! (`SPEC.md` §13, `TODO_TONALANG.md` §ML.10).

use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::constants::{EVENT_AUTOMATE, EVENT_NOTE_ON},
};

const SPEC_EXAMPLE_1: &str = r#"// Night Drive — synthwave, 100 BPM, D minor
bpm: 100
root: D2
scale: #minor
groove: #outrun
kick  = Drum(#kick, punch: 0.8).tape(0.2)
snare = Drum(#snare, tone: 0.4).reverb(mix: 0.25)
hats  = Drum(#hat_closed, decay: 50ms)
bass  = Saw(cutoff: 300hz, decay: 180ms, glide: 30ms)
pad   = PolySynth(waveform: #pad, voices: 8, attack: 400ms, release: 1.5s).chorus(mix: 0.4)
lead  = Pulse(attack: 5ms, release: 300ms).lpf(2khz, res: 0.3).delay(time: 3/16, feedback: 0.4, mix: 0.3).reverb(mix: 0.2)
drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14db)
space = Bus().reverb(room: 0.9)
kick.duck(bass, pad, amount: 0.7, release: 120ms)

mix {
    drums  -1db
    bass   -4db
    pad    -10db  space: -8db
    lead   -6db   space: -14db  color: #magenta
    space  -6db
}
#intro 8bars {
    pad  [Dm9:2bars  Bbmaj7:2bars  Gm9:2bars  A7sus4:2bars]
    pad.cutoff 600hz -> 3khz over 8bars
}
#verse 16bars {
    kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats  [x x x x  x x x x  x x x x  x x x x?]
    bass  [D2 _ D3 _  D2 _ D3 _  Bb1 _ Bb2 _  C2 _ C3 _]
    pad   [Dm9:2bars  Bbmaj7:2bars  Gm9:2bars  A7sus4:2bars]
}
#chorus 16bars < #verse {
    lead [A4 ~ ~ ~  F4 ~ G4 ~  A4 ~ C5 ~  A4 ~ ~ _
          G4 ~ ~ ~  E4 ~ F4 ~  G4 ~ A4 ~  E4 ~ ~ _]
    last(1bar) { snare [x x x x  x x x x  X X X X  X X X X] }
}
#break 8bars {
    pad  [Gm9:4bars  A7sus4:4bars]
    lead [D5:4bars  E5:4bars]
}
#outro 8bars < #intro {
    pad.cutoff 3khz -> 400hz over 8bars
}
song {
    #intro
    #verse
    #chorus x2
    #break
    #chorus  morph: 2bars
    #outro
    marker 57 "Last chorus"
    loop 25..41
    lead   41  #chorus  dur: 8bars  fade_out: 1beat
    hats   49  _
    lead.delay.mix  49: 0.3  57: 0.6  57.3: 0.3 #step
}
"#;

#[test]
fn test_spec_example_1_hats_silence_at_bar_49() {
    let res = compile(SPEC_EXAMPLE_1);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("SPEC_EXAMPLE_1 must compile into a graph");

    // Bar 49 in 4/4 meter is beats [192.0, 196.0).
    // hats 49 _ must create an authoritative rest on hats for that 1 bar.
    let has_hats_b48 = graph.events.iter().any(|e| {
        e.target_id == "hats"
            && e.event_type == EVENT_NOTE_ON
            && e.time_in_beats >= 188.0
            && e.time_in_beats < 192.0
    });
    let count_hats_b49 = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "hats"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 192.0
                && e.time_in_beats < 196.0
        })
        .count();

    assert!(has_hats_b48, "hats must play at bar 48 before the rest row");
    assert_eq!(
        count_hats_b49, 0,
        "hats 49 _ must produce total silence on hats at bar 49"
    );

    // hats remains silent for the remainder of chorus 2 (bars 49..57)
    let count_hats_b50_56 = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "hats"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 196.0
                && e.time_in_beats < 224.0
        })
        .count();
    assert_eq!(
        count_hats_b50_56, 0,
        "hats 49 _ must cover the remainder of chorus 2"
    );

    // hats resumes at bar 65 when #chorus morph: 2.bars plays (bar 65 = beat 256)
    let has_hats_b65 = graph.events.iter().any(|e| {
        e.target_id == "hats"
            && e.event_type == EVENT_NOTE_ON
            && e.time_in_beats >= 256.0
            && e.time_in_beats < 260.0
    });
    assert!(
        has_hats_b65,
        "hats must resume at bar 65 in subsequent chorus"
    );
}

#[test]
fn test_spec_example_1_lead_trim_and_fade_out() {
    let res = compile(SPEC_EXAMPLE_1);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("SPEC_EXAMPLE_1 must compile into a graph");

    // In SPEC_EXAMPLE_1:
    // #chorus x2 starts at bar 25 (beat 96.0):
    // - Chorus 1: bars 25..41 (beats 96.0..160.0)
    // - Chorus 2: bars 41..57 (beats 160.0..224.0)
    // lead 41 #chorus dur: 8.bars fade_out: 1.beat
    // overrides lead in chorus 2 to only play for 8 bars: [160.0, 192.0).
    let has_lead_in_dur = graph.events.iter().any(|e| {
        e.target_id == "lead"
            && e.event_type == EVENT_NOTE_ON
            && e.time_in_beats >= 160.0
            && e.time_in_beats < 192.0
    });
    let count_lead_after_dur = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 192.0
                && e.time_in_beats < 224.0
        })
        .count();

    assert!(
        has_lead_in_dur,
        "lead must play during trimmed 8 bars of chorus 2"
    );
    assert_eq!(
        count_lead_after_dur, 0,
        "lead must be trimmed to 8.bars with silence in remaining 8 bars [192.0, 224.0) of chorus 2"
    );

    // fade_out: 1.beat on a clip ending at 192.0 must schedule a gain ramp from 191.0 to 192.0
    let has_lead_fade = graph.events.iter().any(|e| {
        e.target_id == "lead"
            && e.event_type == EVENT_AUTOMATE
            && e.params.get("parameter").and_then(|v| v.as_str()) == Some("gain")
            && e.time_in_beats >= 190.9
            && e.time_in_beats <= 192.1
    });

    assert!(
        has_lead_fade,
        "lead fade_out: 1.beat must produce gain automation envelope at clip boundary"
    );
}

#[test]
fn test_clip_gain_attenuates_only_clip_not_track() {
    let script = r"
bpm: 120
lead = Saw()
#sec 4bars {
    lead [C4 D4 E4 G4]
}
song {
    lead 1 #sec gain: -6db
    lead 5 #sec
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph must compile");

    // Clip 1 is bars 1..5: beats 0.0..16.0
    let clip1_notes: Vec<_> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 16.0
        })
        .collect();

    // Clip 2 is bars 5..9: beats 16.0..32.0
    let clip2_notes: Vec<_> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead" && e.event_type == EVENT_NOTE_ON && e.time_in_beats >= 16.0
        })
        .collect();

    assert!(!clip1_notes.is_empty(), "Clip 1 must have note events");
    assert!(!clip2_notes.is_empty(), "Clip 2 must have note events");

    // Clip 2 notes have the base unattenuated velocity
    let base_vel = clip2_notes[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .expect("velocity param");

    // Gain of -6 dB is 10^(-6/20) ~= 0.501187
    let gain_lin = 10.0_f64.powf(-6.0 / 20.0);
    let expected_attenuated_vel = base_vel * gain_lin;

    for n in clip1_notes {
        let vel = n
            .params
            .get("velocity")
            .and_then(|v| v.as_f64())
            .expect("velocity param");
        assert!(
            (vel - expected_attenuated_vel).abs() < 1e-3,
            "Clip 1 notes must be attenuated by -6dB: expected {expected_attenuated_vel}, got {vel}"
        );
    }

    // Clip 2 must NOT be attenuated
    for n in clip2_notes {
        let vel = n
            .params
            .get("velocity")
            .and_then(|v| v.as_f64())
            .expect("velocity param");
        assert!(
            (vel - base_vel).abs() < 1e-3,
            "Clip 2 notes must not be attenuated by earlier clip: expected {base_vel}, got {vel}"
        );
    }

    // Crucially: the lead node's permanent track config must NOT be attenuated to -6dB
    let lead_node = graph
        .nodes
        .get("lead")
        .expect("lead node config must exist");
    if let Some(gain_val) = lead_node.params.get("gain").and_then(|v| v.as_f64()) {
        assert!(
            (gain_val - gain_lin).abs() > 1e-3,
            "Track-level gain must not be permanently overridden by per-clip gain"
        );
    }
}

#[test]
fn test_offline_tona_render_matches_live_playback() {
    let script = r"
bpm: 120
lead = Saw(decay: 200ms)
#motif 2bars {
    lead [C4 _ E4 _ G4 _ B4 _]
}
song {
    #motif x2
    lead 3 #motif gain: -3db
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph must compile");

    let sample_rate = 44100.0_f32;
    let duration_secs = 2.0_f32;

    // 1. Offline rendering via AudioRuntime::render_offline
    let mut rt_offline = AudioRuntime::new(sample_rate);
    rt_offline.load_graph(graph.clone(), false);
    let (off_l, off_r) = rt_offline.render_offline(duration_secs);

    // 2. Live playback rendering via sequential process_block calls with OFFLINE_PROCESS_BLOCK_FRAMES (256)
    let mut rt_live = AudioRuntime::new(sample_rate);
    rt_live.load_graph(graph, false);
    rt_live.context.state.realtime_safety_checks = false;
    rt_live.context.state.auto_bypass_active = false;
    rt_live.enable_spectrum = false;
    rt_live.play();

    let total_frames = (duration_secs * sample_rate) as usize;
    let mut live_l = Vec::with_capacity(total_frames);
    let mut live_r = Vec::with_capacity(total_frames);
    let block_size = 256;

    while live_l.len() < total_frames {
        let frames = (total_frames - live_l.len()).min(block_size);
        let (b_l, b_r) = rt_live.process_block(frames);
        live_l.extend_from_slice(&b_l);
        live_r.extend_from_slice(&b_r);
    }

    assert_eq!(
        off_l.len(),
        live_l.len(),
        "Offline and live sample lengths must match"
    );
    assert_eq!(
        off_r.len(),
        live_r.len(),
        "Offline and live sample lengths must match"
    );

    let mut max_diff_l = 0.0_f32;
    for (s_off, s_live) in off_l.iter().zip(&live_l) {
        let diff = (s_off - s_live).abs();
        if diff > max_diff_l {
            max_diff_l = diff;
        }
    }

    let mut max_diff_r = 0.0_f32;
    for (s_off, s_live) in off_r.iter().zip(&live_r) {
        let diff = (s_off - s_live).abs();
        if diff > max_diff_r {
            max_diff_r = diff;
        }
    }

    eprintln!("Max diff left: {max_diff_l}, max diff right: {max_diff_r}");
    assert!(
        max_diff_l < 1e-4,
        "Max left difference between offline and live playback exceeds tolerance: {max_diff_l}"
    );
    assert!(
        max_diff_r < 1e-4,
        "Max right difference between offline and live playback exceeds tolerance: {max_diff_r}"
    );
}

#[test]
fn test_fine_grained_clip_split_mute_and_left_right_trim_in_song_block() {
    let script = r#"
bpm: 120
sub = Saw()
lead = Saw()
#intro 4bars {
    sub [C2 C2 C2 C2  C2 C2 C2 C2  C2 C2 C2 C2  C2 C2 C2 C2]
    lead [E4 E4 E4 E4  E4 E4 E4 E4  E4 E4 E4 E4  E4 E4 E4 E4]
}
song {
    #intro
    sub 1.1 #intro dur: 0.6875bars name: "sub_intro"
    sub 1.3 + 0.75beats #intro dur: 1bars from: 0.6875bars mute name: "sub_intro_R"
    sub 2.3 + 0.75beats #intro dur: 2.3125bars from: 1.6875bars name: "sub_intro_R_R"
    lead 1.2 + 0.5beats #intro dur: 2.5bars from: 0.375bars name: "lead_intro"
}
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Graph must compile");

    // sub_intro plays in [0.0, 2.75) and [6.75, 16.0), and is muted in [2.75, 6.75).
    let sub_early = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "sub"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 0.0
                && e.time_in_beats < 2.75 - 1e-6
        })
        .count();
    let sub_muted_mid = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "sub"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 2.75 - 1e-6
                && e.time_in_beats < 6.75 - 1e-6
        })
        .count();
    let sub_late = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "sub"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 6.75 - 1e-6
                && e.time_in_beats < 16.0
        })
        .count();

    assert!(sub_early > 0, "First sub snippet [0.0, 2.75) must play");
    assert_eq!(
        sub_muted_mid, 0,
        "Muted middle sub snippet [2.75, 6.75) must produce total silence"
    );
    assert!(sub_late > 0, "Third sub snippet [6.75, 16.0) must play");

    // lead_intro is trimmed on both left (starts at beat 1.5) and right (ends at beat 11.5).
    let lead_before_trim = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 1.5 - 1e-6
        })
        .count();
    let lead_inside_trim = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 1.5 - 1e-6
                && e.time_in_beats < 11.5 - 1e-6
        })
        .count();
    let lead_after_trim = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead" && e.event_type == EVENT_NOTE_ON && e.time_in_beats >= 11.5 - 1e-6
        })
        .count();

    assert_eq!(
        lead_before_trim, 0,
        "Left-trimmed region [0.0, 1.5) must be silent"
    );
    assert!(
        lead_inside_trim > 0,
        "Active trimmed clip [1.5, 11.5) must play"
    );
    assert_eq!(
        lead_after_trim, 0,
        "Right-trimmed region [11.5, 16.0) must be silent"
    );
}
