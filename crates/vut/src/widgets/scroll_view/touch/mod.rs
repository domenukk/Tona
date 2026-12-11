//! Multi-touch pan, kinetic flick, and pull-to-refresh bridge for [`super::ScrollView`].

use bevy::{
    ecs::hierarchy::ChildOf,
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
};

use super::{ScrollConfig, ScrollDirection, ScrollState};
use crate::{
    accessibility::A11yAnnouncer,
    scroll::{PullToRefreshEvent, PullToRefreshPhase, PullToRefreshState},
    touch::{
        TouchGestureArena, TouchGestureMessage, is_touch_visible, sanitize_ui_scale, ui_tree_depth,
        window_node_contains_with_slop,
    },
};

fn node_contains(
    pos: Vec2,
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
    ui_scale: Option<&UiScale>,
) -> bool {
    let inv = computed.inverse_scale_factor();
    let safe_inv = if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    };
    if (computed.size() * safe_inv).length_squared() <= 1.0 {
        return true;
    }
    window_node_contains_with_slop(pos, computed, gt, ui_scale, 0.0)
}

fn update_pull_to_refresh(ptr: &mut PullToRefreshState, offset_y: f32) {
    if ptr.phase == PullToRefreshPhase::Refreshing {
        return;
    }
    let pull = offset_y.max(0.0);
    let thresh = ptr.threshold_px.max(16.0);
    ptr.progress = (pull / thresh).clamp(0.0, 1.0);
    ptr.phase = if pull >= thresh {
        PullToRefreshPhase::Armed
    } else if pull > 2.0 {
        PullToRefreshPhase::Pulling
    } else {
        PullToRefreshPhase::Idle
    };
}

type WidgetScrollTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut ScrollState,
        &'static ScrollConfig,
        Option<&'static mut PullToRefreshState>,
        Option<(&'static ComputedNode, &'static UiGlobalTransform)>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

struct ScrollGestureSample<'a> {
    pointer: vut_core::PointerIdKey,
    position: Vec2,
    vertical: bool,
    require_axis: bool,
    ui_scale: Option<&'a UiScale>,
    arena: Option<&'a TouchGestureArena>,
}

fn select_scroll_target(
    gesture: ScrollGestureSample<'_>,
    parents: &Query<'_, '_, &ChildOf>,
    q: &WidgetScrollTouchQuery<'_, '_>,
) -> Option<Entity> {
    let ScrollGestureSample {
        pointer,
        position,
        vertical,
        require_axis,
        ui_scale,
        arena,
    } = gesture;
    if arena.is_some_and(|a| a.owner_of(pointer).is_some()) {
        let owner = arena?.owner_of(pointer)?;
        match q.get(owner) {
            Ok((_, _, _, _, _, node, vis)) => return is_touch_visible(node, vis).then_some(owner),
            Err(err) => {
                tracing::debug!("scroll touch owner {owner:?} not in scroll query: {err}");
                return None;
            }
        }
    }
    let mut best: Option<(usize, Entity)> = None;
    for (entity, state, cfg, _, bounds_opt, node_opt, vis_opt) in q {
        if !is_touch_visible(node_opt, vis_opt) {
            continue;
        }
        let owned = state.active_touch_id == Some(pointer.0);
        if !owned && bounds_opt.is_some_and(|(c, gt)| !node_contains(position, c, gt, ui_scale)) {
            continue;
        }
        if require_axis {
            let can_handle = match cfg.direction {
                ScrollDirection::Both => true,
                ScrollDirection::Vertical => vertical,
                ScrollDirection::Horizontal => !vertical,
            };
            if !can_handle {
                continue;
            }
        }
        if owned {
            return Some(entity);
        }
        let depth = ui_tree_depth(entity, parents);
        if best.is_none_or(|(prev_d, _)| depth >= prev_d) {
            best = Some((depth, entity));
        }
    }
    best.map(|(_, e)| e)
}

/// Bundled auxiliary resources for [`handle_widget_scroll_touch`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct WidgetScrollTouchAux<'w> {
    ui_scale: Option<Res<'w, UiScale>>,
    refresh_out: MessageWriter<'w, PullToRefreshEvent>,
    announcer: Option<ResMut<'w, A11yAnnouncer>>,
}

impl core::fmt::Debug for WidgetScrollTouchAux<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WidgetScrollTouchAux")
            .finish_non_exhaustive()
    }
}

