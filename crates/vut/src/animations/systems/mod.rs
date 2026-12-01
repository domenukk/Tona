use bevy::{prelude::*, ui::CornerRadius};

use super::{
    AnimationProperty, AnimationSequence, AnimationTrack, AnimationTracks, CollapseOnMount,
    DespawnOnAnimationComplete, EaseCurve, PopOnMount,
};
use crate::surfaces::SubtreeOpacity;

const COLLAPSE_FALLBACK_HEIGHT_PX: f32 = 100.0;
const POP_SPRING_STIFFNESS: f32 = 200.0;
const POP_SPRING_DAMPING: f32 = 15.0;
const FINAL_EASE_SNAP_TOLERANCE: f32 = 1e-5;

#[inline]
const fn sanitize_dt(delta: f32) -> f32 {
    if delta.is_finite() {
        delta.max(0.0)
    } else {
        0.0
    }
}

#[inline]
const fn f32_bits_differ(a: f32, b: f32) -> bool {
    let norm_a = if a == 0.0 { 0.0_f32 } else { a };
    let norm_b = if b == 0.0 { 0.0_f32 } else { b };
    norm_a.to_bits() != norm_b.to_bits()
}

fn set_node_if_dirty(slot: &mut Option<Mut<'_, Node>>, dirty: bool, f: impl FnOnce(&mut Node)) {
    if dirty && let Some(node) = slot.as_deref_mut() {
        f(node);
    }
}

const fn val_px_differs(current: Val, target_px: f32) -> bool {
    match current {
        Val::Px(v) => f32_bits_differ(v, target_px),
        _ => true,
    }
}

const fn rect_all_px_differs(rect: UiRect, target_px: f32) -> bool {
    val_px_differs(rect.left, target_px)
        || val_px_differs(rect.right, target_px)
        || val_px_differs(rect.top, target_px)
        || val_px_differs(rect.bottom, target_px)
}

const fn corner_px_differs(corner: CornerRadius, target_px: f32) -> bool {
    val_px_differs(corner.x, target_px) || !matches!(corner.y, Val::Auto)
}

struct TrackTargets<'a, 'w> {
    node: &'a mut Option<Mut<'w, Node>>,
    bg_color: &'a mut Option<Mut<'w, BackgroundColor>>,
    ui_transform: &'a mut Option<Mut<'w, UiTransform>>,
    subtree_opacity: &'a mut Option<Mut<'w, SubtreeOpacity>>,
    border_color: &'a mut Option<Mut<'w, BorderColor>>,
    text_color: &'a mut Option<Mut<'w, TextColor>>,
}

const fn is_node_property(property: AnimationProperty) -> bool {
    matches!(
        property,
        AnimationProperty::Width
            | AnimationProperty::Height
            | AnimationProperty::PaddingAll
            | AnimationProperty::PaddingLeft
            | AnimationProperty::PaddingRight
            | AnimationProperty::PaddingTop
            | AnimationProperty::PaddingBottom
            | AnimationProperty::MarginAll
            | AnimationProperty::MarginLeft
            | AnimationProperty::MarginRight
            | AnimationProperty::MarginTop
            | AnimationProperty::MarginBottom
            | AnimationProperty::Left
            | AnimationProperty::Right
            | AnimationProperty::Top
            | AnimationProperty::Bottom
            | AnimationProperty::BorderWidth
            | AnimationProperty::BorderRadiusTopLeft
            | AnimationProperty::BorderRadiusTopRight
            | AnimationProperty::BorderRadiusBottomRight
            | AnimationProperty::BorderRadiusBottomLeft
    )
}

