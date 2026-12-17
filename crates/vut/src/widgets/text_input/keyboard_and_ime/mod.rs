//! Keyboard, IME composition, and visual cursor blink ECS systems for [`super::TextInput`].

use bevy::{
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
    text::ComputedTextBlock,
};

use super::{
    TextEditHistory, TextInputCursorMarker, TextInputPlaceholderMarker, TextInputState,
    TextInputTextMarker, VutClipboard, history, interaction, snap_to_char_boundary,
    sync_text_input_children, update_selection_for_motion,
};
use crate::{focus::FocusManager, signals::SignalCommandsExt};

/// Advances `idx` to the next valid UTF-8 character boundary within `s` (clamped to `s.len()`).
#[must_use]
const fn next_char_boundary(s: &str, idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    let mut next_index = idx + 1;
    while next_index < s.len() && !s.is_char_boundary(next_index) {
        next_index += 1;
    }
    next_index
}

#[must_use]
const fn is_pure_navigation_key(key_code: KeyCode) -> bool {
    matches!(
        key_code,
        KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::Home | KeyCode::End
    )
}

fn handle_text_input_nav_or_edit(
    state: &mut TextInputState,
    key_code: KeyCode,
    shift_held: bool,
) -> (bool, bool) {
    match key_code {
        KeyCode::Backspace => {
            let changed = if state.delete_selection() {
                true
            } else if state.cursor_byte_index > 0 {
                let prev_index = snap_to_char_boundary(&state.value, state.cursor_byte_index - 1);
                state.value.remove(prev_index);
                state.cursor_byte_index = prev_index;
                true
            } else {
                false
            };
            (true, changed)
        }
        KeyCode::Delete => {
            let changed = if state.delete_selection() {
                true
            } else if state.cursor_byte_index < state.value.len() {
                let idx = state.cursor_byte_index;
                let next_index = next_char_boundary(&state.value, idx);
                state.value.drain(idx..next_index);
                true
            } else {
                false
            };
            (true, changed)
        }
        KeyCode::ArrowLeft => {
            update_selection_for_motion(state, shift_held);
            if state.cursor_byte_index > 0 {
                state.cursor_byte_index =
                    snap_to_char_boundary(&state.value, state.cursor_byte_index - 1);
            }
            (true, false)
        }
        KeyCode::ArrowRight => {
            update_selection_for_motion(state, shift_held);
            state.cursor_byte_index = next_char_boundary(&state.value, state.cursor_byte_index);
            (true, false)
        }
        KeyCode::Home => {
            update_selection_for_motion(state, shift_held);
            state.cursor_byte_index = 0;
            (true, false)
        }
        KeyCode::End => {
            update_selection_for_motion(state, shift_held);
            state.cursor_byte_index = state.value.len();
            (true, false)
        }
        _ => (false, false),
    }
}

/// Extracts printable text from a [`KeyboardInput`] event, preferring `event.text` and falling
/// back to `event.logical_key` (`Key::Character` / `Key::Space`) on platforms or backends that
/// omit `event.text`.
#[must_use]
pub fn extract_keyboard_input_text(event: &KeyboardInput) -> Option<&str> {
    if let Some(text) = event.text.as_deref()
        && !text.is_empty()
    {
        return Some(text);
    }
    match &event.logical_key {
        bevy::input::keyboard::Key::Character(s) if !s.is_empty() => Some(s.as_str()),
        bevy::input::keyboard::Key::Space => Some(" "),
        _ if event.key_code == KeyCode::Space => Some(" "),
        _ => None,
    }
}

