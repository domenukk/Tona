//! ML.15: Audio(warp:) tracks and timeline audio clip rows (`SPEC.md` §14.2).

use tonalang::{compile, runtime::AudioRuntime, types::constants::EVENT_NOTE_ON};

const SPEC_EXAMPLE_2_SNIPPET: &str = r#"
vinyl = Audio().hpf(200hz)
vox   = Audio(warp: #complex).compress(ratio: 3).reverb(mix: 0.15)

#intro 4bars {
    vinyl "vinyl_crackle.wav"
}

song {
    #intro
    vox 5  "verse1_take2.wav"  bpm: 90  fade_in: 20ms  fade_out: 200ms
    vox 21 "hook_take5.wav"    loop: 4bars  dur: 8bars
    vox 45 "hook_take5.wav"    loop: 4bars  dur: 16bars  gain: -1db
    vinyl 21 _
}
"#;

#[test]
fn test_ml15_audio_tracks_compilation_and_graph() {
    let res = compile(SPEC_EXAMPLE_2_SNIPPET);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");

    // 1. Verify Audio tracks are registered as Sampler modules
    let vinyl_node = graph.nodes.get("vinyl").expect("vinyl node");
    assert_eq!(vinyl_node.module_type, "Sampler");
    assert_eq!(
        vinyl_node.params.get("warp").and_then(|v| v.as_str()),
        Some("#beats")
    );

    let vox_node = graph.nodes.get("vox").expect("vox node");
    assert_eq!(vox_node.module_type, "Sampler");
    assert_eq!(
        vox_node.params.get("warp").and_then(|v| v.as_str()),
        Some("#complex")
    );

    // 2. Verify vinyl note_on event at beat 0
    let vinyl_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "vinyl" && e.event_type == EVENT_NOTE_ON)
        .collect();
    assert_eq!(vinyl_events.len(), 1);
    let v0 = vinyl_events[0];
    assert_eq!(v0.time_in_beats, 0.0);
    assert_eq!(
        v0.params.get("sample").and_then(|v| v.as_str()),
        Some("vinyl_crackle.wav")
    );

    // 3. Verify vox note_on events at beats 16, 80, and 176
    let vox_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "vox" && e.event_type == EVENT_NOTE_ON)
        .collect();
    assert_eq!(vox_events.len(), 3);

    // Bar 5 = beat 16: verse1_take2.wav bpm: 90
    let vox_verse = vox_events[0];
    assert_eq!(vox_verse.time_in_beats, 16.0);
    assert_eq!(
        vox_verse.params.get("sample").and_then(|v| v.as_str()),
        Some("verse1_take2.wav")
    );
    assert_eq!(
        vox_verse.params.get("bpm").and_then(|v| v.as_f64()),
        Some(90.0)
    );
    assert_eq!(
        vox_verse.params.get("warp").and_then(|v| v.as_str()),
        Some("#complex")
    );

    // Bar 21 = beat 80: hook_take5.wav loop: 4bars (16 beats) dur: 8bars (32 beats)
    let vox_hook1 = vox_events[1];
    assert_eq!(vox_hook1.time_in_beats, 80.0);
    assert_eq!(
        vox_hook1.params.get("sample").and_then(|v| v.as_str()),
        Some("hook_take5.wav")
    );
    assert_eq!(
        vox_hook1.params.get("loop").and_then(|v| v.as_f64()),
        Some(16.0)
    );
    assert_eq!(
        vox_hook1.params.get("duration").and_then(|v| v.as_f64()),
        Some(32.0)
    );

    // Bar 45 = beat 176: hook_take5.wav loop: 4bars dur: 16bars (64 beats) gain: -1db
    let vox_hook2 = vox_events[2];
    assert_eq!(vox_hook2.time_in_beats, 176.0);
    assert_eq!(
        vox_hook2.params.get("sample").and_then(|v| v.as_str()),
        Some("hook_take5.wav")
    );
    assert_eq!(
        vox_hook2.params.get("loop").and_then(|v| v.as_f64()),
        Some(16.0)
    );
    assert_eq!(
        vox_hook2.params.get("duration").and_then(|v| v.as_f64()),
        Some(64.0)
    );
    let gain = vox_hook2
        .params
        .get("gain")
        .and_then(|v| v.as_f64())
        .expect("gain");
    assert!((gain - 0.89125).abs() < 1e-3);
}

#[test]
fn test_ml15_audio_warp_options_and_properties() {
    let code = r#"
t_beats   = Audio(warp: #beats)
t_complex = Audio(warp: #complex)
t_pro     = Audio(warp: #complex_pro)
t_off     = Audio(warp: #off)

song {
    t_beats   1  "amen.wav"  pitch: +2semitones  reverse  from: 1beat
    t_complex 5  "amen.wav"  warp: #complex_pro
    t_off     9  "amen.wav"
}
"#;
    let res = compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("graph");

    assert_eq!(
        graph
            .nodes
            .get("t_beats")
            .unwrap()
            .params
            .get("warp")
            .and_then(|v| v.as_str()),
        Some("#beats")
    );
    assert_eq!(
        graph
            .nodes
            .get("t_complex")
            .unwrap()
            .params
            .get("warp")
            .and_then(|v| v.as_str()),
        Some("#complex")
    );
    assert_eq!(
        graph
            .nodes
            .get("t_pro")
            .unwrap()
            .params
            .get("warp")
            .and_then(|v| v.as_str()),
        Some("#complex_pro")
    );
    assert_eq!(
        graph
            .nodes
            .get("t_off")
            .unwrap()
            .params
            .get("warp")
            .and_then(|v| v.as_str()),
        Some("#off")
    );

    let evs = &graph.events;
    let b1 = evs
        .iter()
        .find(|e| e.target_id == "t_beats" && e.event_type == EVENT_NOTE_ON)
        .unwrap();
    assert_eq!(
        b1.params.get("reverse").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(b1.params.get("offset").and_then(|v| v.as_f64()), Some(1.0));

    let b5 = evs
        .iter()
        .find(|e| e.target_id == "t_complex" && e.event_type == EVENT_NOTE_ON)
        .unwrap();
    assert_eq!(
        b5.params.get("warp").and_then(|v| v.as_str()),
        Some("#complex_pro")
    );
}

#[test]
fn test_ml15_audio_tracks_render_non_silent() {
    let res = compile(SPEC_EXAMPLE_2_SNIPPET);
    assert!(res.diagnostics.is_empty(), "expected empty");
    let graph = res.graph.expect("compiled graph");

    let sample_rate = 44100.0;
    let mut rt = AudioRuntime::new(sample_rate);
    rt.load_graph(graph, false);

    // Render 10 seconds of audio offline (covering bar 1 intro and bar 5 vox)
    let (left, right) = rt.render_offline(10.0);
    assert!(!left.is_empty(), "expected non-empty");
    assert_eq!(left.len(), right.len());

    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.01,
        "Rendered audio peak ({peak}) must be audible (> 0.01)"
    );
}
