//! Dirty-checked visual synchronization, direct multi-touch pointer-capture with
//! [`TouchGestureArena`] arbitration, keyboard/mouse-wheel, and gamepad stepping for [`Slider`].

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
        mouse::{MouseScrollUnit, MouseWheel},
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
};
use vut_core::{DEFAULT_TOUCH_SLOP_PX, DragAxis, HapticEvent, MIN_TOUCH_TARGET_PX, PointerIdKey};

use super::{
    SLIDER_DOUBLE_TAP_SECS, SliderBindSignal, SliderFill, SliderLastTap, SliderMutQuery,
    SliderOrientation, SliderParts, SliderState, SliderThumb, SliderTouchCapture, SliderTrack,
    SliderTrackRef, SliderValueText, commit_slider_value, crossed_bipolar_origin, ordered_bounds,
};
use crate::{
    Interaction,
    accessibility::A11yNode,
    focus::{
        FocusManager, FocusStepValue, is_focusable_visible, reveal_focus_visible,
        set_focus_from_pointer,
    },
    persistence::StateKey,
    theme::UiDisabled,
    touch::{
        HapticRequest, InputModality, TouchGestureArena, window_node_contains_with_slop,
        window_node_rect,
    },
    widgets::{
        UserManipulating,
        input_control::{DirectNumericEntry, parse_direct_numeric_value},
    },
};

const SLIDER_ACTIVE_THUMB_SCALE: f32 = 1.28;

const KEY_STEP_FRACTION: f32 = 0.02;
const KEY_FINE_STEP_FRACTION: f32 = 0.0025;
const KEY_PAGE_STEP_FRACTION: f32 = 0.10;
const WHEEL_PIXEL_DIVISOR: f32 = 40.0;
const PERCENT_SCALE: f32 = 100.0;
const DIRECT_ENTRY_MAX_CHARS: usize = 24;
const SHIFT_KEYS: [KeyCode; 2] = [KeyCode::ShiftLeft, KeyCode::ShiftRight];
const BLOCKING_MODIFIERS: [KeyCode; 6] = [
    KeyCode::ControlLeft,
    KeyCode::ControlRight,
    KeyCode::AltLeft,
    KeyCode::AltRight,
    KeyCode::SuperLeft,
    KeyCode::SuperRight,
];

/// Disjoint fill and thumb queries updated by [`sync_slider_visuals`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct SliderGeometryQueries<'w, 's> {
    fills: Query<'w, 's, (&'static SliderFill, &'static mut Node), Without<SliderThumb>>,
    thumbs: Query<
        'w,
        's,
        (
            &'static SliderThumb,
            &'static mut Node,
            Option<&'static mut UiTransform>,
        ),
        Without<SliderFill>,
    >,
}

impl core::fmt::Debug for SliderGeometryQueries<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SliderGeometryQueries")
            .finish_non_exhaustive()
    }
}

#[inline]
fn apply_slider_fill(state: &SliderState, node: &mut Mut<'_, Node>) {
    let (start_pct, span_pct) = state.fill_span_percent();
    let next_start = Val::Percent(start_pct);
    let next_span = Val::Percent(span_pct);
    match state.orientation {
        SliderOrientation::Horizontal => {
            if node.as_ref().left != next_start || node.as_ref().width != next_span {
                node.left = next_start;
                node.width = next_span;
            }
        }
        SliderOrientation::Vertical => {
            if node.as_ref().bottom != next_start || node.as_ref().height != next_span {
                node.bottom = next_start;
                node.height = next_span;
            }
        }
    }
}

#[inline]
fn apply_slider_thumb(state: &SliderState, node: &mut Mut<'_, Node>) {
    let next_pos = Val::Percent(state.normalized() * PERCENT_SCALE);
    match state.orientation {
        SliderOrientation::Horizontal => {
            if node.as_ref().left != next_pos {
                node.left = next_pos;
            }
        }
        SliderOrientation::Vertical => {
            if node.as_ref().bottom != next_pos {
                node.bottom = next_pos;
            }
        }
    }
}

