use bevy::prelude::*;
use vut_audio::widgets::video_player::{
    AddMarkerButton, VideoPlayer, VideoPlayerState, VideoTimelinePlayhead,
};
#[cfg(feature = "video")]
use vut_audio::widgets::video_player::{
    VideoFrameDisplayBg, VideoPlayerContainer, update_video_player,
};

#[test]
fn test_video_player_add_marker() {
    let mut harness = vut_audio::new_audio_test_harness();

    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<bevy::prelude::KeyCode>>();

    harness.app.insert_resource(Time::<()>::default());

    let video_player = VideoPlayer::new("test_video.mp4".to_string());
    let player_entity = harness.spawn(video_player);

    // Verify initial state
    let state = harness.get::<VideoPlayerState>(player_entity);
    assert_eq!(state.markers.len(), 2); // Default has 2 markers

    // Find the button entity
    let mut button_query = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<AddMarkerButton>>();
    let button_entity = button_query.iter(harness.app.world()).next().unwrap();

    // Simulate a click on the button
    harness.simulate_click(button_entity);

    // Verify that a marker was added
    let state = harness.get::<VideoPlayerState>(player_entity);
    assert_eq!(state.markers.len(), 3, "A new marker should be added");
    assert_eq!(state.markers[2].name, "Marker 3");
}

#[test]
fn test_video_player_load_markers() {
    let mut state = VideoPlayerState::default();
    let marker_text = "
frame=10 name=Marker 1
frame=20 name=Marker 2
// frame=30 name=Ignored
invalid line
frame=40 name=Marker 3
";
    state.load_markers(marker_text);
    assert_eq!(state.markers.len(), 3);
    assert_eq!(state.markers[0].frame, 10);
    assert_eq!(state.markers[0].name, "Marker 1");
    assert_eq!(state.markers[1].frame, 20);
    assert_eq!(state.markers[1].name, "Marker 2");
    assert_eq!(state.markers[2].frame, 40);
    assert_eq!(state.markers[2].name, "Marker 3");
}

#[test]
fn test_video_player_timeline_update() {
    let mut harness = vut_audio::new_audio_test_harness();

    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<bevy::prelude::KeyCode>>();

    harness.app.insert_resource(Time::<()>::default());

    let video_player = VideoPlayer::new("test_video.mp4".to_string());
    harness.spawn(video_player);

    // Spawn ArrangementTimelineState
    harness.app.world_mut().spawn((
        vut_audio::widgets::arrangement_timeline::ArrangementTimelineState::default(),
        vut_audio::widgets::arrangement_timeline::PlaybackPosition(10.0),
    ));

    harness.app.update();

    let mut playhead_query = harness
        .app
        .world_mut()
        .query_filtered::<&Node, With<VideoTimelinePlayhead>>();
    let playhead_node = playhead_query.iter(harness.app.world()).next().unwrap();

    if let Val::Percent(left_percent) = playhead_node.left {
        // 120 frames / 1000 duration = 0.12 = 12%
        assert!(
            (left_percent - 12.0).abs() < 0.001,
            "Playhead should be at 12%"
        );
    } else {
        panic!("Playhead left should be a percentage");
    }
}

#[test]
fn test_video_player_sync_markers() {
    let mut harness = vut_audio::new_audio_test_harness();

    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<bevy::prelude::KeyCode>>();

    harness.app.insert_resource(Time::<()>::default());

    let video_player = VideoPlayer::new("test_video.mp4".to_string());
    let player_entity = harness.spawn(video_player);

    harness.app.world_mut().spawn((
        vut_audio::widgets::arrangement_timeline::ArrangementTimelineState::default(),
        vut_audio::widgets::arrangement_timeline::PlaybackPosition(0.0),
    ));

    harness.app.update();

    let mut marker_query = harness
        .app
        .world_mut()
        .query_filtered::<&Node, With<vut_audio::widgets::video_player::VideoTimelineMarker>>();
    let marker_count = marker_query.iter(harness.app.world()).count();
    assert_eq!(marker_count, 2, "Default should have 2 markers");

    let mut video_state = harness
        .app
        .world_mut()
        .get_mut::<VideoPlayerState>(player_entity)
        .unwrap();
    video_state
        .markers
        .push(vut_audio::widgets::video_player::VideoMarker {
            name: "Dynamic".to_string(),
            frame: 50,
        });

    harness.app.update();

    let marker_count = marker_query.iter(harness.app.world()).count();
    assert_eq!(marker_count, 3, "Should have 3 markers after adding one");
}