fn insert_text_input_chars(state: &mut TextInputState, text_str: &str) -> bool {
    if !text_str.chars().any(|c| !c.is_control()) {
        return false;
    }
    state.clamp_cursor_and_selection();
    let mut candidate = String::with_capacity(state.value.len() + text_str.len());
    candidate.push_str(&state.value);
    let mut cursor = state.cursor_byte_index;
    let mut selection = state.selection_byte_index;
    let mut value_changed = false;

    for c in text_str.chars() {
        if c.is_control() {
            continue;
        }
        if let Some(sel) = selection {
            let start = cursor.min(sel);
            let end = cursor.max(sel);
            if start < end {
                // Only replace the selected span if the candidate remains valid.
                let removed: String = candidate.drain(start..end).collect();
                candidate.insert(start, c);
                if state.validation.accepts(&candidate) {
                    cursor = start + c.len_utf8();
                    selection = None;
                    value_changed = true;
                } else {
                    candidate.remove(start);
                    candidate.insert_str(start, &removed);
                }
                continue;
            }
            selection = None;
        }
        candidate.insert(cursor, c);
        if state.validation.accepts(&candidate) {
            cursor += c.len_utf8();
            value_changed = true;
        } else {
            candidate.remove(cursor);
        }
    }

    if value_changed {
        state.value = candidate;
        state.cursor_byte_index = cursor;
        state.selection_byte_index = selection;
    }
    value_changed
}

/// Bundled child queries for [`handle_text_input`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct TextInputChildQueries<'w, 's> {
    text_query: Query<'w, 's, &'static mut Text, With<TextInputTextMarker>>,
    placeholder_query: Query<'w, 's, &'static mut Visibility, With<TextInputPlaceholderMarker>>,
}

impl core::fmt::Debug for TextInputChildQueries<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TextInputChildQueries")
            .finish_non_exhaustive()
    }
}

type TextInputEditQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut TextInputState,
        Option<&'static mut TextEditHistory>,
        &'static Children,
    ),
>;

/// System to handle keyboard input (`Ctrl`/`Cmd` shortcuts, undo/redo, word navigation, and typing)
/// for focused text fields, draining stale events unconditionally when idle.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_text_input(
    mut keyboard_input_reader: MessageReader<'_, '_, KeyboardInput>,
    keyboard: Res<'_, ButtonInput<KeyCode>>,
    focus_manager: Res<'_, FocusManager>,
    mut clipboard: Option<ResMut<'_, VutClipboard>>,
    mut query: TextInputEditQuery<'_, '_>,
    mut children_q: TextInputChildQueries<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let Some(focused_entity) = focus_manager.focused_entity else {
        keyboard_input_reader.clear();
        return;
    };
    if !query.contains(focused_entity) {
        keyboard_input_reader.clear();
        return;
    }
    let primary_mod = crate::touch::is_primary_shortcut_modifier(&keyboard);
    let alt_held = keyboard.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let shift_held = keyboard.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);

    for event in keyboard_input_reader.read() {
        if event.state != ButtonState::Pressed {
            continue;
        }
        let Ok((_, mut state, mut history_opt, children)) = query.get_mut(focused_entity) else {
            continue;
        };

        state.clamp_cursor_and_selection();
        let prev_cursor = state.cursor_byte_index;
        let mut preedit_cleared = false;
        let value_changed = if primary_mod || alt_held {
            let changed = history::apply_text_input_modifier_key(
                &mut state,
                history_opt.as_deref_mut(),
                event.key_code,
                (shift_held, !primary_mod && alt_held),
                clipboard.as_deref_mut(),
            );
            if changed && !state.ime_preedit.is_empty() {
                state.ime_preedit.clear();
                preedit_cleared = true;
            }
            changed
        } else {
            let text_opt = extract_keyboard_input_text(event);
            let may_edit = !is_pure_navigation_key(event.key_code)
                && (matches!(event.key_code, KeyCode::Backspace | KeyCode::Delete)
                    || text_opt.is_some());
            let snap = (history_opt.is_some() && may_edit).then(|| {
                (
                    state.value.clone(),
                    state.cursor_byte_index,
                    state.selection_byte_index,
                )
            });
            let (handled, edited) =
                handle_text_input_nav_or_edit(&mut state, event.key_code, shift_held);
            let changed = if handled {
                state.blink_timer.reset();
                edited
            } else if let Some(text_str) = text_opt {
                let inserted = insert_text_input_chars(&mut state, text_str);
                if inserted {
                    state.blink_timer.reset();
                    if !state.ime_preedit.is_empty() {
                        state.ime_preedit.clear();
                        preedit_cleared = true;
                    }
                }
                inserted
            } else {
                false
            };
            if changed
                && let Some(h) = history_opt.as_deref_mut()
                && let Some((prev_val, prev_cur, prev_sel)) = snap
            {
                h.record(&prev_val, prev_cur, prev_sel);
            }
            changed
        };

        let preedit_cursor_shifted =
            !state.ime_preedit.is_empty() && state.cursor_byte_index != prev_cursor;
        if value_changed || preedit_cleared || preedit_cursor_shifted {
            sync_text_input_children(
                &state,
                children,
                &mut children_q.text_query,
                &mut children_q.placeholder_query,
            );
            if value_changed && let Some(sig) = state.bind {
                commands.set_signal(sig, state.value.clone());
            }
        }
    }
}

