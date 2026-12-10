//! Keyboard & searchable-combobox input handler for [`Select`](super::Select).

use bevy::{
    input::{
        ButtonState,
        keyboard::{KeyCode, KeyboardInput},
    },
    prelude::*,
};

use super::{SelectChanged, SelectOptionMarker, SelectState, SelectTriggerMarker};
use crate::{
    focus::{FocusManager, reveal_focus_visible},
    signals::SignalCommandsExt,
};

fn visible_option_indices(state: &SelectState) -> Vec<usize> {
    (0..state.options.len())
        .filter(|&idx| state.matches_filter(idx))
        .collect()
}

fn step_visible_option(state: &SelectState, delta: isize) -> Option<usize> {
    let visible = visible_option_indices(state);
    if visible.is_empty() {
        return None;
    }
    let pos = state
        .selected
        .and_then(|cur| visible.iter().position(|&idx| idx == cur));
    let next_pos = match pos {
        Some(p) if delta > 0 => (p + 1) % visible.len(),
        Some(p) if delta < 0 => (p + visible.len() - 1) % visible.len(),
        Some(p) => p,
        None if delta < 0 => visible.len() - 1,
        None => 0,
    };
    visible.get(next_pos).copied()
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct SelectKeyboardInputs<'w, 's> {
    key_events: MessageReader<'w, 's, KeyboardInput>,
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
    focus_mgr: Option<ResMut<'w, FocusManager>>,
}

/// Handles `ArrowDown`/`ArrowUp`/`Home`/`End` option navigation, `Enter`/`Space` open & commit,
/// `Escape` close, and searchable type-to-filter on [`Select`](super::Select).
///
/// Always drains `key_events` unconditionally so newly mounted popups never replay stale keys.
pub fn handle_select_keyboard_input(
    mut inputs: SelectKeyboardInputs<'_, '_>,
    triggers: Query<'_, '_, &SelectTriggerMarker>,
    options: Query<'_, '_, &SelectOptionMarker>,
    mut selects: Query<'_, '_, (Entity, &mut SelectState)>,
    mut out: MessageWriter<'_, SelectChanged>,
    mut commands: Commands<'_, '_>,
) {
    if inputs.key_events.is_empty() {
        return;
    }
    if selects.is_empty() {
        inputs.key_events.clear();
        return;
    }
    let focused_select = inputs
        .focus_mgr
        .as_deref()
        .and_then(|fm| fm.focused_entity)
        .and_then(|e| {
            if selects.contains(e) {
                Some(e)
            } else if let Ok(m) = triggers.get(e) {
                Some(m.select)
            } else if let Ok(m) = options.get(e) {
                Some(m.select)
            } else {
                None
            }
        })
        .or_else(|| selects.iter().find_map(|(e, st)| st.open.then_some(e)));

    let Some(select_id) = focused_select else {
        inputs.key_events.clear();
        return;
    };
    let Ok((_, mut st)) = selects.get_mut(select_id) else {
        inputs.key_events.clear();
        return;
    };
    let primary_mod = inputs
        .keys
        .as_deref()
        .is_some_and(crate::touch::is_primary_shortcut_modifier);

    for ev in inputs.key_events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match ev.key_code {
            KeyCode::Escape if st.open => {
                st.open = false;
                st.filter_query.clear();
                if let Some(fm) = inputs.focus_mgr.as_deref_mut() {
                    reveal_focus_visible(fm);
                }
            }
            KeyCode::ArrowDown => {
                if let Some(fm) = inputs.focus_mgr.as_deref_mut() {
                    reveal_focus_visible(fm);
                }
                if !st.open {
                    st.open = true;
                }
                if let Some(next) = step_visible_option(&st, 1) {
                    st.selected = Some(next);
                }
            }
            KeyCode::ArrowUp => {
                if let Some(fm) = inputs.focus_mgr.as_deref_mut() {
                    reveal_focus_visible(fm);
                }
                if !st.open {
                    st.open = true;
                }
                if let Some(next) = step_visible_option(&st, -1) {
                    st.selected = Some(next);
                }
            }
            KeyCode::Home if st.open => {
                if let Some(&first) = visible_option_indices(&st).first() {
                    st.selected = Some(first);
                    if let Some(fm) = inputs.focus_mgr.as_deref_mut() {
                        reveal_focus_visible(fm);
                    }
                }
            }
            KeyCode::End if st.open => {
                if let Some(&last) = visible_option_indices(&st).last() {
                    st.selected = Some(last);
                    if let Some(fm) = inputs.focus_mgr.as_deref_mut() {
                        reveal_focus_visible(fm);
                    }
                }
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if let Some(fm) = inputs.focus_mgr.as_deref_mut() {
                    reveal_focus_visible(fm);
                }
                if !st.open {
                    st.open = true;
                    if st.selected.is_none()
                        && let Some(&first) = visible_option_indices(&st).first()
                    {
                        st.selected = Some(first);
                    }
                } else if let Some(idx) = st.selected {
                    let bind = st.bind;
                    if let Some(opt) = st.choose(idx) {
                        let value = opt.value.clone();
                        st.filter_query.clear();
                        if let Some(sig) = bind {
                            commands.set_signal(sig, Some(idx));
                        }
                        out.write(SelectChanged {
                            select: select_id,
                            index: idx,
                            value,
                        });
                    }
                } else {
                    st.open = false;
                }
            }
            KeyCode::Space if !st.open || !st.searchable || st.filter_query.is_empty() => {
                if let Some(fm) = inputs.focus_mgr.as_deref_mut() {
                    reveal_focus_visible(fm);
                }
                if !st.open {
                    st.open = true;
                    if st.selected.is_none()
                        && let Some(&first) = visible_option_indices(&st).first()
                    {
                        st.selected = Some(first);
                    }
                } else if let Some(idx) = st.selected {
                    let bind = st.bind;
                    if let Some(opt) = st.choose(idx) {
                        let value = opt.value.clone();
                        st.filter_query.clear();
                        if let Some(sig) = bind {
                            commands.set_signal(sig, Some(idx));
                        }
                        out.write(SelectChanged {
                            select: select_id,
                            index: idx,
                            value,
                        });
                    }
                } else {
                    st.open = false;
                }
            }
            KeyCode::Backspace if st.open && st.searchable && !st.filter_query.is_empty() => {
                st.filter_query.pop();
            }
            _ if st.open && st.searchable && !primary_mod => {
                if let Some(ref txt) = ev.text
                    && !txt.chars().all(char::is_control)
                {
                    st.filter_query.push_str(txt);
                }
            }
            _ => {}
        }
    }
}
