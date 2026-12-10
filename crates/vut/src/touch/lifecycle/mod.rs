//! Lifecycle and focus-loss gesture cancellation (`WindowFocused`, `AppLifecycle`, `CursorLeft`).
//!
//! When the user Alt-Tabs away, switches apps on mobile, enters a system gesture/call overlay,
//! locks the screen, or switches browser tabs mid-interaction, platforms routinely drop trailing
//! `TouchPhase::Ended` / `TouchPhase::Canceled` and pointer-up events. This module fans out a
//! canonical `TouchPhase::Canceled` for every active pointer and clears non-`TouchInput` drag,
//! hold, hover, tooltip, and `UserManipulating` state so nothing stays stuck on return.

use alloc::vec::Vec;

use bevy::{
    ecs::system::SystemParam,
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
    window::{AppLifecycle, CursorLeft, WindowFocused},
};
use vut_core::PointerIdKey;

use super::TouchGestureArena;
use crate::{
    Interaction,
    docking::window::SubWindowState,
    drag_drop::{ActiveDrag, DragOver, Dragging},
    events::LongPressTracker,
    scroll::{PullToRefreshPhase, PullToRefreshState, ScrollState as LegacyScrollState},
    widgets::{
        UserManipulating,
        hud::{TouchActionButtonState, TouchActionEvent},
        scroll_view::ScrollState as WidgetScrollState,
        tooltip_host::TooltipNode,
        xy_pad::XyPadState,
        zoomable_view::ZoomState,
    },
};

#[derive(SystemParam)]
pub(super) struct LifecycleEventStreams<'w, 's> {
    focused: Option<MessageReader<'w, 's, WindowFocused>>,
    lifecycle: Option<MessageReader<'w, 's, AppLifecycle>>,
    cursor_left: Option<MessageReader<'w, 's, CursorLeft>>,
}

impl LifecycleEventStreams<'_, '_> {
    fn poll(&mut self) -> (bool, bool) {
        let mut blur_or_suspend = false;
        if let Some(ref mut reader) = self.focused {
            for ev in reader.read() {
                if !ev.focused {
                    blur_or_suspend = true;
                }
            }
        }
        if let Some(ref mut reader) = self.lifecycle {
            for ev in reader.read() {
                if matches!(ev, AppLifecycle::WillSuspend | AppLifecycle::Suspended) {
                    blur_or_suspend = true;
                }
            }
        }
        let cursor_left = self
            .cursor_left
            .as_mut()
            .is_some_and(|r| r.read().count() > 0);
        (blur_or_suspend, cursor_left)
    }
}