#[test]
fn test_video_player_add_named_marker() {
    let mut harness = vut_audio::new_audio_test_harness();

    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<bevy::prelude::KeyCode>>();

    harness.app.insert_resource(Time::<()>::default());

    let video_player = VideoPlayer::new("test_video.mp4".to_string());
    let player_entity = harness.spawn(video_player);

    // Set signal value
    let mut signal_query = harness.app.world_mut().query::<&mut vut::Signal<String>>();
    let mut signal = signal_query
        .iter_mut(harness.app.world_mut())
        .next()
        .unwrap();
    signal.value = "Custom Marker".to_string();

    // Find the button entity
    let mut button_query = harness
        .app
        .world_mut()
        .query_filtered::<Entity, With<AddMarkerButton>>();
    let button_entity = button_query.iter(harness.app.world()).next().unwrap();

    // Simulate a click on the button
    harness.simulate_click(button_entity);

    // Verify that a marker was added with the custom name
    let state = harness.get::<VideoPlayerState>(player_entity);
    assert_eq!(state.markers.len(), 3, "A new marker should be added");
    assert_eq!(state.markers[2].name, "Custom Marker");

    // Verify that the signal was cleared
    let signal = signal_query.iter(harness.app.world()).next().unwrap();
    assert!(signal.value.is_empty(), "Signal should be cleared");
}

#[test]
fn test_video_player_click_marker() {
    let mut harness = vut_audio::new_audio_test_harness();

    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<bevy::prelude::KeyCode>>();

    harness.app.insert_resource(Time::<()>::default());

    let video_player = VideoPlayer::new("test_video.mp4".to_string());
    harness.spawn(video_player);

    // Spawn ArrangementTimelineState
    let timeline_entity = harness
        .app
        .world_mut()
        .spawn((
            vut_audio::widgets::arrangement_timeline::ArrangementTimelineState::default(),
            vut_audio::widgets::arrangement_timeline::PlaybackPosition(0.0),
        ))
        .id();

    harness.app.update();

    let mut marker_query = harness.app.world_mut().query_filtered::<(
        Entity,
        &vut_audio::widgets::video_player::VideoTimelineMarker,
    ), With<
        vut_audio::widgets::video_player::VideoTimelineMarker,
    >>();

    let marker_100 = marker_query
        .iter(harness.app.world())
        .find(|(_, m)| m.frame == 100)
        .map(|(e, _)| e)
        .unwrap();

    harness.simulate_click(marker_100);
    harness.app.update();

    let playback_pos = harness
        .app
        .world()
        .get::<vut_audio::widgets::arrangement_timeline::PlaybackPosition>(timeline_entity)
        .unwrap();

    assert!(
        playback_pos.0 > 0.0,
        "Playback position should be greater than 0 after clicking marker at frame 100"
    );
}

#[test]
fn test_video_player_bpm_and_offset_edge_cases() {
    let mut harness = vut_audio::new_audio_test_harness();

    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<bevy::prelude::KeyCode>>();

    harness.app.insert_resource(Time::<()>::default());

    let video_player = VideoPlayer::new("test_video.mp4".to_string());
    let player_entity = harness.spawn(video_player);

    harness.app.world_mut().spawn((
        vut_audio::widgets::arrangement_timeline::ArrangementTimelineState::default(),
        vut_audio::widgets::arrangement_timeline::PlaybackPosition(10.0),
    ));

    harness.app.update();

    let mut video_state = harness
        .app
        .world_mut()
        .get_mut::<VideoPlayerState>(player_entity)
        .unwrap();
    video_state.bpm = 1000.0;
    video_state.offset_frames = -500;
    *video_state.video_data.lock().unwrap() =
        Some(Ok(vut_audio::widgets::video_player::VideoData {
            width: 320,
            height: 240,
            fps: 24.0,
            duration_frames: 1000,
            current_stream_frame: 0,
        }));
    video_state.error = None;

    harness.app.update();

    let video_state = harness
        .app
        .world()
        .get::<VideoPlayerState>(player_entity)
        .unwrap();

    assert_eq!(video_state.current_frame, 514);

    let mut video_state_mut = harness
        .app
        .world_mut()
        .get_mut::<VideoPlayerState>(player_entity)
        .unwrap();
    video_state_mut.bpm = 120.0;
    video_state_mut.offset_frames = 1_000_000;
    *video_state_mut.video_data.lock().unwrap() =
        Some(Ok(vut_audio::widgets::video_player::VideoData {
            width: 320,
            height: 240,
            fps: 24.0,
            duration_frames: 1000,
            current_stream_frame: 0,
        }));
    video_state_mut.error = None;

    harness.app.update();

    let video_state = harness
        .app
        .world()
        .get::<VideoPlayerState>(player_entity)
        .unwrap();

    assert_eq!(video_state.current_frame, 0);
}

