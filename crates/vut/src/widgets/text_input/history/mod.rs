//! Bounded UTF-8-safe undo/redo history and word-boundary helpers shared by
//! [`TextInput`](super::TextInput) and [`TextArea`](crate::widgets::mobile::TextArea).

use bevy::prelude::*;

use super::snap_to_char_boundary;

/// Maximum undo/redo snapshots retained per text control before dropping the oldest entry.
pub const MAX_TEXT_HISTORY_ENTRIES: usize = 64;

/// Single immutable text snapshot captured prior to a mutating edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSnapshot {
    /// Text string at snapshot time.
    pub value: String,
    /// Caret byte index (`0..=value.len()`).
    pub cursor_byte: usize,
    /// Optional selection anchor byte index (`0..=value.len()`).
    pub selection_byte: Option<usize>,
}

/// Bounded undo/redo stack attached automatically to [`super::TextInput`] and
/// [`crate::widgets::mobile::TextArea`] entities.
#[derive(Component, Debug, Default, Clone)]
pub struct TextEditHistory {
    undo_stack: Vec<TextSnapshot>,
    redo_stack: Vec<TextSnapshot>,
}

impl TextEditHistory {
    /// Creates an empty history stack.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Records `snapshot` on the undo stack (deduplicating identical top values) and clears redo.
    pub fn record(&mut self, value: &str, cursor_byte: usize, selection_byte: Option<usize>) {
        if self.undo_stack.last().is_some_and(|top| top.value == value) {
            return;
        }
        if self.undo_stack.len() >= MAX_TEXT_HISTORY_ENTRIES {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(TextSnapshot {
            value: value.to_owned(),
            cursor_byte,
            selection_byte,
        });
        self.redo_stack.clear();
    }

    /// Pops the previous snapshot onto the caller and pushes the current state to redo.
    pub fn undo(
        &mut self,
        current_value: &str,
        current_cursor: usize,
        current_selection: Option<usize>,
    ) -> Option<TextSnapshot> {
        let prev = self.undo_stack.pop()?;
        if self.redo_stack.len() >= MAX_TEXT_HISTORY_ENTRIES {
            self.redo_stack.remove(0);
        }
        self.redo_stack.push(TextSnapshot {
            value: current_value.to_owned(),
            cursor_byte: current_cursor,
            selection_byte: current_selection,
        });
        Some(prev)
    }

    /// Pops the next snapshot from redo and pushes the current state back to undo.
    pub fn redo(
        &mut self,
        current_value: &str,
        current_cursor: usize,
        current_selection: Option<usize>,
    ) -> Option<TextSnapshot> {
        let next = self.redo_stack.pop()?;
        if self.undo_stack.len() >= MAX_TEXT_HISTORY_ENTRIES {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(TextSnapshot {
            value: current_value.to_owned(),
            cursor_byte: current_cursor,
            selection_byte: current_selection,
        });
        Some(next)
    }

    /// Returns the number of available undo steps.
    #[must_use]
    pub const fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Returns the number of available redo steps.
    #[must_use]
    pub const fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }
}

/// Multi-click cadence tracker for double-click word selection and triple-click select-all.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TextInputClickTracker {
    /// Timestamp (`Time::elapsed_secs()`) of the last primary press.
    pub last_press_secs: Option<f32>,
    /// Pointer position of the last primary press in logical pixels.
    pub last_press_pos: Vec2,
    /// Consecutive click count (`1` = caret, `2` = word, `3` = select all).
    pub click_count: u8,
}

const MULTI_CLICK_WINDOW_SECS: f32 = 0.35;
const MULTI_CLICK_SLOP_PX: f32 = 8.0;

