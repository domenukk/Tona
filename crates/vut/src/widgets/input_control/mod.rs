//! Shared keyboard navigation, direct numeric entry, mouse-wheel, and multi-touch control systems
//! for VUT interactive widgets.

use bevy::{
    ecs::{hierarchy::ChildSpawnerCommands, system::SystemParam},
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput},
        mouse::{MouseScrollUnit, MouseWheel},
    },
    prelude::*,
    ui::FocusPolicy,
};

pub use crate::widgets::xy_pad::handle_xypad_touch_and_keyboard;
use crate::{
    Interaction,
    focus::FocusManager,
    theme::ThemeTokens,
    widgets::{
        encoder::{self, EncoderControlQueryData, EncoderFill, EncoderState, commit_encoder_value},
        fader::{self, FaderControlQueryData, FaderFill, FaderState, commit_fader_value},
        machined_button::MachinedButtonKbParams,
        radio_group::RadioGroupKbParams,
        tabs::TabsKbParams,
        toggle_switch::ToggleSwitchKbParams,
    },
};

const DIRECT_ENTRY_MAX_CHARS: usize = 24;
const DIRECT_ENTRY_BG: Color = Color::srgb(13.0 / 255.0, 15.0 / 255.0, 20.0 / 255.0);
const DIRECT_ENTRY_BORDER: Color = Color::srgb(1.0, 79.0 / 255.0, 0.0);
const DIRECT_ENTRY_TEXT_COLOR: Color = Color::WHITE;
const DIRECT_ENTRY_BORDER_PX: f32 = 1.5;
const DIRECT_ENTRY_CORNER_RADIUS_PX: f32 = 4.0;
const DIRECT_ENTRY_PAD_X_PX: f32 = 6.0;
const DIRECT_ENTRY_PAD_Y_PX: f32 = 2.0;
const DIRECT_ENTRY_MIN_WIDTH_PX: f32 = 44.0;
const DIRECT_ENTRY_FONT_PX: f32 = 11.0;
const DIRECT_ENTRY_Z_INDEX: i32 = 5;

const KEYBOARD_STEP_FRACTION: f32 = 0.02;
const KEYBOARD_FINE_STEP_FRACTION: f32 = 0.0025;
const KEYBOARD_PAGE_STEP_FRACTION: f32 = 0.10;
const WHEEL_PIXEL_LINES_DIVISOR: f32 = 40.0;
const KILO_MULTIPLIER: f32 = 1_000.0;
const UNIT_SUFFIXES: [&str; 4] = ["hz", "db", "ms", "%"];
const SHIFT_KEYS: [KeyCode; 2] = [KeyCode::ShiftLeft, KeyCode::ShiftRight];
const BLOCKING_MODIFIER_KEYS: [KeyCode; 6] = [
    KeyCode::ControlLeft,
    KeyCode::ControlRight,
    KeyCode::AltLeft,
    KeyCode::AltRight,
    KeyCode::SuperLeft,
    KeyCode::SuperRight,
];
const STEP_KEYS: [KeyCode; 8] = [
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::PageUp,
    KeyCode::PageDown,
    KeyCode::Home,
    KeyCode::End,
];
const NAV_KEYS: [KeyCode; 6] = [
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::Home,
    KeyCode::End,
];

/// Component attached to continuous controls (`Fader`, `Encoder`) enabling direct typed numeric
/// entry (e.g. `"440"`, `"-6.5"`, `"1.5k"`, `"1.5e3"`) with `Enter` commit and `Escape` cancel.
#[derive(Component, Debug, Default, Clone, PartialEq, Reflect)]
#[reflect(Component, Default, Debug, PartialEq)]
pub struct DirectNumericEntry {
    /// Whether this control is currently capturing typed numeric characters.
    pub active: bool,
    /// In-progress user input text buffer (bounded to 24 ASCII characters).
    pub buffer: String,
    /// Control value captured when direct entry started, restored on `Escape`.
    pub original_value: f32,
}

/// Marker component for the inline numeric-entry pill overlay spawned as a child of a control.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Component, Default, Debug, PartialEq)]
pub struct DirectEntryBadge;

/// Marker component for the text node inside a [`DirectEntryBadge`].
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Component, Default, Debug, PartialEq)]
pub struct DirectEntryText;