/// Synchronizes fill bars, thumb pips, active drag lift scale, and tabular readout text strictly
/// for changed [`SliderState`]s or drag transitions, producing zero ECS change ticks on static frames.
pub fn sync_slider_visuals(
    changed_sliders: Query<
        '_,
        '_,
        (Entity, &SliderState, Option<&SliderParts>),
        Changed<SliderState>,
    >,
    started_drag: Query<'_, '_, &SliderParts, Added<UserManipulating>>,
    mut ended_drag: RemovedComponents<'_, '_, UserManipulating>,
    parts_q: Query<'_, '_, &SliderParts>,
    all_sliders: Query<'_, '_, &SliderState>,
    mut geometry: SliderGeometryQueries<'_, '_>,
    mut readouts: Query<'_, '_, (&SliderValueText, &mut Text)>,
) {
    for parts in &started_drag {
        if let Ok((_, _, Some(mut tf))) = geometry.thumbs.get_mut(parts.thumb) {
            let active = Vec2::splat(SLIDER_ACTIVE_THUMB_SCALE);
            if tf.as_ref().scale != active {
                tf.scale = active;
            }
        }
    }
    for ended_ent in ended_drag.read() {
        if let Ok(parts) = parts_q.get(ended_ent)
            && let Ok((_, _, Some(mut tf))) = geometry.thumbs.get_mut(parts.thumb)
            && tf.as_ref().scale != Vec2::ONE
        {
            tf.scale = Vec2::ONE;
        }
    }

    if changed_sliders.is_empty() {
        return;
    }

    let mut any_legacy = false;
    for (_, state, parts_opt) in &changed_sliders {
        if let Some(parts) = parts_opt {
            if let Ok((_, mut node)) = geometry.fills.get_mut(parts.fill) {
                apply_slider_fill(state, &mut node);
            }
            if let Ok((_, mut node, _)) = geometry.thumbs.get_mut(parts.thumb) {
                apply_slider_thumb(state, &mut node);
            }
            if let Some(ro_ent) = parts.readout
                && let Ok((_, mut text)) = readouts.get_mut(ro_ent)
            {
                sync_slider_readout_text(state, &mut text);
            }
        } else {
            any_legacy = true;
        }
    }

    if !any_legacy {
        return;
    }

    for (fill, mut node) in &mut geometry.fills {
        let Ok((_, _, None)) = changed_sliders.get(fill.slider_entity) else {
            continue;
        };
        if let Ok(state) = all_sliders.get(fill.slider_entity) {
            apply_slider_fill(state, &mut node);
        }
    }

    for (thumb, mut node, _) in &mut geometry.thumbs {
        let Ok((_, _, None)) = changed_sliders.get(thumb.slider_entity) else {
            continue;
        };
        if let Ok(state) = all_sliders.get(thumb.slider_entity) {
            apply_slider_thumb(state, &mut node);
        }
    }

    for (readout, mut text) in &mut readouts {
        let Ok((_, _, None)) = changed_sliders.get(readout.slider_entity) else {
            continue;
        };
        if let Ok(state) = all_sliders.get(readout.slider_entity) {
            sync_slider_readout_text(state, &mut text);
        }
    }
}

pub(super) fn sync_slider_a11y(
    state: &SliderState,
    a11y: &mut Mut<'_, A11yNode>,
    value_now: Option<f32>,
) {
    let mut stack = crate::widgets::StackFmt::<48>::new();
    match state.write_value_into(&mut stack) {
        Ok(()) => crate::widgets::sync_a11y_value_str(a11y, value_now, stack.as_str()),
        Err(err) => {
            tracing::trace!("StackFmt overflow for Slider a11y: {err}");
            let heap = state.format_value();
            crate::widgets::sync_a11y_value_str(a11y, value_now, heap.as_str());
        }
    }
}

fn sync_slider_readout_text(state: &SliderState, text: &mut Mut<'_, Text>) {
    let mut stack = crate::widgets::StackFmt::<48>::new();
    match state.write_value_into(&mut stack) {
        Ok(()) => {
            crate::widgets::sync_text_in_place(text, stack.as_str());
        }
        Err(err) => {
            tracing::trace!("StackFmt overflow for Slider readout: {err}");
            let heap = state.format_value();
            crate::widgets::sync_text_in_place(text, heap.as_str());
        }
    }
}

type SliderControlQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SliderState,
        &'static mut DirectNumericEntry,
        Option<&'static Interaction>,
        Option<&'static mut A11yNode>,
        Option<&'static SliderBindSignal>,
        Option<&'static StateKey>,
    ),
