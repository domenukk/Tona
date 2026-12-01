mod live;
mod menus;

use std::collections::HashMap;

use bevy::prelude::*;
pub use live::{
    LiveRecordingPeaks, update_live_recording_clips, update_live_waveform_bars,
    update_timeline_clip_animations,
};
use menus::{spawn_clip_context_menu, spawn_flatten_confirm_modal, spawn_pitch_editor_modal};
use vut::{
    Interaction,
    animations::{AnimationProperty, AnimationTrack, AnimationTracks, EaseCurve},
    drag_drop::AudioClipPayload,
    portal::{PortalAnchor, PortalAnchorMarker},
    theme::ThemeTokens,
};

use crate::widgets::arrangement_timeline::{
    PIXELS_PER_BEAT,
    components::{
        ClipIndex, JustSplitClips, LeftResizeHandle, RightResizeHandle, TimelineClipMarker,
        TimelineContent,
    },
    events::{ClipDragEnd, ClipDragStart, CrossfadeClips, QuantizeAudio, SplitClip},
    handlers::{
        MIN_CLIP_DURATION_BEATS, handle_clip_drag, handle_left_resize, handle_right_resize,
    },
    types::{ArrangementTimelineState, TimelineTool},
};

/// Marker for clip-owned modal anchors, modal portals, and context-menu portals
/// so re-renders despawn them deterministically alongside `TimelineClipMarker` entities.
#[derive(Component, Debug)]
pub struct TimelineClipOverlay;

pub type ClipCleanupFilter = Or<(With<TimelineClipMarker>, With<TimelineClipOverlay>)>;

pub(super) const TOP_PADDING_PX: f32 = 10.0;
pub(super) const DEFAULT_TRACK_HEIGHT_PX: f32 = 60.0;
pub(super) const CLIP_HEIGHT_PX: f32 = 20.0;
const LANE_START_OFFSET_PX: f32 = 30.0;
const LANE_STRIDE_PX: f32 = 25.0;
const LANE_BG_HEIGHT_PX: f32 = 22.0;
const LANE_BG_ALPHA: f32 = 0.5;
const LANE_REGION_ALPHA: f32 = 0.3;
const LANE_LABEL_FONT_PX: f32 = 10.0;
const CLIP_CORNER_RADIUS_PX: f32 = 4.0;
const CLIP_LABEL_FONT_PX: f32 = 12.0;
const SPLIT_MATCH_TOLERANCE_BEATS: f64 = 0.01;
const SPLIT_RECOIL_PX: f32 = 20.0;
const SPLIT_ANIM_DURATION_SECS: f32 = 0.3;
const CONTEXT_MENU_OFFSET_Y_PX: f32 = 20.0;
const WARP_MARKER_WIDTH_PX: f32 = 2.0;
const PERCENT_SCALE: f32 = 100.0;
const FADE_OVERLAY_ALPHA: f32 = 0.3;
const RESIZE_HANDLE_WIDTH_PX: f32 = 10.0;
const RESIZE_HANDLE_ALPHA: f32 = 0.2;

pub(super) fn despawn_recursive(
    entity: Entity,
    commands: &mut Commands,
    children_q: &Query<&Children>,
) {
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_q);
        }
    }
    commands.entity(entity).try_despawn();
}

fn track_top_offset(state: &ArrangementTimelineState, track_index: usize) -> f32 {
    let mut top = TOP_PADDING_PX;
    for idx in 0..track_index {
        top += state
            .tracks
            .get(idx)
            .map_or(DEFAULT_TRACK_HEIGHT_PX, |track| {
                if track.height.is_finite() {
                    track.height
                } else {
                    DEFAULT_TRACK_HEIGHT_PX
                }
            });
    }
    top
}

