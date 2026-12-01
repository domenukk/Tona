//! Dirty-checked visual synchronization, keyboard/mouse-wheel, and gamepad stepping for [`Slider`].

use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
        mouse::{MouseScrollUnit, MouseWheel},
    },
    prelude::*,
};

use super::{
    SliderBindSignal, SliderFill, SliderMutQuery, SliderOrientation, SliderParts, SliderState,
    SliderThumb, SliderValueText, commit_slider_value, ordered_bounds,
};
use crate::{
    Interaction,
    accessibility::A11yNode,
    focus::{FocusManager, FocusStepValue},
    persistence::StateKey,
    widgets::input_control::{DirectNumericEntry, parse_direct_numeric_value},
};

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
    thumbs: Query<'w, 's, (&'static SliderThumb, &'static mut Node), Without<SliderFill>>,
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

/// Synchronizes fill bars, thumb pips, and tabular readout text strictly for changed [`SliderState`]s,
/// producing zero ECS change ticks on static frames.
pub fn sync_slider_visuals(
    changed_sliders: Query<
        '_,
        '_,
        (Entity, &SliderState, Option<&SliderParts>),
        Changed<SliderState>,
    >,
    all_sliders: Query<'_, '_, &SliderState>,
    mut geometry: SliderGeometryQueries<'_, '_>,
    mut readouts: Query<'_, '_, (&SliderValueText, &mut Text)>,
) {
    if changed_sliders.is_empty() {
        return;
    }

    let mut any_legacy = false;
    for (_, state, parts_opt) in &changed_sliders {
        if let Some(parts) = parts_opt {
            if let Ok((_, mut node)) = geometry.fills.get_mut(parts.fill) {
                apply_slider_fill(state, &mut node);
            }
            if let Ok((_, mut node)) = geometry.thumbs.get_mut(parts.thumb) {
                apply_slider_thumb(state, &mut node);
            }
            if let Some(ro_ent) = parts.readout
                && let Ok((_, mut text)) = readouts.get_mut(ro_ent)
            {
                let formatted = state.format_value();
                if text.as_ref().0 != formatted {
                    text.0 = formatted;
                }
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

    for (thumb, mut node) in &mut geometry.thumbs {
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
            let formatted = state.format_value();
            if text.as_ref().0 != formatted {
                text.0 = formatted;
            }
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
) -> bool {
    let Ok((mut state, mut entry, _, mut a11y, bind, key)) = sliders.get_mut(target) else {
        key_events.clear();
        return false;
    };

    for ev in key_events.read() {
        if ev.state != ButtonState::Pressed || blocked_mod {
            continue;
        }
        if entry.as_ref().active {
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

        // Start direct numeric entry when typing a digit, '.', or '-' (when min < 0).
        if let Key::Character(ref s) = ev.logical_key
            && let Some(first) = s.chars().next()
            && (first.is_ascii_digit()
                || first == '.'
                || (first == '-' && state.as_ref().min < 0.0))
        {
            entry.original_value = state.as_ref().current;
            entry.buffer.clear();
            for ch in s.chars().take(DIRECT_ENTRY_MAX_CHARS) {
                entry.buffer.push(ch);
            }
            entry.active = true;
        }
    }
    true
}

fn apply_slider_arrow_stepping(
    target: Entity,
    shift: bool,
    kb: &ButtonInput<KeyCode>,
    sliders: &mut SliderControlQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok((mut state, entry, _, mut a11y, bind, key)) = sliders.get_mut(target) else {
        return;
    };
    if entry.active {
        return;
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
    } else if kb.just_pressed(KeyCode::PageUp) {
        Some(state.as_ref().current + span * KEY_PAGE_STEP_FRACTION)
    } else if kb.just_pressed(KeyCode::PageDown) {
        Some(state.as_ref().current - span * KEY_PAGE_STEP_FRACTION)
    } else if kb.just_pressed(KeyCode::ArrowRight) || kb.just_pressed(KeyCode::ArrowUp) {
        Some(state.as_ref().current + step)
    } else if kb.just_pressed(KeyCode::ArrowLeft) || kb.just_pressed(KeyCode::ArrowDown) {
        Some(state.as_ref().current - step)
    } else {
        None
    };
    if let Some(next) = next_opt {
        commit_slider_value(target, next, &mut state, a11y.as_mut(), bind, key, commands);
    }
}

fn apply_slider_wheel_scrub(
    shift: bool,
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
    let wheel_target = hovered_q
        .iter()
        .find_map(|(e, i)| (*i == Interaction::Hovered).then_some(e))
        .or(focused);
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

/// Handles keyboard stepping (`Arrow*`/`Home`/`End`/`Page*`, `Shift` fine adjust), inline
/// [`DirectNumericEntry`], and mouse-wheel scrubbing on focused or hovered [`super::Slider`] widgets.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_slider_keyboard_and_wheel(
    focus_manager: Option<Res<'_, FocusManager>>,
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    mut wheel_events: MessageReader<'_, '_, MouseWheel>,
    mut sliders: SliderControlQuery<'_, '_>,
    hovered_q: Query<'_, '_, (Entity, &Interaction), With<SliderState>>,
    mut commands: Commands<'_, '_>,
) {
    let shift = keyboard
        .as_deref()
        .is_some_and(|kb| kb.any_pressed(SHIFT_KEYS));
    let blocked_mod = keyboard
        .as_deref()
        .is_some_and(|kb| kb.any_pressed(BLOCKING_MODIFIERS));
    let focused = focus_manager.as_deref().and_then(|fm| fm.focused_entity);

    if let Some(target) = focused {
        let matched = apply_direct_numeric_entry_events(
            target,
            blocked_mod,
            &mut key_events,
            &mut sliders,
            &mut commands,
        );
        if matched
            && !blocked_mod
            && let Some(kb) = keyboard.as_deref()
        {
            apply_slider_arrow_stepping(target, shift, kb, &mut sliders, &mut commands);
        }
    } else {
        key_events.clear();
    }

    apply_slider_wheel_scrub(
        shift,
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