>;

fn apply_direct_numeric_entry_events(
    target: Entity,
    blocked_mod: bool,
    key_events: &mut MessageReader<'_, '_, KeyboardInput>,
    sliders: &mut SliderControlQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) -> (bool, bool, Option<KeyCode>) {
    let Ok((mut state, mut entry, _, mut a11y, bind, key)) = sliders.get_mut(target) else {
        key_events.clear();
        return (false, false, None);
    };

    let mut had_entry_activity = false;
    let mut repeat_nav_key: Option<KeyCode> = None;

    for ev in key_events.read() {
        if ev.state != ButtonState::Pressed || blocked_mod {
            continue;
        }
        if entry.as_ref().active {
            had_entry_activity = true;
            match ev.key_code {
                KeyCode::Escape => {
                    entry.active = false;
                    entry.buffer.clear();
                }
                KeyCode::Backspace => {
                    entry.buffer.pop();
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    let parsed = parse_direct_numeric_value(
                        &entry.buffer,
                        state.as_ref().min,
                        state.as_ref().max,
                    );
                    entry.active = false;
                    entry.buffer.clear();
                    if let Some(val) = parsed {
                        commit_slider_value(
                            target,
                            val,
                            &mut state,
                            a11y.as_mut(),
                            bind,
                            key,
                            commands,
                        );
                    }
                }
                _ => {
                    if let Key::Character(ref s) = ev.logical_key {
                        for ch in s.chars().filter(|c| !c.is_control()) {
                            if entry.buffer.len() < DIRECT_ENTRY_MAX_CHARS {
                                entry.buffer.push(ch);
                            }
                        }
                    }
                }
            }
            continue;
        }

        if ev.repeat
            && matches!(
                ev.key_code,
                KeyCode::ArrowRight
                    | KeyCode::ArrowUp
                    | KeyCode::ArrowLeft
                    | KeyCode::ArrowDown
                    | KeyCode::PageUp
                    | KeyCode::PageDown
            )
        {
            repeat_nav_key = Some(ev.key_code);
            continue;
        }

        // Start direct numeric entry when typing a digit, '.', or '-' (when min < 0).
        if let Key::Character(ref s) = ev.logical_key
            && let Some(first) = s.chars().next()
            && (first.is_ascii_digit()
                || first == '.'
                || (first == '-' && state.as_ref().min < 0.0))
        {
            had_entry_activity = true;
            entry.original_value = state.as_ref().current;
            entry.buffer.clear();
            for ch in s.chars().take(DIRECT_ENTRY_MAX_CHARS) {
                entry.buffer.push(ch);
            }
            entry.active = true;
        }
    }
    (true, had_entry_activity, repeat_nav_key)
}

fn apply_slider_arrow_stepping(
    target: Entity,
    shift: bool,
    kb: &ButtonInput<KeyCode>,
    repeat_nav_key: Option<KeyCode>,
    sliders: &mut SliderControlQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) -> bool {
    let Ok((mut state, entry, _, mut a11y, bind, key)) = sliders.get_mut(target) else {
        return false;
    };
    if entry.active {
        return false;
    }
    let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
    let span = hi - lo;
    let step = if shift {
        span * KEY_FINE_STEP_FRACTION
    } else {
        span * KEY_STEP_FRACTION
    };
    let next_opt = if kb.just_pressed(KeyCode::Home) {
        Some(lo)
    } else if kb.just_pressed(KeyCode::End) {
        Some(hi)
    } else if kb.just_pressed(KeyCode::PageUp) || repeat_nav_key == Some(KeyCode::PageUp) {
        Some(state.as_ref().current + span * KEY_PAGE_STEP_FRACTION)
    } else if kb.just_pressed(KeyCode::PageDown) || repeat_nav_key == Some(KeyCode::PageDown) {
        Some(state.as_ref().current - span * KEY_PAGE_STEP_FRACTION)
    } else if kb.just_pressed(KeyCode::ArrowRight)
        || kb.just_pressed(KeyCode::ArrowUp)
        || matches!(repeat_nav_key, Some(KeyCode::ArrowRight | KeyCode::ArrowUp))
    {
        Some(state.as_ref().current + step)
    } else if kb.just_pressed(KeyCode::ArrowLeft)
        || kb.just_pressed(KeyCode::ArrowDown)
        || matches!(
            repeat_nav_key,
            Some(KeyCode::ArrowLeft | KeyCode::ArrowDown)
        )
    {
        Some(state.as_ref().current - step)
    } else {
        None
    };
    if let Some(next) = next_opt {
        commit_slider_value(target, next, &mut state, a11y.as_mut(), bind, key, commands);
        return true;
    }
    false
}