fn spawn_comp_lanes(
    parent: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
    state: &ArrangementTimelineState,
    theme: &ThemeTokens,
) {
    let lane_bg = theme.surface_dim.with_alpha(LANE_BG_ALPHA);
    let region_bg = theme.primary.with_alpha(LANE_REGION_ALPHA);

    for (track_idx, comp_state) in state.track_comping.iter().enumerate() {
        let lane_start_y = track_top_offset(state, track_idx) + LANE_START_OFFSET_PX;

        for (lane_idx, lane) in comp_state.lanes.iter().enumerate() {
            let lane_y = lane_start_y + lane_idx as f32 * LANE_STRIDE_PX;

            parent.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(lane_y),
                    width: Val::Percent(PERCENT_SCALE),
                    height: Val::Px(LANE_BG_HEIGHT_PX),
                    ..default()
                },
                BackgroundColor(lane_bg),
                TimelineClipMarker,
            ));

            for region in &lane.regions {
                let left_px = region.start_beat as f32 * PIXELS_PER_BEAT;
                let width_px = region.length_beats as f32 * PIXELS_PER_BEAT;

                parent
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(left_px),
                            top: Val::Px(lane_y + 1.0),
                            width: Val::Px(width_px),
                            height: Val::Px(CLIP_HEIGHT_PX),
                            ..default()
                        },
                        BackgroundColor(region_bg),
                        TimelineClipMarker,
                    ))
                    .with_children(|lane_clip| {
                        lane_clip.spawn((
                            Text::new(lane.name.clone()),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(LANE_LABEL_FONT_PX),
                                ..default()
                            },
                        ));
                    });
            }
        }
    }
}

fn attach_clip_resize_handles(
    clip_node: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
    theme: &ThemeTokens,
    timeline_entity: Entity,
    clip_index: usize,
) {
    let handle_bg = BackgroundColor(theme.on_surface.with_alpha(RESIZE_HANDLE_ALPHA));

    clip_node
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                width: Val::Px(RESIZE_HANDLE_WIDTH_PX),
                height: Val::Percent(PERCENT_SCALE),
                ..default()
            },
            handle_bg,
            Interaction::default(),
            LeftResizeHandle,
        ))
        .observe(
            move |_trigger: On<PointerDragStart>,
                  q_state: Query<&ArrangementTimelineState>,
                  mut cmd: Commands| {
                if let Ok(state) = q_state.get(timeline_entity)
                    && let Some(clip) = state.clips.get(clip_index)
                {
                    cmd.entity(timeline_entity).trigger(|entity| ClipDragStart {
                        target: entity,
                        track_index: clip.track_index,
                        clip_index,
                        old_clip: clip.clone(),
                    });
                }
            },
        )
        .observe(
            move |mut trigger: On<PointerDrag>,
                  mut q_clip: Query<(&mut Node, &ClipIndex)>,
                  q_parent: Query<&ChildOf>,
                  mut q_state: Query<&mut ArrangementTimelineState>| {
                handle_left_resize(
                    &mut trigger,
                    &mut q_clip,
                    &q_parent,
                    &mut q_state,
                    timeline_entity,
                );
            },
        )
        .observe(
            move |_trigger: On<PointerDragEnd>,
                  q_state: Query<&ArrangementTimelineState>,
                  mut cmd: Commands| {
                if let Ok(state) = q_state.get(timeline_entity)
                    && let Some(clip) = state.clips.get(clip_index)
                {
                    cmd.entity(timeline_entity).trigger(|entity| ClipDragEnd {
                        target: entity,
                        track_index: clip.track_index,
                        clip_index,
                        new_clip: clip.clone(),
                    });
                }
            },
        );

    clip_node
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                width: Val::Px(RESIZE_HANDLE_WIDTH_PX),
                height: Val::Percent(PERCENT_SCALE),
                ..default()
            },
            handle_bg,
            Interaction::default(),
            RightResizeHandle,
        ))
        .observe(
            move |_trigger: On<PointerDragStart>,
                  q_state: Query<&ArrangementTimelineState>,
                  mut cmd: Commands| {
                if let Ok(state) = q_state.get(timeline_entity)
                    && let Some(clip) = state.clips.get(clip_index)
                {
                    cmd.entity(timeline_entity).trigger(|entity| ClipDragStart {
                        target: entity,
                        track_index: clip.track_index,
                        clip_index,
                        old_clip: clip.clone(),
                    });
                }
            },
        )
        .observe(
            move |mut trigger: On<PointerDrag>,
                  mut q_clip: Query<(&mut Node, &ClipIndex)>,
                  q_parent: Query<&ChildOf>,
                  mut q_state: Query<&mut ArrangementTimelineState>| {
                handle_right_resize(
                    &mut trigger,
                    &mut q_clip,
                    &q_parent,
                    &mut q_state,
                    timeline_entity,
                );
            },
        )
        .observe(
            move |_trigger: On<PointerDragEnd>,
                  q_state: Query<&ArrangementTimelineState>,
                  mut cmd: Commands| {
                if let Ok(state) = q_state.get(timeline_entity)
                    && let Some(clip) = state.clips.get(clip_index)
                {
                    cmd.entity(timeline_entity).trigger(|entity| ClipDragEnd {
                        target: entity,
                        track_index: clip.track_index,
                        clip_index,
                        new_clip: clip.clone(),
                    });
                }
            },
        );
}

