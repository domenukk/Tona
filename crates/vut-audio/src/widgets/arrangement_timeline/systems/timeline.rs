use bevy::prelude::*;
use vut::{Interaction, theme::ThemeTokens};

use crate::widgets::arrangement_timeline::{
    PIXELS_PER_BEAT,
    components::{
        CompLaneMarker, CompZoneMarker, LoopRegionBar, PlaybackCursor, RulerContent,
        TakeRegionMarker, TimelineContainer, TimelineContent, TrackHeadersContent,
    },
    events::CreateCompZone,
    types::{ArrangementTimelineState, LoopRegion, PlaybackPosition},
};

/// Exponential damping rate for smooth offset/zoom interpolation (higher = snappier).
const LERP_DAMPING_RATE: f32 = 15.0;

pub type ContentFilter = (
    With<TimelineContent>,
    Without<TrackHeadersContent>,
    Without<RulerContent>,
);
pub type HeadersFilter = (
    With<TrackHeadersContent>,
    Without<TimelineContent>,
    Without<RulerContent>,
);
pub type RulerFilter = (
    With<RulerContent>,
    Without<TimelineContent>,
    Without<TrackHeadersContent>,
);

type ContentViewQuery<'w, 's> =
    Query<'w, 's, (&'static mut Transform, Option<&'static mut UiTransform>), ContentFilter>;
type HeadersViewQuery<'w, 's> =
    Query<'w, 's, (&'static mut Transform, Option<&'static mut UiTransform>), HeadersFilter>;
type RulerViewQuery<'w, 's> =
    Query<'w, 's, (&'static mut Transform, Option<&'static mut UiTransform>), RulerFilter>;

pub fn update_timeline_view(
    time: Res<Time>,
    mut timeline_q: Query<
        (
            &mut ArrangementTimelineState,
            &PlaybackPosition,
            &LoopRegion,
        ),
        With<TimelineContainer>,
    >,
    mut content_q: ContentViewQuery,
    mut headers_q: HeadersViewQuery,
    mut ruler_q: RulerViewQuery,
    mut cursor_q: Query<&mut Node, With<PlaybackCursor>>,
    mut loop_bar_q: Query<&mut Node, (With<LoopRegionBar>, Without<PlaybackCursor>)>,
) {
    for (mut state, playback_pos, loop_region) in &mut timeline_q {
        let dt = time.delta_secs();
        let lerp_factor = 1.0 - (-LERP_DAMPING_RATE * dt).exp();
        let next_offset = state.offset.lerp(state.target_offset, lerp_factor);
        let next_zoom = state.zoom_x + (state.target_zoom_x - state.zoom_x) * lerp_factor;
        if (next_offset - state.offset).length_squared() > 1e-6
            || (next_zoom - state.zoom_x).abs() > 1e-6
        {
            state.offset = next_offset;
            state.zoom_x = next_zoom;
        }

        for mut node in &mut cursor_q {
            node.left = Val::Px(playback_pos.0 as f32 * PIXELS_PER_BEAT);
        }
        for mut node in &mut loop_bar_q {
            node.left = Val::Px(loop_region.start as f32 * PIXELS_PER_BEAT);
            node.width = Val::Px((loop_region.end - loop_region.start) as f32 * PIXELS_PER_BEAT);
        }
        for (mut transform, ui_transform) in &mut content_q {
            transform.translation.x = state.offset.x;
            transform.translation.y = state.offset.y;
            transform.scale = Vec3::new(state.zoom_x, 1.0, 1.0);
            if let Some(mut ui_tf) = ui_transform {
                ui_tf.translation = Val2::px(state.offset.x, state.offset.y);
                ui_tf.scale = Vec2::new(state.zoom_x, 1.0);
            }
        }
        if let Some(headers_ent) = state.track_headers
            && let Ok((mut transform, ui_transform)) = headers_q.get_mut(headers_ent)
        {
            transform.translation.y = state.offset.y;
            transform.translation.x = 0.0;
            transform.scale = Vec3::ONE;
            if let Some(mut ui_tf) = ui_transform {
                ui_tf.translation = Val2::px(0.0, state.offset.y);
                ui_tf.scale = Vec2::ONE;
            }
        }
        for (mut transform, ui_transform) in &mut ruler_q {
            transform.translation.x = state.offset.x;
            transform.scale = Vec3::new(state.zoom_x, 1.0, 1.0);
            if let Some(mut ui_tf) = ui_transform {
                ui_tf.translation.x = Val::Px(state.offset.x);
                ui_tf.scale = Vec2::new(state.zoom_x, 1.0);
            }
        }
    }
}

// Helper function used in render_timeline_comp_lanes
fn despawn_recursive(entity: Entity, commands: &mut Commands, children_q: &Query<&Children>) {
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_q);
        }
    }
    commands.entity(entity).try_despawn();
}

