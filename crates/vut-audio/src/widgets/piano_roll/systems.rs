use bevy::prelude::*;
use vut::Interaction;

use crate::widgets::piano_roll::types::{
    CcLaneContent, CcLaneMarker, CcLanesContainer, CcTool, MpeLaneMarker, MpePitchBendStalkView,
    MpePressureStalkView, MpeSlideStalkView, NoteView, PianoKeysContent, PianoRollContainer,
    PianoRollContent, PianoRollState, VelocityStalkView, VelocityStalksContent,
};

/// Base horizontal zoom in pixels per beat for `PianoRoll` transforms.
const BASE_ZOOM_X_PX: f32 = 100.0;
/// Base vertical zoom in pixels per semitone row for `PianoRoll` transforms.
const BASE_ZOOM_Y_PX: f32 = 20.0;
/// Vertical baseline offset (in pixels) for the 128-note grid.
const GRID_BASE_TOP_OFFSET_PX: f32 = -1180.0;
/// Total beat span represented across a CC lane canvas.
const CC_LANE_TOTAL_BEATS: f32 = 50.0;
/// Half-range offset for Bevy 0.20 center-origin `[-0.5, +0.5]` cursor coordinates.
const CURSOR_CENTER_OFFSET: f32 = 0.5;

/// Converts Bevy 0.20 center-origin `[-0.5, +0.5]` cursor coordinates into CC `(beat_pos, value)`.
///
/// Maps `x` left-to-right from `[-0.5, +0.5]` to `[0.0, CC_LANE_TOTAL_BEATS]` and
/// `y` bottom-to-top from `[+0.5, -0.5]` to `[0.0, 1.0]`.
#[must_use]
pub const fn normalized_cursor_to_cc(pos: Vec2) -> (f32, f32) {
    let u = (pos.x + CURSOR_CENTER_OFFSET).clamp(0.0, 1.0);
    let value = (CURSOR_CENTER_OFFSET - pos.y).clamp(0.0, 1.0);
    (u * CC_LANE_TOTAL_BEATS, value)
}

/// Replaces existing CC points within the beat range spanned by `start_pos` and `end_pos`
/// (in either drag direction) with a linear segment between the two endpoints.
pub fn apply_cc_line_segment(
    points: &mut Vec<audio_engine::data_model::automation::AutomationPoint<f32>>,
    start_pos: Vec2,
    end_pos: Vec2,
) {
    let (start_beat, start_val) = normalized_cursor_to_cc(start_pos);
    let (end_beat, end_val) = normalized_cursor_to_cc(end_pos);

    let s_beat = f64::from(start_beat);
    let e_beat = f64::from(end_beat);
    let (min_b, max_b) = (s_beat.min(e_beat), s_beat.max(e_beat));

    points.retain(|pt| pt.position_beats < min_b || pt.position_beats > max_b);
    points.push(audio_engine::data_model::automation::AutomationPoint {
        position_beats: s_beat,
        value: start_val,
        curve: audio_engine::data_model::automation::CurveType::Linear,
    });
    points.push(audio_engine::data_model::automation::AutomationPoint {
        position_beats: e_beat,
        value: end_val,
        curve: audio_engine::data_model::automation::CurveType::Linear,
    });
    points.sort_by(|a, b| a.position_beats.total_cmp(&b.position_beats));
}

type PianoRollContentFilter = (
    With<PianoRollContent>,
    Without<PianoKeysContent>,
    Without<VelocityStalksContent>,
    Without<CcLaneContent>,
);
type PianoKeysContentFilter = (
    With<PianoKeysContent>,
    Without<PianoRollContent>,
    Without<VelocityStalksContent>,
    Without<CcLaneContent>,
);
type VelocityStalksContentFilter = (
    With<VelocityStalksContent>,
    Without<PianoRollContent>,
    Without<PianoKeysContent>,
    Without<CcLaneContent>,
);
type CcLaneContentFilter = (
    With<CcLaneContent>,
    Without<PianoRollContent>,
    Without<PianoKeysContent>,
    Without<VelocityStalksContent>,
);

type PianoRollContentViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
        &'static mut Node,
    ),
    PianoRollContentFilter,
