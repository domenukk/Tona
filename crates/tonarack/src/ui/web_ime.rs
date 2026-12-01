//! Native OS soft-keyboard (`<input>`) IME bridge for mobile Web (`wasm32`) search & text fields.
//!
//! `<canvas>` elements do not summon the iOS/Android system keyboard on tap; focusing a visually
//! hidden `#tonarack-ime-input` element when the user taps a search or name field opens the native
//! mobile keyboard, mirrors typed text live into Bevy state, and blurs cleanly on close.

use bevy::prelude::*;
use vut::Interaction;

/// Marker attached to the clickable search field inside the `Add Module` / `Replace` modal.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct GlobalMenuSearchBar;

/// Identifies which in-app text input currently owns the mobile OS soft keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveWebImeField {
    GlobalModuleSearch,
    LibraryPresetSearch,
    VutTextInput(Entity),
}

/// Tracks active mobile IME ownership across frames.
#[derive(Resource, Default, Debug)]
pub struct WebImeState {
    pub active: Option<ActiveWebImeField>,
}

#[cfg(target_arch = "wasm32")]
mod wasm_dom {
    use wasm_bindgen::JsCast;

    const IME_ELEMENT_ID: &str = "tonarack-ime-input";

    pub(super) fn is_touch_browser() -> bool {
        web_sys::window().is_some_and(|w| w.navigator().max_touch_points() > 0)
    }

    fn get_ime_input() -> Option<web_sys::HtmlInputElement> {
        let doc = web_sys::window()?.document()?;
        let el = doc.get_element_by_id(IME_ELEMENT_ID)?;
        match el.dyn_into::<web_sys::HtmlInputElement>() {
            Ok(inp) => Some(inp),
            Err(err) => {
                bevy::log::debug!("IME element cast note: {err:?}");
                None
            }
        }
    }

    pub(super) fn focus_with_value(value: &str) {
        if let Some(input) = get_ime_input() {
            input.set_value(value);
            if let Err(err) = input.focus() {
                bevy::log::debug!("Mobile IME focus deferred: {err:?}");
            }
        }
    }

    pub(super) fn blur_and_clear() {
        if let Some(input) = get_ime_input() {
            if let Err(err) = input.set_attribute("data-enter", "0") {
                bevy::log::debug!("Mobile IME clear note: {err:?}");
            }
            input.set_value("");
            if let Err(err) = input.blur() {
                bevy::log::debug!("Mobile IME blur note: {err:?}");
            }
        }
    }

    pub(super) fn poll_value_and_enter() -> Option<(String, bool)> {
        let doc = web_sys::window()?.document()?;
        let input = get_ime_input()?;
        let is_focused = doc
            .active_element()
            .is_some_and(|ae| ae.id() == IME_ELEMENT_ID);
        let submitted = input.get_attribute("data-enter").as_deref() == Some("1");
        if submitted && let Err(err) = input.set_attribute("data-enter", "0") {
            bevy::log::debug!("Mobile IME enter reset note: {err:?}");
        }
        if !is_focused && !submitted {
            return None;
        }
        Some((input.value(), submitted))
    }
}

type SearchBarTapQueries<'w, 's> = (
    Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<GlobalMenuSearchBar>)>,
    Query<
        'w,
        's,
        &'static Interaction,
        (
            Changed<Interaction>,
            With<crate::ui::library_browser::LibrarySearchInput>,
        ),
    >,
);