#[test]
fn test_video_player_timeline_out_of_bounds() {
    let mut harness = vut_audio::new_audio_test_harness();

    harness
        .app
        .add_message::<bevy::input::keyboard::KeyboardInput>();
    harness.app.add_message::<bevy::input::mouse::MouseWheel>();
    harness.app.add_message::<bevy::input::mouse::MouseMotion>();
    harness
        .app
        .add_message::<bevy::input::mouse::MouseButtonInput>();
    harness
        .app
        .init_resource::<bevy::input::ButtonInput<bevy::prelude::KeyCode>>();

    harness.app.insert_resource(Time::<()>::default());

    let video_player = VideoPlayer::new("test_video.mp4".to_string());
    harness.spawn(video_player);

    harness.app.world_mut().spawn((
        vut_audio::widgets::arrangement_timeline::ArrangementTimelineState::default(),
        vut_audio::widgets::arrangement_timeline::PlaybackPosition(1_000_000.0),
    ));

    harness.app.update();

    let mut playhead_query = harness
        .app
        .world_mut()
        .query_filtered::<&Node, With<VideoTimelinePlayhead>>();
    let playhead_node = playhead_query.iter(harness.app.world()).next().unwrap();

    if let Val::Percent(left_percent) = playhead_node.left {
        assert!(
            (left_percent - 100.0).abs() < 0.001,
            "Playhead should clamp to 100% when out of bounds"
        );
    } else {
        panic!("Playhead left should be a percentage");
    }
}

#[cfg(feature = "video")]
#[test]
fn test_video_integration_decoding_mp4() {
    use std::process::Command;

    use tempfile::tempdir;

    let dir = tempdir().unwrap();
    let video_path = dir.path().join("integration_test.mp4");
    let path_str = video_path.to_str().unwrap().to_string();

    let status = Command::new("ffmpeg")
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=16x16:rate=10",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            &path_str,
        ])
        .status();

    if status.is_err() || !status.unwrap().success() || !video_path.exists() {
        println!("Skipping test, ffmpeg not available or failed");
        return;
    }

    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::image::ImagePlugin::default());
    app.init_asset::<Image>();

    let container = app
        .world_mut()
        .spawn((
            VideoPlayerContainer,
            VideoPlayerState {
                video_path: path_str,
                fps: 10.0,
                bpm: 120.0,
                duration_frames: 10,
                ..default()
            },
        ))
        .id();

    app.world_mut()
        .spawn(vut_audio::widgets::arrangement_timeline::PlaybackPosition(
            2.0,
        ));
    app.world_mut()
        .spawn((Node::default(), VideoTimelinePlayhead));
    app.world_mut().spawn(VideoFrameDisplayBg);

    app.add_systems(Update, update_video_player);

    // Run updates to let ffmpeg initialize and decode
    for _ in 0..100 {
        app.update();
        app.world_mut().flush();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let state = app.world().get::<VideoPlayerState>(container).unwrap();
    let handle = state.frame_texture.clone().unwrap();
    let images = app.world().resource::<Assets<Image>>();
    let image = images.get(&handle).unwrap();
    let data = image.data.as_ref().unwrap();

    // Check that some non-zero data was written (real decoded frame instead of solid black)
    let has_non_zero = data.iter().any(|&b| b > 0);
    assert!(has_non_zero, "Frame data should have real decoded pixels");
}