>;
type PianoKeysContentViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
        &'static mut Node,
    ),
    PianoKeysContentFilter,
>;
type VelocityStalksViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
    ),
    VelocityStalksContentFilter,
>;
type CcLaneViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
    ),
    CcLaneContentFilter,
>;

pub fn update_piano_roll_view(
    piano_roll_q: Query<&PianoRollState, (With<PianoRollContainer>, Changed<PianoRollState>)>,
    mut content_q: PianoRollContentViewQuery,
    mut keys_q: PianoKeysContentViewQuery,
    mut stalks_q: VelocityStalksViewQuery,
    mut cc_lane_q: CcLaneViewQuery,
) {
    for state in &piano_roll_q {
        let offset_x = if state.offset.x.is_finite() {
            state.offset.x
        } else {
            0.0
        };
        let offset_y = if state.offset.y.is_finite() {
            state.offset.y
        } else {
            0.0
        };
        let scale_x = if state.zoom_x.is_finite() {
            state.zoom_x / BASE_ZOOM_X_PX
        } else {
            1.0
        };
        let scale_y = if state.zoom_y.is_finite() {
            state.zoom_y / BASE_ZOOM_Y_PX
        } else {
            1.0
        };
        let content_scale = Vec3::new(scale_x, scale_y, 1.0);
        let content_ui_scale = Vec2::new(scale_x, scale_y);
        let content_ui_trans = Val2::px(offset_x, offset_y);
        let next_left = Val::Px(offset_x);
        let next_top = Val::Px(GRID_BASE_TOP_OFFSET_PX + offset_y);
        let next_offset_y_px = Val::Px(offset_y);

        for (transform_opt, ui_transform, mut node) in &mut content_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.x != offset_x
                    || tf_ref.translation.y != offset_y
                    || tf_ref.scale != content_scale
                {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.x = offset_x;
                    tf_mut.translation.y = offset_y;
                    tf_mut.scale = content_scale;
                }
            }
            if let Some(mut ui_tf) = ui_transform
                && (ui_tf.as_ref().translation != content_ui_trans
                    || ui_tf.as_ref().scale != content_ui_scale)
            {
                ui_tf.translation = content_ui_trans;
                ui_tf.scale = content_ui_scale;
            }
            let node_ref = node.as_ref();
            if node_ref.left != next_left || node_ref.top != next_top {
                let node_mut = node.as_mut();
                node_mut.left = next_left;
                node_mut.top = next_top;
            }
        }

        let keys_scale = Vec3::new(1.0, scale_y, 1.0);
        let keys_ui_scale = Vec2::new(1.0, scale_y);
        for (transform_opt, ui_transform, mut node) in &mut keys_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.y != offset_y || tf_ref.scale != keys_scale {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.y = offset_y;
                    tf_mut.scale = keys_scale;
                }
            }
            if let Some(mut ui_tf) = ui_transform
                && (ui_tf.as_ref().translation.y != next_offset_y_px
                    || ui_tf.as_ref().scale != keys_ui_scale)
            {
                ui_tf.translation.y = next_offset_y_px;
                ui_tf.scale = keys_ui_scale;
            }
            if node.as_ref().top != next_top {
                node.top = next_top;
            }
        }

        let lane_scale = Vec3::new(scale_x, 1.0, 1.0);
        let lane_ui_scale = Vec2::new(scale_x, 1.0);
        for (transform_opt, ui_transform) in &mut stalks_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.x != offset_x || tf_ref.scale != lane_scale {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.x = offset_x;
                    tf_mut.scale = lane_scale;
                }
            }
            if let Some(mut ui_tf) = ui_transform
                && (ui_tf.as_ref().translation.x != next_left
                    || ui_tf.as_ref().scale != lane_ui_scale)
            {
                ui_tf.translation.x = next_left;
                ui_tf.scale = lane_ui_scale;
            }
        }

        for (transform_opt, ui_transform) in &mut cc_lane_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.x != offset_x || tf_ref.scale != lane_scale {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.x = offset_x;
                    tf_mut.scale = lane_scale;
                }
            }
            if let Some(mut ui_tf) = ui_transform
                && (ui_tf.as_ref().translation.x != next_left
                    || ui_tf.as_ref().scale != lane_ui_scale)
            {
                ui_tf.translation.x = next_left;
                ui_tf.scale = lane_ui_scale;
            }
        }
    }
}