fn apply_node_spacing_and_inset(
    property: AnimationProperty,
    value: f32,
    node_slot: &mut Option<Mut<'_, Node>>,
) -> bool {
    let Some(node_ref) = node_slot.as_deref() else {
        return true;
    };
    match property {
        AnimationProperty::PaddingAll => {
            let dirty = rect_all_px_differs(node_ref.padding, value);
            set_node_if_dirty(node_slot, dirty, |n| {
                n.padding = UiRect::all(Val::Px(value));
            });
        }
        AnimationProperty::PaddingLeft => {
            let dirty = val_px_differs(node_ref.padding.left, value);
            set_node_if_dirty(node_slot, dirty, |n| n.padding.left = Val::Px(value));
        }
        AnimationProperty::PaddingRight => {
            let dirty = val_px_differs(node_ref.padding.right, value);
            set_node_if_dirty(node_slot, dirty, |n| n.padding.right = Val::Px(value));
        }
        AnimationProperty::PaddingTop => {
            let dirty = val_px_differs(node_ref.padding.top, value);
            set_node_if_dirty(node_slot, dirty, |n| n.padding.top = Val::Px(value));
        }
        AnimationProperty::PaddingBottom => {
            let dirty = val_px_differs(node_ref.padding.bottom, value);
            set_node_if_dirty(node_slot, dirty, |n| n.padding.bottom = Val::Px(value));
        }
        AnimationProperty::MarginAll => {
            let dirty = rect_all_px_differs(node_ref.margin, value);
            set_node_if_dirty(node_slot, dirty, |n| n.margin = UiRect::all(Val::Px(value)));
        }
        AnimationProperty::MarginLeft => {
            let dirty = val_px_differs(node_ref.margin.left, value);
            set_node_if_dirty(node_slot, dirty, |n| n.margin.left = Val::Px(value));
        }
        AnimationProperty::MarginRight => {
            let dirty = val_px_differs(node_ref.margin.right, value);
            set_node_if_dirty(node_slot, dirty, |n| n.margin.right = Val::Px(value));
        }
        AnimationProperty::MarginTop => {
            let dirty = val_px_differs(node_ref.margin.top, value);
            set_node_if_dirty(node_slot, dirty, |n| n.margin.top = Val::Px(value));
        }
        AnimationProperty::MarginBottom => {
            let dirty = val_px_differs(node_ref.margin.bottom, value);
            set_node_if_dirty(node_slot, dirty, |n| n.margin.bottom = Val::Px(value));
        }
        AnimationProperty::Left => {
            let dirty = val_px_differs(node_ref.left, value);
            set_node_if_dirty(node_slot, dirty, |n| n.left = Val::Px(value));
        }
        AnimationProperty::Right => {
            let dirty = val_px_differs(node_ref.right, value);
            set_node_if_dirty(node_slot, dirty, |n| n.right = Val::Px(value));
        }
        AnimationProperty::Top => {
            let dirty = val_px_differs(node_ref.top, value);
            set_node_if_dirty(node_slot, dirty, |n| n.top = Val::Px(value));
        }
        AnimationProperty::Bottom => {
            let dirty = val_px_differs(node_ref.bottom, value);
            set_node_if_dirty(node_slot, dirty, |n| n.bottom = Val::Px(value));
        }
        _ => return false,
    }
    true
}

fn apply_node_property(
    property: AnimationProperty,
    value: f32,
    node_slot: &mut Option<Mut<'_, Node>>,
) -> bool {
    if !is_node_property(property) {
        return false;
    }
    if apply_node_spacing_and_inset(property, value, node_slot) {
        return true;
    }
    let Some(node_ref) = node_slot.as_deref() else {
        return true;
    };

    match property {
        AnimationProperty::Width => {
            let next = if matches!(node_ref.width, Val::Percent(_)) {
                Val::Percent(value)
            } else {
                Val::Px(value)
            };
            let dirty = node_ref.width != next;
            set_node_if_dirty(node_slot, dirty, |n| n.width = next);
        }
        AnimationProperty::Height => {
            let next = if matches!(node_ref.height, Val::Percent(_)) {
                Val::Percent(value)
            } else {
                Val::Px(value)
            };
            let dirty = node_ref.height != next;
            set_node_if_dirty(node_slot, dirty, |n| n.height = next);
        }
        AnimationProperty::BorderWidth => {
            let dirty = rect_all_px_differs(node_ref.border, value);
            set_node_if_dirty(node_slot, dirty, |n| n.border = UiRect::all(Val::Px(value)));
        }
        AnimationProperty::BorderRadiusTopLeft => {
            let dirty = corner_px_differs(node_ref.border_radius.top_left, value);
            let next: CornerRadius = Val::Px(value).into();
            set_node_if_dirty(node_slot, dirty, |n| n.border_radius.top_left = next);
        }
        AnimationProperty::BorderRadiusTopRight => {
            let dirty = corner_px_differs(node_ref.border_radius.top_right, value);
            let next: CornerRadius = Val::Px(value).into();
            set_node_if_dirty(node_slot, dirty, |n| n.border_radius.top_right = next);
        }
        AnimationProperty::BorderRadiusBottomRight => {
            let dirty = corner_px_differs(node_ref.border_radius.bottom_right, value);
            let next: CornerRadius = Val::Px(value).into();
            set_node_if_dirty(node_slot, dirty, |n| n.border_radius.bottom_right = next);
        }
        AnimationProperty::BorderRadiusBottomLeft => {
            let dirty = corner_px_differs(node_ref.border_radius.bottom_left, value);
            let next: CornerRadius = Val::Px(value).into();
            set_node_if_dirty(node_slot, dirty, |n| n.border_radius.bottom_left = next);
        }
        _ => {}
    }
    true
}

