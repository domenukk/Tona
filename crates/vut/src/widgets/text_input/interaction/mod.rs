//! Portable clipboard, caret/selection hit-testing, selection highlight, password visibility toggle,
//! and live `AccessKit` synchronization for [`super::TextInput`].

use bevy::{prelude::*, text::ComputedTextBlock, ui::RelativeCursorPosition};
use bevy_picking::prelude::{PointerClick, PointerDrag, PointerPress};

use super::{TextInputState, TextInputTextMarker, snap_to_char_boundary, sync_text_input_children};
use crate::{
    accessibility::A11yNode,
    focus::{FocusManager, set_focus},
    theme::ActiveTheme,
};

pub(super) const TEXT_INPUT_PAD_X_PX: f32 = 10.0;
const SELECTION_HIGHLIGHT_ALPHA: f32 = 0.34;
pub(super) const DEFAULT_MONOSPACE_FALLBACK_ADVANCE_PX: f32 = 7.8;

/// Label displayed on [`TextInputPasswordToggle`] while password masking is active.
pub const PASSWORD_SHOW_LABEL: &str = "Show";
/// Label displayed on [`TextInputPasswordToggle`] while password text is revealed.
pub const PASSWORD_HIDE_LABEL: &str = "Hide";

/// Portable cross-platform clipboard resource.
///
/// Uses a persistent OS `arboard::Clipboard` handle on desktop builds (`feature = "desktop"`) so
/// X11 and Wayland selection ownership survives across copies for external paste consumers, while
/// maintaining a clean in-memory fallback on Android, iOS, WebAssembly, and headless targets.
#[derive(Resource, Default, Clone)]
pub struct VutClipboard {
    in_memory: String,
    #[cfg(all(
        feature = "desktop",
        not(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))
    ))]
    os_clipboard: std::sync::Arc<std::sync::Mutex<Option<arboard::Clipboard>>>,
}

impl core::fmt::Debug for VutClipboard {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VutClipboard")
            .field("in_memory_len", &self.in_memory.len())
            .finish_non_exhaustive()
    }
}

impl VutClipboard {
    /// Stores `text` in the clipboard (OS clipboard on desktop + portable fallback buffer).
    pub fn set_text(&mut self, text: impl Into<String>) {
        let value = text.into();
        self.in_memory.clone_from(&value);
        #[cfg(all(
            feature = "desktop",
            not(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))
        ))]
        {
            let mut guard = match self.os_clipboard.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if guard.is_none() {
                match arboard::Clipboard::new() {
                    Ok(cb) => *guard = Some(cb),
                    Err(err) => {
                        tracing::debug!("OS clipboard unavailable; kept in-memory fallback: {err}");
                        return;
                    }
                }
            }
            if let Some(clipboard) = guard.as_mut()
                && let Err(err) = clipboard.set_text(value)
            {
                tracing::debug!("OS clipboard write failed; kept in-memory fallback: {err}");
                *guard = None;
            }
        }
    }

    /// Reads text from the OS clipboard when available, otherwise falls back to the portable buffer.
    #[must_use]
    pub fn get_text(&mut self) -> Option<String> {
        #[cfg(all(
            feature = "desktop",
            not(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))
        ))]
        {
            let mut guard = match self.os_clipboard.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if guard.is_none() {
                match arboard::Clipboard::new() {
                    Ok(cb) => *guard = Some(cb),
                    Err(err) => {
                        tracing::debug!(
                            "OS clipboard unavailable; falling back to in-memory buffer: {err}"
                        );
                    }
                }
            }
            if let Some(clipboard) = guard.as_mut() {
                match clipboard.get_text() {
                    Ok(text) => {
                        self.in_memory.clone_from(&text);
                        return Some(text);
                    }
                    Err(err) => {
                        tracing::debug!(
                            "OS clipboard read failed; falling back to in-memory buffer: {err}"
                        );
                    }
                }
            }
        }
        (!self.in_memory.is_empty()).then(|| self.in_memory.clone())
    }
}

/// Marker for the visual text selection highlight bar inside [`super::TextInput`].
#[derive(Component, Debug)]
pub struct TextInputSelectionMarker;

/// Marker linking a password show/hide toggle button to its parent [`super::TextInput`].
#[derive(Component, Debug, Clone, Copy)]
pub struct TextInputPasswordToggle {
    /// Parent input entity.
    pub input: Entity,
    /// Mask character restored when masking is re-enabled.
    pub mask: char,
}