fn apply_slider_wheel_scrub(
    shift: bool,
    suppress_hover: bool,
    focused: Option<Entity>,
    wheel_events: &mut MessageReader<'_, '_, MouseWheel>,
    hovered_q: &Query<'_, '_, (Entity, &Interaction), With<SliderState>>,
    sliders: &mut SliderControlQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let mut wheel_lines = 0.0_f32;
    for ev in wheel_events.read() {
        let delta = if ev.y.abs() >= ev.x.abs() { ev.y } else { ev.x };
        if !delta.is_finite() {
            continue;
        }
        wheel_lines += match ev.unit {
            MouseScrollUnit::Line => delta,
            MouseScrollUnit::Pixel => delta / WHEEL_PIXEL_DIVISOR,
        };
    }
    if wheel_lines.abs() <= f32::EPSILON {
        return;
    }
    let hovered = if suppress_hover {
        None
    } else {
        hovered_q
            .iter()
            .find_map(|(e, i)| (*i == Interaction::Hovered).then_some(e))
    };
    let wheel_target = hovered.or(focused);
    if let Some(target) = wheel_target
        && let Ok((mut state, entry, _, mut a11y, bind, key)) = sliders.get_mut(target)
        && !entry.active
    {
        let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
        let frac = if shift {
            KEY_FINE_STEP_FRACTION
        } else {
            KEY_STEP_FRACTION
        };
        let next = state.as_ref().current + wheel_lines * (hi - lo) * frac;
        commit_slider_value(target, next, &mut state, a11y.as_mut(), bind, key, commands);
    }
}

/// Bundled focus, keyboard, and input-modality resources for [`handle_slider_keyboard_and_wheel`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct SliderKeyboardCtx<'w> {
    focus_manager: Option<ResMut<'w, FocusManager>>,
    keyboard: Option<Res<'w, ButtonInput<KeyCode>>>,
    modality: Option<Res<'w, InputModality>>,
}

impl core::fmt::Debug for SliderKeyboardCtx<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SliderKeyboardCtx").finish_non_exhaustive()
    }
}

/// Handles keyboard stepping (`Arrow*`/`Home`/`End`/`Page*` including OS key repeat, `Shift` fine
/// adjust), inline [`DirectNumericEntry`], and mouse-wheel scrubbing on focused or hovered
/// [`super::Slider`] widgets.
pub fn handle_slider_keyboard_and_wheel(
    mut ctx: SliderKeyboardCtx<'_>,
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    mut wheel_events: MessageReader<'_, '_, MouseWheel>,
    mut sliders: SliderControlQuery<'_, '_>,
    hovered_q: Query<'_, '_, (Entity, &Interaction), With<SliderState>>,
    mut commands: Commands<'_, '_>,
) {
    let shift = ctx
        .keyboard
        .as_deref()
        .is_some_and(|kb| kb.any_pressed(SHIFT_KEYS));
    let blocked_mod = ctx
        .keyboard
        .as_deref()
        .is_some_and(|kb| kb.any_pressed(BLOCKING_MODIFIERS));
    let suppress_hover = ctx.modality.as_deref().is_some_and(|m| m.suppress_hover());
    let focused = ctx
        .focus_manager
        .as_deref()
        .and_then(|fm| fm.focused_entity);

    if let Some(target) = focused {
        let (matched, had_entry, repeat_nav) = apply_direct_numeric_entry_events(
            target,
            blocked_mod,
            &mut key_events,
            &mut sliders,
            &mut commands,
        );
        let stepped = if matched
            && !blocked_mod
            && let Some(kb) = ctx.keyboard.as_deref()
        {
            apply_slider_arrow_stepping(target, shift, kb, repeat_nav, &mut sliders, &mut commands)
        } else {
            false
        };
        if (had_entry || stepped)
            && ctx
                .focus_manager
                .as_deref()
                .is_some_and(|fm| !fm.focus_visible)
            && let Some(fm) = ctx.focus_manager.as_deref_mut()
        {
            reveal_focus_visible(fm);
        }
    } else {
        key_events.clear();
    }

    apply_slider_wheel_scrub(
        shift,
        suppress_hover,
        focused,
        &mut wheel_events,
        &hovered_q,
        &mut sliders,
        &mut commands,
    );
}

