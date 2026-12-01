//! Integration tests for ML.17: `VideoOut` track timelines and crossfaded scene/shader/clip rows (`SPEC.md` §15).

use tonalang::{
    compile,
    video_timeline::{VideoSceneSource, VideoTrackSchedule, VideoTransitionStyle},
};

#[test]
fn test_ml17_section_video_scenes() {
    let code = r"
visuals = VideoOut(theme: #cyberpunk)

#intro 8bars {
    visuals #plasma_aurora
}
#drop 16bars {
    visuals tunnel
    visuals.zoom 1 -> 2 over 16bars
}
";
    let res = compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let schedule = VideoTrackSchedule::from_compiled_graph(&graph, "visuals")
        .expect("Expected video_schedule on visuals node");

    assert_eq!(schedule.track, "visuals");
    assert_eq!(schedule.entries.len(), 2);

    let intro_entry = &schedule.entries[0];
    assert_eq!(intro_entry.start_beat, 0.0);
    assert_eq!(intro_entry.duration_beats, 32.0);
    assert_eq!(
        intro_entry.source,
        VideoSceneSource::BuiltinScene("#plasma_aurora".to_string())
    );

    let drop_entry = &schedule.entries[1];
    assert_eq!(drop_entry.start_beat, 32.0);
    assert_eq!(drop_entry.duration_beats, 64.0);
    assert_eq!(
        drop_entry.source,
        VideoSceneSource::ShaderFunction("tunnel".to_string())
    );

    // Evaluate active scenes at key beats
    let at_start = schedule
        .evaluate_at_beat(0.0)
        .expect("Active scene at beat 0");
    assert_eq!(
        at_start.current_source,
        VideoSceneSource::BuiltinScene("#plasma_aurora".to_string())
    );
    assert_eq!(at_start.previous_source, None);
    assert_eq!(at_start.blend_weight, 1.0);

    let at_drop = schedule
        .evaluate_at_beat(32.0)
        .expect("Active scene at beat 32");
    assert_eq!(
        at_drop.current_source,
        VideoSceneSource::ShaderFunction("tunnel".to_string())
    );
    assert_eq!(at_drop.blend_weight, 1.0);

    // Verify scheduled video_scene events in graph
    let video_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "video_scene" && e.target_id == "visuals")
        .collect();
    assert_eq!(video_events.len(), 2);
    assert_eq!(video_events[0].time_in_beats, 0.0);
    assert_eq!(
        video_events[0].params.get("scene").and_then(|v| v.as_str()),
        Some("#plasma_aurora")
    );
    assert_eq!(video_events[1].time_in_beats, 32.0);
    assert_eq!(
        video_events[1].params.get("scene").and_then(|v| v.as_str()),
        Some("tunnel")
    );
}