/// Computes pixel X offset of `byte_index` from a [`ComputedTextBlock`]'s shaped visual clusters.
#[must_use]
pub fn pixel_x_for_byte_index(computed: &ComputedTextBlock, byte_index: usize) -> f32 {
    let mut pen_x = 0.0_f32;
    for line in computed.buffer().lines() {
        pen_x = 0.0;
        for run in line.runs() {
            for cluster in run.visual_clusters() {
                let range = cluster.text_range();
                let adv: f32 = cluster.glyphs().map(|g| g.advance).sum();
                if byte_index >= range.start && byte_index < range.end {
                    return pen_x;
                }
                pen_x += adv;
                if byte_index == range.end {
                    return pen_x;
                }
            }
        }
    }
    pen_x
}

/// Maps a local pixel `x` coordinate (relative to text start) to the nearest UTF-8 byte boundary.
#[must_use]
pub fn byte_index_from_local_x(
    text: &str,
    computed_opt: Option<&ComputedTextBlock>,
    local_x: f32,
) -> usize {
    if text.is_empty() || local_x <= 0.0 {
        return 0;
    }
    if let Some(computed) = computed_opt
        && let Some(line) = computed.buffer().lines().next()
    {
        let mut pen_x = 0.0_f32;
        for run in line.runs() {
            for cluster in run.visual_clusters() {
                let range = cluster.text_range();
                let adv: f32 = cluster.glyphs().map(|g| g.advance).sum();
                if local_x < pen_x + adv * 0.5 {
                    return snap_to_char_boundary(text, range.start);
                }
                pen_x += adv;
            }
        }
        return text.len();
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "local_x is positive and bounded to text char count"
    )]
    let est_chars = ((local_x / DEFAULT_MONOSPACE_FALLBACK_ADVANCE_PX) + 0.5) as usize;
    text.char_indices()
        .nth(est_chars)
        .map_or(text.len(), |(idx, _)| idx)
}

fn find_computed_text<'a>(
    children: &Children,
    texts: &'a Query<'_, '_, &ComputedTextBlock, With<TextInputTextMarker>>,
) -> Option<&'a ComputedTextBlock> {
    for c in children.iter() {
        match texts.get(c) {
            Ok(ct) => return Some(ct),
            Err(err) => {
                tracing::trace!(?c, ?err, "Skipping non-text TextInput child");
            }
        }
    }
    None
}
fn relative_local_text_x(rel: &RelativeCursorPosition, computed: &ComputedNode) -> Option<f32> {
    let norm = rel.normalized?;
    let inv = computed.inverse_scale_factor();
    let safe_inv = if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    };
    let width = computed.size().x * safe_inv;
    Some(((norm.x + 0.5) * width - TEXT_INPUT_PAD_X_PX).max(0.0))
}

/// Maps a UTF-8 byte offset inside `state.display_value()` (`display`) back to the corresponding
/// UTF-8 character-boundary byte offset inside `state.value`.
#[must_use]
pub fn display_byte_to_value_byte(
    state: &TextInputState,
    display: &str,
    display_byte_idx: usize,
) -> usize {
    if state.password_mask.is_some() {
        let clamped_display = snap_to_char_boundary(display, display_byte_idx);
        let char_count = display
            .get(..clamped_display)
            .map_or(0, |prefix| prefix.chars().count());
        state
            .value
            .char_indices()
            .nth(char_count)
            .map_or(state.value.len(), |(byte_idx, _)| byte_idx)
    } else {
        snap_to_char_boundary(&state.value, display_byte_idx)
    }
}

/// Maps a UTF-8 byte offset inside `state.value` to the corresponding UTF-8 character-boundary
/// byte offset inside `state.display_value()`.
#[must_use]
pub fn value_byte_to_display_byte(state: &TextInputState, value_byte_idx: usize) -> usize {
    let snapped_val = snap_to_char_boundary(&state.value, value_byte_idx);
    if let Some(mask) = state.password_mask {
        let char_count = state
            .value
            .get(..snapped_val)
            .map_or(0, |prefix| prefix.chars().count());
        char_count.saturating_mul(mask.len_utf8())
    } else {
        snapped_val
    }
}

/// Builds the visible string rendered in [`TextInputTextMarker`], splicing any active
/// `state.ime_preedit` composition at the mapped display byte offset of `state.cursor_byte_index`.
#[must_use]
pub fn compose_rendered_display_text(state: &TextInputState) -> String {
    let mut display = state.display_value();
    if !state.ime_preedit.is_empty() {
        let idx = value_byte_to_display_byte(state, state.cursor_byte_index).min(display.len());
        display.insert_str(idx, &state.ime_preedit);
    }
    display
}