/// Spawns the hidden high-contrast inline [`DirectEntryBadge`] pill child centered over a control.
pub fn spawn_direct_entry_badge(parent: &mut ChildSpawnerCommands<'_>) -> Entity {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                align_self: AlignSelf::Center,
                justify_self: JustifySelf::Center,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                min_width: Val::Px(DIRECT_ENTRY_MIN_WIDTH_PX),
                padding: UiRect::axes(
                    Val::Px(DIRECT_ENTRY_PAD_X_PX),
                    Val::Px(DIRECT_ENTRY_PAD_Y_PX),
                ),
                border: UiRect::all(Val::Px(DIRECT_ENTRY_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(DIRECT_ENTRY_CORNER_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(DIRECT_ENTRY_BG),
            BorderColor::all(DIRECT_ENTRY_BORDER),
            ZIndex(DIRECT_ENTRY_Z_INDEX),
            Pickable::IGNORE,
            FocusPolicy::Pass,
            DirectEntryBadge,
        ))
        .with_children(|badge| {
            badge.spawn((
                Text::new(String::new()),
                TextLayout::no_wrap(),
                TextFont {
                    font_size: FontSize::Px(DIRECT_ENTRY_FONT_PX),
                    ..default()
                },
                TextColor(DIRECT_ENTRY_TEXT_COLOR),
                Pickable::IGNORE,
                FocusPolicy::Pass,
                DirectEntryText,
            ));
        })
        .id()
}

/// Parses a user-entered numeric string into a finite `f32` clamped to ordered `[min, max]`.
///
/// Trims whitespace, strips optional case-insensitive unit suffixes (`hz`, `db`, `ms`, `%`),
/// supports trailing `k`/`K` multipliers (`× 1000.0`, e.g. `"1.5k"` -> `1500.0`,
/// `"2.4kHz"` -> `2400.0`), rejects `NaN` and infinities, and clamps safely to `[lo, hi]`.
#[must_use]
pub fn parse_direct_numeric_value(raw: &str, min: f32, max: f32) -> Option<f32> {
    let mut trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    for suffix in UNIT_SUFFIXES {
        if lower.ends_with(suffix) {
            trimmed = trimmed[..trimmed.len().saturating_sub(suffix.len())].trim_end();
            break;
        }
    }
    if trimmed.is_empty() {
        return None;
    }
    let (num_str, multiplier) = if trimmed.ends_with(['k', 'K']) {
        (
            trimmed[..trimmed.len().saturating_sub(1)].trim_end(),
            KILO_MULTIPLIER,
        )
    } else {
        (trimmed, 1.0)
    };
    if num_str.is_empty() {
        return None;
    }
    let parsed = match num_str.parse::<f32>() {
        Ok(value) if value.is_finite() => value,
        Ok(_) => return None,
        Err(err) => {
            tracing::trace!("Rejected invalid direct numeric entry '{raw}': {err}");
            return None;
        }
    };
    let scaled = parsed * multiplier;
    if !scaled.is_finite() {
        return None;
    }
    let (lo, hi) = fader::ordered_bounds(min, max);
    Some(scaled.clamp(lo, hi))
}

/// Returns `true` when any [`DirectNumericEntry`] control is actively capturing typed input.
#[must_use]
pub fn is_any_direct_numeric_entry_active(q: &Query<'_, '_, &DirectNumericEntry>) -> bool {
    q.iter().any(|entry| entry.active)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DirectEntryOutcome {
    PassThrough,
    Consumed,
    ApplyValue(f32),
}

fn extract_typed_char(event: &KeyboardInput) -> Option<char> {
    if let Key::Character(ref s) = event.logical_key
        && let Some(ch) = s.chars().find(|c| !c.is_control())
    {
        return Some(ch);
    }
    if let Some(ref text) = event.text
        && let Some(ch) = text.chars().find(|c| !c.is_control())
    {
        return Some(ch);
    }
    match event.key_code {
        KeyCode::Digit0 | KeyCode::Numpad0 => Some('0'),
        KeyCode::Digit1 | KeyCode::Numpad1 => Some('1'),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some('2'),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some('3'),
        KeyCode::Digit4 | KeyCode::Numpad4 => Some('4'),
        KeyCode::Digit5 | KeyCode::Numpad5 => Some('5'),
        KeyCode::Digit6 | KeyCode::Numpad6 => Some('6'),
        KeyCode::Digit7 | KeyCode::Numpad7 => Some('7'),
        KeyCode::Digit8 | KeyCode::Numpad8 => Some('8'),
        KeyCode::Digit9 | KeyCode::Numpad9 => Some('9'),
        KeyCode::Period | KeyCode::NumpadDecimal => Some('.'),
        KeyCode::Minus | KeyCode::NumpadSubtract => Some('-'),
        KeyCode::NumpadAdd => Some('+'),
        KeyCode::KeyE => Some('e'),
        KeyCode::KeyK => Some('k'),
        _ => None,
    }
}

const fn is_enter_event(event: &KeyboardInput) -> bool {
    matches!(event.key_code, KeyCode::Enter | KeyCode::NumpadEnter)
        || matches!(event.logical_key, Key::Enter)
}

const fn is_escape_event(event: &KeyboardInput) -> bool {
    matches!(event.key_code, KeyCode::Escape) || matches!(event.logical_key, Key::Escape)
}

const fn is_backspace_event(event: &KeyboardInput) -> bool {
    matches!(event.key_code, KeyCode::Backspace) || matches!(event.logical_key, Key::Backspace)
}

fn append_direct_entry_char(entry: &mut DirectNumericEntry, ch: char, allow_negative: bool) {
    if entry.buffer.len() >= DIRECT_ENTRY_MAX_CHARS {
        return;
    }
    let has_kilo = entry.buffer.ends_with(['k', 'K']);
    let has_exp = entry.buffer.contains(['e', 'E']);
    let after_exp = entry.buffer.ends_with(['e', 'E']);
    let has_digit = entry.buffer.chars().any(|c| c.is_ascii_digit());
    if ch.is_ascii_digit() && !has_kilo {
        entry.buffer.push(ch);
    } else if ch == '.' && !has_kilo && !has_exp && !entry.buffer.contains('.') {
        entry.buffer.push('.');
    } else if ch == '-' && ((allow_negative && entry.buffer.is_empty()) || after_exp) {
        entry.buffer.push('-');
    } else if ch == '+' && (entry.buffer.is_empty() || after_exp) {
        entry.buffer.push('+');
    } else if matches!(ch, 'e' | 'E' | 'k' | 'K') && !has_kilo && !has_exp && has_digit {
        entry.buffer.push(ch);
    }
}

fn process_direct_entry_events(
    entry: &mut Mut<'_, DirectNumericEntry>,
    events: &mut MessageReader<'_, '_, KeyboardInput>,
    current: f32,
    (lo, hi): (f32, f32),
    modifier_blocked: bool,
) -> DirectEntryOutcome {
    let allow_negative = lo < 0.0;
    let mut consumed = entry.as_ref().active;
    let mut pending: Option<f32> = None;

    for event in events.read() {
        if event.state != ButtonState::Pressed || modifier_blocked {
            continue;
        }
        if entry.as_ref().active {
            if is_escape_event(event) || is_enter_event(event) {
                let next = if is_escape_event(event) {
                    let orig = entry.as_ref().original_value;
                    Some(if orig.is_finite() { orig } else { current }.clamp(lo, hi))
                } else {
                    parse_direct_numeric_value(&entry.as_ref().buffer, lo, hi)
                };
                let e = entry.as_mut();
                e.active = false;
                e.buffer.clear();
                if let Some(val) = next {
                    pending = Some(val);
                }
            } else if is_backspace_event(event) {
                if !entry.as_ref().buffer.is_empty() {
                    entry.buffer.pop();
                }
            } else if let Some(ch) = extract_typed_char(event) {
                append_direct_entry_char(entry.as_mut(), ch, allow_negative);
            }
        } else {
            let first = if is_enter_event(event) {
                Some(None)
            } else {
                extract_typed_char(event)
                    .filter(|&c| {
                        c.is_ascii_digit() || matches!(c, '.' | '+') || (c == '-' && allow_negative)
                    })
                    .map(Some)
            };
            if let Some(initial) = first {
                let e = entry.as_mut();
                e.active = true;
                e.original_value = current;
                e.buffer.clear();
                if let Some(ch) = initial {
                    e.buffer.push(ch);
                }
                consumed = true;
            }
        }
    }

    if let Some(val) = pending {
        DirectEntryOutcome::ApplyValue(val)
    } else if consumed || entry.as_ref().active {
        DirectEntryOutcome::Consumed
    } else {
        DirectEntryOutcome::PassThrough
    }
}

fn compute_keyboard_step_target(
    kb: &ButtonInput<KeyCode>,
    current: f32,
    (lo, hi): (f32, f32),
    shift_held: bool,
) -> Option<f32> {
    if kb.just_pressed(KeyCode::Home) {
        return Some(lo);
    }
    if kb.just_pressed(KeyCode::End) {
        return Some(hi);
    }
    let range = hi - lo;
    if !range.is_finite() || range <= f32::EPSILON {
        return None;
    }
    let step = range
        * if shift_held {
            KEYBOARD_FINE_STEP_FRACTION
        } else {
            KEYBOARD_STEP_FRACTION
        };
    let page = range * KEYBOARD_PAGE_STEP_FRACTION;
    let delta: f32 = [
        (KeyCode::ArrowUp, step),
        (KeyCode::ArrowRight, step),
        (KeyCode::ArrowDown, -step),
        (KeyCode::ArrowLeft, -step),
        (KeyCode::PageUp, page),
        (KeyCode::PageDown, -page),
    ]
    .iter()
    .filter(|&&(k, _)| kb.just_pressed(k))
    .map(|&(_, d)| d)
    .sum();
    if delta.abs() <= f32::EPSILON {
        return None;
    }
    let base = if current.is_finite() { current } else { lo }.clamp(lo, hi);
    Some((base + delta).clamp(lo, hi))
}

fn resolve_control_keyboard_value(
    entry_opt: &mut Option<Mut<'_, DirectNumericEntry>>,
    events: &mut MessageReader<'_, '_, KeyboardInput>,
    keyboard: Option<&ButtonInput<KeyCode>>,
    current: f32,
    bounds: (f32, f32),
    modifiers: (bool, bool),
) -> Option<f32> {
    let (modifier_blocked, shift_held) = modifiers;
    if let Some(entry) = entry_opt.as_mut() {
        match process_direct_entry_events(entry, events, current, bounds, modifier_blocked) {
            DirectEntryOutcome::ApplyValue(val) => return Some(val),
            DirectEntryOutcome::Consumed => return None,
            DirectEntryOutcome::PassThrough => {}
        }
    } else {
        events.clear();
    }
    keyboard.and_then(|kb| compute_keyboard_step_target(kb, current, bounds, shift_held))
}

const fn compute_wheel_target(current: f32, bounds: (f32, f32), delta_frac: f32) -> Option<f32> {
    let (lo, hi) = bounds;
    let range = hi - lo;
    if !range.is_finite() || range <= f32::EPSILON {
        return None;
    }
    let base = if current.is_finite() {
        current.clamp(lo, hi)
    } else {
        lo
    };
    Some((base + delta_frac * range).clamp(lo, hi))
}

type EncoderFillQuery<'w, 's> =
    Query<'w, 's, (&'static mut Transform, Option<&'static mut UiTransform>), With<EncoderFill>>;

/// Shared queries for continuous `Fader` and `Encoder` keyboard/wheel control systems.
#[derive(SystemParam)]
pub struct FaderEncoderControlQueries<'w, 's> {
    faders: Query<'w, 's, FaderControlQueryData, Without<EncoderState>>,
    encoders: Query<'w, 's, EncoderControlQueryData, Without<FaderState>>,
    fader_fills: Query<'w, 's, &'static mut Node, With<FaderFill>>,
    encoder_fills: EncoderFillQuery<'w, 's>,
    commands: Commands<'w, 's>,
}

impl core::fmt::Debug for FaderEncoderControlQueries<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FaderEncoderControlQueries")
            .finish_non_exhaustive()
    }
}