pub type CompElementFilter = Or<(
    With<CompLaneMarker>,
    With<TakeRegionMarker>,
    With<CompZoneMarker>,
)>;

pub fn render_timeline_comp_lanes(
    mut commands: Commands,
    timeline_q: Query<(Entity, &ArrangementTimelineState), Changed<ArrangementTimelineState>>,
    content_q: Query<Entity, With<TimelineContent>>,
    comp_element_q: Query<Entity, CompElementFilter>,
    children_q: Query<&Children>,
) {
    let Some(content_entity) = content_q.iter().next() else {
        return;
    };

    for (timeline_entity, state) in &timeline_q {
        for entity in &comp_element_q {
            despawn_recursive(entity, &mut commands, &children_q);
        }

        commands.entity(content_entity).with_children(|parent| {
            let mut current_top = 10.0;

            for (track_idx, comp_state) in state.track_comping.iter().enumerate() {
                let track_meta = state.tracks.get(track_idx);
                let is_expanded = track_meta.is_some_and(|t| t.is_expanded);
                let track_height = track_meta.map_or(60.0, |t| t.height);

                if let Some(meta) = track_meta
                    && meta.is_automation_expanded
                {
                    super::utils::spawn_automation_drawer(
                        parent,
                        current_top,
                        track_idx,
                        timeline_entity,
                        meta,
                    );
                }

                super::utils::spawn_active_zones(parent, current_top, &comp_state.active_zones);

                if is_expanded {
                    let mut lane_top = current_top + 30.0;
                    for lane in &comp_state.lanes {
                        for region in &lane.regions {
                            let left_px = region.start_beat as f32 * PIXELS_PER_BEAT;
                            let width_px = region.length_beats as f32 * PIXELS_PER_BEAT;
                            let take_id = region.id.clone().into_owned();
                            let start_beat = region.start_beat;
                            let length_beats = region.length_beats;

                            parent
                                .spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: Val::Px(left_px),
                                        top: Val::Px(lane_top),
                                        width: Val::Px(width_px),
                                        height: Val::Px(15.0),
                                        ..default()
                                    },
                                    BackgroundColor(ThemeTokens::default().success.with_alpha(0.8)),
                                    Interaction::default(),
                                    TakeRegionMarker,
                                ))
                                .observe(
                                    move |_trigger: On<PointerClick>, mut commands: Commands| {
                                        let take_id = take_id.clone();
                                        commands.entity(timeline_entity).trigger(move |entity| {
                                            CreateCompZone {
                                                target: entity,
                                                track_index: track_idx,
                                                take_id,
                                                start_beat,
                                                length_beats,
                                            }
                                        });
                                    },
                                )
                                .with_children(|node| {
                                    node.spawn((
                                        Text::new(region.id.clone().into_owned()),
                                        TextFont {
                                            font_size: bevy::text::FontSize::Px(8.0),
                                            ..default()
                                        },
                                    ));
                                });
                        }
                        lane_top += 25.0;
                    }
                }

                current_top += track_height;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_update_timeline_view_syncs_ui_transform() {
        let mut app = App::new();
        app.insert_resource(Time::<()>::default());
        app.add_systems(Update, update_timeline_view);

        let headers = app
            .world_mut()
            .spawn((
                TrackHeadersContent,
                Transform::default(),
                UiTransform::IDENTITY,
            ))
            .id();
        let content = app
            .world_mut()
            .spawn((TimelineContent, Transform::default(), UiTransform::IDENTITY))
            .id();
        let ruler = app
            .world_mut()
            .spawn((RulerContent, Transform::default(), UiTransform::IDENTITY))
            .id();

        app.world_mut().spawn((
            TimelineContainer,
            ArrangementTimelineState {
                offset: Vec2::new(-120.0, 45.0),
                target_offset: Vec2::new(-120.0, 45.0),
                zoom_x: 2.5,
                target_zoom_x: 2.5,
                track_headers: Some(headers),
                ..default()
            },
            PlaybackPosition(0.0),
            LoopRegion::default(),
        ));

        app.update();

        let content_ui = app.world().get::<UiTransform>(content).unwrap();
        assert_eq!(content_ui.translation, Val2::px(-120.0, 45.0));
        assert_eq!(content_ui.scale, Vec2::new(2.5, 1.0));

        let headers_ui = app.world().get::<UiTransform>(headers).unwrap();
        assert_eq!(headers_ui.translation, Val2::px(0.0, 45.0));
        assert_eq!(headers_ui.scale, Vec2::ONE);

        let ruler_ui = app.world().get::<UiTransform>(ruler).unwrap();
        assert_eq!(ruler_ui.translation.x, Val::Px(-120.0));
        assert_eq!(ruler_ui.scale, Vec2::new(2.5, 1.0));
    }
}