/// Returns the UTF-8 byte offset inside [`compose_rendered_display_text`] where the visual caret
/// sits (immediately after any active `state.ime_preedit` composition).
#[must_use]
pub fn cursor_display_byte_index(state: &TextInputState) -> usize {
    value_byte_to_display_byte(state, state.cursor_byte_index)
        .saturating_add(state.ime_preedit.len())
}

/// Returns the character count preceding the visual caret (including any active `state.ime_preedit`)
/// for fallback caret positioning before glyph shaping completes.
#[must_use]
pub fn cursor_display_char_count(state: &TextInputState) -> usize {
    let idx = snap_to_char_boundary(&state.value, state.cursor_byte_index);
    let base_chars = state.value.get(..idx).map_or(0, |s| s.chars().count());
    base_chars.saturating_add(state.ime_preedit.chars().count())
}

fn is_input_disabled(
    ui_disabled: Option<&crate::theme::UiDisabled>,
    a11y: Option<&A11yNode>,
) -> bool {
    ui_disabled.is_some_and(|d| d.0) || a11y.is_some_and(A11yNode::is_disabled)
}

type TextInputPointerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut TextInputState,
        Option<&'static mut super::TextInputClickTracker>,
        Option<&'static ComputedNode>,
        Option<&'static RelativeCursorPosition>,
        Option<&'static Children>,
        Option<&'static crate::theme::UiDisabled>,
        Option<&'static A11yNode>,
    ),
>;

/// Observer placing the caret on single-click, selecting the word on double-click, and selecting
/// all text on triple-click inside a [`super::TextInput`].
pub fn on_text_input_pointer_press(
    mut trigger: On<'_, '_, PointerPress>,
    mut inputs: TextInputPointerQuery<'_, '_>,
    texts: Query<'_, '_, &ComputedTextBlock, With<TextInputTextMarker>>,
    time: Option<Res<'_, Time>>,
    mut focus_mgr: Option<ResMut<'_, FocusManager>>,
    mut commands: Commands<'_, '_>,
) {
    let entity = trigger.entity;
    let Ok((mut state, click_tracker, computed_opt, rel_opt, children_opt, disabled_opt, a11y_opt)) =
        inputs.get_mut(entity)
    else {
        return;
    };
    if is_input_disabled(disabled_opt, a11y_opt) {
        return;
    }
    trigger.propagate(false);
    state.blink_timer.reset();
    if let Some(ref mut fm) = focus_mgr {
        set_focus(fm, &mut commands, entity);
    }
    let streak = click_tracker.map_or(1, |mut tracker| {
        let now = time
            .as_deref()
            .map(Time::elapsed_secs)
            .filter(|t| t.is_finite());
        tracker.register_press(now, trigger.pointer.position)
    });
    if streak >= 3 {
        state.selection_byte_index = (!state.value.is_empty()).then_some(0);
        state.cursor_byte_index = state.value.len();
        return;
    }
    let (Some(computed), Some(rel)) = (computed_opt, rel_opt) else {
        return;
    };
    let Some(local_x) = relative_local_text_x(rel, computed) else {
        return;
    };
    let computed_text = children_opt.and_then(|children| find_computed_text(children, &texts));
    let display = state.display_value();
    let idx = byte_index_from_local_x(&display, computed_text, local_x);
    let target_idx = display_byte_to_value_byte(&state, &display, idx);
    if streak == 2 && !state.value.is_empty() {
        let (ws, we) = super::word_range_at(&state.value, target_idx);
        state.selection_byte_index = (ws != we).then_some(ws);
        state.cursor_byte_index = we;
    } else {
        state.cursor_byte_index = target_idx;
        state.selection_byte_index = None;
    }
}

/// Observer dragging a text selection range inside a [`super::TextInput`].
pub fn on_text_input_pointer_drag(
    mut trigger: On<'_, '_, PointerDrag>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    mut inputs: TextInputPointerQuery<'_, '_>,
    texts: Query<'_, '_, &ComputedTextBlock, With<TextInputTextMarker>>,
) {
    if !crate::touch::claim_touch_drag(trigger.pointer.id, trigger.entity, arena.as_deref_mut()) {
        return;
    }
    let Ok((mut state, _, computed_opt, rel_opt, children_opt, disabled_opt, a11y_opt)) =
        inputs.get_mut(trigger.entity)
    else {
        return;
    };
    if is_input_disabled(disabled_opt, a11y_opt) {
        return;
    }
    trigger.propagate(false);
    let (Some(computed), Some(rel)) = (computed_opt, rel_opt) else {
        return;
    };
    let Some(local_x) = relative_local_text_x(rel, computed) else {
        return;
    };
    let computed_text = children_opt.and_then(|children| find_computed_text(children, &texts));
    let display = state.display_value();
    let idx = byte_index_from_local_x(&display, computed_text, local_x);
    let target_idx = display_byte_to_value_byte(&state, &display, idx);
    if state.selection_byte_index.is_none() {
        state.selection_byte_index = Some(state.cursor_byte_index);
    }
    state.cursor_byte_index = target_idx;
    if state.selection_byte_index == Some(state.cursor_byte_index) {
        state.selection_byte_index = None;
    }
}