/// Applies directional gamepad [`FocusStepValue`] messages to focused [`super::Slider`] widgets.
pub fn handle_slider_focus_step_values(
    mut events: MessageReader<'_, '_, FocusStepValue>,
    mut sliders: SliderMutQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    for ev in events.read() {
        if !ev.delta.is_finite() {
            continue;
        }
        let Ok((mut state, mut a11y, bind, key)) = sliders.get_mut(ev.target) else {
            continue;
        };
        let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
        let frac = if ev.fine {
            KEY_FINE_STEP_FRACTION
        } else {
            KEY_STEP_FRACTION
        };
        let next = state.as_ref().current + ev.delta * (hi - lo) * frac;
        commit_slider_value(
            ev.target,
            next,
            &mut state,
            a11y.as_mut(),
            bind,
            key,
            &mut commands,
        );
    }
}

#[inline]
fn project_touch_to_slider_value(
    pos: Vec2,
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
    ui_scale: Option<&UiScale>,
    state: &SliderState,
) -> Option<f32> {
    if !pos.x.is_finite() || !pos.y.is_finite() {
        return None;
    }
    let (tl, size) = window_node_rect(computed, gt, ui_scale)?;
    let frac = match state.orientation {
        SliderOrientation::Horizontal => ((pos.x - tl.x) / size.x.max(1.0)).clamp(0.0, 1.0),
        SliderOrientation::Vertical => (1.0 - (pos.y - tl.y) / size.y.max(1.0)).clamp(0.0, 1.0),
    };
    let (lo, hi) = ordered_bounds(state.min, state.max);
    Some(lo + frac * (hi - lo))
}

#[inline]
fn resolve_slider_touch_axis(
    arena: Option<&TouchGestureArena>,
    key: PointerIdKey,
    delta: Vec2,
) -> Option<DragAxis> {
    if let Some(axis) = arena.and_then(|a| a.active_axis(key)) {
        return Some(axis);
    }
    if delta.length_squared() >= DEFAULT_TOUCH_SLOP_PX * DEFAULT_TOUCH_SLOP_PX {
        Some(if delta.y.abs() >= delta.x.abs() {
            DragAxis::Vertical
        } else {
            DragAxis::Horizontal
        })
    } else {
        None
    }
}

type SliderTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut SliderState,
        &'static mut SliderTouchCapture,
        &'static mut SliderLastTap,
        &'static SliderTrackRef,
        Option<&'static mut A11yNode>,
        Option<&'static SliderBindSignal>,
        Option<&'static StateKey>,
        (
            Option<&'static UiDisabled>,
            Option<&'static Node>,
            Option<&'static Visibility>,
            Option<&'static InheritedVisibility>,
        ),
    ),
>;

/// Bundled resources for [`handle_slider_touch_capture`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct SliderTouchCtx<'w> {
    arena: Option<ResMut<'w, TouchGestureArena>>,
    time: Option<Res<'w, Time>>,
    ui_scale: Option<Res<'w, UiScale>>,
    focus_manager: Option<ResMut<'w, FocusManager>>,
    haptics: Option<MessageWriter<'w, HapticRequest>>,
}

impl core::fmt::Debug for SliderTouchCtx<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SliderTouchCtx").finish_non_exhaustive()
    }
}

