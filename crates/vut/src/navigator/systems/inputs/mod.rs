//! Hardware, keyboard, mouse, app-bar, and tab-reselection input routing for navigators.
//!
//! Uses deepest-`ChildOf` tie-breaking so nested navigators handle back/forward before outer shells.

use bevy::{
    ecs::hierarchy::ChildOf,
    input::{
        ButtonState,
        keyboard::{KeyCode, KeyboardInput},
        mouse::MouseButtonInput,
    },
    prelude::*,
    window::PrimaryWindow,
};

use super::MAX_ANCESTOR_HOPS;
use crate::{
    bounds::CachedLogicalBounds,
    focus::{FocusCancel, FocusManager, FocusScopeStackRes},
    navigator::{NavigateForward, NavigatePop, NavigateSelectTab, NavigatorHost, RouteSlot},
    widgets::{
        input_control::is_any_direct_numeric_entry_active, mobile::AppBarBackPressed,
        modern::NavigationItemReselected, text_input::is_any_text_input_focused,
    },
};

/// Computes hierarchy depth (ancestor hops) so overlapping nested navigators prefer the deepest one.
pub(super) fn entity_tree_depth(entity: Entity, parents: &Query<'_, '_, &ChildOf>) -> usize {
    let mut cur = Some(entity);
    let mut hops: usize = 0;
    while let Some(ent) = cur {
        if hops >= usize::from(MAX_ANCESTOR_HOPS) {
            break;
        }
        if let Ok(parent) = parents.get(ent) {
            hops += 1;
            cur = Some(parent.0);
        } else {
            break;
        }
    }
    hops
}

pub(super) fn handle_app_bar_back_for_navigators(
    mut back_events: Option<MessageReader<'_, '_, AppBarBackPressed>>,
    parents: Query<'_, '_, &ChildOf>,
    slots: Query<'_, '_, &RouteSlot>,
    hosts: Query<'_, '_, &NavigatorHost>,
    mut commands: Commands<'_, '_>,
) {
    let Some(ref mut reader) = back_events else {
        return;
    };
    if reader.is_empty() {
        return;
    }
    if hosts.is_empty() {
        reader.clear();
        return;
    }
    for ev in reader.read() {
        let mut cur = Some(ev.app_bar);
        let mut hops: u8 = 0;
        while let Some(ent) = cur {
            if let Ok(slot) = slots.get(ent)
                && let Ok(host) = hosts.get(slot.navigator)
                && host.app_bar_back
                && host.can_pop
                && host.active_slot == Some(ent)
            {
                let nav = slot.navigator;
                commands
                    .entity(nav)
                    .trigger(|navigator| NavigatePop { navigator });
                break;
            }
            hops = hops.saturating_add(1);
            if hops > MAX_ANCESTOR_HOPS {
                break;
            }
            cur = parents.get(ent).map_or(None, |p| Some(p.0));
        }
    }
}