#[test]
fn test_ml17_song_video_timeline_crossfades() {
    let code = r"
visuals = VideoOut()

fn rings(p, t) {
    p * t
}

song {
    visuals  1   #minimal_spline
    visuals  17  rings           fade_in: 2beats  transition: #crossfade
    visuals  49  #neon_tunnel    fade_in: 2beats  transition: #portal
}
";
    let res = compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let schedule = VideoTrackSchedule::from_compiled_graph(&graph, "visuals")
        .expect("Expected video_schedule on visuals node");

    assert_eq!(schedule.entries.len(), 3);

    // Entry 0: bar 1 (beat 0) to bar 17 (beat 64)
    assert_eq!(schedule.entries[0].start_beat, 0.0);
    assert_eq!(schedule.entries[0].duration_beats, 64.0);
    assert_eq!(
        schedule.entries[0].source,
        VideoSceneSource::BuiltinScene("#minimal_spline".to_string())
    );

    // Entry 1: bar 17 (beat 64) to bar 49 (beat 192)
    assert_eq!(schedule.entries[1].start_beat, 64.0);
    assert_eq!(schedule.entries[1].duration_beats, 128.0);
    assert_eq!(
        schedule.entries[1].source,
        VideoSceneSource::ShaderFunction("rings".to_string())
    );
    assert_eq!(schedule.entries[1].fade_in_beats, 2.0);
    assert_eq!(
        schedule.entries[1].transition,
        VideoTransitionStyle::Crossfade
    );

    // Entry 2: bar 49 (beat 192) onwards
    assert_eq!(schedule.entries[2].start_beat, 192.0);
    assert_eq!(
        schedule.entries[2].source,
        VideoSceneSource::BuiltinScene("#neon_tunnel".to_string())
    );
    assert_eq!(schedule.entries[2].fade_in_beats, 2.0);
    assert_eq!(schedule.entries[2].transition, VideoTransitionStyle::Portal);

    // Evaluate in first scene
    let at_16 = schedule
        .evaluate_at_beat(16.0)
        .expect("Active scene at beat 16");
    assert_eq!(
        at_16.current_source,
        VideoSceneSource::BuiltinScene("#minimal_spline".to_string())
    );
    assert_eq!(at_16.previous_source, None);
    assert_eq!(at_16.blend_weight, 1.0);

    // Evaluate at start of bar 17 crossfade (beat 64.0)
    let at_64 = schedule
        .evaluate_at_beat(64.0)
        .expect("Active scene at beat 64");
    assert_eq!(
        at_64.current_source,
        VideoSceneSource::ShaderFunction("rings".to_string())
    );
    assert_eq!(
        at_64.previous_source,
        Some(VideoSceneSource::BuiltinScene(
            "#minimal_spline".to_string()
        ))
    );
    assert_eq!(at_64.blend_weight, 0.0);
    assert_eq!(at_64.transition, VideoTransitionStyle::Crossfade);

    // Evaluate halfway through 2-beat crossfade (beat 65.0)
    let at_65 = schedule
        .evaluate_at_beat(65.0)
        .expect("Active scene at beat 65");
    assert_eq!(
        at_65.current_source,
        VideoSceneSource::ShaderFunction("rings".to_string())
    );
    assert_eq!(
        at_65.previous_source,
        Some(VideoSceneSource::BuiltinScene(
            "#minimal_spline".to_string()
        ))
    );
    assert_eq!(at_65.blend_weight, 0.5);

    // Evaluate after crossfade finishes (beat 66.0)
    let at_66 = schedule
        .evaluate_at_beat(66.0)
        .expect("Active scene at beat 66");
    assert_eq!(
        at_66.current_source,
        VideoSceneSource::ShaderFunction("rings".to_string())
    );
    assert_eq!(at_66.previous_source, None);
    assert_eq!(at_66.blend_weight, 1.0);

    // Evaluate at start of bar 49 portal transition (beat 192.0)
    let at_192 = schedule
        .evaluate_at_beat(192.0)
        .expect("Active scene at beat 192");
    assert_eq!(
        at_192.current_source,
        VideoSceneSource::BuiltinScene("#neon_tunnel".to_string())
    );
    assert_eq!(
        at_192.previous_source,
        Some(VideoSceneSource::ShaderFunction("rings".to_string()))
    );
    assert_eq!(at_192.blend_weight, 0.0);
    assert_eq!(at_192.transition, VideoTransitionStyle::Portal);

    // Halfway through portal transition (beat 193.0)
    let at_193 = schedule
        .evaluate_at_beat(193.0)
        .expect("Active scene at beat 193");
    assert_eq!(at_193.blend_weight, 0.5);
    assert_eq!(at_193.transition, VideoTransitionStyle::Portal);

    // End of portal transition (beat 194.0)
    let at_194 = schedule
        .evaluate_at_beat(194.0)
        .expect("Active scene at beat 194");
    assert_eq!(at_194.previous_source, None);
    assert_eq!(at_194.blend_weight, 1.0);
}

#[test]
fn test_ml17_video_clip_timeline_and_transitions() {
    let code = r#"
bpm: 120
visuals = VideoOut()

song {
    visuals  1   "clips/city_loop.mp4"
    visuals  9   #synthwave_canyon   fade_in: 4beats  transition: #vortex
    visuals  25  #cyberpunk_spectrum fade_in: 4beats  transition: #dissolve
}
"#;
    let res = compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let schedule = VideoTrackSchedule::from_compiled_graph(&graph, "visuals")
        .expect("Expected video_schedule on visuals node");

    assert_eq!(schedule.entries.len(), 3);
    assert_eq!(
        schedule.entries[0].source,
        VideoSceneSource::VideoClip("clips/city_loop.mp4".to_string())
    );
    assert_eq!(schedule.entries[1].transition, VideoTransitionStyle::Vortex);
    assert_eq!(
        schedule.entries[2].transition,
        VideoTransitionStyle::Dissolve
    );

    // Time-based evaluation at 120 BPM (1 beat = 0.5s):
    // Bar 9 starts at beat 32.0 -> 16.0 seconds.
    // Fade duration = 4 beats -> 2.0 seconds.
    let at_16s = schedule
        .evaluate_at_time(16.0, 120.0)
        .expect("Active scene at 16s");
    assert_eq!(
        at_16s.current_source,
        VideoSceneSource::BuiltinScene("#synthwave_canyon".to_string())
    );
    assert_eq!(
        at_16s.previous_source,
        Some(VideoSceneSource::VideoClip(
            "clips/city_loop.mp4".to_string()
        ))
    );
    assert_eq!(at_16s.blend_weight, 0.0);
    assert_eq!(at_16s.transition, VideoTransitionStyle::Vortex);

    // 17.0s is 1.0s into the 2.0s fade -> blend weight = 0.5
    let at_17s = schedule
        .evaluate_at_time(17.0, 120.0)
        .expect("Active scene at 17s");
    assert_eq!(at_17s.blend_weight, 0.5);

    // 18.0s is 2.0s into the fade -> fully faded in
    let at_18s = schedule
        .evaluate_at_time(18.0, 120.0)
        .expect("Active scene at 18s");
    assert_eq!(at_18s.previous_source, None);
    assert_eq!(at_18s.blend_weight, 1.0);
}