fn despawn_recursive(entity: Entity, commands: &mut Commands, children_q: &Query<&Children>) {
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_q);
        }
    }
    commands.entity(entity).try_despawn();
}

fn spawn_cc_lane_header(lane_builder: &mut bevy::ecs::hierarchy::ChildSpawnerCommands, cc_num: u8) {
    lane_builder.spawn((
        Text::new(format!("CC{cc_num}")),
        TextFont {
            font_size: bevy::text::FontSize::Px(10.0),
            ..default()
        },
        TextColor(Color::WHITE),
    ));
}

fn spawn_cc_lane_dots(
    dots_builder: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
    points: &[audio_engine::data_model::automation::AutomationPoint<f32>],
) {
    for window in points.windows(2) {
        let pt1 = &window[0];
        let pt2 = &window[1];

        let x1 = pt1.position_beats as f32 * 100.0;
        let y1 = pt1.value * 40.0;
        let x2 = pt2.position_beats as f32 * 100.0;
        let y2 = pt2.value * 40.0;

        let dx = x2 - x1;
        let dy = y2 - y1;
        let dist = dx.hypot(dy);

        let step = 2.0;
        let count = (dist / step) as usize;

        if count > 0 {
            for i in 0..count {
                let t = i as f32 / count as f32;
                let x = x1 + t * dx;
                let y = y1 + t * dy;

                dots_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(x),
                        bottom: Val::Px(y),
                        width: Val::Px(2.0),
                        height: Val::Px(2.0),
                        border_radius: BorderRadius::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.2, 0.8, 0.2, 0.5)),
                ));
            }
        }
    }

    for pt in points {
        let left_px = pt.position_beats as f32 * 100.0;
        let bottom_px = pt.value * 40.0;

        dots_builder.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(left_px),
                bottom: Val::Px(bottom_px),
                width: Val::Px(4.0),
                height: Val::Px(4.0),
                border_radius: BorderRadius::all(Val::Px(2.0)),
                margin: UiRect {
                    left: Val::Px(-2.0),
                    bottom: Val::Px(-2.0),
                    ..default()
                },
                ..default()
            },
            BackgroundColor(Color::srgba(0.2, 0.8, 0.2, 1.0)),
        ));
    }
}

fn spawn_cc_lane_content(
    lane_builder: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
    cc_num_val: u8,
    pr_entity: Entity,
    points: &[audio_engine::data_model::automation::AutomationPoint<f32>],
) {
    let mut content = lane_builder.spawn((
        Node {
            position_type: PositionType::Absolute,
            width: Val::Px(5000.0),
            height: Val::Percent(100.0),
            ..default()
        },
        CcLaneContent,
        Interaction::default(),
        bevy::ui::RelativeCursorPosition::default(),
    ));

    content.observe(
        move |trigger: On<PointerDrag>,
              query: Query<&bevy::ui::RelativeCursorPosition>,
              mut q_state: Query<&mut PianoRollState>| {
            if let Ok(rel_pos) = query.get(trigger.entity)
                && let Some(norm_pos) = rel_pos.normalized
                && let Ok(mut state) = q_state.get_mut(pr_entity)
            {
                let (beat_pos, value) = normalized_cursor_to_cc(norm_pos);

                if state.active_cc_tool == CcTool::Pencil
                    && let Some(lane) = state.cc_lanes.get_mut(&cc_num_val)
                {
                    lane.points
                        .push(audio_engine::data_model::automation::AutomationPoint {
                            position_beats: f64::from(beat_pos),
                            value,
                            curve: audio_engine::data_model::automation::CurveType::Linear,
                        });
                    lane.points
                        .sort_by(|a, b| a.position_beats.total_cmp(&b.position_beats));
                }
            }
        },
    );

    content.observe(
        move |trigger: On<PointerDragStart>,
              query: Query<&bevy::ui::RelativeCursorPosition>,
              mut q_state: Query<&mut PianoRollState>| {
            if let Ok(rel_pos) = query.get(trigger.entity)
                && let Some(norm_pos) = rel_pos.normalized
                && let Ok(mut state) = q_state.get_mut(pr_entity)
                && state.active_cc_tool == CcTool::Line
            {
                state.cc_line_start = Some(norm_pos);
            }
        },
    );

    content.observe(
        move |trigger: On<PointerDragEnd>,
              query: Query<&bevy::ui::RelativeCursorPosition>,
              mut q_state: Query<&mut PianoRollState>| {
            if let Ok(rel_pos) = query.get(trigger.entity)
                && let Some(norm_pos) = rel_pos.normalized
                && let Ok(mut state) = q_state.get_mut(pr_entity)
                && state.active_cc_tool == CcTool::Line
                && let Some(start_pos) = state.cc_line_start
            {
                if let Some(lane) = state.cc_lanes.get_mut(&cc_num_val) {
                    apply_cc_line_segment(&mut lane.points, start_pos, norm_pos);
                }

                state.cc_line_start = None;
            }
        },
    );

    content.with_children(|dots_builder| {
        spawn_cc_lane_dots(dots_builder, points);
    });
}