pub(super) fn handle_tab_reselection_for_navigators(
    mut reselected: Option<MessageReader<'_, '_, NavigationItemReselected>>,
    navigators: Query<'_, '_, (Entity, &NavigatorHost)>,
    mut commands: Commands<'_, '_>,
) {
    let Some(ref mut reader) = reselected else {
        return;
    };
    if reader.is_empty() {
        return;
    }
    if navigators.is_empty() {
        reader.clear();
        return;
    }
    for ev in reader.read() {
        let Some(bound_sig) = ev.bind else {
            continue;
        };
        for (nav_ent, host) in &navigators {
            if host.bind_tab == Some(bound_sig)
                && host.active_tab == ev.index
                && host.reselect_pops_to_root
                && host.can_pop
            {
                let idx = ev.index;
                commands
                    .entity(nav_ent)
                    .trigger(move |navigator| NavigateSelectTab {
                        navigator,
                        index: idx,
                    });
            }
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct EscapeBackInputs<'w, 's> {
    keyboard: Option<Res<'w, ButtonInput<KeyCode>>>,
    kb_messages: Option<Res<'w, Messages<KeyboardInput>>>,
    kb_cursor: Local<'s, bevy::ecs::message::MessageCursor<KeyboardInput>>,
    cancel_reader: Option<MessageReader<'w, 's, FocusCancel>>,
    scope_stack: Option<Res<'w, FocusScopeStackRes>>,
    focus_mgr: Option<Res<'w, FocusManager>>,
    text_inputs: Query<'w, 's, (), With<crate::widgets::text_input::TextInputState>>,
    direct_entries: Query<'w, 's, &'static crate::widgets::input_control::DirectNumericEntry>,
}

pub(super) fn handle_escape_and_cancel_for_navigators(
    mut inputs: EscapeBackInputs<'_, '_>,
    parents: Query<'_, '_, &ChildOf>,
    navigators: Query<'_, '_, (Entity, &NavigatorHost)>,
    mut commands: Commands<'_, '_>,
) {
    let mut esc_from_msg = false;
    if let Some(msgs) = inputs.kb_messages.as_deref() {
        for ev in inputs.kb_cursor.read(msgs) {
            if ev.state == ButtonState::Pressed && ev.key_code == KeyCode::Escape && !ev.repeat {
                esc_from_msg = true;
            }
        }
    }
    let esc_pressed = inputs
        .keyboard
        .as_deref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Escape))
        || esc_from_msg;
    let cancel_fired = inputs
        .cancel_reader
        .as_mut()
        .is_some_and(|r| r.read().count() > 0);

    if !esc_pressed && !cancel_fired {
        return;
    }
    if navigators.is_empty() {
        return;
    }

    if inputs
        .scope_stack
        .as_deref()
        .is_some_and(|st| st.0.is_trapped())
    {
        return;
    }
    if is_any_text_input_focused(inputs.focus_mgr.as_deref(), &inputs.text_inputs) {
        return;
    }
    if is_any_direct_numeric_entry_active(&inputs.direct_entries) {
        return;
    }

    let mut chosen: Option<Entity> = None;
    if let Some(focused) = inputs.focus_mgr.as_deref().and_then(|fm| fm.focused_entity) {
        let mut cur = Some(focused);
        let mut hops: u8 = 0;
        while let Some(ent) = cur {
            if let Ok((_, host)) = navigators.get(ent)
                && host.back_on_escape
                && host.can_pop
            {
                chosen = Some(ent);
                break;
            }
            hops = hops.saturating_add(1);
            if hops > MAX_ANCESTOR_HOPS {
                break;
            }
            cur = parents.get(ent).map_or(None, |p| Some(p.0));
        }
    }

    // When focus is absent or outside any poppable navigator, prefer the deepest nested navigator.
    if chosen.is_none() {
        let mut best_depth: Option<usize> = None;
        for (ent, host) in &navigators {
            if host.back_on_escape && host.can_pop {
                let d = entity_tree_depth(ent, &parents);
                if best_depth.is_none_or(|prev| d >= prev) {
                    best_depth = Some(d);
                    chosen = Some(ent);
                }
            }
        }
    }

    if let Some(nav) = chosen {
        commands
            .entity(nav)
            .trigger(|navigator| NavigatePop { navigator });
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct MouseAndAltInputs<'w, 's> {
    mouse: Option<Res<'w, ButtonInput<MouseButton>>>,
    mouse_messages: Option<Res<'w, Messages<MouseButtonInput>>>,
    mouse_cursor: Local<'s, bevy::ecs::message::MessageCursor<MouseButtonInput>>,
    keyboard: Option<Res<'w, ButtonInput<KeyCode>>>,
    kb_messages: Option<Res<'w, Messages<KeyboardInput>>>,
    kb_cursor: Local<'s, bevy::ecs::message::MessageCursor<KeyboardInput>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    ui_scale: Option<Res<'w, UiScale>>,
    direction: Option<Res<'w, crate::responsive::TextDirectionRes>>,
    scope_stack: Option<Res<'w, FocusScopeStackRes>>,
    focus_mgr: Option<Res<'w, FocusManager>>,
    text_inputs: Query<'w, 's, (), With<crate::widgets::text_input::TextInputState>>,
    direct_entries: Query<'w, 's, &'static crate::widgets::input_control::DirectNumericEntry>,
}

pub(super) fn handle_mouse_and_alt_back_forward(
    mut inputs: MouseAndAltInputs<'_, '_>,
    parents: Query<'_, '_, &ChildOf>,
    bounds_q: Query<'_, '_, &CachedLogicalBounds>,
    navigators: Query<'_, '_, (Entity, &NavigatorHost)>,
    mut commands: Commands<'_, '_>,
) {
    let mut msg_mouse_back = false;
    let mut msg_mouse_fwd = false;
    if let Some(msgs) = inputs.mouse_messages.as_deref() {
        for ev in inputs.mouse_cursor.read(msgs) {
            if ev.state == ButtonState::Pressed {
                if ev.button == MouseButton::Back {
                    msg_mouse_back = true;
                } else if ev.button == MouseButton::Forward {
                    msg_mouse_fwd = true;
                }
            }
        }
    }

    let mouse_back = msg_mouse_back
        || inputs
            .mouse
            .as_deref()
            .is_some_and(|m| m.just_pressed(MouseButton::Back));
    let mouse_fwd = msg_mouse_fwd
        || inputs
            .mouse
            .as_deref()
            .is_some_and(|m| m.just_pressed(MouseButton::Forward));

    let mut msg_arrow_left = false;
    let mut msg_arrow_right = false;
    if let Some(msgs) = inputs.kb_messages.as_deref() {
        for ev in inputs.kb_cursor.read(msgs) {
            if ev.state == ButtonState::Pressed && !ev.repeat {
                if ev.key_code == KeyCode::ArrowLeft {
                    msg_arrow_left = true;
                } else if ev.key_code == KeyCode::ArrowRight {
                    msg_arrow_right = true;
                }
            }
        }
    }

    let alt_held = inputs
        .keyboard
        .as_deref()
        .is_some_and(|kb| kb.pressed(KeyCode::AltLeft) || kb.pressed(KeyCode::AltRight));
    let is_rtl = inputs
        .direction
        .as_deref()
        .is_some_and(|d| d.0 == vut_core::TextDirection::Rtl);
    let arrow_left = msg_arrow_left
        || inputs
            .keyboard
            .as_deref()
            .is_some_and(|kb| kb.just_pressed(KeyCode::ArrowLeft));
    let arrow_right = msg_arrow_right
        || inputs
            .keyboard
            .as_deref()
            .is_some_and(|kb| kb.just_pressed(KeyCode::ArrowRight));
    let alt_back = alt_held && if is_rtl { arrow_right } else { arrow_left };
    let alt_fwd = alt_held && if is_rtl { arrow_left } else { arrow_right };

    let want_back = mouse_back || alt_back;
    let want_fwd = !want_back && (mouse_fwd || alt_fwd);
    if !want_back && !want_fwd {
        return;
    }
    if navigators.is_empty() {
        return;
    }

    if inputs
        .scope_stack
        .as_deref()
        .is_some_and(|st| st.0.is_trapped())
    {
        return;
    }
    if is_any_text_input_focused(inputs.focus_mgr.as_deref(), &inputs.text_inputs) {
        return;
    }
    if is_any_direct_numeric_entry_active(&inputs.direct_entries) {
        return;
    }

    let scale = inputs.ui_scale.map_or(1.0, |s| {
        if s.0.is_finite() && s.0 > 0.01 {
            s.0
        } else {
            1.0
        }
    });
    let cursor_pos = inputs
        .windows
        .single()
        .map_or(None, Window::cursor_position)
        .map(|p| p / scale);

    let chosen = pick_target_navigator(
        want_back,
        cursor_pos,
        inputs.focus_mgr.as_deref().and_then(|fm| fm.focused_entity),
        &parents,
        &bounds_q,
        &navigators,
    );

    if let Some(nav) = chosen {
        if want_back {
            commands
                .entity(nav)
                .trigger(|navigator| NavigatePop { navigator });
        } else {
            commands
                .entity(nav)
                .trigger(|navigator| NavigateForward { navigator });
        }
    }
}

fn pick_target_navigator(
    want_back: bool,
    cursor_pos: Option<Vec2>,
    focused_entity: Option<Entity>,
    parents: &Query<'_, '_, &ChildOf>,
    bounds_q: &Query<'_, '_, &CachedLogicalBounds>,
    navigators: &Query<'_, '_, (Entity, &NavigatorHost)>,
) -> Option<Entity> {
    let eligible = |host: &NavigatorHost| -> bool {
        host.mouse_back_forward
            && if want_back {
                host.can_pop
            } else {
                host.can_go_forward
            }
    };

    // 1. Deepest hovered navigator containing the pointer cursor.
    if let Some(pos) = cursor_pos {
        let mut hovered_best: Option<(usize, Entity)> = None;
        for (ent, host) in navigators {
            if !eligible(host) {
                continue;
            }
            let contains = bounds_contains(bounds_q, host.slot_parent, pos)
                || bounds_contains(bounds_q, ent, pos);
            if contains {
                let d = entity_tree_depth(ent, parents);
                if hovered_best.is_none_or(|(prev_d, _)| d >= prev_d) {
                    hovered_best = Some((d, ent));
                }
            }
        }
        if let Some((_, ent)) = hovered_best {
            return Some(ent);
        }
    }

    // 2. Nearest focused ancestor navigator.
    if let Some(focused) = focused_entity {
        let mut cur = Some(focused);
        let mut hops: u8 = 0;
        while let Some(ent) = cur {
            if let Ok((_, host)) = navigators.get(ent)
                && eligible(host)
            {
                return Some(ent);
            }
            hops = hops.saturating_add(1);
            if hops > MAX_ANCESTOR_HOPS {
                break;
            }
            cur = parents.get(ent).map_or(None, |p| Some(p.0));
        }
    }

    // 3. Deepest eligible navigator in the hierarchy.
    let mut best: Option<(usize, Entity)> = None;
    for (ent, host) in navigators {
        if eligible(host) {
            let d = entity_tree_depth(ent, parents);
            if best.is_none_or(|(prev_d, _)| d >= prev_d) {
                best = Some((d, ent));
            }
        }
    }
    best.map(|(_, ent)| ent)
}

fn bounds_contains(
    bounds_q: &Query<'_, '_, &CachedLogicalBounds>,
    entity: Entity,
    pos: Vec2,
) -> bool {
    bounds_q.get(entity).is_ok_and(|b| b.contains_point(pos))
}
