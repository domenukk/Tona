//! Multi-touch pan, kinetic flick, and pull-to-refresh bridge for [`super::ScrollView`].

use bevy::prelude::*;

use super::{ScrollConfig, ScrollDirection, ScrollState};
use crate::{
    accessibility::A11yAnnouncer,
    scroll::{PullToRefreshEvent, PullToRefreshPhase, PullToRefreshState},
    touch::{TouchGestureArena, TouchGestureMessage, logical_node_contains_with_slop},
};

fn node_contains(pos: Vec2, computed: &ComputedNode, gt: &UiGlobalTransform) -> bool {
    let inv = computed.inverse_scale_factor();
    let safe_inv = if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    };
    if (computed.size() * safe_inv).length_squared() <= 1.0 {
        return true;
    }
    logical_node_contains_with_slop(pos, computed, gt, 0.0)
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
    ),
>;

/// Applies `TouchGestureArena` pan and flick gestures directly to [`super::ScrollView`] containers
/// while respecting exclusive per-pointer claims held by child widgets (such as horizontal sliders).
pub fn handle_widget_scroll_touch(
    mut gestures: MessageReader<'_, '_, TouchGestureMessage>,
    mut arena: Option<ResMut<'_, TouchGestureArena>>,
    mut q: WidgetScrollTouchQuery<'_, '_>,
    mut refresh_out: MessageWriter<'_, PullToRefreshEvent>,
    mut announcer: Option<ResMut<'_, A11yAnnouncer>>,
) {
    if gestures.is_empty() {
        return;
    }
    for gesture in gestures.read() {
        match *gesture {
            TouchGestureMessage::DragMoved {
                pointer,
                position,
                delta,
                vertical,
            } => {
                for (entity, mut state, cfg, ptr_opt, bounds_opt) in &mut q {
                    if arena
                        .as_deref()
                        .is_some_and(|a| a.is_claimed_by_other(pointer, entity))
                    {
                        continue;
                    }
                    let owned = state.as_ref().active_touch_id == Some(pointer.0)
                        || arena
                            .as_deref()
                            .is_some_and(|a| a.owner_of(pointer) == Some(entity));
                    if !owned && bounds_opt.is_some_and(|(c, gt)| !node_contains(position, c, gt)) {
                        continue;
                    }
                    let allow_y = matches!(
                        cfg.direction,
                        ScrollDirection::Vertical | ScrollDirection::Both
                    );
                    let allow_x = matches!(
                        cfg.direction,
                        ScrollDirection::Horizontal | ScrollDirection::Both
                    );
                    let handled = if vertical && allow_y {
                        state.offset.y += delta.y;
                        state.is_dragging = true;
                        state.active_touch_id = Some(pointer.0);
                        true
                    } else if !vertical && allow_x {
                        state.offset.x += delta.x;
                        state.is_dragging = true;
                        state.active_touch_id = Some(pointer.0);
                        true
                    } else {
                        false
                    };
                    if handled {
                        if let Some(a) = arena.as_deref_mut() {
                            a.claim_pointer(pointer, entity);
                        }
                        if let Some(mut ptr) = ptr_opt {
                            update_pull_to_refresh(&mut ptr, state.offset.y);
                        }
                    }
                }
            }
            TouchGestureMessage::DragEnded {
                pointer,
                position,
                velocity,
                vertical,
            } => {
                for (entity, mut state, cfg, ptr_opt, bounds_opt) in &mut q {
                    if arena
                        .as_deref()
                        .is_some_and(|a| a.is_claimed_by_other(pointer, entity))
                    {
                        continue;
                    }
                    let owned = state.as_ref().active_touch_id == Some(pointer.0)
                        || arena
                            .as_deref()
                            .is_some_and(|a| a.owner_of(pointer) == Some(entity));
                    if !owned && bounds_opt.is_some_and(|(c, gt)| !node_contains(position, c, gt)) {
                        continue;
                    }
                    if state.as_ref().is_dragging {
                        state.is_dragging = false;
                    }
                    if state.as_ref().active_touch_id == Some(pointer.0) {
                        state.active_touch_id = None;
                    }
                    if let Some(a) = arena.as_deref_mut() {
                        a.release_pointer(pointer, entity);
                    }
                    if vertical
                        && matches!(
                            cfg.direction,
                            ScrollDirection::Vertical | ScrollDirection::Both
                        )
                    {
                        state.velocity.y = velocity.y;
                    } else if !vertical
                        && matches!(
                            cfg.direction,
                            ScrollDirection::Horizontal | ScrollDirection::Both
                        )
                    {
                        state.velocity.x = velocity.x;
                    }
                    if let Some(mut ptr) = ptr_opt {
                        if ptr.phase == PullToRefreshPhase::Armed {
                            ptr.phase = PullToRefreshPhase::Refreshing;
                            ptr.progress = 1.0;
                            refresh_out.write(PullToRefreshEvent { target: entity });
                            if let Some(ref mut a) = announcer {
                                a.0.polite("Refreshing");
                            }
                        } else if ptr.phase != PullToRefreshPhase::Refreshing {
                            ptr.phase = PullToRefreshPhase::Idle;
                            ptr.progress = 0.0;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