/// Applies `TouchGestureArena` pan and flick gestures to the deepest matching [`super::ScrollView`].
///
/// Respects exclusive per-pointer claims held by child widgets (such as horizontal sliders) and
/// enables 2D diagonal panning on [`ScrollDirection::Both`].
pub fn handle_widget_scroll_touch(
    mut gestures: MessageReader<'_, '_, TouchGestureMessage>,
    mut touch_events: Option<MessageReader<'_, '_, TouchInput>>,
    mut arena: Option<ResMut<'_, TouchGestureArena>>,
    parents: Query<'_, '_, &ChildOf>,
    mut q: WidgetScrollTouchQuery<'_, '_>,
    mut aux: WidgetScrollTouchAux<'_>,
) {
    if q.is_empty() {
        if let Some(ref mut reader) = touch_events {
            reader.clear();
        }
        gestures.clear();
        return;
    }
    if let Some(ref mut reader) = touch_events {
        for ev in reader.read() {
            if !matches!(ev.phase, TouchPhase::Canceled) {
                continue;
            }
            let key = vut_core::PointerIdKey(ev.id);
            for (entity, mut state, _, ptr_opt, _, _, _) in &mut q {
                let owned_by_state = state.as_ref().active_touch_id == Some(ev.id);
                let owned_by_arena = arena
                    .as_deref()
                    .is_some_and(|a| a.owner_of(key) == Some(entity));
                if !owned_by_state && !owned_by_arena {
                    continue;
                }
                state.is_dragging = false;
                state.active_touch_id = None;
                state.velocity = Vec2::ZERO;
                if let Some(a) = arena.as_deref_mut() {
                    a.release_pointer(key, entity);
                }
                if let Some(mut ptr) = ptr_opt
                    && ptr.phase != PullToRefreshPhase::Refreshing
                {
                    ptr.phase = PullToRefreshPhase::Idle;
                    ptr.progress = 0.0;
                }
            }
        }
    }
    if gestures.is_empty() {
        return;
    }
    let us = aux.ui_scale.as_deref();
    let inv_us = 1.0 / sanitize_ui_scale(us);
    for gesture in gestures.read() {
        match *gesture {
            TouchGestureMessage::DragMoved {
                pointer,
                position,
                delta,
                vertical,
            } => {
                let Some(entity) = select_scroll_target(
                    ScrollGestureSample {
                        pointer,
                        position,
                        vertical,
                        require_axis: true,
                        ui_scale: us,
                        arena: arena.as_deref(),
                    },
                    &parents,
                    &q,
                ) else {
                    continue;
                };
                if arena
                    .as_deref()
                    .is_some_and(|a| a.is_claimed_by_other(pointer, entity))
                {
                    continue;
                }
                let Ok((_, mut state, cfg, ptr_opt, _, _, _)) = q.get_mut(entity) else {
                    continue;
                };
                let ui_delta = delta * inv_us;
                let handled = match cfg.direction {
                    ScrollDirection::Both => {
                        state.offset += ui_delta;
                        true
                    }
                    ScrollDirection::Vertical if vertical => {
                        state.offset.y += ui_delta.y;
                        true
                    }
                    ScrollDirection::Horizontal if !vertical => {
                        state.offset.x += ui_delta.x;
                        true
                    }
                    _ => false,
                };
                if handled {
                    state.is_dragging = true;
                    state.active_touch_id = Some(pointer.0);
                    if let Some(a) = arena.as_deref_mut() {
                        a.claim_pointer(pointer, entity);
                    }
                    if let Some(mut ptr) = ptr_opt {
                        update_pull_to_refresh(&mut ptr, state.offset.y);
                    }
                }
            }
            TouchGestureMessage::DragEnded {
                pointer,
                position,
                velocity,
                vertical,
            } => {
                let Some(entity) = select_scroll_target(
                    ScrollGestureSample {
                        pointer,
                        position,
                        vertical,
                        require_axis: false,
                        ui_scale: us,
                        arena: arena.as_deref(),
                    },
                    &parents,
                    &q,
                ) else {
                    continue;
                };
                if arena
                    .as_deref()
                    .is_some_and(|a| a.is_claimed_by_other(pointer, entity))
                {
                    continue;
                }
                let Ok((_, mut state, cfg, ptr_opt, _, _, _)) = q.get_mut(entity) else {
                    continue;
                };
                if state.as_ref().is_dragging {
                    state.is_dragging = false;
                }
                if state.as_ref().active_touch_id == Some(pointer.0) {
                    state.active_touch_id = None;
                }
                if let Some(a) = arena.as_deref_mut() {
                    a.release_pointer(pointer, entity);
                }
                let ui_vel = velocity * inv_us;
                match cfg.direction {
                    ScrollDirection::Both => {
                        state.velocity = ui_vel;
                    }
                    ScrollDirection::Vertical if vertical => {
                        state.velocity.y = ui_vel.y;
                    }
                    ScrollDirection::Horizontal if !vertical => {
                        state.velocity.x = ui_vel.x;
                    }
                    _ => {}
                }
                if let Some(mut ptr) = ptr_opt {
                    if ptr.phase == PullToRefreshPhase::Armed {
                        ptr.phase = PullToRefreshPhase::Refreshing;
                        ptr.progress = 1.0;
                        aux.refresh_out.write(PullToRefreshEvent { target: entity });
                        if let Some(ref mut a) = aux.announcer {
                            a.0.polite("Refreshing");
                        }
                    } else if ptr.phase != PullToRefreshPhase::Refreshing {
                        ptr.phase = PullToRefreshPhase::Idle;
                        ptr.progress = 0.0;
                    }
                }
            }
            _ => {}
        }
    }
}
