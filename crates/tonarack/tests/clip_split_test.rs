use bevy::prelude::*;
use vut::animations::AnimationTracks;
use vut_audio::widgets::arrangement_timeline::{
    ArrangementTimelineState, TimelineClipMarker, TimelineContent,
    components::JustSplitClips,
    types::{PlaybackPosition, TimelineClip},
};

#[test]
fn test_clip_split_animation() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);

    app.add_systems(
        Update,
        vut_audio::widgets::arrangement_timeline::render_timeline_clips,
    );

    app.insert_resource(JustSplitClips(vec![(0, 1.0)])); // Track 0, split at beat 1.0

    let state = ArrangementTimelineState {
        clips: vec![TimelineClip {
            track_index: 0,
            start_beat: 1.0, // Matches the split!
            duration_beats: 1.0,
            color: Color::WHITE,
            ..default()
        }],
        ..Default::default()
    };
    // Spawning the state counts as a change for Changed<ArrangementTimelineState>

    app.world_mut().spawn((state, PlaybackPosition(0.0)));

    app.world_mut().spawn(TimelineContent);

    app.update();

    // Verify that AnimationTracks was added to the clip entity
    let mut query = app
        .world_mut()
        .query_filtered::<&AnimationTracks, With<TimelineClipMarker>>();
    let anims: Vec<&AnimationTracks> = query.iter(app.world()).collect();
    assert_eq!(anims.len(), 1, "Should have 1 clip with animation");
}