/// Text and accessibility queries used by [`on_password_toggle_click`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct PasswordToggleTextQueries<'w, 's> {
    texts: Query<'w, 's, &'static mut Text, With<TextInputTextMarker>>,
    button_texts: Query<'w, 's, &'static mut Text, Without<TextInputTextMarker>>,
    placeholders: Query<'w, 's, &'static mut Visibility, With<super::TextInputPlaceholderMarker>>,
    a11y_q: Query<'w, 's, &'static mut A11yNode>,
}

impl core::fmt::Debug for PasswordToggleTextQueries<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PasswordToggleTextQueries")
            .finish_non_exhaustive()
    }
}

/// Observer toggling password masking when clicking a [`TextInputPasswordToggle`] button.
pub fn on_password_toggle_click(
    mut trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    toggles: Query<'_, '_, (&TextInputPasswordToggle, Option<&Children>)>,
    mut inputs: Query<'_, '_, (&mut TextInputState, &Children)>,
    mut q: PasswordToggleTextQueries<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    trigger.propagate(false);
    let Ok((toggle, toggle_children_opt)) = toggles.get(trigger.entity) else {
        return;
    };
    let Ok((mut state, children)) = inputs.get_mut(toggle.input) else {
        return;
    };
    let reveal = state.password_mask.is_some();
    state.password_mask = if reveal { None } else { Some(toggle.mask) };
    sync_text_input_children(&state, children, &mut q.texts, &mut q.placeholders);
    let next_label = if reveal {
        PASSWORD_HIDE_LABEL
    } else {
        PASSWORD_SHOW_LABEL
    };
    if let Some(toggle_children) = toggle_children_opt {
        for child in toggle_children.iter() {
            if let Ok(mut btn_text) = q.button_texts.get_mut(child) {
                (**btn_text).clear();
                (**btn_text).push_str(next_label);
            }
        }
    }
    if let Ok(mut a11y) = q.a11y_q.get_mut(trigger.entity) {
        a11y.toggled = Some(if reveal {
            vut_core::A11yToggled::True
        } else {
            vut_core::A11yToggled::False
        });
    }
}

/// Keeps `A11yNode.value` synced with [`TextInputState::display_value`] on every text mutation.
pub fn sync_text_input_a11y(
    mut query: Query<'_, '_, (&TextInputState, &mut A11yNode), Changed<TextInputState>>,
) {
    for (state, mut a11y) in &mut query {
        let display = state.display_value();
        if a11y.value.as_deref() != Some(display.as_str()) {
            a11y.value = Some(display);
        }
    }
}