/// Handles keyboard stepping and direct numeric entry on the focused `Fader` or `Encoder`.
///
/// Supports `Arrow*`, `Shift` fine step, `PageUp`/`PageDown`, `Home`/`End`, and typed numeric
/// entry (`0-9`, `.`, `-`, `k`/`K`, `Backspace`, `Enter`, `Escape`) with zero idle churn.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_fader_and_encoder_keyboard_and_direct_entry(
    mut focus_manager: Option<ResMut<'_, FocusManager>>,
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    mut controls: FaderEncoderControlQueries<'_, '_>,
) {
    let Some(focused) = focus_manager.as_deref().and_then(|fm| fm.focused_entity) else {
        key_events.clear();
        return;
    };

    let kb_ref = keyboard.as_deref();
    let has_events = !key_events.is_empty();
    let has_step = kb_ref.is_some_and(|kb| kb.any_just_pressed(STEP_KEYS));
    if !has_events && !has_step {
        return;
    }

    let modifiers = (
        kb_ref.is_some_and(|kb| kb.any_pressed(BLOCKING_MODIFIER_KEYS)),
        kb_ref.is_some_and(|kb| kb.any_pressed(SHIFT_KEYS)),
    );

    match controls.faders.get_mut(focused) {
        Ok((_, state, momentum, mut entry, bind_sig, state_key, a11y, children)) => {
            if let Some(fm) = focus_manager.as_deref_mut() {
                crate::focus::reveal_focus_visible(fm);
            }
            let bounds = fader::ordered_bounds(state.as_ref().min, state.as_ref().max);
            let cur = state.as_ref().current;
            if let Some(val) = resolve_control_keyboard_value(
                &mut entry,
                &mut key_events,
                kb_ref,
                cur,
                bounds,
                modifiers,
            ) {
                commit_fader_value(
                    val,
                    (state, momentum, a11y, children, bind_sig, state_key),
                    &mut controls.fader_fills,
                    &mut controls.commands,
                );
            }
            return;
        }
        Err(err) => tracing::trace!("Focused entity {focused:?} is not a Fader: {err}"),
    }

    match controls.encoders.get_mut(focused) {
        Ok((_, state, momentum, mut entry, bind_sig, state_key, a11y, children)) => {
            if let Some(fm) = focus_manager.as_deref_mut() {
                crate::focus::reveal_focus_visible(fm);
            }
            let bounds = encoder::ordered_bounds(state.as_ref().min, state.as_ref().max);
            let cur = state.as_ref().current;
            if let Some(val) = resolve_control_keyboard_value(
                &mut entry,
                &mut key_events,
                kb_ref,
                cur,
                bounds,
                modifiers,
            ) {
                commit_encoder_value(
                    val,
                    (state, momentum, a11y, children, bind_sig, state_key),
                    &mut controls.encoder_fills,
                    &mut controls.commands,
                );
            }
            return;
        }
        Err(err) => tracing::trace!("Focused entity {focused:?} is not an Encoder: {err}"),
    }

    key_events.clear();
}