/// Processes Bevy `Ime::Preedit` / `Ime::Commit` composition events and toggles `Window::ime_enabled`
/// automatically whenever a [`TextInputState`] holds focus (essential for CJK & mobile keyboards).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_text_input_ime(
    mut ime_events: MessageReader<'_, '_, Ime>,
    focus_manager: Option<Res<'_, FocusManager>>,
    mut windows: Query<'_, '_, &mut Window, With<bevy::window::PrimaryWindow>>,
    mut input_query: Query<'_, '_, (&mut TextInputState, &Children)>,
    mut text_query: Query<'_, '_, &mut Text, With<TextInputTextMarker>>,
    mut placeholder_query: Query<'_, '_, &mut Visibility, With<TextInputPlaceholderMarker>>,
    mut commands: Commands<'_, '_>,
) {
    let focused_input = focus_manager
        .as_deref()
        .and_then(|fm| fm.focused_entity)
        .filter(|&e| input_query.contains(e));

    if let Ok(mut win) = windows.single_mut() {
        let should_enable = focused_input.is_some();
        if win.as_ref().ime_enabled != should_enable {
            win.ime_enabled = should_enable;
        }
    }

    let Some(focused) = focused_input else {
        ime_events.clear();
        return;
    };
    let Ok((mut state, children)) = input_query.get_mut(focused) else {
        return;
    };

    let mut changed = false;
    for ev in ime_events.read() {
        match ev {
            Ime::Preedit { value, .. } => {
                if state.ime_preedit != *value {
                    state.ime_preedit.clone_from(value);
                    changed = true;
                }
            }
            Ime::Commit { value, .. } => {
                state.ime_preedit.clear();
                state.delete_selection();
                let idx = snap_to_char_boundary(&state.value, state.cursor_byte_index);
                let mut candidate = state.value.clone();
                candidate.insert_str(idx, value);
                if state.validation.accepts(&candidate) {
                    state.value = candidate;
                    state.cursor_byte_index = idx + value.len();
                    if let Some(sig) = state.bind {
                        commands.set_signal(sig, state.value.clone());
                    }
                    changed = true;
                }
            }
            Ime::Disabled { .. } => {
                if !state.ime_preedit.is_empty() {
                    state.ime_preedit.clear();
                    changed = true;
                }
            }
            Ime::Enabled { .. } => {}
        }
    }

    if changed {
        sync_text_input_children(&state, children, &mut text_query, &mut placeholder_query);
    }
}

type TextInputCursorOwnerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut TextInputState,
        &'static Children,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
    Without<TextInputCursorMarker>,
>;