#[test]
fn test_ml17_implicit_video_track_creation() {
    // SPEC.md §20: referencing an undeclared track in `song { }` reports an error diagnostic.
    let undeclared_code = r"
song {
    visuals  1   #minimal_spline
}
";
    let undeclared_res = compile(undeclared_code);
    assert!(
        undeclared_res
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Unknown track 'visuals'")),
        "Expected Unknown track 'visuals' diagnostic, got: {:?}",
        undeclared_res.diagnostics
    );

    let code = r"
visuals = VideoOut()
song {
    visuals  1   #minimal_spline
    visuals  9   #plasma_aurora  fade_in: 2beats  transition: #portal
}
";
    let res = compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    assert!(
        graph.nodes.contains_key("visuals"),
        "Expected visuals node in graph"
    );
    let schedule = VideoTrackSchedule::from_compiled_graph(&graph, "visuals")
        .expect("Expected video_schedule on visuals node");
    assert_eq!(schedule.entries.len(), 2);
    assert_eq!(
        schedule.entries[0].source,
        VideoSceneSource::BuiltinScene("#minimal_spline".to_string())
    );
    assert_eq!(
        schedule.entries[1].source,
        VideoSceneSource::BuiltinScene("#plasma_aurora".to_string())
    );
    assert_eq!(schedule.entries[1].transition, VideoTransitionStyle::Portal);
}

#[test]
fn test_ml17_multiple_video_tracks() {
    let code = r"
screen1 = VideoOut()
screen2 = VideoOut()

song {
    screen1 1 #minimal_spline
    screen2 1 #neon_tunnel
    screen1 9 #plasma_aurora    fade_in: 2beats transition: #crossfade
    screen2 9 #synthwave_canyon fade_in: 4beats transition: #portal
}
";
    let res = compile(code);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let sched1 = VideoTrackSchedule::from_compiled_graph(&graph, "screen1")
        .expect("Expected video_schedule for screen1");
    let sched2 = VideoTrackSchedule::from_compiled_graph(&graph, "screen2")
        .expect("Expected video_schedule for screen2");

    assert_eq!(sched1.entries.len(), 2);
    assert_eq!(sched2.entries.len(), 2);

    assert_eq!(
        sched1.entries[0].source,
        VideoSceneSource::BuiltinScene("#minimal_spline".to_string())
    );
    assert_eq!(
        sched1.entries[1].source,
        VideoSceneSource::BuiltinScene("#plasma_aurora".to_string())
    );
    assert_eq!(
        sched1.entries[1].transition,
        VideoTransitionStyle::Crossfade
    );

    assert_eq!(
        sched2.entries[0].source,
        VideoSceneSource::BuiltinScene("#neon_tunnel".to_string())
    );
    assert_eq!(
        sched2.entries[1].source,
        VideoSceneSource::BuiltinScene("#synthwave_canyon".to_string())
    );
    assert_eq!(sched2.entries[1].transition, VideoTransitionStyle::Portal);
}

#[test]
fn test_ml17_schedule_serde_roundtrip() {
    let mut schedule = VideoTrackSchedule::new("visuals");
    schedule.add_entry(tonalang::video_timeline::VideoTimelineEntry {
        track: "visuals".to_string(),
        start_beat: 0.0,
        duration_beats: 64.0,
        source: VideoSceneSource::BuiltinScene("#cyberpunk_spectrum".to_string()),
        fade_in_beats: 0.0,
        transition: VideoTransitionStyle::Crossfade,
    });
    schedule.add_entry(tonalang::video_timeline::VideoTimelineEntry {
        track: "visuals".to_string(),
        start_beat: 64.0,
        duration_beats: 64.0,
        source: VideoSceneSource::ShaderFunction("tunnel".to_string()),
        fade_in_beats: 4.0,
        transition: VideoTransitionStyle::Wipe,
    });

    let serialized = serde_json::to_string(&schedule).expect("Serialize schedule");
    let deserialized: VideoTrackSchedule =
        serde_json::from_str(&serialized).expect("Deserialize schedule");

    assert_eq!(schedule, deserialized);
    let active = deserialized
        .evaluate_at_beat(66.0)
        .expect("Active scene at 66");
    assert_eq!(active.blend_weight, 0.5);
    assert_eq!(active.transition, VideoTransitionStyle::Wipe);
}