pub fn render_cc_lanes(
    mut commands: Commands,
    piano_roll_q: Query<(Entity, &PianoRollState), Changed<PianoRollState>>,
    container_q: Query<(Entity, Option<&Children>), With<CcLanesContainer>>,
    children_q: Query<&Children>,
) {
    for (piano_roll_entity, state) in &piano_roll_q {
        for (container_entity, children) in &container_q {
            if let Some(children) = children {
                for child in children.iter() {
                    despawn_recursive(child, &mut commands, &children_q);
                }
            }
            commands.entity(container_entity).with_children(|builder| {
                for (cc_num, lane) in &state.cc_lanes {
                    let points = lane.points.clone();
                    let cc_num_val = *cc_num;
                    let pr_entity = piano_roll_entity;

                    builder
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(40.0),
                                border: UiRect::top(Val::Px(1.0)),
                                flex_direction: FlexDirection::Column,
                                ..default()
                            },
                            BorderColor::all(Color::srgba(0.3, 0.3, 0.3, 1.0)),
                            BackgroundColor(Color::srgba(0.15, 0.15, 0.15, 1.0)),
                            Interaction::default(),
                            CcLaneMarker { cc_num: *cc_num },
                        ))
                        .with_children(|lane_builder| {
                            spawn_cc_lane_header(lane_builder, cc_num_val);
                            spawn_cc_lane_content(lane_builder, cc_num_val, pr_entity, &points);
                        });
                }
            });
        }
    }
}

pub fn handle_piano_roll_input(
    mut piano_roll_q: Query<(&mut PianoRollState, &Interaction), With<PianoRollContainer>>,
    mut scroll_evr: bevy::prelude::MessageReader<bevy::input::mouse::MouseWheel>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    let mut wheel_y = 0.0;
    let mut wheel_x = 0.0;
    for ev in scroll_evr.read() {
        wheel_y += ev.y;
        wheel_x += ev.x;
    }

    if wheel_y == 0.0 && wheel_x == 0.0 {
        return;
    }

    let is_ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let is_shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);

    for (mut state, interaction) in &mut piano_roll_q {
        if *interaction == Interaction::Hovered {
            if is_ctrl {
                let zoom_speed = 0.1;
                let factor = (1.0 + wheel_y * zoom_speed).max(0.1);
                if is_shift {
                    let old_zoom = state.zoom_y;
                    state.zoom_y =
                        (state.zoom_y * factor).clamp(state.min_zoom_y, state.max_zoom_y);
                    if old_zoom.is_finite() && old_zoom.abs() > f32::EPSILON {
                        state.offset.y *= state.zoom_y / old_zoom;
                    }
                } else {
                    let old_zoom = state.zoom_x;
                    state.zoom_x =
                        (state.zoom_x * factor).clamp(state.min_zoom_x, state.max_zoom_x);
                    if old_zoom.is_finite() && old_zoom.abs() > f32::EPSILON {
                        state.offset.x *= state.zoom_x / old_zoom;
                    }
                }
            } else if is_shift {
                state.offset.x += wheel_y * 20.0;
            } else {
                state.offset.y += wheel_y * 20.0;
                state.offset.x += wheel_x * 20.0;
            }
        }
    }
}

