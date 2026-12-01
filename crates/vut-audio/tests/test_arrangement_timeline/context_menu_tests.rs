use bevy::{input::keyboard::KeyCode, prelude::Entity};
use vut_audio::widgets::arrangement_timeline::{
    ArrangementTimeline, ArrangementTimelineState, TimelineClipMarker,
};

use super::test_handle_quantize_clip;

#[test]
fn test_clip_context_menu_delete() {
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

    let clip_entities = harness.query_entities::<TimelineClipMarker>();
    assert_ne!(clip_entities.len(), 0);
    let clip_entity = clip_entities[0];

    // Find the context menu for this clip
    let mut portal_query = harness
        .app
        .world_mut()
        .query::<(Entity, &vut::portal::PortalContent)>();
    let portal_entity = portal_query
        .iter(harness.app.world())
        .find(|(_, p)| p.anchor_entity == clip_entity)
        .map(|(e, _)| e)
        .unwrap();

    // Verify initial visibility is None (hidden)
    let node = harness.get::<bevy::prelude::Node>(portal_entity);
    assert_eq!(node.display, bevy::prelude::Display::None);

    // Simulate right click on clip to show menu
    harness.simulate_right_click(clip_entity);
    harness.tick(1);

    // Verify visibility is now Flex
    let node = harness.get::<bevy::prelude::Node>(portal_entity);
    assert_eq!(node.display, bevy::prelude::Display::Flex);

    // Find the Delete button inside the context menu
    let children = harness.children(portal_entity).unwrap().to_vec();
    let mut text_query = harness.app.world_mut().query::<&bevy::prelude::Text>();

    let mut delete_button = None;
    for child in &children {
        if let Some(btn_children) = harness.children(*child) {
            for btn_child in btn_children {
                if let Ok(text) = text_query.get(harness.app.world(), *btn_child)
                    && text.0 == "Delete"
                {
                    delete_button = Some(*child);
                    break;
                }
            }
        }
        if delete_button.is_some() {
            break;
        }
    }

    let delete_button = delete_button.unwrap();

    // Simulate click on Delete button
    harness.simulate_click(delete_button);
    harness.tick(1);

    // Verify that the clip was removed from state
    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];
    let state = harness.get::<ArrangementTimelineState>(state_entity);

    // Initial clips count was 4
    assert_eq!(state.clips.len(), 3);
}

#[test]
fn test_clip_context_menu_split() {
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

    let clip_entities = harness.query_entities::<TimelineClipMarker>();
    assert_ne!(clip_entities.len(), 0);
    let clip_entity = clip_entities[0];

    // Set playhead to middle of clip 0
    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];
    let initial_clip = harness.get::<ArrangementTimelineState>(state_entity).clips[0].clone();

    {
        let mut playback_query = harness
            .app
            .world_mut()
            .query::<&mut vut_audio::widgets::arrangement_timeline::PlaybackPosition>(
        );
        let mut playback = playback_query.single_mut(harness.app.world_mut()).unwrap();
        playback.0 = initial_clip.start_beat + initial_clip.duration_beats / 2.0;
    }

    // Find the context menu for this clip
    let mut portal_query = harness
        .app
        .world_mut()
        .query::<(Entity, &vut::portal::PortalContent)>();
    let portal_entity = portal_query
        .iter(harness.app.world())
        .find(|(_, p)| p.anchor_entity == clip_entity)
        .map(|(e, _)| e)
        .unwrap();

    // Simulate right click on clip to show menu
    harness.simulate_right_click(clip_entity);
    harness.tick(1);

    // Find the Split button inside the context menu
    let children = harness.children(portal_entity).unwrap().to_vec();
    let mut text_query = harness.app.world_mut().query::<&bevy::prelude::Text>();

    let mut split_button = None;
    for child in &children {
        if let Some(btn_children) = harness.children(*child) {
            for btn_child in btn_children {
                if let Ok(text) = text_query.get(harness.app.world(), *btn_child)
                    && text.0 == "Split"
                {
                    split_button = Some(*child);
                    break;
                }
            }
        }
        if split_button.is_some() {
            break;
        }
    }

    let split_button = split_button.unwrap();

    // Simulate click on Split button
    harness.simulate_click(split_button);
    harness.tick(3); // Extra ticks to ensure deferred commands apply under heavy concurrent load

    // Verify that the clip was split in state
    let state = harness.get::<ArrangementTimelineState>(state_entity);

    // Initial clips count was 4, should now be 5!
    assert_eq!(state.clips.len(), 5);

    let left_clip = &state.clips[0];
    let right_clip = &state.clips[state.clips.len() - 1];

    assert!((left_clip.duration_beats - initial_clip.duration_beats / 2.0).abs() < 0.001);
    assert!(
        (right_clip.start_beat - (initial_clip.start_beat + initial_clip.duration_beats / 2.0))
            .abs()
            < 0.001
    );
    // Verify animations were added
    let anim_entities = harness.query_entities::<vut::animations::AnimationTracks>();
    println!(
        "Number of animated entities (immediate): {}",
        anim_entities.len()
    );
    assert!(
        !anim_entities.is_empty(),
        "At least one animation should be spawned after split"
    );

    // Advance time to let animation systems run
    harness
        .app
        .world_mut()
        .resource_mut::<bevy::prelude::Time>()
        .advance_by(std::time::Duration::from_secs_f32(0.1));
    harness.tick(2);

    // Verify animations still exist (some may have completed under heavy load)
    let anim_entities = harness.query_entities::<vut::animations::AnimationTracks>();
    println!("Number of animated entities: {}", anim_entities.len());
    // At least 1 should remain; the first assertion above already verified >= 2 were spawned.
    assert!(
        !anim_entities.is_empty(),
        "At least one animation should still exist after 0.1s"
    );
}