/// Positions and sizes the visual selection highlight bar inside focused [`super::TextInput`] nodes.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_text_input_selection_highlight(
    focus_manager: Option<Res<'_, FocusManager>>,
    active_theme: Option<Res<'_, ActiveTheme>>,
    inputs: Query<'_, '_, (Entity, &TextInputState, &Children)>,
    texts: Query<'_, '_, &ComputedTextBlock, With<TextInputTextMarker>>,
    mut highlights: Query<
        '_,
        '_,
        (&mut Node, &mut BackgroundColor),
        With<TextInputSelectionMarker>,
    >,
) {
    let focused = focus_manager.as_ref().and_then(|fm| fm.focused_entity);
    let accent = active_theme.as_ref().map_or(
        Color::srgba(0.25, 0.56, 0.96, SELECTION_HIGHLIGHT_ALPHA),
        |t| {
            let p = t.0.colors.primary.solid;
            Color::srgba(p.r, p.g, p.b, SELECTION_HIGHLIGHT_ALPHA)
        },
    );

    for (entity, state, children) in &inputs {
        let is_focused = focused == Some(entity);
        let sel_range = if is_focused {
            state.selection_byte_index.and_then(|sel| {
                let s = sel.min(state.cursor_byte_index);
                let e = sel.max(state.cursor_byte_index);
                (s < e).then_some((s, e))
            })
        } else {
            None
        };
        let computed_opt = find_computed_text(children, &texts);

        for child in children.iter() {
            let Ok((mut node, mut bg)) = highlights.get_mut(child) else {
                continue;
            };
            if let Some((start, end)) = sel_range {
                let (x0, x1) = computed_opt.map_or_else(
                    || {
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "Character indices fit cleanly in f32"
                        )]
                        let a = state.value.get(..start).map_or(0, |s| s.chars().count()) as f32
                            * DEFAULT_MONOSPACE_FALLBACK_ADVANCE_PX;
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "Character indices fit cleanly in f32"
                        )]
                        let b = state.value.get(..end).map_or(0, |s| s.chars().count()) as f32
                            * DEFAULT_MONOSPACE_FALLBACK_ADVANCE_PX;
                        (a, b)
                    },
                    |ct| {
                        let disp_start = value_byte_to_display_byte(state, start);
                        let disp_end = value_byte_to_display_byte(state, end);
                        (
                            pixel_x_for_byte_index(ct, disp_start),
                            pixel_x_for_byte_index(ct, disp_end),
                        )
                    },
                );
                let width = (x1 - x0).max(4.0);
                node.display = Display::Flex;
                node.left = Val::Px(TEXT_INPUT_PAD_X_PX + x0);
                node.width = Val::Px(width);
                bg.0 = accent;
            } else if node.display != Display::None {
                node.display = Display::None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_mask_byte_offset_mapping_roundtrips_multibyte_masks_and_unicode_values() {
        let bullet_state = TextInputState {
            value: "abcd".to_owned(),
            password_mask: Some('•'),
            ..default()
        };
        let bullet_display = bullet_state.display_value();
        assert_eq!(bullet_display, "••••");
        assert_eq!(bullet_display.len(), 12);

        for (char_idx, expected_disp_byte) in [(0, 0), (1, 3), (2, 6), (3, 9), (4, 12)] {
            assert_eq!(
                value_byte_to_display_byte(&bullet_state, char_idx),
                expected_disp_byte
            );
            assert_eq!(
                display_byte_to_value_byte(&bullet_state, &bullet_display, expected_disp_byte),
                char_idx
            );
        }
        // Mid-bullet byte index 5 snaps cleanly to bullet 1 (byte 3 -> value byte 1).
        assert_eq!(
            display_byte_to_value_byte(&bullet_state, &bullet_display, 5),
            1
        );

        let unicode_state = TextInputState {
            value: "aé🎵z".to_owned(),
            password_mask: Some('*'),
            ..default()
        };
        let unicode_display = unicode_state.display_value();
        assert_eq!(unicode_display, "****");
        // 'a'=[0..1], 'é'=[1..3], '🎵'=[3..7], 'z'=[7..8]
        for (val_byte, disp_byte) in [(0, 0), (1, 1), (3, 2), (7, 3), (8, 4)] {
            assert_eq!(
                value_byte_to_display_byte(&unicode_state, val_byte),
                disp_byte
            );
            assert_eq!(
                display_byte_to_value_byte(&unicode_state, &unicode_display, disp_byte),
                val_byte
            );
        }
    }

    #[test]
    fn ime_preedit_display_composition_and_cursor_mapping_handle_masked_and_unmasked_unicode() {
        let masked_state = TextInputState {
            value: "aé".to_owned(),
            password_mask: Some('•'),
            cursor_byte_index: 1, // after 'a', before 'é'
            ime_preedit: "にほん".to_owned(),
            ..default()
        };
        let rendered_masked = compose_rendered_display_text(&masked_state);
        assert_eq!(rendered_masked, "•にほん•");
        // '•' is 3 bytes, "にほん" is 9 bytes -> caret sits at byte 12 (right before trailing '•').
        assert_eq!(cursor_display_byte_index(&masked_state), 12);
        assert_eq!(cursor_display_char_count(&masked_state), 4);

        let unmasked_state = TextInputState {
            value: "aé".to_owned(),
            password_mask: None,
            cursor_byte_index: 3, // end of "aé" (3 bytes, 2 chars)
            ime_preedit: "か".to_owned(),
            ..default()
        };
        assert_eq!(compose_rendered_display_text(&unmasked_state), "aéか");
        assert_eq!(cursor_display_byte_index(&unmasked_state), 6);
        assert_eq!(cursor_display_char_count(&unmasked_state), 3);
    }
}