fn mutate_srgba_channel(base: Color, property: AnimationProperty, channel: f32) -> Color {
    let mut srgba = base.to_srgba();
    match property {
        AnimationProperty::BackgroundColorR
        | AnimationProperty::BorderColorR
        | AnimationProperty::TextColorR => srgba.red = channel,
        AnimationProperty::BackgroundColorG
        | AnimationProperty::BorderColorG
        | AnimationProperty::TextColorG => srgba.green = channel,
        AnimationProperty::BackgroundColorB
        | AnimationProperty::BorderColorB
        | AnimationProperty::TextColorB => srgba.blue = channel,
        _ => srgba.alpha = channel,
    }
    Color::from(srgba)
}

fn apply_color_track_property(
    property: AnimationProperty,
    clamped: f32,
    targets: &mut TrackTargets<'_, '_>,
) -> bool {
    match property {
        AnimationProperty::Opacity => {
            if let Some(op_ref) = targets.subtree_opacity.as_deref() {
                if f32_bits_differ(op_ref.0, clamped)
                    && let Some(op) = targets.subtree_opacity.as_deref_mut()
                {
                    op.0 = clamped;
                }
            } else if let Some(bg_ref) = targets.bg_color.as_deref() {
                let next = mutate_srgba_channel(bg_ref.0, property, clamped);
                if bg_ref.0 != next
                    && let Some(bg) = targets.bg_color.as_deref_mut()
                {
                    bg.0 = next;
                }
            }
            true
        }
        AnimationProperty::BackgroundAlpha
        | AnimationProperty::BackgroundColorR
        | AnimationProperty::BackgroundColorG
        | AnimationProperty::BackgroundColorB => {
            if let Some(bg_ref) = targets.bg_color.as_deref() {
                let next = mutate_srgba_channel(bg_ref.0, property, clamped);
                if bg_ref.0 != next
                    && let Some(bg) = targets.bg_color.as_deref_mut()
                {
                    bg.0 = next;
                }
            }
            true
        }
        AnimationProperty::BorderColorR
        | AnimationProperty::BorderColorG
        | AnimationProperty::BorderColorB
        | AnimationProperty::BorderColorA => {
            if let Some(bc_ref) = targets.border_color.as_deref() {
                let next = BorderColor::all(mutate_srgba_channel(bc_ref.top, property, clamped));
                if *bc_ref != next
                    && let Some(bc) = targets.border_color.as_deref_mut()
                {
                    *bc = next;
                }
            }
            true
        }
        AnimationProperty::TextColorR
        | AnimationProperty::TextColorG
        | AnimationProperty::TextColorB
        | AnimationProperty::TextColorA => {
            if let Some(tc_ref) = targets.text_color.as_deref() {
                let next = mutate_srgba_channel(tc_ref.0, property, clamped);
                if tc_ref.0 != next
                    && let Some(tc) = targets.text_color.as_deref_mut()
                {
                    tc.0 = next;
                }
            }
            true
        }
        _ => false,
    }
}