pub fn render_timeline_clips(
    mut commands: Commands,
    timeline_q: Query<(Entity, &ArrangementTimelineState), Changed<ArrangementTimelineState>>,
    content_q: Query<Entity, With<TimelineContent>>,
    clip_q: Query<Entity, ClipCleanupFilter>,
    children_q: Query<&Children>,
    mut clip_anim_q: Query<(&ClipIndex, &mut AnimationTracks)>,
    mut just_split: ResMut<JustSplitClips>,
) {
    if timeline_q.is_empty() {
        return;
    }
    let Some(content_entity) = content_q.iter().next() else {
        return;
    };

    let mut retained_animations = HashMap::new();
    for (clip_idx, mut anims) in &mut clip_anim_q {
        if !anims.as_ref().0.is_empty() {
            retained_animations.insert(clip_idx.0, AnimationTracks(core::mem::take(&mut anims.0)));
        }
    }

    let theme = ThemeTokens::default();
    for (timeline_entity, state) in &timeline_q {
        for clip_entity in &clip_q {
            despawn_recursive(clip_entity, &mut commands, &children_q);
        }

        commands.entity(content_entity).with_children(|parent| {
            spawn_comp_lanes(parent, state, &theme);

            for (i, clip) in state.clips.iter().enumerate() {
                let top = track_top_offset(state, clip.track_index)
                    + clip.lane_index as f32 * LANE_STRIDE_PX;
                let left_px = clip.start_beat as f32 * PIXELS_PER_BEAT;
                let width_px = clip.duration_beats as f32 * PIXELS_PER_BEAT;

                let is_right_split = just_split.0.iter().position(|(track, beat)| {
                    *track == clip.track_index
                        && (*beat - clip.start_beat).abs() < SPLIT_MATCH_TOLERANCE_BEATS
                });
                let is_left_split = just_split.0.iter().position(|(track, beat)| {
                    *track == clip.track_index
                        && (*beat - (clip.start_beat + clip.duration_beats)).abs()
                            < SPLIT_MATCH_TOLERANCE_BEATS
                });

                let mut clip_entity = parent.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(left_px),
                        top: Val::Px(top),
                        width: Val::Px(width_px),
                        height: Val::Px(CLIP_HEIGHT_PX),
                        border_radius: BorderRadius::all(Val::Px(CLIP_CORNER_RADIUS_PX)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(clip.color),
                    Interaction::default(),
                    ClipIndex(i),
                    TimelineClipMarker,
                ));

                if let Some(idx) = is_right_split {
                    tracing::debug!("Adding right split animation");
                    clip_entity.insert(AnimationTracks::new(AnimationTrack::new(
                        AnimationProperty::TranslateX,
                        SPLIT_RECOIL_PX,
                        0.0,
                        SPLIT_ANIM_DURATION_SECS,
                        EaseCurve::BackOut,
                    )));
                    just_split.0.swap_remove(idx);
                } else if let Some(idx) = is_left_split {
                    tracing::debug!("Adding left split animation");
                    clip_entity.insert(AnimationTracks::new(AnimationTrack::new(
                        AnimationProperty::TranslateX,
                        -SPLIT_RECOIL_PX,
                        0.0,
                        SPLIT_ANIM_DURATION_SECS,
                        EaseCurve::BackOut,
                    )));
                    just_split.0.swap_remove(idx);
                } else if let Some(retained_anim) = retained_animations.remove(&i) {
                    clip_entity.insert(retained_anim);
                }

                let clip_entity_id = clip_entity.id();

                {
                    let mut sub_cmd = parent.commands();
                    let mut clip_cmd_draggable = sub_cmd.entity(clip_entity_id);
                    vut::drag_drop::make_entity_draggable(
                        &mut clip_cmd_draggable,
                        AudioClipPayload {
                            file_path: clip.file_path.clone(),
                            start_beat: clip.start_beat,
                            duration_beats: clip.duration_beats,
                        },
                    );
                }

                let dialog_portal = spawn_flatten_confirm_modal(parent, &theme, timeline_entity, i);
                let pitch_editor_portal = spawn_pitch_editor_modal(parent, &theme, i);
                let portal_content = spawn_clip_context_menu(
                    &mut parent.commands(),
                    &theme,
                    clip_entity_id,
                    timeline_entity,
                    i,
                    dialog_portal,
                    pitch_editor_portal,
                );

                parent
                    .commands()
                    .entity(clip_entity_id)
                    .insert(PortalAnchorMarker {
                        portal_entity: portal_content,
                        anchor: PortalAnchor::FollowParent {
                            offset: Vec2::new(0.0, CONTEXT_MENU_OFFSET_Y_PX),
                        },
                    });

                parent.commands().entity(clip_entity_id).observe(
                    move |trigger: On<PointerClick>,
                          mut visibility: Query<&mut Node>,
                          mut cmd: Commands,
                          q_state: Query<(&ArrangementTimelineState, &GlobalTransform)>| {
                        if trigger.event().button == PointerButton::Secondary {
                            if let Ok(mut node) = visibility.get_mut(portal_content) {
                                node.display = if node.display == Display::None {
                                    Display::Flex
                                } else {
                                    Display::None
                                };
                            }
                        } else if trigger.event().button == PointerButton::Primary
                            && let Ok((tl_state, transform)) = q_state.get(timeline_entity)
                            && i < tl_state.clips.len()
                        {
                            match tl_state.active_tool {
                                TimelineTool::Scissors => {
                                    let click_pos = trigger.event().pointer.position;
                                    let local_pos = transform
                                        .affine()
                                        .inverse()
                                        .transform_point3(Vec3::new(click_pos.x, click_pos.y, 0.0));
                                    let split_beat = f64::from(local_pos.x / PIXELS_PER_BEAT);
                                    if split_beat.is_finite() {
                                        cmd.entity(timeline_entity).trigger(move |entity| {
                                            SplitClip {
                                                target: entity,
                                                clip_index: i,
                                                beat: split_beat,
                                            }
                                        });
                                    }
                                }
                                TimelineTool::Quantize => {
                                    cmd.entity(timeline_entity).trigger(move |entity| {
                                        QuantizeAudio {
                                            target: entity,
                                            clip_index: i,
                                        }
                                    });
                                }
                                TimelineTool::Crossfade => {
                                    cmd.entity(timeline_entity).trigger(move |entity| {
                                        CrossfadeClips {
                                            target: entity,
                                            clip_index: i,
                                        }
                                    });
                                }
                                TimelineTool::Pointer => {}
                            }
                        }
                    },
                );

                parent
                    .commands()
                    .entity(clip_entity_id)
                    .with_children(|clip_node| {
                        let label_text = if clip.is_reversed {
                            format!("{} (R)", clip.name)
                        } else {
                            clip.name.clone()
                        };
                        clip_node.spawn((
                            Text::new(label_text),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(CLIP_LABEL_FONT_PX),
                                ..default()
                            },
                        ));

                        let safe_clip_duration = if clip.duration_beats.is_finite() {
                            clip.duration_beats.max(MIN_CLIP_DURATION_BEATS)
                        } else {
                            MIN_CLIP_DURATION_BEATS
                        };
                        for marker in &clip.warp_markers {
                            let ratio = (marker.beat / safe_clip_duration) as f32;
                            if !ratio.is_finite() {
                                continue;
                            }
                            clip_node.spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    left: Val::Px(ratio * PERCENT_SCALE),
                                    top: Val::Px(0.0),
                                    width: Val::Px(WARP_MARKER_WIDTH_PX),
                                    height: Val::Percent(PERCENT_SCALE),
                                    ..default()
                                },
                                BackgroundColor(theme.primary),
                            ));
                        }

                        if clip.fade_in.is_finite() && clip.fade_in > 0.0 {
                            clip_node.spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    left: Val::Px(0.0),
                                    top: Val::Px(0.0),
                                    width: Val::Px(clip.fade_in as f32 * PIXELS_PER_BEAT),
                                    height: Val::Percent(PERCENT_SCALE),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, FADE_OVERLAY_ALPHA)),
                            ));
                        }

                        if clip.fade_out.is_finite() && clip.fade_out > 0.0 {
                            clip_node.spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    right: Val::Px(0.0),
                                    top: Val::Px(0.0),
                                    width: Val::Px(clip.fade_out as f32 * PIXELS_PER_BEAT),
                                    height: Val::Percent(PERCENT_SCALE),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, FADE_OVERLAY_ALPHA)),
                            ));
                        }

                        attach_clip_resize_handles(clip_node, &theme, timeline_entity, i);
                    });

                parent
                    .commands()
                    .entity(clip_entity_id)
                    .observe(
                        move |_trigger: On<PointerDragStart>,
                              q_state: Query<&ArrangementTimelineState>,
                              mut cmd: Commands| {
                            if let Ok(tl_state) = q_state.get(timeline_entity)
                                && let Some(c) = tl_state.clips.get(i)
                            {
                                cmd.entity(timeline_entity).trigger(|entity| ClipDragStart {
                                    target: entity,
                                    track_index: c.track_index,
                                    clip_index: i,
                                    old_clip: c.clone(),
                                });
                            }
                        },
                    )
                    .observe(
                        move |trigger: On<PointerDrag>,
                              mut q_node: Query<(&mut Node, &ClipIndex)>,
                              mut q_state: Query<&mut ArrangementTimelineState>| {
                            handle_clip_drag(&trigger, &mut q_node, &mut q_state, timeline_entity);
                        },
                    )
                    .observe(
                        move |_trigger: On<PointerDragEnd>,
                              q_state: Query<&ArrangementTimelineState>,
                              mut cmd: Commands| {
                            if let Ok(tl_state) = q_state.get(timeline_entity)
                                && let Some(c) = tl_state.clips.get(i)
                            {
                                cmd.entity(timeline_entity).trigger(|entity| ClipDragEnd {
                                    target: entity,
                                    track_index: c.track_index,
                                    clip_index: i,
                                    new_clip: c.clone(),
                                });
                            }
                        },
                    );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::arrangement_timeline::types::{PlaybackPosition, TimelineClip};

    #[test]
    fn test_render_timeline_clips_preserves_idle_animations_and_does_not_leak_modals() {
        let mut app = App::new();
        app.init_resource::<JustSplitClips>();
        app.add_systems(Update, render_timeline_clips);

        let timeline_entity = app
            .world_mut()
            .spawn((
                ArrangementTimelineState {
                    clips: vec![TimelineClip {
                        track_index: 0,
                        start_beat: 1.0,
                        duration_beats: 2.0,
                        name: "Clip A".to_string(),
                        ..default()
                    }],
                    ..default()
                },
                PlaybackPosition(0.0),
            ))
            .id();
        app.world_mut().spawn((Node::default(), TimelineContent));

        app.update();

        let clip_entity = app
            .world_mut()
            .query_filtered::<Entity, With<TimelineClipMarker>>()
            .single(app.world())
            .expect("Expected exactly 1 rendered TimelineClipMarker");

        app.world_mut()
            .entity_mut(clip_entity)
            .insert(AnimationTracks::new(AnimationTrack::new(
                AnimationProperty::TranslateX,
                20.0,
                0.0,
                0.3,
                EaseCurve::BackOut,
            )));

        for _ in 0..5 {
            app.update();
        }
        let tracks = app
            .world()
            .get::<AnimationTracks>(clip_entity)
            .expect("Idle frames must not remove AnimationTracks");
        assert_eq!(tracks.0.len(), 1);

        let baseline_entity_count = app.world_mut().query::<Entity>().iter(app.world()).count();
        let baseline_modal_count = app
            .world_mut()
            .query::<&Name>()
            .iter(app.world())
            .filter(|n| n.as_str() == "FlattenConfirmModal" || n.as_str() == "PitchEditorModal")
            .count();
        assert_eq!(baseline_modal_count, 2);

        for step in 1..=10 {
            app.world_mut()
                .get_mut::<ArrangementTimelineState>(timeline_entity)
                .unwrap()
                .clips[0]
                .start_beat = f64::from(step);
            app.update();
        }

        let after_entity_count = app.world_mut().query::<Entity>().iter(app.world()).count();
        let after_modal_count = app
            .world_mut()
            .query::<&Name>()
            .iter(app.world())
            .filter(|n| n.as_str() == "FlattenConfirmModal" || n.as_str() == "PitchEditorModal")
            .count();
        let after_clip_markers = app
            .world_mut()
            .query_filtered::<Entity, With<TimelineClipMarker>>()
            .iter(app.world())
            .count();

        assert_eq!(after_clip_markers, 1);
        assert_eq!(after_modal_count, baseline_modal_count);
        assert_eq!(after_entity_count, baseline_entity_count);
    }
}