/// Synchronizes inline [`DirectEntryBadge`] display and [`DirectEntryText`] content strictly on
/// `Changed<DirectNumericEntry>`, guaranteeing zero idle-frame churn.
pub fn sync_direct_entry_badges(
    entries: Query<'_, '_, (&DirectNumericEntry, &Children), Changed<DirectNumericEntry>>,
    mut badges: Query<'_, '_, (&mut Node, &Children), With<DirectEntryBadge>>,
    mut texts: Query<'_, '_, &mut Text, With<DirectEntryText>>,
) {
    for (entry, children) in &entries {
        let target_display = if entry.active {
            Display::Flex
        } else {
            Display::None
        };
        let formatted = if entry.active {
            format!("{}|", entry.buffer)
        } else {
            String::new()
        };
        for child in children {
            let Ok((mut badge_node, badge_children)) = badges.get_mut(*child) else {
                continue;
            };
            if badge_node.as_ref().display != target_display {
                badge_node.display = target_display;
            }
            for text_child in badge_children {
                if let Ok(mut text) = texts.get_mut(*text_child)
                    && text.as_ref().as_str() != formatted
                {
                    text.0.clone_from(&formatted);
                }
            }
        }
    }
}

/// Adjusts hovered `Fader` or `Encoder` controls on [`MouseWheel`] input (`±2%` per line,
/// `±0.25%` with `Shift`), early-outing immediately when no wheel events arrived.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_fader_and_encoder_mouse_wheel(
    mut wheel_events: MessageReader<'_, '_, MouseWheel>,
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    modality: Option<Res<'_, crate::touch::InputModality>>,
    mut controls: FaderEncoderControlQueries<'_, '_>,
) {
    if wheel_events.is_empty() {
        return;
    }

    let mut lines = 0.0_f32;
    for ev in wheel_events.read() {
        if ev.y.is_finite() {
            lines += match ev.unit {
                MouseScrollUnit::Line => ev.y,
                MouseScrollUnit::Pixel => ev.y / WHEEL_PIXEL_LINES_DIVISOR,
            };
        }
    }
    if !lines.is_finite()
        || lines.abs() <= f32::EPSILON
        || modality
            .as_deref()
            .copied()
            .is_some_and(crate::touch::InputModality::suppress_hover)
    {
        return;
    }

    let shift_held = keyboard
        .as_deref()
        .is_some_and(|kb| kb.any_pressed(SHIFT_KEYS));
    let delta_frac = lines
        * if shift_held {
            KEYBOARD_FINE_STEP_FRACTION
        } else {
            KEYBOARD_STEP_FRACTION
        };

    for (interaction, state, momentum, _, bind_sig, state_key, a11y, children) in
        &mut controls.faders
    {
        if interaction != Some(&Interaction::Hovered) {
            continue;
        }
        let bounds = fader::ordered_bounds(state.as_ref().min, state.as_ref().max);
        if let Some(next) = compute_wheel_target(state.as_ref().current, bounds, delta_frac) {
            commit_fader_value(
                next,
                (state, momentum, a11y, children, bind_sig, state_key),
                &mut controls.fader_fills,
                &mut controls.commands,
            );
        }
    }

    for (interaction, state, momentum, _, bind_sig, state_key, a11y, children) in
        &mut controls.encoders
    {
        if interaction != Some(&Interaction::Hovered) {
            continue;
        }
        let bounds = encoder::ordered_bounds(state.as_ref().min, state.as_ref().max);
        if let Some(next) = compute_wheel_target(state.as_ref().current, bounds, delta_frac) {
            commit_encoder_value(
                next,
                (state, momentum, a11y, children, bind_sig, state_key),
                &mut controls.encoder_fills,
                &mut controls.commands,
            );
        }
    }
}