/// System to update the visual cursor position and energy-saving `1 Hz` (`500 ms` on / off) blink.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_text_input_cursor(
    time: Res<'_, Time>,
    focus_manager: Option<Res<'_, FocusManager>>,
    a11y: Option<Res<'_, crate::accessibility::A11yPreferencesRes>>,
    mut query: TextInputCursorOwnerQuery<'_, '_>,
    mut cursor_query: Query<'_, '_, (&mut Node, &mut BackgroundColor), With<TextInputCursorMarker>>,
    mut children_q: TextInputChildQueries<'_, '_>,
    text_child_query: Query<'_, '_, &ComputedTextBlock, With<TextInputTextMarker>>,
) {
    let focused_entity = focus_manager.as_ref().and_then(|fm| fm.focused_entity);
    let reduced_motion = a11y.as_deref().is_some_and(|p| p.0.reduced_motion);
    for (entity, mut state, children, node_opt, vis_opt) in &mut query {
        // Keep rendered text & placeholder visibility synchronized even after external
        // `TextInputState::value` mutations (e.g., mobile Web IME bridge or programmatic writes).
        if state.is_changed() {
            sync_text_input_children(
                &state,
                children,
                &mut children_q.text_query,
                &mut children_q.placeholder_query,
            );
        }
        let is_visible =
            node_opt.is_none_or(|n| n.display != Display::None) && vis_opt.is_none_or(|v| v.get());
        let is_focused = is_visible && focused_entity == Some(entity);
        if !is_focused {
            for child in children.iter() {
                if let Ok((mut node, _)) = cursor_query.get_mut(child)
                    && node.as_ref().display != Display::None
                {
                    node.display = Display::None;
                }
            }
            continue;
        }
        let alpha = if reduced_motion {
            1.0
        } else {
            let delta = time.delta();
            if !delta.is_zero() {
                state.blink_timer.tick(delta);
            }
            // Standard OS text caret: solid `1.0` for the first `500 ms` (immediate feedback on
            // focus/keypress), crisp `0.0` for the second `500 ms` — pairs cleanly with `2 Hz`
            // low-power throttler sleep (`0` per-frame color churn between toggles).
            if state.as_ref().blink_timer.fraction() < 0.5 {
                1.0
            } else {
                0.0
            }
        };

        let mut cursor_offset = Vec2::ZERO;
        let mut found = false;
        let display_cursor_byte = interaction::cursor_display_byte_index(&state);

        // Find text child and accumulate visual cluster advances up to `display_cursor_byte`.
        for child in children.iter() {
            if let Ok(computed_text) = text_child_query.get(child) {
                let layout = computed_text.buffer();
                for line in layout.lines() {
                    let mut pen_x = 0.0_f32;
                    for run in line.runs() {
                        for cluster in run.visual_clusters() {
                            let range = cluster.text_range();
                            let cluster_adv: f32 = cluster.glyphs().map(|g| g.advance).sum();
                            if display_cursor_byte >= range.start && display_cursor_byte < range.end
                            {
                                cursor_offset.x = pen_x;
                                found = true;
                                break;
                            }
                            pen_x += cluster_adv;
                            if display_cursor_byte == range.end {
                                cursor_offset.x = pen_x;
                                found = true;
                            }
                        }
                        if found {
                            break;
                        }
                    }
                    if found {
                        break;
                    }
                }
            }
        }

        for child in children.iter() {
            if let Ok((mut node, mut bg_color)) = cursor_query.get_mut(child) {
                if node.display != Display::Flex {
                    node.display = Display::Flex;
                }
                let target_color = Color::srgba(1.0, 1.0, 1.0, alpha);
                if bg_color.0 != target_color {
                    bg_color.0 = target_color;
                }

                let target_left = if found {
                    Val::Px(interaction::TEXT_INPUT_PAD_X_PX + cursor_offset.x)
                } else {
                    let char_count = interaction::cursor_display_char_count(&state);
                    let [lo, hi, ..] = char_count.min(usize::from(u16::MAX)).to_le_bytes();
                    let chars_before = f32::from(u16::from_le_bytes([lo, hi]));
                    Val::Px(
                        interaction::TEXT_INPUT_PAD_X_PX
                            + chars_before * interaction::DEFAULT_MONOSPACE_FALLBACK_ADVANCE_PX,
                    )
                };
                if node.left != target_left {
                    node.left = target_left;
                }
            }
        }
    }
}