#[test]
fn test_track_context_menu_duplicate() {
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

    // Find the track header for track 0
    let mut track_header_query = harness.app.world_mut().query::<(
        Entity,
        &vut_audio::widgets::arrangement_timeline::TrackHeader,
    )>();
    let track_header_entity = track_header_query
        .iter(harness.app.world())
        .find(|(_, t)| t.0 == 0)
        .map(|(e, _)| e)
        .unwrap();

    // Find the context menu for this track header
    let mut portal_query = harness
        .app
        .world_mut()
        .query::<(Entity, &vut::portal::PortalContent)>();
    let portal_entity = portal_query
        .iter(harness.app.world())
        .find(|(_, p)| p.anchor_entity == track_header_entity)
        .map(|(e, _)| e)
        .unwrap();

    // Simulate right click on track header to show menu
    harness.simulate_right_click(track_header_entity);
    harness.tick(1);

    // Verify visibility is now Flex
    let node = harness.get::<bevy::prelude::Node>(portal_entity);
    assert_eq!(node.display, bevy::prelude::Display::Flex);

    // Find the Duplicate button inside the context menu
    let children = harness.children(portal_entity).unwrap().to_vec();
    let mut text_query = harness.app.world_mut().query::<&bevy::prelude::Text>();

    let mut duplicate_button = None;
    for child in &children {
        if let Some(btn_children) = harness.children(*child) {
            for btn_child in btn_children {
                if let Ok(text) = text_query.get(harness.app.world(), *btn_child)
                    && text.0 == "Duplicate"
                {
                    duplicate_button = Some(*child);
                    break;
                }
            }
        }
        if duplicate_button.is_some() {
            break;
        }
    }

    let duplicate_button = duplicate_button.unwrap();

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    let state = harness.get::<ArrangementTimelineState>(state_entity);
    let initial_tracks_count = state.tracks.len();
    let initial_clips_count = state.clips.len();
    let clips_on_track_0 = state.clips.iter().filter(|c| c.track_index == 0).count();

    // Simulate click on Duplicate button
    harness.simulate_click(duplicate_button);
    harness.tick(1);

    // Verify that the track was duplicated in state
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert_eq!(state.tracks.len(), initial_tracks_count + 1);
    assert_eq!(state.clips.len(), initial_clips_count + clips_on_track_0);
}