#[derive(SystemParam)]
pub(super) struct ResettableUiQueries<'w, 's> {
    widget_scrolls: Query<'w, 's, &'static mut WidgetScrollState>,
    legacy_scrolls: Query<'w, 's, &'static mut LegacyScrollState>,
    pull_to_refresh: Query<'w, 's, &'static mut PullToRefreshState>,
    xy_pads: Query<'w, 's, &'static mut XyPadState>,
    zooms: Query<'w, 's, &'static mut ZoomState>,
    long_presses: Query<'w, 's, &'static mut LongPressTracker>,
    action_buttons: Query<'w, 's, (Entity, &'static mut TouchActionButtonState)>,
    subwindows: Query<'w, 's, &'static mut SubWindowState>,
    active_drags: Query<'w, 's, (Entity, &'static ActiveDrag)>,
    drag_overs: Query<'w, 's, Entity, With<DragOver>>,
    manipulating: Query<'w, 's, Entity, With<UserManipulating>>,
    interactions: Query<'w, 's, &'static mut Interaction>,
    tooltips: Query<'w, 's, Entity, With<TooltipNode>>,
}

fn push_unique_pointer(out: &mut Vec<(PointerIdKey, Vec2)>, key: PointerIdKey, pos: Vec2) {
    if !out.iter().any(|(existing, _)| *existing == key) {
        out.push((key, pos));
    }
}

fn clear_floating_tooltips(
    tooltips: &Query<'_, '_, Entity, With<TooltipNode>>,
    commands: &mut Commands<'_, '_>,
) {
    for entity in tooltips {
        commands.entity(entity).try_despawn();
    }
}

#[derive(SystemParam)]
pub(super) struct LifecyclePointerState<'w, 's> {
    arena: Res<'w, TouchGestureArena>,
    touches: Option<ResMut<'w, Touches>>,
    touch_messages: ResMut<'w, Messages<TouchInput>>,
    action_out: Option<MessageWriter<'w, TouchActionEvent>>,
    pending_cancels: Local<'s, Vec<(PointerIdKey, Vec2)>>,
}

/// Cancels all in-flight touch/pointer gestures on window blur or app suspend, and clears floating
/// hover tooltips and sticky hover states on `CursorLeft`.
///
/// Runs in `PreUpdate` right before `process_multi_touch_gestures` so every downstream `TouchInput`
/// consumer observes a genuine `TouchPhase::Canceled` on the very same frame. Performs zero
/// resource/component writes when no lifecycle transition occurred.
pub(super) fn cancel_active_gestures_on_lifecycle_loss(
    mut streams: LifecycleEventStreams<'_, '_>,
    mut ptrs: LifecyclePointerState<'_, '_>,
    mut ui: ResettableUiQueries<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let (blur_or_suspend, cursor_left) = streams.poll();
    if !blur_or_suspend && !cursor_left {
        return;
    }

    clear_floating_tooltips(&ui.tooltips, &mut commands);

    if !blur_or_suspend {
        for mut interaction in &mut ui.interactions {
            if *interaction.as_ref() == Interaction::Hovered {
                *interaction = Interaction::None;
            }
        }
        return;
    }

    ptrs.pending_cancels.clear();
    ptrs.arena
        .collect_active_pointers(&mut ptrs.pending_cancels);
    if let Some(t) = ptrs.touches.as_deref() {
        for finger in t.iter() {
            push_unique_pointer(
                &mut ptrs.pending_cancels,
                PointerIdKey(finger.id()),
                finger.position(),
            );
        }
    }
    for (key, pos) in ptrs.pending_cancels.drain(..) {
        let safe_pos = if pos.is_finite() { pos } else { Vec2::ZERO };
        ptrs.touch_messages.write(TouchInput {
            phase: TouchPhase::Canceled,
            position: safe_pos,
            window: Entity::PLACEHOLDER,
            force: None,
            id: key.0,
        });
    }
    if let Some(ref mut t) = ptrs.touches
        && (t.iter().next().is_some()
            || t.any_just_pressed()
            || t.any_just_released()
            || t.any_just_canceled())
    {
        t.reset_all();
    }

    for mut st in &mut ui.widget_scrolls {
        if st.as_ref().is_dragging || st.as_ref().active_touch_id.is_some() {
            let s = st.as_mut();
            s.is_dragging = false;
            s.active_touch_id = None;
            s.velocity = Vec2::ZERO;
        }
    }
    for mut st in &mut ui.legacy_scrolls {
        if st.as_ref().velocity_x != 0.0 || st.as_ref().velocity_y != 0.0 {
            let s = st.as_mut();
            s.velocity_x = 0.0;
            s.velocity_y = 0.0;
        }
    }
    for mut ptr in &mut ui.pull_to_refresh {
        if ptr.as_ref().phase != PullToRefreshPhase::Idle
            && ptr.as_ref().phase != PullToRefreshPhase::Refreshing
        {
            ptr.phase = PullToRefreshPhase::Idle;
            ptr.progress = 0.0;
        }
    }
    for mut pad in &mut ui.xy_pads {
        if pad.as_ref().is_dragging {
            pad.is_dragging = false;
        }
    }
    for mut zoom in &mut ui.zooms {
        if zoom.as_ref().last_pinch_distance.is_some()
            || zoom.as_ref().last_pinch_midpoint.is_some()
        {
            let z = zoom.as_mut();
            z.last_pinch_distance = None;
            z.last_pinch_midpoint = None;
        }
    }
    for mut lp in &mut ui.long_presses {
        if lp.as_ref().is_down {
            lp.is_down = false;
            lp.timer.reset();
        }
    }
    for (entity, mut btn) in &mut ui.action_buttons {
        if btn.as_ref().pressed {
            btn.pressed = false;
            if let Some(ref mut out) = ptrs.action_out {
                out.write(TouchActionEvent {
                    button: entity,
                    action: btn.action.clone(),
                    pressed: false,
                });
            }
        }
    }
    for mut win in &mut ui.subwindows {
        if win.as_ref().is_dragging {
            win.is_dragging = false;
        }
    }
    for (entity, active) in &ui.active_drags {
        if let Some(ghost) = active.ghost_entity {
            commands.entity(ghost).try_despawn();
        }
        commands.entity(entity).try_remove::<ActiveDrag>();
        commands.entity(entity).try_remove::<Dragging>();
    }
    for entity in &ui.drag_overs {
        commands.entity(entity).try_remove::<DragOver>();
    }
    for entity in &ui.manipulating {
        commands.entity(entity).try_remove::<UserManipulating>();
    }
    for mut interaction in &mut ui.interactions {
        if *interaction.as_ref() != Interaction::None {
            *interaction = Interaction::None;
        }
    }
}