type NoteQueryFilter = (
    Without<VelocityStalkView>,
    Without<MpePressureStalkView>,
    Without<MpeSlideStalkView>,
    Without<MpePitchBendStalkView>,
);

type VelocityStalkQueryFilter = (
    Without<NoteView>,
    Without<MpePressureStalkView>,
    Without<MpeSlideStalkView>,
    Without<MpePitchBendStalkView>,
);

type MpePressureStalkQueryFilter = (
    Without<NoteView>,
    Without<VelocityStalkView>,
    Without<MpeSlideStalkView>,
    Without<MpePitchBendStalkView>,
);

type MpeSlideStalkQueryFilter = (
    Without<NoteView>,
    Without<VelocityStalkView>,
    Without<MpePressureStalkView>,
    Without<MpePitchBendStalkView>,
);

type MpePitchBendStalkQueryFilter = (
    Without<NoteView>,
    Without<VelocityStalkView>,
    Without<MpePressureStalkView>,
    Without<MpeSlideStalkView>,
);

type MpeLaneQueryFilter = (
    With<MpeLaneMarker>,
    Without<NoteView>,
    Without<VelocityStalkView>,
    Without<MpePressureStalkView>,
    Without<MpeSlideStalkView>,
    Without<MpePitchBendStalkView>,
);

pub fn update_piano_roll_elements(
    piano_roll_q: Query<&PianoRollState, Changed<PianoRollState>>,
    mut note_q: Query<(&NoteView, &mut Node), NoteQueryFilter>,
    mut stalk_q: Query<(&VelocityStalkView, &mut Node), VelocityStalkQueryFilter>,
    mut pressure_q: Query<(&MpePressureStalkView, &mut Node), MpePressureStalkQueryFilter>,
    mut slide_q: Query<(&MpeSlideStalkView, &mut Node), MpeSlideStalkQueryFilter>,
    mut pitch_bend_q: Query<(&MpePitchBendStalkView, &mut Node), MpePitchBendStalkQueryFilter>,
    mut mpe_lane_q: Query<&mut Node, MpeLaneQueryFilter>,
) {
    let base_zoom_x = 100.0;
    let base_zoom_y = 20.0;
    for state in &piano_roll_q {
        let mpe_display = if state.mpe_enabled {
            Display::Flex
        } else {
            Display::None
        };
        for mut node in &mut mpe_lane_q {
            if node.as_ref().display != mpe_display {
                node.display = mpe_display;
            }
        }

        for (note_view, mut node) in &mut note_q {
            if let Some(note) = state.notes.get(note_view.index) {
                let next_left = Val::Px(note.start_beat as f32 * base_zoom_x);
                let next_width = Val::Px(note.duration_beats as f32 * base_zoom_x);
                let next_top = Val::Px(f32::from(127_u8.saturating_sub(note.note)) * base_zoom_y);
                let node_ref = node.as_ref();
                if node_ref.left != next_left
                    || node_ref.width != next_width
                    || node_ref.top != next_top
                {
                    let node_mut = node.as_mut();
                    node_mut.left = next_left;
                    node_mut.width = next_width;
                    node_mut.top = next_top;
                }
            }
        }

        for (stalk_view, mut node) in &mut stalk_q {
            if let Some(note) = state.notes.get(stalk_view.index) {
                let next_left = Val::Px(note.start_beat as f32 * base_zoom_x);
                let next_height = Val::Percent(note.velocity * 100.0);
                if node.as_ref().left != next_left || node.as_ref().height != next_height {
                    node.left = next_left;
                    node.height = next_height;
                }
            }
        }

        for (stalk_view, mut node) in &mut pressure_q {
            if let Some(note) = state.notes.get(stalk_view.index) {
                let next_left = Val::Px(note.start_beat as f32 * base_zoom_x);
                let next_height = Val::Percent(note.pressure * 100.0);
                if node.as_ref().left != next_left || node.as_ref().height != next_height {
                    node.left = next_left;
                    node.height = next_height;
                }
            }
        }

        for (stalk_view, mut node) in &mut slide_q {
            if let Some(note) = state.notes.get(stalk_view.index) {
                let next_left = Val::Px(note.start_beat as f32 * base_zoom_x);
                let next_height = Val::Percent(note.slide * 100.0);
                if node.as_ref().left != next_left || node.as_ref().height != next_height {
                    node.left = next_left;
                    node.height = next_height;
                }
            }
        }

        for (stalk_view, mut node) in &mut pitch_bend_q {
            if let Some(note) = state.notes.get(stalk_view.index) {
                let next_left = Val::Px(note.start_beat as f32 * base_zoom_x);
                let next_height = Val::Px(note.pitch_bend * 20.0);
                if node.as_ref().left != next_left || node.as_ref().height != next_height {
                    node.left = next_left;
                    node.height = next_height;
                }
            }
        }
    }
}