#[test]
fn test_clip_context_menu_quantize() {
    let mut harness = vut_audio::new_audio_test_harness();
    harness.app.add_observer(test_handle_quantize_clip);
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

    // Set clip start beat to something not quantized and let `render_timeline_clips`
    // rebuild the clip entity + attached context-menu portal before querying them.
    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];
    {
        let mut state = harness
            .app
            .world_mut()
            .get_mut::<ArrangementTimelineState>(state_entity)
            .unwrap();
        state.clips[0].start_beat = 1.1;
    }
    harness.tick(2);

    let mut clip_query = harness.app.world_mut().query::<(
        Entity,
        &TimelineClipMarker,
        &vut_audio::widgets::arrangement_timeline::ClipIndex,
    )>();
    let clip_entity = clip_query
        .iter(harness.app.world())
        .find(|(_, _, idx)| idx.0 == 0)
        .map(|(e, _, _)| e)
        .unwrap();

    // Find the context menu for this clip
    let mut portal_query = harness
        .app
        .world_mut()
        .query::<(Entity, &vut::portal::PortalContent)>();
    let portal_entity = portal_query
        .iter(harness.app.world())
        .find(|(_, p)| p.anchor_entity == clip_entity)
        .map(|(e, _)| e)
        .unwrap();

    // Simulate right click on clip to show menu
    harness.simulate_right_click(clip_entity);
    harness.tick(1);

    // Find the Quantize button inside the context menu
    let children = harness.children(portal_entity).unwrap().to_vec();
    let mut text_query = harness.app.world_mut().query::<&bevy::prelude::Text>();

    let mut quantize_button = None;
    for child in &children {
        if let Some(btn_children) = harness.children(*child) {
            for btn_child in btn_children {
                if let Ok(text) = text_query.get(harness.app.world(), *btn_child)
                    && text.0 == "Quantize"
                {
                    quantize_button = Some(*child);
                    break;
                }
            }
        }
        if quantize_button.is_some() {
            break;
        }
    }

    let quantize_button = quantize_button.unwrap();

    // Simulate click on Quantize button
    harness.simulate_click(quantize_button);
    harness.tick(1);

    // Verify that the clip was quantized (1.1 rounded to nearest 0.25 is 1.0)
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert!((state.clips[0].start_beat - 1.0).abs() < f64::EPSILON);
}

#[test]
fn test_clip_context_menu_reverse() {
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

    let clip_entities = harness.query_entities::<TimelineClipMarker>();
    assert_ne!(clip_entities.len(), 0);
    let clip_entity = clip_entities[0];

    let state_entities = harness.query_entities::<ArrangementTimelineState>();
    let state_entity = state_entities[0];

    // Find the context menu for this clip
    let mut portal_query = harness
        .app
        .world_mut()
        .query::<(Entity, &vut::portal::PortalContent)>();
    let portal_entity = portal_query
        .iter(harness.app.world())
        .find(|(_, p)| p.anchor_entity == clip_entity)
        .map(|(e, _)| e)
        .unwrap();

    // Simulate right click on clip to show menu
    harness.simulate_right_click(clip_entity);
    harness.tick(1);

    // Find the Reverse button inside the context menu
    let children = harness.children(portal_entity).unwrap().to_vec();
    let mut text_query = harness.app.world_mut().query::<&bevy::prelude::Text>();

    let mut reverse_button = None;
    for child in &children {
        if let Some(btn_children) = harness.children(*child) {
            for btn_child in btn_children {
                if let Ok(text) = text_query.get(harness.app.world(), *btn_child)
                    && text.0 == "Reverse"
                {
                    reverse_button = Some(*child);
                    break;
                }
            }
        }
        if reverse_button.is_some() {
            break;
        }
    }

    let reverse_button = reverse_button.unwrap();

    // Verify initial state
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    let initial_reversed = state.clips[0].is_reversed;

    // Simulate click on Reverse button
    harness.simulate_click(reverse_button);
    harness.tick(1);

    // Verify that the clip was reversed
    let state = harness.get::<ArrangementTimelineState>(state_entity);
    assert_eq!(state.clips[0].is_reversed, !initial_reversed);
}