fn find_closest_slider_for_touch(
    pos: Vec2,
    ui_scale: Option<&UiScale>,
    sliders: &SliderTouchQuery<'_, '_>,
    tracks: &Query<'_, '_, (&ComputedNode, &UiGlobalTransform), With<SliderTrack>>,
) -> Option<Entity> {
    let mut best: Option<(Entity, f32)> = None;
    for (ent, state, capture, _, track_ref, _, _, _, (disabled, node, vis, inh)) in sliders {
        if capture.captured.is_some()
            || disabled.is_some_and(|d| d.0)
            || !is_focusable_visible(node, vis, inh)
        {
            continue;
        }
        let Ok((cn, gt)) = tracks.get(track_ref.0) else {
            continue;
        };
        if !window_node_contains_with_slop(pos, cn, gt, ui_scale, MIN_TOUCH_TARGET_PX) {
            continue;
        }
        let Some((tl, size)) = window_node_rect(cn, gt, ui_scale) else {
            continue;
        };
        let center = tl + size * 0.5;
        let cross_dist = match state.orientation {
            SliderOrientation::Horizontal => (pos.y - center.y).abs(),
            SliderOrientation::Vertical => (pos.x - center.x).abs(),
        };
        if best.is_none_or(|(_, d)| cross_dist < d) {
            best = Some((ent, cross_dist));
        }
    }
    best.map(|(e, _)| e)
}