const NOTE_ANIM_PRESSED_SCALE: f32 = 0.95;
const NOTE_ANIM_PRESSED_Y: f32 = 2.0;
const NOTE_ANIM_HOVERED_SCALE: f32 = 1.05;
const NOTE_ANIM_HOVERED_Y: f32 = -1.0;
const NOTE_ANIM_REST_SCALE: f32 = 1.0;
const NOTE_ANIM_REST_Y: f32 = 0.0;
const NOTE_ANIM_RATE: f32 = 15.0;
const NOTE_ANIM_SNAP_EPSILON: f32 = 1e-4;

type NoteAnimQuery<'w, 's> =
    Query<'w, 's, (&'static Interaction, &'static mut Transform), With<NoteView>>;

pub fn update_piano_roll_animations(time: Res<Time>, mut query: NoteAnimQuery) {
    let raw_dt = time.delta_secs();
    let safe_dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, 0.1)
    } else {
        0.0
    };
    let alpha = 1.0 - (-NOTE_ANIM_RATE * safe_dt).exp();

    for (interaction, mut transform) in &mut query {
        let (target_scale, target_y) = match interaction {
            Interaction::Pressed => (NOTE_ANIM_PRESSED_SCALE, NOTE_ANIM_PRESSED_Y),
            Interaction::Hovered => (NOTE_ANIM_HOVERED_SCALE, NOTE_ANIM_HOVERED_Y),
            Interaction::None => (NOTE_ANIM_REST_SCALE, NOTE_ANIM_REST_Y),
        };
        let target_vec = Vec3::splat(target_scale);
        let tf_ref = transform.as_ref();
        let cur_scale = tf_ref.scale;
        let cur_y = tf_ref.translation.y;

        if !cur_scale.is_finite() || !cur_y.is_finite() {
            let tf_mut = transform.as_mut();
            tf_mut.scale = target_vec;
            tf_mut.translation.y = target_y;
            continue;
        }
        if cur_scale == target_vec && cur_y == target_y {
            continue;
        }

        let scale_close = (cur_scale.x - target_scale).abs() <= NOTE_ANIM_SNAP_EPSILON
            && (cur_scale.y - target_scale).abs() <= NOTE_ANIM_SNAP_EPSILON
            && (cur_scale.z - target_scale).abs() <= NOTE_ANIM_SNAP_EPSILON;
        let y_close = (cur_y - target_y).abs() <= NOTE_ANIM_SNAP_EPSILON;
        if scale_close && y_close {
            let tf_mut = transform.as_mut();
            tf_mut.scale = target_vec;
            tf_mut.translation.y = target_y;
            continue;
        }
        if safe_dt <= 0.0 {
            continue;
        }

        let raw_scale = cur_scale.lerp(target_vec, alpha);
        let next_scale = if (raw_scale.x - target_scale).abs() <= NOTE_ANIM_SNAP_EPSILON {
            target_vec
        } else {
            raw_scale
        };
        let raw_y = cur_y + (target_y - cur_y) * alpha;
        let next_y = if (raw_y - target_y).abs() <= NOTE_ANIM_SNAP_EPSILON {
            target_y
        } else {
            raw_y
        };
        if next_scale != cur_scale || next_y != cur_y {
            let tf_mut = transform.as_mut();
            tf_mut.scale = next_scale;
            tf_mut.translation.y = next_y;
        }
    }
}
