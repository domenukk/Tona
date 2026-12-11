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

type ContentViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
    ),
    ContentFilter,
>;
type HeadersViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
    ),
    HeadersFilter,
>;
type RulerViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
    ),
    RulerFilter,
>;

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
    const SNAP_EPS: f32 = 1e-3;

    let raw_dt = time.delta_secs();
    let dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, 0.1)
    } else {
        0.0
    };
    let lerp_factor = 1.0 - (-LERP_DAMPING_RATE * dt).exp();

    for (mut state, playback_pos, loop_region) in &mut timeline_q {
        let cur_offset = state.as_ref().offset;
        let target_offset = state.as_ref().target_offset;
        let cur_zoom = state.as_ref().zoom_x;
        let target_zoom = state.as_ref().target_zoom_x;

        let next_offset = if cur_offset.distance_squared(target_offset) <= SNAP_EPS * SNAP_EPS {
            target_offset
        } else {
            cur_offset.lerp(target_offset, lerp_factor)
        };
        let next_zoom = if (target_zoom - cur_zoom).abs() <= SNAP_EPS {
            target_zoom
        } else {
            cur_zoom + (target_zoom - cur_zoom) * lerp_factor
        };
        if next_offset.x.to_bits() != cur_offset.x.to_bits()
            || next_offset.y.to_bits() != cur_offset.y.to_bits()
            || next_zoom.to_bits() != cur_zoom.to_bits()
        {
            let st_mut = state.as_mut();
            st_mut.offset = next_offset;
            st_mut.zoom_x = next_zoom;
        }

        let offset = state.as_ref().offset;
        let zoom_x = state.as_ref().zoom_x;
        let cursor_left = Val::Px(playback_pos.0 as f32 * PIXELS_PER_BEAT);
        for mut node in &mut cursor_q {
            if node.as_ref().left != cursor_left {
                node.left = cursor_left;
            }
        }
        let loop_left = Val::Px(loop_region.start as f32 * PIXELS_PER_BEAT);
        let loop_width = Val::Px((loop_region.end - loop_region.start) as f32 * PIXELS_PER_BEAT);
        for mut node in &mut loop_bar_q {
            if node.as_ref().left != loop_left || node.as_ref().width != loop_width {
                let n = node.as_mut();
                n.left = loop_left;
                n.width = loop_width;
            }
        }
        let content_scale = Vec3::new(zoom_x, 1.0, 1.0);
        let content_ui_tr = Val2::px(offset.x, offset.y);
        let content_ui_scale = Vec2::new(zoom_x, 1.0);
        for (transform_opt, ui_transform) in &mut content_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.x.to_bits() != offset.x.to_bits()
                    || tf_ref.translation.y.to_bits() != offset.y.to_bits()
                    || tf_ref.scale != content_scale
                {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.x = offset.x;
                    tf_mut.translation.y = offset.y;
                    tf_mut.scale = content_scale;
                }
            }
            if let Some(mut ui_tf) = ui_transform {
                let ui_ref = ui_tf.as_ref();
                if ui_ref.translation != content_ui_tr || ui_ref.scale != content_ui_scale {
                    let ui_mut = ui_tf.as_mut();
                    ui_mut.translation = content_ui_tr;
                    ui_mut.scale = content_ui_scale;
                }
            }
        }
        if let Some(headers_ent) = state.as_ref().track_headers {
            match headers_q.get_mut(headers_ent) {
                Ok((transform_opt, ui_transform)) => {
                    if let Some(mut transform) = transform_opt {
                        let tf_ref = transform.as_ref();
                        if tf_ref.translation.y.to_bits() != offset.y.to_bits()
                            || tf_ref.translation.x.to_bits() != 0.0_f32.to_bits()
                            || tf_ref.scale != Vec3::ONE
                        {
                            let tf_mut = transform.as_mut();
                            tf_mut.translation.y = offset.y;
                            tf_mut.translation.x = 0.0;
                            tf_mut.scale = Vec3::ONE;
                        }
                    }
                    let hdr_tr = Val2::px(0.0, offset.y);
                    if let Some(mut ui_tf) = ui_transform {
                        let ui_ref = ui_tf.as_ref();
                        if ui_ref.translation != hdr_tr || ui_ref.scale != Vec2::ONE {
                            let ui_mut = ui_tf.as_mut();
                            ui_mut.translation = hdr_tr;
                            ui_mut.scale = Vec2::ONE;
                        }
                    }
                }
                Err(err) => {
                    tracing::trace!(?headers_ent, "Track headers missing during sync: {err}");
                }
            }
        }
        let ruler_x = Val::Px(offset.x);
        for (transform_opt, ui_transform) in &mut ruler_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.x.to_bits() != offset.x.to_bits()
                    || tf_ref.scale != content_scale
                {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.x = offset.x;
                    tf_mut.scale = content_scale;
                }
            }
            if let Some(mut ui_tf) = ui_transform {
                let ui_ref = ui_tf.as_ref();
                if ui_ref.translation.x != ruler_x || ui_ref.scale != content_ui_scale {
                    let ui_mut = ui_tf.as_mut();
                    ui_mut.translation.x = ruler_x;
                    ui_mut.scale = content_ui_scale;
                }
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
