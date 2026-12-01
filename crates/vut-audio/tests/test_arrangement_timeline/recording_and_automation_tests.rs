use bevy::{
    input::keyboard::KeyCode,
    prelude::{Entity, With},
};
use vut::Button;
use vut_audio::widgets::arrangement_timeline::{ArrangementTimeline, ArrangementTimelineState};

#[test]
fn test_live_recording_clips() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();

    let timeline = ArrangementTimeline::new();
    harness.spawn(timeline);

    harness.tick(2);

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    // Arm track 0 for recording
    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<ArrangementTimelineState>(state_entity)
            .unwrap();
        state.tracks[0].is_recording = true;
        state.is_master_recording = true;
        state.recording_start_beat = Some(1.0);
    }

    // Set playback position to 2.0 (duration will be 1.0)
    {
        let mut playback_query = harness
            .app
            .world_mut()
            .query::<&mut vut_audio::widgets::arrangement_timeline::PlaybackPosition>(
        );
        let mut playback = playback_query.single_mut(harness.app.world_mut()).unwrap();
        playback.0 = 2.0;
    }

    harness.tick(1); // Run update_live_recording_clips system

    // Verify that a LiveRecordingClipMarker was spawned
    let live_clip_entities = harness
        .query_entities::<vut_audio::widgets::arrangement_timeline::LiveRecordingClipMarker>(
    );
    assert_eq!(live_clip_entities.len(), 1);

    let live_clip_entity = live_clip_entities[0];
    let marker = harness
        .get::<vut_audio::widgets::arrangement_timeline::LiveRecordingClipMarker>(live_clip_entity);
    assert_eq!(marker.track_index, 0);
    assert!((marker.start_beat - 1.0).abs() < f64::EPSILON);

    // Verify node dimensions
    let node = harness.get::<bevy::prelude::Node>(live_clip_entity);
    assert_eq!(node.left, bevy::prelude::Val::Px(100.0));
    assert_eq!(node.width, bevy::prelude::Val::Px(100.0));
}

#[test]
fn test_track_automation_toggle() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<KeyCode>>();

    let timeline = ArrangementTimeline::new();
    harness.spawn(timeline);

    harness.tick(2);

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    // Find the Automation button for track 0
    // It's a button with a child text "A"
    let mut button_query = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<Button>>();
    let mut text_query = harness.app.world_mut().query::<&bevy::prelude::Text>();

    let mut automation_button = None;
    for entity in button_query.iter(harness.app.world()) {
        if let Some(children) = harness.children(entity) {
            for child in children {
                if let Ok(text) = text_query.get(harness.app.world(), *child)
                    && text.0 == "A"
                {
                    automation_button = Some(entity);
                    break;
                }
            }
        }
        if automation_button.is_some() {
            break;
        }
    }

    let automation_button = automation_button.unwrap();

    // Verify initial state
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert!(!state.tracks[0].is_automation_expanded);

    // Simulate click
    harness.simulate_click(automation_button);
    harness.tick(1);

    // Verify updated state
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert!(state.tracks[0].is_automation_expanded);
    assert!(!state.tracks[0].is_expanded); // Should collapse normal expansion
    assert!((state.tracks[0].target_height - 120.0).abs() < f32::EPSILON);

    // Verify that automation controls are spawned
    let mut text_query = harness.app.world_mut().query::<&bevy::prelude::Text>();
    let mut found_rec = false;
    let mut found_touch = false;
    let mut found_latch = false;
    let mut found_write = false;

    for text in text_query.iter(harness.app.world()) {
        if text.0 == "REC" {
            found_rec = true;
        } else if text.0 == "Touch" {
            found_touch = true;
        } else if text.0 == "Latch" {
            found_latch = true;
        } else if text.0 == "Write" {
            found_write = true;
        }
    }

    assert!(found_rec, "REC button not found in automation drawer");
    assert!(found_touch, "Touch button not found in automation drawer");
    assert!(found_latch, "Latch button not found in automation drawer");
    assert!(found_write, "Write button not found in automation drawer");
}

#[test]
fn test_flatten_comp() {
    use vut_audio::widgets::arrangement_timeline::events::FlattenComp;

    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<bevy::input::keyboard::KeyCode>>();

    let timeline = vut_audio::widgets::arrangement_timeline::ArrangementTimeline::new();
    harness.spawn(timeline);

    harness.tick(2);

    let state_entities = harness
        .query_entities::<vut_audio::widgets::arrangement_timeline::ArrangementTimelineState>();
    let state_entity = state_entities[0];

    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<vut_audio::widgets::arrangement_timeline::ArrangementTimelineState>(
                state_entity,
            )
            .unwrap();

        state.clips.clear();

        state
            .clips
            .push(vut_audio::widgets::arrangement_timeline::TimelineClip {
                track_index: 0,
                lane_index: 0,
                start_beat: 0.0,
                duration_beats: 2.0,
                name: "Clip 1".to_string(),
                file_path: "samples/kick.wav".to_string(),
                ..Default::default()
            });

        state
            .clips
            .push(vut_audio::widgets::arrangement_timeline::TimelineClip {
                track_index: 0,
                lane_index: 1,
                start_beat: 1.0,
                duration_beats: 2.0,
                name: "Clip 2".to_string(),
                file_path: "samples/snare.wav".to_string(),
                ..Default::default()
            });
    }

    // Create dummy files
    {
        use audio_engine::io::{BitDepth, DitherType, wav_io::WavWriter};

        if let Err(e) = std::fs::create_dir_all("samples") {
            panic!("Failed to create samples directory: {e}");
        }

        let file1 = std::fs::File::create("samples/kick.wav").unwrap();
        let mut writer1 =
            WavWriter::new(file1, 44100, 1, DitherType::None, BitDepth::Float32).unwrap();
        writer1.write_samples(&vec![0.5; 1000]).unwrap();
        writer1.finalize().unwrap();

        let file2 = std::fs::File::create("samples/snare.wav").unwrap();
        let mut writer2 =
            WavWriter::new(file2, 44100, 1, DitherType::None, BitDepth::Float32).unwrap();
        writer2.write_samples(&vec![0.5; 1000]).unwrap();
        writer2.finalize().unwrap();
    }

    // Trigger FlattenComp
    harness
        .app
        .world_mut()
        .commands()
        .entity(state_entity)
        .trigger(move |entity| FlattenComp {
            target: entity,
            track_index: 0,
        });

    harness.tick(1);

    let state = harness
        .get::<vut_audio::widgets::arrangement_timeline::ArrangementTimelineState>(state_entity);
    assert_eq!(state.clips.len(), 1);
    assert_eq!(state.clips[0].name, "Flattened Comp");

    // Clean up
    if let Err(e) = std::fs::remove_file("samples/kick.wav") {
        eprintln!("Warning: cleanup failed for samples/kick.wav: {e}");
    }
    if let Err(e) = std::fs::remove_file("samples/snare.wav") {
        eprintln!("Warning: cleanup failed for samples/snare.wav: {e}");
    }
    if let Err(e) = std::fs::remove_file("autosaves/flattened_track_0.wav") {
        eprintln!("Warning: cleanup failed for autosaves/flattened_track_0.wav: {e}");
    }
}