impl TextInputClickTracker {
    /// Registers a primary press at `(now_secs, pos)` and returns the resolved click streak (`1..=3`).
    pub fn register_press(&mut self, now_secs: Option<f32>, pos: Vec2) -> u8 {
        let within = match (now_secs, self.last_press_secs) {
            (Some(now), Some(prev)) => {
                let dt = now - prev;
                (0.0..=MULTI_CLICK_WINDOW_SECS).contains(&dt)
                    && (pos - self.last_press_pos).length() <= MULTI_CLICK_SLOP_PX
            }
            _ => false,
        };
        self.click_count = if within {
            match self.click_count {
                1 => 2,
                2 => 3,
                _ => 1,
            }
        } else {
            1
        };
        self.last_press_secs = now_secs;
        self.last_press_pos = pos;
        self.click_count
    }
}

#[inline]
fn char_word_class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// Finds the previous UTF-8 word boundary strictly before `byte_idx` (`Ctrl/Alt + ArrowLeft`).
#[must_use]
pub fn prev_word_boundary(s: &str, byte_idx: usize) -> usize {
    let clamped = snap_to_char_boundary(s, byte_idx);
    let prefix = &s[..clamped];
    let mut iter = prefix.char_indices().rev().peekable();
    while let Some(&(_, c)) = iter.peek() {
        if char_word_class(c) == 0 {
            iter.next();
        } else {
            break;
        }
    }
    let Some((mut start, first)) = iter.next() else {
        return 0;
    };
    let cls = char_word_class(first);
    for (i, c) in iter {
        if char_word_class(c) == cls {
            start = i;
        } else {
            break;
        }
    }
    start
}

/// Finds the next UTF-8 word boundary strictly after `byte_idx` (`Ctrl/Alt + ArrowRight`).
#[must_use]
pub fn next_word_boundary(s: &str, byte_idx: usize) -> usize {
    let clamped = snap_to_char_boundary(s, byte_idx);
    let suffix = &s[clamped..];
    let mut iter = suffix.char_indices().peekable();
    while let Some(&(_, c)) = iter.peek() {
        if char_word_class(c) == 0 {
            iter.next();
        } else {
            break;
        }
    }
    let Some((_, first)) = iter.next() else {
        return s.len();
    };
    let cls = char_word_class(first);
    for (rel_i, c) in iter {
        if char_word_class(c) != cls {
            return clamped + rel_i;
        }
    }
    s.len()
}

/// Returns the `(start, end)` byte range of the word or punctuation run around `byte_idx`.
#[must_use]
pub fn word_range_at(s: &str, byte_idx: usize) -> (usize, usize) {
    if s.is_empty() {
        return (0, 0);
    }
    let mut pos = snap_to_char_boundary(s, byte_idx);
    if pos == s.len() {
        pos = snap_to_char_boundary(s, pos.saturating_sub(1));
    }
    let Some(pivot) = s[pos..].chars().next() else {
        return (0, 0);
    };
    let cls = char_word_class(pivot);
    let mut start = pos;
    for (i, c) in s[..pos].char_indices().rev() {
        if char_word_class(c) == cls {
            start = i;
        } else {
            break;
        }
    }
    let mut end = pos + pivot.len_utf8();
    for (rel_i, c) in s[end..].char_indices() {
        if char_word_class(c) != cls {
            return (start, end + rel_i);
        }
    }
    end = s.len();
    (start, end)
}