/// Synchronizes mobile OS keyboard focus and text value with active Tona search/text inputs.
pub fn sync_web_mobile_ime(
    mut ime_state: ResMut<WebImeState>,
    (global_bar_q, lib_bar_q): SearchBarTapQueries,
    cm_state: Option<ResMut<crate::ui::context_menu::ContextMenuState>>,
    lib_modal_q: Query<(
        &mut crate::ui::library_browser::LibrarySearchQuery,
        &mut crate::ui::library_browser::LibrarySearchFocus,
    )>,
    focus_mgr: Option<Res<vut::FocusManager>>,
    text_inputs: Query<&mut vut::TextInputState>,
) {
    let global_tapped = global_bar_q.iter().any(|i| *i == Interaction::Pressed);
    let lib_tapped = lib_bar_q.iter().any(|i| *i == Interaction::Pressed);
    let focused_vut = focus_mgr
        .as_deref()
        .and_then(|fm| fm.focused_entity)
        .filter(|&e| text_inputs.contains(e));

    let cm_open = cm_state.as_deref().is_some_and(|s| s.is_open);
    let lib_open = !lib_modal_q.is_empty();

    // Clear stale field if its owning surface closed.
    let became_stale = match ime_state.active {
        Some(ActiveWebImeField::GlobalModuleSearch) => !cm_open,
        Some(ActiveWebImeField::LibraryPresetSearch) => !lib_open,
        Some(ActiveWebImeField::VutTextInput(e)) => focused_vut != Some(e),
        None => false,
    };
    if became_stale {
        ime_state.active = None;
        #[cfg(target_arch = "wasm32")]
        if wasm_dom::is_touch_browser() {
            wasm_dom::blur_and_clear();
        }
    }

    // Acquire focus on new tap.
    let next_target = if global_tapped && cm_open {
        Some(ActiveWebImeField::GlobalModuleSearch)
    } else if lib_tapped && lib_open {
        Some(ActiveWebImeField::LibraryPresetSearch)
    } else if let Some(ent) = focused_vut {
        (ime_state.active != Some(ActiveWebImeField::VutTextInput(ent)))
            .then_some(ActiveWebImeField::VutTextInput(ent))
    } else {
        None
    };

    if let Some(target) = next_target {
        ime_state.active = Some(target);
        #[cfg(target_arch = "wasm32")]
        if wasm_dom::is_touch_browser() {
            let seed = match target {
                ActiveWebImeField::GlobalModuleSearch => {
                    cm_state.as_deref().map_or("", |s| s.search_query.as_str())
                }
                ActiveWebImeField::LibraryPresetSearch => {
                    lib_modal_q.iter().next().map_or("", |(q, _)| q.0.as_str())
                }
                ActiveWebImeField::VutTextInput(ent) => {
                    text_inputs.get(ent).map_or("", |ti| ti.value.as_str())
                }
            };
            wasm_dom::focus_with_value(seed);
        }
    }

    #[cfg(target_arch = "wasm32")]
    {
        let mut cm_state = cm_state;
        let mut lib_modal_q = lib_modal_q;
        let mut text_inputs = text_inputs;
        if wasm_dom::is_touch_browser()
            && let Some(active) = ime_state.active
            && let Some((val, enter_pressed)) = wasm_dom::poll_value_and_enter()
        {
            match active {
                ActiveWebImeField::GlobalModuleSearch => {
                    if let Some(ref mut cm) = cm_state {
                        if cm.search_query != val {
                            cm.search_query = val;
                        }
                        if enter_pressed {
                            cm.submit_first_match = true;
                            wasm_dom::blur_and_clear();
                        }
                    }
                }
                ActiveWebImeField::LibraryPresetSearch => {
                    for (mut q, mut f) in &mut lib_modal_q {
                        if !f.0 {
                            f.0 = true;
                        }
                        if q.0 != val {
                            q.0.clone_from(&val);
                        }
                    }
                    if enter_pressed {
                        wasm_dom::blur_and_clear();
                    }
                }
                ActiveWebImeField::VutTextInput(ent) => {
                    if let Ok(mut ti) = text_inputs.get_mut(ent)
                        && ti.value != val
                    {
                        ti.cursor_byte_index = val.len();
                        ti.selection_byte_index = None;
                        ti.value = val;
                    }
                    if enter_pressed {
                        wasm_dom::blur_and_clear();
                    }
                }
            }
        }
    }
}