/// Direct multi-touch pointer-capture and [`TouchGestureArena`] axis arbitration for [`super::Slider`].
///
/// - Expands hit-testing symmetrically to `>= 48 dp` (`MIN_TOUCH_TARGET_PX`) and picks the closest
///   row/column when sliders are densely stacked.
/// - Defers touch-down mutation until `8 dp` slop resolves: matching-axis drags claim exclusive
///   pointer ownership in [`TouchGestureArena`] and remain captured even when the finger drifts far
///   off the thin track; orthogonal drags yield immediately to parent [`ScrollView`](crate::ScrollView)s.
/// - Clean taps jump to the tapped position; double-taps within `0.30 s` reset to `default_value`.
pub fn handle_slider_touch_capture(
    mut touch_events: MessageReader<'_, '_, TouchInput>,
    mut ctx: SliderTouchCtx<'_>,
    tracks: Query<'_, '_, (&ComputedNode, &UiGlobalTransform), With<SliderTrack>>,
    mut sliders: SliderTouchQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    if touch_events.is_empty() {
        return;
    }
    let now_opt = ctx
        .time
        .as_deref()
        .map(Time::elapsed_secs)
        .filter(|t| t.is_finite());

    for ev in touch_events.read() {
        let key = PointerIdKey(ev.id);
        match ev.phase {
            TouchPhase::Started => {
                if ctx
                    .arena
                    .as_deref()
                    .is_some_and(|a| a.owner_of(key).is_some())
                {
                    continue;
                }
                if let Some(hit_ent) = find_closest_slider_for_touch(
                    ev.position,
                    ctx.ui_scale.as_deref(),
                    &sliders,
                    &tracks,
                ) && let Ok((_, _, mut capture, ..)) = sliders.get_mut(hit_ent)
                {
                    capture.pending = Some((key, ev.position));
                }
            }
            TouchPhase::Moved => {
                for (ent, mut state, mut capture, mut tap, track_ref, mut a11y, bind, skey, _) in
                    &mut sliders
                {
                    if capture.as_ref().captured == Some(key) {
                        if let Ok((cn, gt)) = tracks.get(track_ref.0)
                            && let Some(target) = project_touch_to_slider_value(
                                ev.position,
                                cn,
                                gt,
                                ctx.ui_scale.as_deref(),
                                state.as_ref(),
                            )
                        {
                            let prev = state.as_ref().current;
                            if commit_slider_value(
                                ent,
                                target,
                                &mut state,
                                a11y.as_mut(),
                                bind,
                                skey,
                                &mut commands,
                            ) && crossed_bipolar_origin(
                                state.as_ref(),
                                prev,
                                state.as_ref().current,
                            ) && let Some(ref mut hw) = ctx.haptics
                            {
                                hw.write(HapticRequest(HapticEvent::DetentSnap));
                            }
                        }
                        break;
                    }

                    let Some((pending_key, start_pos)) = capture.as_ref().pending else {
                        continue;
                    };
                    if pending_key != key {
                        continue;
                    }
                    if ctx
                        .arena
                        .as_deref()
                        .is_some_and(|a| a.is_claimed_by_other(key, ent))
                    {
                        capture.pending = None;
                        continue;
                    }
                    let Some(axis) = resolve_slider_touch_axis(
                        ctx.arena.as_deref(),
                        key,
                        ev.position - start_pos,
                    ) else {
                        continue;
                    };
                    let desired_axis = match state.as_ref().orientation {
                        SliderOrientation::Horizontal => DragAxis::Horizontal,
                        SliderOrientation::Vertical => DragAxis::Vertical,
                    };
                    if axis != desired_axis {
                        // Orthogonal drag -> yield cleanly to parent ScrollView with zero mutation.
                        capture.pending = None;
                        continue;
                    }
                    let claimed = ctx
                        .arena
                        .as_deref_mut()
                        .is_none_or(|a| a.claim_pointer(key, ent));
                    if !claimed {
                        capture.pending = None;
                        continue;
                    }
                    capture.pending = None;
                    capture.captured = Some(key);
                    tap.last_secs = None;
                    commands.entity(ent).try_insert(UserManipulating);
                    if let Some(fm) = ctx.focus_manager.as_deref_mut() {
                        set_focus_from_pointer(fm, &mut commands, ent);
                    }
                    if let Ok((cn, gt)) = tracks.get(track_ref.0)
                        && let Some(target) = project_touch_to_slider_value(
                            ev.position,
                            cn,
                            gt,
                            ctx.ui_scale.as_deref(),
                            state.as_ref(),
                        )
                    {
                        let prev = state.as_ref().current;
                        if commit_slider_value(
                            ent,
                            target,
                            &mut state,
                            a11y.as_mut(),
                            bind,
                            skey,
                            &mut commands,
                        ) && crossed_bipolar_origin(state.as_ref(), prev, state.as_ref().current)
                            && let Some(ref mut hw) = ctx.haptics
                        {
                            hw.write(HapticRequest(HapticEvent::DetentSnap));
                        }
                    }
                    break;
                }
            }
            TouchPhase::Ended => {
                for (ent, mut state, mut capture, mut tap, track_ref, mut a11y, bind, skey, _) in
                    &mut sliders
                {
                    if capture.as_ref().captured == Some(key) {
                        capture.captured = None;
                        commands.entity(ent).try_remove::<UserManipulating>();
                        // Keep arena claim until next PreUpdate so ScrollView ignores this DragEnded.
                        break;
                    }
                    if capture.as_ref().pending.is_some_and(|(p, _)| p == key) {
                        capture.pending = None;
                        if ctx
                            .arena
                            .as_deref()
                            .is_some_and(|a| a.is_claimed_by_other(key, ent))
                        {
                            break;
                        }
                        if let Some(fm) = ctx.focus_manager.as_deref_mut() {
                            set_focus_from_pointer(fm, &mut commands, ent);
                        }
                        if let Some(now) = now_opt {
                            if tap.as_ref().last_secs.is_some_and(|prev| {
                                (now - prev) >= 0.0 && (now - prev) < SLIDER_DOUBLE_TAP_SECS
                            }) {
                                tap.last_secs = None;
                                let reset = state.as_ref().default_value;
                                if commit_slider_value(
                                    ent,
                                    reset,
                                    &mut state,
                                    a11y.as_mut(),
                                    bind,
                                    skey,
                                    &mut commands,
                                ) && let Some(ref mut hw) = ctx.haptics
                                {
                                    hw.write(HapticRequest(HapticEvent::DetentSnap));
                                }
                                break;
                            }
                            tap.last_secs = Some(now);
                        }
                        if let Ok((cn, gt)) = tracks.get(track_ref.0)
                            && let Some(target) = project_touch_to_slider_value(
                                ev.position,
                                cn,
                                gt,
                                ctx.ui_scale.as_deref(),
                                state.as_ref(),
                            )
                            && commit_slider_value(
                                ent,
                                target,
                                &mut state,
                                a11y.as_mut(),
                                bind,
                                skey,
                                &mut commands,
                            )
                            && let Some(ref mut hw) = ctx.haptics
                        {
                            hw.write(HapticRequest(HapticEvent::Selection));
                        }
                        break;
                    }
                }
            }
            TouchPhase::Canceled => {
                for (ent, _, mut capture, ..) in &mut sliders {
                    if capture.as_ref().captured == Some(key) {
                        capture.captured = None;
                        commands.entity(ent).try_remove::<UserManipulating>();
                        if let Some(arena) = ctx.arena.as_deref_mut() {
                            arena.release_pointer(key, ent);
                        }
                    } else if capture.as_ref().pending.is_some_and(|(p, _)| p == key) {
                        capture.pending = None;
                    }
                }
            }
        }
    }
}