/// Applies primary shortcut (`Ctrl` / macOS `Cmd`) and `Alt` word-editing keys to [`super::TextInputState`].
pub(super) fn apply_text_input_modifier_key(
    state: &mut super::TextInputState,
    history: Option<&mut TextEditHistory>,
    key_code: KeyCode,
    (shift_held, word_mod_only): (bool, bool),
    clipboard: Option<&mut super::VutClipboard>,
) -> bool {
    if word_mod_only {
        return match key_code {
            KeyCode::ArrowLeft => {
                super::update_selection_for_motion(state, shift_held);
                state.cursor_byte_index = prev_word_boundary(&state.value, state.cursor_byte_index);
                false
            }
            KeyCode::ArrowRight => {
                super::update_selection_for_motion(state, shift_held);
                state.cursor_byte_index = next_word_boundary(&state.value, state.cursor_byte_index);
                false
            }
            KeyCode::Backspace => {
                let prev = prev_word_boundary(&state.value, state.cursor_byte_index);
                if state.selection_byte_index.is_some() || prev < state.cursor_byte_index {
                    if let Some(h) = history {
                        h.record(
                            &state.value,
                            state.cursor_byte_index,
                            state.selection_byte_index,
                        );
                    }
                    if !state.delete_selection() {
                        state.value.drain(prev..state.cursor_byte_index);
                        state.cursor_byte_index = prev;
                    }
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
    }

    match key_code {
        KeyCode::KeyA => {
            state.selection_byte_index = (!state.value.is_empty()).then_some(0);
            state.cursor_byte_index = state.value.len();
            false
        }
        KeyCode::KeyC => {
            if let Some(sel) = state.selection_byte_index {
                let start = state.cursor_byte_index.min(sel);
                let end = state.cursor_byte_index.max(sel);
                if start < end
                    && let Some(slice) = state.value.get(start..end)
                    && let Some(cb) = clipboard
                {
                    cb.set_text(slice);
                }
            }
            false
        }
        KeyCode::KeyX => {
            if let Some(sel) = state.selection_byte_index {
                let start = state.cursor_byte_index.min(sel);
                let end = state.cursor_byte_index.max(sel);
                if start < end {
                    if let Some(h) = history {
                        h.record(
                            &state.value,
                            state.cursor_byte_index,
                            state.selection_byte_index,
                        );
                    }
                    if let Some(slice) = state.value.get(start..end)
                        && let Some(cb) = clipboard
                    {
                        cb.set_text(slice);
                    }
                    return state.delete_selection();
                }
            }
            false
        }
        KeyCode::KeyV => {
            let before = (
                state.value.clone(),
                state.cursor_byte_index,
                state.selection_byte_index,
            );
            let changed = super::paste_clipboard_into_text_input(state, clipboard);
            if changed && let Some(h) = history {
                h.record(&before.0, before.1, before.2);
            }
            changed
        }
        KeyCode::KeyZ if shift_held => restore_snapshot(
            state,
            history.and_then(|h| {
                h.redo(
                    &state.value,
                    state.cursor_byte_index,
                    state.selection_byte_index,
                )
            }),
        ),
        KeyCode::KeyZ => restore_snapshot(
            state,
            history.and_then(|h| {
                h.undo(
                    &state.value,
                    state.cursor_byte_index,
                    state.selection_byte_index,
                )
            }),
        ),
        KeyCode::KeyY => restore_snapshot(
            state,
            history.and_then(|h| {
                h.redo(
                    &state.value,
                    state.cursor_byte_index,
                    state.selection_byte_index,
                )
            }),
        ),
        KeyCode::ArrowLeft => {
            super::update_selection_for_motion(state, shift_held);
            state.cursor_byte_index = prev_word_boundary(&state.value, state.cursor_byte_index);
            false
        }
        KeyCode::ArrowRight => {
            super::update_selection_for_motion(state, shift_held);
            state.cursor_byte_index = next_word_boundary(&state.value, state.cursor_byte_index);
            false
        }
        KeyCode::Backspace => {
            let prev = prev_word_boundary(&state.value, state.cursor_byte_index);
            if state.selection_byte_index.is_some() || prev < state.cursor_byte_index {
                if let Some(h) = history {
                    h.record(
                        &state.value,
                        state.cursor_byte_index,
                        state.selection_byte_index,
                    );
                }
                if !state.delete_selection() {
                    state.value.drain(prev..state.cursor_byte_index);
                    state.cursor_byte_index = prev;
                }
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn restore_snapshot(state: &mut super::TextInputState, snap: Option<TextSnapshot>) -> bool {
    let Some(s) = snap else {
        return false;
    };
    state.value = s.value;
    state.cursor_byte_index = s.cursor_byte;
    state.selection_byte_index = s.selection_byte;
    state.clamp_cursor_and_selection();
    true
}