fn select_adjacent_index(current: usize, count: usize, kb: &ButtonInput<KeyCode>) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let last = count - 1;
    let next = if kb.just_pressed(KeyCode::Home) {
        0
    } else if kb.just_pressed(KeyCode::End) {
        last
    } else if kb.just_pressed(KeyCode::ArrowLeft) || kb.just_pressed(KeyCode::ArrowUp) {
        current.saturating_sub(1).min(last)
    } else if kb.just_pressed(KeyCode::ArrowRight) || kb.just_pressed(KeyCode::ArrowDown) {
        current.saturating_add(1).min(last)
    } else {
        return None;
    };
    (next != current).then_some(next)
}

/// Disjoint `ParamSet` grouping button and selector widget queries for keyboard control.
pub type ButtonsAndSelectorsParamSet<'w, 's> = ParamSet<
    'w,
    's,
    (
        ToggleSwitchKbParams<'static, 'static>,
        MachinedButtonKbParams<'static, 'static>,
        RadioGroupKbParams<'static, 'static>,
        TabsKbParams<'static, 'static>,
    ),
>;

/// Handles keyboard activation and navigation on focused button and selector widgets.
///
/// Supports `Space`/`Enter` toggling on `ToggleSwitch` and `MachinedButton`, plus
/// `Arrow*`/`Home`/`End` selection on `RadioGroup` and `Tabs`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_buttons_and_selectors_keyboard(
    mut focus_manager: Option<ResMut<'_, FocusManager>>,
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    theme: Option<Res<'_, ThemeTokens>>,
    mut widgets: ButtonsAndSelectorsParamSet<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let Some(kb) = keyboard.as_deref() else {
        return;
    };
    let activate_pressed =
        kb.any_just_pressed([KeyCode::Space, KeyCode::Enter, KeyCode::NumpadEnter]);
    let nav_pressed = kb.any_just_pressed(NAV_KEYS);
    if !activate_pressed && !nav_pressed {
        return;
    }

    let Some(focused) = focus_manager.as_deref().and_then(|fm| fm.focused_entity) else {
        return;
    };
    if focus_manager.as_deref().is_some_and(|fm| !fm.focus_visible)
        && let Some(fm) = focus_manager.as_deref_mut()
    {
        crate::focus::reveal_focus_visible(fm);
    }
    let default_theme = ThemeTokens::default();
    let theme_ref = theme.as_deref().unwrap_or(&default_theme);

    if activate_pressed {
        if widgets
            .p0()
            .activate_focused(focused, theme_ref, &mut commands)
            || widgets
                .p1()
                .activate_focused(focused, theme_ref, &mut commands)
        {
            return;
        }
        match commands.get_entity(focused) {
            Ok(mut ecmd) => {
                ecmd.trigger(|target| crate::focus::FocusActivate { target });
            }
            Err(err) => {
                tracing::debug!("Focused entity {focused:?} unavailable on activate: {err}");
            }
        }
        return;
    }

    if nav_pressed {
        let select = |cur, count| select_adjacent_index(cur, count, kb);
        if widgets
            .p2()
            .navigate_focused(focused, select, &mut commands)
        {
            return;
        }
        if widgets
            .p3()
            .navigate_focused(focused, select, theme_ref, &mut commands)
        {
            tracing::trace!("Navigated focused Tabs entity {focused:?} via keyboard");
        }
    }
}

#[cfg(test)]
mod tests;