fn apply_transform_track_property(
    property: AnimationProperty,
    current_value: f32,
    targets: &mut TrackTargets<'_, '_>,
) {
    match property {
        AnimationProperty::TranslateX => {
            if let Some(ui_ref) = targets.ui_transform.as_deref()
                && val_px_differs(ui_ref.translation.x, current_value)
                && let Some(ui_tf) = targets.ui_transform.as_deref_mut()
            {
                ui_tf.translation.x = Val::Px(current_value);
            }
        }
        AnimationProperty::TranslateY => {
            if let Some(ui_ref) = targets.ui_transform.as_deref()
                && val_px_differs(ui_ref.translation.y, current_value)
                && let Some(ui_tf) = targets.ui_transform.as_deref_mut()
            {
                ui_tf.translation.y = Val::Px(current_value);
            }
        }
        AnimationProperty::ScaleX => {
            if let Some(ui_ref) = targets.ui_transform.as_deref()
                && f32_bits_differ(ui_ref.scale.x, current_value)
                && let Some(ui_tf) = targets.ui_transform.as_deref_mut()
            {
                ui_tf.scale.x = current_value;
            }
        }
        AnimationProperty::ScaleY => {
            if let Some(ui_ref) = targets.ui_transform.as_deref()
                && f32_bits_differ(ui_ref.scale.y, current_value)
                && let Some(ui_tf) = targets.ui_transform.as_deref_mut()
            {
                ui_tf.scale.y = current_value;
            }
        }
        AnimationProperty::ScaleUniform => {
            let next_ui = Vec2::splat(current_value);
            if let Some(ui_ref) = targets.ui_transform.as_deref()
                && ui_ref.scale != next_ui
                && let Some(ui_tf) = targets.ui_transform.as_deref_mut()
            {
                ui_tf.scale = next_ui;
            }
        }
        AnimationProperty::Rotation => {
            let next_ui = Rot2::radians(current_value);
            if let Some(ui_ref) = targets.ui_transform.as_deref()
                && ui_ref.rotation != next_ui
                && let Some(ui_tf) = targets.ui_transform.as_deref_mut()
            {
                ui_tf.rotation = next_ui;
            }
        }
        _ => {}
    }
}

fn apply_track_property(
    property: AnimationProperty,
    current_value: f32,
    targets: &mut TrackTargets<'_, '_>,
) {
    if apply_node_property(property, current_value, targets.node) {
        return;
    }
    if apply_color_track_property(property, current_value.clamp(0.0, 1.0), targets) {
        return;
    }
    apply_transform_track_property(property, current_value, targets);
}

fn step_and_apply_track(
    track: &mut AnimationTrack,
    safe_dt: f32,
    policy: vut_core::MotionPolicy,
    targets: &mut TrackTargets<'_, '_>,
) -> bool {
    if !track.active {
        return false;
    }

    if !track.elapsed.is_finite() || track.elapsed < 0.0 {
        track.elapsed = 0.0;
    }
    let start = if track.start.is_finite() {
        track.start
    } else {
        0.0
    };
    let target = if track.target.is_finite() {
        track.target
    } else {
        start
    };

    // Honor accessibility MotionPolicy across all legacy AnimationTrack properties.
    if matches!(policy, vut_core::MotionPolicy::None) {
        track.elapsed = track.duration.max(0.0);
        track.active = false;
        apply_track_property(track.property, target, targets);
        return false;
    }
    if matches!(policy, vut_core::MotionPolicy::Reduced)
        && matches!(
            track.property,
            AnimationProperty::TranslateX
                | AnimationProperty::TranslateY
                | AnimationProperty::ScaleX
                | AnimationProperty::ScaleY
                | AnimationProperty::ScaleUniform
                | AnimationProperty::Rotation
        )
    {
        track.elapsed = track.duration.max(0.0);
        track.active = false;
        apply_track_property(track.property, target, targets);
        return false;
    }

    let valid_duration = track.duration.is_finite() && track.duration > f32::EPSILON;
    let (t, keep_running) = if valid_duration {
        if track.looping {
            track.elapsed = (track.elapsed + safe_dt).rem_euclid(track.duration);
            let norm = (track.elapsed / track.duration).clamp(0.0, 1.0);
            (norm, true)
        } else {
            track.elapsed += safe_dt;
            let norm = (track.elapsed / track.duration).clamp(0.0, 1.0);
            let done = track.elapsed >= track.duration;
            if done {
                track.active = false;
            }
            (norm, !done)
        }
    } else {
        track.elapsed = 0.0;
        track.active = false;
        (1.0, false)
    };

    let factor = track.ease.evaluate(t);
    let current_value = if !keep_running && (factor - 1.0).abs() <= FINAL_EASE_SNAP_TOLERANCE {
        target
    } else {
        let interpolated = start + (target - start) * factor;
        if interpolated.is_finite() {
            interpolated
        } else {
            target
        }
    };

    apply_track_property(track.property, current_value, targets);
    keep_running
}

type AnimationQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut AnimationTracks,
        Option<&'static mut Node>,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut UiTransform>,
        Option<&'static mut SubtreeOpacity>,
        Option<&'static mut BorderColor>,
        Option<&'static mut TextColor>,
        Has<DespawnOnAnimationComplete>,
        Option<&'static AnimationSequence>,
    ),
>;

type SingleAnimationTrackQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut AnimationTrack,
        Option<&'static mut Node>,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut UiTransform>,
        Option<&'static mut SubtreeOpacity>,
        Option<&'static mut BorderColor>,
        Option<&'static mut TextColor>,
        Has<DespawnOnAnimationComplete>,
        Option<&'static AnimationSequence>,
    ),
    Without<AnimationTracks>,
>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn update_animations(
    clock_override: Option<Res<'_, super::MotionClockOverride>>,
    time: Res<'_, Time>,
    motion: Option<Res<'_, super::MotionSettings>>,
    mut query: AnimationQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let raw_dt = clock_override
        .as_deref()
        .and_then(|c| c.fixed_dt_secs)
        .unwrap_or_else(|| time.delta_secs());
    let safe_dt = sanitize_dt(raw_dt);
    let policy = motion
        .as_deref()
        .map_or(vut_core::MotionPolicy::Full, |m| m.policy);

    for (
        entity,
        mut tracks,
        mut node,
        mut bg_color,
        mut ui_transform,
        mut subtree_opacity,
        mut border_color,
        mut text_color,
        despawn_on_done,
        seq_opt,
    ) in &mut query
    {
        let mut targets = TrackTargets {
            node: &mut node,
            bg_color: &mut bg_color,
            ui_transform: &mut ui_transform,
            subtree_opacity: &mut subtree_opacity,
            border_color: &mut border_color,
            text_color: &mut text_color,
        };

        tracks
            .0
            .retain_mut(|track| step_and_apply_track(track, safe_dt, policy, &mut targets));

        if tracks.0.is_empty() {
            commands.entity(entity).try_remove::<AnimationTracks>();
            let seq_active = seq_opt.is_some_and(|s| s.active);
            if despawn_on_done && !seq_active {
                commands.entity(entity).try_despawn();
            }
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn update_single_animation_tracks(
    clock_override: Option<Res<'_, super::MotionClockOverride>>,
    time: Res<'_, Time>,
    motion: Option<Res<'_, super::MotionSettings>>,
    mut query: SingleAnimationTrackQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let raw_dt = clock_override
        .as_deref()
        .and_then(|c| c.fixed_dt_secs)
        .unwrap_or_else(|| time.delta_secs());
    let safe_dt = sanitize_dt(raw_dt);
    let policy = motion
        .as_deref()
        .map_or(vut_core::MotionPolicy::Full, |m| m.policy);

    for (
        entity,
        mut track,
        mut node,
        mut bg_color,
        mut ui_transform,
        mut subtree_opacity,
        mut border_color,
        mut text_color,
        despawn_on_done,
        seq_opt,
    ) in &mut query
    {
        let mut targets = TrackTargets {
            node: &mut node,
            bg_color: &mut bg_color,
            ui_transform: &mut ui_transform,
            subtree_opacity: &mut subtree_opacity,
            border_color: &mut border_color,
            text_color: &mut text_color,
        };

        if !step_and_apply_track(&mut track, safe_dt, policy, &mut targets) {
            commands.entity(entity).try_remove::<AnimationTrack>();
            let seq_active = seq_opt.is_some_and(|s| s.active);
            if despawn_on_done && !seq_active {
                commands.entity(entity).try_despawn();
            }
        }
    }
}

/// Detects `CollapseOnMount` and initializes the collapse animation.
pub(super) fn init_collapse_on_mount(
    query: Query<'_, '_, (Entity, &Node, &CollapseOnMount), Added<CollapseOnMount>>,
    mut commands: Commands<'_, '_>,
) {
    for (entity, node, collapse) in &query {
        let start_height = match node.height {
            Val::Px(px) if px.is_finite() => px,
            _ => COLLAPSE_FALLBACK_HEIGHT_PX,
        };
        commands
            .entity(entity)
            .insert(AnimationTracks::new(AnimationTrack::new(
                AnimationProperty::Height,
                start_height,
                0.0,
                collapse.duration,
                EaseCurve::CubicIn,
            )))
            .insert(DespawnOnAnimationComplete)
            .remove::<CollapseOnMount>();
    }
}

/// Detects `PopOnMount` and initializes the pop-in animation using `UiTransform` (zero 3D `Transform`).
pub(super) fn init_pop_on_mount(
    query: Query<'_, '_, (Entity, &PopOnMount, Option<&BackgroundColor>), Added<PopOnMount>>,
    mut commands: Commands<'_, '_>,
) {
    for (entity, pop, bg_color) in &query {
        let target_alpha = bg_color.map_or(1.0, |bg| bg.0.to_srgba().alpha);

        let mut tracks = AnimationTracks::default();
        tracks.add(AnimationTrack::new(
            AnimationProperty::ScaleUniform,
            0.0,
            1.0,
            pop.duration,
            EaseCurve::Spring {
                stiffness: POP_SPRING_STIFFNESS,
                damping: POP_SPRING_DAMPING,
            },
        ));
        tracks.add(AnimationTrack::new(
            AnimationProperty::BackgroundAlpha,
            0.0,
            target_alpha,
            pop.duration,
            EaseCurve::Linear,
        ));

        commands
            .entity(entity)
            .insert((tracks, UiTransform::from_scale(Vec2::ZERO)))
            .remove::<PopOnMount>();

        if let Some(bg) = bg_color {
            let mut color = bg.0.to_srgba();
            color.alpha = 0.0;
            commands
                .entity(entity)
                .insert(BackgroundColor(Color::from(color)));
        }
    }
}

/// Ticks `AnimationSequence` components and dispatches ready tracks without `ApplyDeferred` barriers.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn tick_animation_sequences(
    time: Res<'_, Time>,
    mut query: Query<'_, '_, (Entity, &mut AnimationSequence, Option<&mut AnimationTracks>)>,
    mut ready: Local<'_, Vec<(AnimationTrack, f32)>>,
    mut pending: Local<'_, Vec<(AnimationTrack, f32)>>,
    mut commands: Commands<'_, '_>,
) {
    let safe_dt = sanitize_dt(time.delta_secs());

    for (entity, mut seq, existing_tracks) in &mut query {
        if !seq.as_ref().active {
            if seq.as_ref().tracks.is_empty() {
                commands.entity(entity).try_remove::<AnimationSequence>();
            }
            continue;
        }

        if !seq.elapsed.is_finite() || seq.elapsed < 0.0 {
            seq.elapsed = 0.0;
        }
        seq.elapsed += safe_dt;
        let elapsed = seq.elapsed;

        let any_ready = seq
            .tracks
            .iter()
            .any(|(_, delay)| !delay.is_finite() || *delay <= elapsed);

        if any_ready {
            ready.clear();
            pending.clear();
            for (track, delay) in seq.tracks.drain(..) {
                if !delay.is_finite() || delay <= elapsed {
                    let sort_key = if delay.is_finite() {
                        delay
                    } else {
                        f32::NEG_INFINITY
                    };
                    ready.push((track, sort_key));
                } else {
                    pending.push((track, delay));
                }
            }
            seq.tracks.extend(pending.drain(..));
            ready.sort_by(|a, b| a.1.total_cmp(&b.1));

            if let Some(mut tracks) = existing_tracks {
                tracks.0.extend(ready.drain(..).map(|(track, _)| track));
            } else {
                let collected: Vec<AnimationTrack> =
                    ready.drain(..).map(|(track, _)| track).collect();
                commands.entity(entity).insert(AnimationTracks(collected));
            }
        }

        if seq.tracks.is_empty() {
            seq.active = false;
            commands.entity(entity).try_remove::<AnimationSequence>();
        }
    }
}
