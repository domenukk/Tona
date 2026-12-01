//! ECS systems and entity observers for [`Navigator`](super::Navigator) and [`SplitNavigator`](super::SplitNavigator).
//!
//! Coordinates pop-guard enforcement, `AccessKit` screen announcements, and scroll/focus restoration.

mod inputs;
mod swipe;

use alloc::{string::String, vec::Vec};

use bevy::prelude::*;
use inputs::{
    handle_app_bar_back_for_navigators, handle_escape_and_cancel_for_navigators,
    handle_mouse_and_alt_back_forward, handle_tab_reselection_for_navigators,
};
use swipe::{MIN_SWIPE_SCALE, finish_swipe, handle_navigator_edge_swipe, spawn_swipe_preview};
use vut_core::{
    A11yRole, DEFAULT_FALLBACK_NAV_HEIGHT_PX, DEFAULT_FALLBACK_NAV_WIDTH_PX, HapticEvent,
    MotionPolicy, NavigationActionKind, PageTransitionSpec, PresencePhase, SavedRouteMetadata,
    SpringState, TextDirection,
};

use super::{
    BASE_ROUTE_Z_INDEX, INERT_EXITING_FOCUS_SCOPE, NavRoute, NavigateForward, NavigatePop,
    NavigatePopForced, NavigatePopToDepth, NavigatePopToRoot, NavigatePush, NavigateReplace,
    NavigateReset, NavigateSelectTab, Navigated, NavigationPopBlocked, NavigationPopGuard,
    NavigatorBuilder, NavigatorHost, NavigatorState, NavigatorSwipeFinish,
    NavigatorSwipePreviewSpawn, PendingRouteRestore, RouteContext, RouteSlot,
    hero::{PendingHeroFlights, apply_pending_hero_flights, capture_outgoing_hero_bounds},
    split::{SplitNavigatorHost, sync_split_navigator_breakpoints},
};
use crate::{
    accessibility::{A11yAnnouncer, A11yNode},
    animations::{MotionSettings, Presence, RetainVisibleOnExit},
    bounds::CachedLogicalBounds,
    focus::{FocusManager, FocusScope, TabIndex, clear_focus, set_focus},
    persistence::SaveRouteState,
    responsive::{TextDirectionRes, ViewportMetricsRes},
    scroll::ScrollState,
    signals::{OnChange, SignalCommandsExt},
    surfaces::SubtreeOpacity,
    touch::HapticRequest,
    widget::Widget,
    widgets::{mobile::AppBarBackPressed, modern::NavigationItemReselected},
};

pub(super) const MAX_ANCESTOR_HOPS: u8 = 48;
const MIN_ANNOUNCED_TEXT_CHARS: usize = 2;
const MID_FLIGHT_MAX_PROGRESS: f32 = 0.98;
const MID_FLIGHT_MIRROR_CLAMP_MAX: f32 = 0.95;

#[cfg(feature = "throttler")]
pub(crate) fn wake_throttler(world: &mut World) {
    crate::throttler::wake_world_for_data(world);
}

#[cfg(not(feature = "throttler"))]
pub(crate) const fn wake_throttler(_world: &World) {}

/// Plugin registering runtime navigation, input, gesture, and restoration systems.
///
/// Wires adaptive split-breakpoint sync, `AppBar` back, tab reselection, `Escape` / `FocusCancel`,
/// `MouseButton::Back`/`Forward` + `Alt+ArrowLeft`/`Right`, edge-swipe back, and `AccessKit` announcements.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutNavigatorPlugin;

impl Plugin for VutNavigatorPlugin {
    fn build(&self, app: &mut App) {
        use bevy::{
            ecs::schedule::common_conditions::any_with_component,
            input::{keyboard::KeyboardInput, mouse::MouseButtonInput, touch::TouchInput},
        };
        app.init_resource::<ButtonInput<MouseButton>>()
            .add_message::<MouseButtonInput>()
            .add_message::<KeyboardInput>()
            .add_message::<TouchInput>()
            .add_message::<AppBarBackPressed>()
            .add_message::<NavigationItemReselected>()
            .add_systems(
                Update,
                (
                    sync_split_navigator_breakpoints
                        .run_if(any_with_component::<SplitNavigatorHost>),
                    // Message-cursor systems run unconditionally and bail in O(1) after draining
                    // cursors when `NavigatorHost` is absent, preventing Bevy's 2-frame double-buffered
                    // `Messages<T>` from replaying stale `Escape`/`Back`/`TouchInput` onto newly spawned navigators.
                    handle_app_bar_back_for_navigators,
                    handle_tab_reselection_for_navigators,
                    handle_escape_and_cancel_for_navigators,
                    handle_mouse_and_alt_back_forward,
                    handle_navigator_edge_swipe,
                    apply_pending_route_restores.run_if(any_with_component::<PendingRouteRestore>),
                ),
            )
            .add_systems(
                PostUpdate,
                apply_pending_hero_flights
                    .run_if(any_with_component::<PendingHeroFlights>)
                    .after(bevy::ui::UiSystems::Layout)
                    .before(crate::bounds::sync_cached_logical_bounds),
            );
    }
}

#[derive(Clone)]
pub(super) enum NavOp<R> {
    Push {
        route: R,
        transition: Option<PageTransitionSpec>,
        dedup: bool,
    },
    Pop {
        force: bool,
    },
    Forward,
    PopToRoot,
    PopToDepth(usize),
    SelectTab(usize),
    Replace {
        route: R,
        transition: Option<PageTransitionSpec>,
    },
    Reset {
        route: R,
        transition: Option<PageTransitionSpec>,
    },
}

pub(crate) fn sync_bound_signals_initial(
    commands: &mut Commands<'_, '_>,
    cfg: crate::navigator::NavigatorConfig,
    init_ctx: RouteContext,
) {
    if let Some(sig) = cfg.bind_depth {
        commands.set_signal(sig, init_ctx.depth());
    }
    if let Some(sig) = cfg.bind_tab {
        commands.set_signal(sig, init_ctx.active_tab());
    }
    if let Some(sig) = cfg.bind_can_pop {
        commands.set_signal(sig, init_ctx.can_pop());
    }
    if let Some(sig) = cfg.bind_can_forward {
        commands.set_signal(sig, init_ctx.can_go_forward());
    }
}

pub(super) fn sync_bound_signals_after_op(
    world: &mut World,
    host_snapshot: &NavigatorHost,
    depth: usize,
    active_tab: usize,
    can_pop: bool,
    can_go_forward: bool,
) {
    if let Some(sig) = host_snapshot.bind_depth {
        world.commands().set_signal(sig, depth);
    }
    if let Some(sig) = host_snapshot.bind_tab
        && active_tab != host_snapshot.active_tab
    {
        world.commands().set_signal(sig, active_tab);
    }
    if let Some(sig) = host_snapshot.bind_can_pop {
        world.commands().set_signal(sig, can_pop);
    }
    if let Some(sig) = host_snapshot.bind_can_forward {
        world.commands().set_signal(sig, can_go_forward);
    }
}

pub(crate) fn attach_navigator_observers<R: NavRoute>(
    commands: &mut Commands<'_, '_>,
    nav_entity: Entity,
    bind_tab: Option<Entity>,
) {
    commands
        .entity(nav_entity)
        .observe(
            move |trigger: On<'_, '_, NavigatePush<R>>, mut cmds: Commands<'_, '_>| {
                let ev = trigger.event().clone();
                let target = ev.navigator;
                let op = NavOp::Push {
                    route: ev.route,
                    transition: ev.transition,
                    dedup: ev.dedup,
                };
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, op);
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigatePop>, mut cmds: Commands<'_, '_>| {
                let target = trigger.navigator;
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, NavOp::Pop { force: false });
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigatePopForced>, mut cmds: Commands<'_, '_>| {
                let target = trigger.navigator;
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, NavOp::Pop { force: true });
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigateForward>, mut cmds: Commands<'_, '_>| {
                let target = trigger.navigator;
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, NavOp::Forward);
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigatePopToRoot>, mut cmds: Commands<'_, '_>| {
                let target = trigger.navigator;
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, NavOp::PopToRoot);
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigatePopToDepth>, mut cmds: Commands<'_, '_>| {
                let target = trigger.navigator;
                let depth = trigger.target_depth;
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, NavOp::PopToDepth(depth));
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigateSelectTab>, mut cmds: Commands<'_, '_>| {
                let target = trigger.navigator;
                let idx = trigger.index;
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, NavOp::SelectTab(idx));
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigateReplace<R>>, mut cmds: Commands<'_, '_>| {
                let ev = trigger.event().clone();
                let target = ev.navigator;
                let op = NavOp::Replace {
                    route: ev.route,
                    transition: ev.transition,
                };
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, op);
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigateReset<R>>, mut cmds: Commands<'_, '_>| {
                let ev = trigger.event().clone();
                let target = ev.navigator;
                let op = NavOp::Reset {
                    route: ev.route,
                    transition: ev.transition,
                };
                cmds.queue(move |world: &mut World| {
                    perform_nav_op::<R>(world, target, op);
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigatorSwipePreviewSpawn>, mut cmds: Commands<'_, '_>| {
                let target = trigger.navigator;
                cmds.queue(move |world: &mut World| {
                    spawn_swipe_preview::<R>(world, target);
                });
            },
        )
        .observe(
            move |trigger: On<'_, '_, NavigatorSwipeFinish>, mut cmds: Commands<'_, '_>| {
                let target = trigger.navigator;
                let outcome = trigger.outcome;
                cmds.queue(move |world: &mut World| {
                    finish_swipe::<R>(world, target, outcome);
                });
            },
        );

    if let Some(sig) = bind_tab {
        commands.observe_signal_scoped(
            sig,
            nav_entity,
            move |trigger: On<'_, '_, OnChange<usize>>,
                  hosts: Query<'_, '_, &NavigatorHost>,
                  mut cmds: Commands<'_, '_>| {
                let next_idx = trigger.new_value;
                if let Ok(host) = hosts.get(nav_entity)
                    && host.active_tab != next_idx
                {
                    cmds.entity(nav_entity)
                        .trigger(move |navigator| NavigateSelectTab {
                            navigator,
                            index: next_idx,
                        });
                }
            },
        );
    }
}

pub(super) fn resolve_nav_viewport_size(
    world: &World,
    nav_entity: Entity,
    slot_parent: Entity,
) -> [f32; 2] {
    if let Some(bounds) = world.get::<CachedLogicalBounds>(slot_parent)
        && bounds.valid
        && bounds.size.x > 1.0
        && bounds.size.y > 1.0
    {
        return [bounds.size.x, bounds.size.y];
    }
    if let Some(bounds) = world.get::<CachedLogicalBounds>(nav_entity)
        && bounds.valid
        && bounds.size.x > 1.0
        && bounds.size.y > 1.0
    {
        return [bounds.size.x, bounds.size.y];
    }
    if let Some(vp) = world.get_resource::<ViewportMetricsRes>()
        && vp.0.logical_size[0] > 1.0
        && vp.0.logical_size[1] > 1.0
    {
        return vp.0.logical_size;
    }
    [
        DEFAULT_FALLBACK_NAV_WIDTH_PX,
        DEFAULT_FALLBACK_NAV_HEIGHT_PX,
    ]
}

pub(super) fn resolve_world_direction_and_policy(world: &World) -> (TextDirection, MotionPolicy) {
    let dir = world
        .get_resource::<TextDirectionRes>()
        .map_or(TextDirection::Ltr, |d| d.0);
    let policy = world
        .get_resource::<MotionSettings>()
        .map_or(MotionPolicy::Full, |m| m.policy);
    (dir, policy)
}

/// Zero-allocation upward `ChildOf` walk checking whether `candidate` is `ancestor` or inside its subtree.
fn is_entity_within_subtree(world: &World, candidate: Entity, ancestor: Entity) -> bool {
    let mut cur = Some(candidate);
    let mut hops: u8 = 0;
    while let Some(ent) = cur {
        if ent == ancestor {
            return true;
        }
        hops = hops.saturating_add(1);
        if hops > MAX_ANCESTOR_HOPS {
            break;
        }
        cur = world.get::<bevy::ecs::hierarchy::ChildOf>(ent).map(|p| p.0);
    }
    false
}

/// Zero-allocation recursive subtree scan checking for any blocked [`NavigationPopGuard`].
pub(super) fn slot_has_active_pop_guard(world: &World, entity: Entity) -> bool {
    if world
        .get::<NavigationPopGuard>(entity)
        .is_some_and(|g| g.blocked)
    {
        return true;
    }
    if let Some(children) = world.get::<Children>(entity) {
        for child in children.iter() {
            if slot_has_active_pop_guard(world, child) {
                return true;
            }
        }
    }
    false
}

pub(super) fn emit_pop_blocked(world: &mut World, nav_entity: Entity) {
    wake_throttler(world);
    if world.contains_resource::<Messages<HapticRequest>>() {
        world.write_message(HapticRequest(HapticEvent::Warning));
    }
    // Give restrained physical shake feedback on the guarded screen when MotionPolicy::Full.
    let policy = world
        .get_resource::<MotionSettings>()
        .map_or(MotionPolicy::Full, |m| m.policy);
    if matches!(policy, MotionPolicy::Full)
        && let Some(active_slot) = world
            .get::<NavigatorHost>(nav_entity)
            .and_then(|h| h.active_slot)
    {
        match world.get_entity_mut(active_slot) {
            Ok(mut slot_mut) => {
                slot_mut.insert(crate::animations::KeyframePlayer::new(
                    vut_core::KeyframeClip::subtle_shake(),
                ));
            }
            Err(err) => {
                tracing::trace!(slot = ?active_slot, "Pop-blocked shake skipped: {err}");
            }
        }
    }
    if world.get_entity(nav_entity).is_ok() {
        world
            .entity_mut(nav_entity)
            .trigger(|navigator| NavigationPopBlocked { navigator });
        world.flush();
    }
}

fn find_first_scroll_offset_y(world: &World, entity: Entity) -> Option<f32> {
    if let Some(scroll) = world.get::<ScrollState>(entity) {
        return Some(scroll.offset_y);
    }
    if let Some(widget_scroll) = world.get::<crate::widgets::scroll_view::ScrollState>(entity) {
        return Some(widget_scroll.offset.y);
    }
    if let Some(children) = world.get::<Children>(entity) {
        for child in children.iter() {
            if let Some(off) = find_first_scroll_offset_y(world, child) {
                return Some(off);
            }
        }
    }
    None
}

fn collect_tab_focusables(world: &World, entity: Entity, out: &mut Vec<(Entity, usize)>) {
    if let Some(ti) = world.get::<TabIndex>(entity) {
        out.push((entity, ti.0));
    }
    if let Some(children) = world.get::<Children>(entity) {
        for child in children.iter() {
            collect_tab_focusables(world, child, out);
        }
    }
}

pub(crate) fn capture_outgoing_slot_metadata(
    world: &World,
    slot: Entity,
) -> (SavedRouteMetadata, bool) {
    let scroll_offset_y = find_first_scroll_offset_y(world, slot).unwrap_or(0.0);

    let focused_entity = world
        .get_resource::<FocusManager>()
        .and_then(|fm| fm.focused_entity);

    let mut focused_child_ordinal = None;
    let mut had_focus_inside = false;
    if let Some(focused) = focused_entity
        && is_entity_within_subtree(world, focused, slot)
    {
        had_focus_inside = true;
        let mut focusables: Vec<(Entity, usize)> = Vec::new();
        collect_tab_focusables(world, slot, &mut focusables);
        focusables.sort_by_key(|&(_, idx)| idx);
        if let Some(pos) = focusables.iter().position(|&(e, _)| e == focused)
            && let Ok(ord) = u32::try_from(pos)
        {
            focused_child_ordinal = Some(ord);
        }
    }

    (
        SavedRouteMetadata {
            scroll_offset_y,
            focused_child_ordinal,
        },
        had_focus_inside,
    )
}

pub(crate) fn clear_focus_if_inside_slot(world: &mut World, slot: Entity) -> bool {
    let inside = world
        .get_resource::<FocusManager>()
        .and_then(|fm| fm.focused_entity)
        .is_some_and(|f| is_entity_within_subtree(world, f, slot));
    if inside {
        let prev = world
            .get_resource_mut::<FocusManager>()
            .and_then(|mut fm| fm.focused_entity.take());
        if let Some(prev_ent) = prev
            && world.get_entity(prev_ent).is_ok()
        {
            world
                .entity_mut(prev_ent)
                .trigger(|e| crate::focus::OnBlur { target: e });
        }
    }
    inside
}

fn compute_next_z_pair(
    world: &World,
    slot_parent: Entity,
    action: NavigationActionKind,
) -> (i32, i32) {
    let mut max_z = BASE_ROUTE_Z_INDEX;
    let mut any_exiting = false;
    if let Some(children) = world.get::<Children>(slot_parent) {
        for child in children.iter() {
            if let Some(z) = world.get::<ZIndex>(child)
                && z.0 > max_z
            {
                max_z = z.0;
            }
            if let Some(pres) = world.get::<Presence>(child)
                && !pres.visible
            {
                any_exiting = true;
            }
        }
    }
    let base = if any_exiting {
        max_z.saturating_add(1)
    } else {
        BASE_ROUTE_Z_INDEX
    };
    if matches!(action, NavigationActionKind::Pop) {
        (base, base.saturating_add(1))
    } else {
        (base.saturating_add(1), base)
    }
}

pub(super) fn perform_nav_op<R: NavRoute>(world: &mut World, nav_entity: Entity, op: NavOp<R>) {
    if world.get_entity(nav_entity).is_err() {
        return;
    }

    let (Some(host_snapshot), Some(builder)) = (
        world.get::<NavigatorHost>(nav_entity).cloned(),
        world.get::<NavigatorBuilder<R>>(nav_entity).cloned(),
    ) else {
        return;
    };

    // Enforce unsaved-changes NavigationPopGuard on non-forced back/pop-to-root/pop-to-depth/reselect operations.
    let checks_pop_guard = match &op {
        NavOp::Pop { force } => !*force && host_snapshot.can_pop,
        NavOp::PopToRoot => host_snapshot.can_pop,
        NavOp::PopToDepth(d) => host_snapshot.depth > (*d).max(1),
        NavOp::SelectTab(idx) => {
            *idx == host_snapshot.active_tab
                && host_snapshot.reselect_pops_to_root
                && host_snapshot.can_pop
        }
        NavOp::Push { .. } | NavOp::Forward | NavOp::Replace { .. } | NavOp::Reset { .. } => false,
    };
    if checks_pop_guard
        && let Some(active_slot) = host_snapshot.active_slot
        && world.get_entity(active_slot).is_ok()
        && slot_has_active_pop_guard(world, active_slot)
    {
        emit_pop_blocked(world, nav_entity);
        return;
    }

    // Check if the operation is a no-op before despawning previews or clearing focus.
    let would_mutate = {
        let Some(nav_state) = world.get::<NavigatorState<R>>(nav_entity) else {
            return;
        };
        match &op {
            NavOp::Push { route, dedup, .. } => !(*dedup && nav_state.current_route() == route),
            NavOp::Pop { .. } | NavOp::PopToRoot => nav_state.can_pop(),
            NavOp::PopToDepth(d) => nav_state.depth() > (*d).max(1),
            NavOp::Forward => nav_state.can_go_forward(),
            NavOp::SelectTab(idx) => {
                *idx < nav_state.tab_count()
                    && (*idx != nav_state.active_tab()
                        || (host_snapshot.reselect_pops_to_root && nav_state.can_pop()))
            }
            NavOp::Replace { .. } | NavOp::Reset { .. } => true,
        }
    };
    if !would_mutate {
        return;
    }

    wake_throttler(world);

    if let Some(preview_ent) = host_snapshot.preview_slot
        && world.get_entity(preview_ent).is_ok()
    {
        world.despawn(preview_ent);
    }

    let mut had_focus_inside = false;
    let mut interrupted_enter: Option<(f32, f32)> = None;
    let mut hero_sources = super::hero::HeroSourceMap::new();
    if let Some(active_slot) = host_snapshot.active_slot
        && world.get_entity(active_slot).is_ok()
    {
        if let Some(pres) = world.get::<Presence>(active_slot)
            && pres.phase == PresencePhase::Entering
            && pres.progress.value < MID_FLIGHT_MAX_PROGRESS
        {
            interrupted_enter = Some((
                pres.progress.value.clamp(0.0, MID_FLIGHT_MAX_PROGRESS),
                pres.progress.velocity,
            ));
        }
        hero_sources = capture_outgoing_hero_bounds(world, active_slot);
        if !matches!(op, NavOp::Replace { .. } | NavOp::Reset { .. }) {
            let (saved, focused_in_slot) = capture_outgoing_slot_metadata(world, active_slot);
            had_focus_inside = focused_in_slot;
            let stacked_tab = world
                .get::<crate::navigator::SplitNavigatorHost>(nav_entity)
                .filter(|sh| sh.breakpoint.mode == vut_core::SplitLayoutMode::Stacked)
                .and_then(|_| {
                    let st = world.get::<NavigatorState<R>>(nav_entity)?;
                    (st.depth() == 1).then(|| st.active_tab())
                });
            if let Some(tab_idx) = stacked_tab {
                if let Some(mut sh) =
                    world.get_mut::<crate::navigator::SplitNavigatorHost>(nav_entity)
                    && let Some(entry) = sh.master_saved_by_tab.get_mut(tab_idx)
                {
                    *entry = saved;
                }
            } else if let Some(mut nav_state) = world.get_mut::<NavigatorState<R>>(nav_entity) {
                nav_state.tabs.active_stack_mut().current_mut().saved = saved;
            }
        }
        if clear_focus_if_inside_slot(world, active_slot) {
            had_focus_inside = true;
        }
    }

    let (
        prev_tab,
        prev_route,
        tx,
        explicit_op_spec,
        new_depth,
        new_tab,
        new_can_pop,
        new_can_fwd,
        persisted_uri,
    ) = {
        let Some(mut nav_state) = world.get_mut::<NavigatorState<R>>(nav_entity) else {
            return;
        };
        let old_tab = nav_state.active_tab();
        let old_route = nav_state.current_route().clone();
        let mut op_override: Option<PageTransitionSpec> = None;
        let maybe_tx = match op {
            NavOp::Push {
                route,
                transition,
                dedup,
            } => {
                if dedup && *nav_state.current_route() == route {
                    None
                } else {
                    let resolved = transition.or_else(|| {
                        builder
                            .transition_resolver
                            .as_ref()
                            .and_then(|res| (res)(&old_route, &route, NavigationActionKind::Push))
                    });
                    if let Some(spec) = resolved {
                        Some(
                            nav_state
                                .tabs
                                .active_stack_mut()
                                .push_with_transition(route, spec),
                        )
                    } else {
                        Some(nav_state.tabs.active_stack_mut().push(route))
                    }
                }
            }
            NavOp::Pop { .. } => nav_state.tabs.active_stack_mut().pop(),
            NavOp::Forward => nav_state.tabs.active_stack_mut().go_forward(),
            NavOp::PopToRoot => nav_state.tabs.active_stack_mut().pop_to_root(),
            NavOp::PopToDepth(d) => nav_state.tabs.active_stack_mut().pop_to_depth(d),
            NavOp::SelectTab(idx) => nav_state
                .tabs
                .select_tab(idx, host_snapshot.reselect_pops_to_root),
            NavOp::Replace { route, transition } => {
                op_override = transition;
                Some(nav_state.tabs.active_stack_mut().replace(route))
            }
            NavOp::Reset { route, transition } => {
                op_override = transition;
                Some(nav_state.tabs.active_stack_mut().reset(route))
            }
        };
        let Some(tx) = maybe_tx else {
            return;
        };
        let persisted = builder
            .persist
            .as_ref()
            .map(|(k, enc)| (k.clone(), (enc)(&nav_state.tabs)));
        (
            old_tab,
            old_route,
            tx,
            op_override,
            nav_state.depth(),
            nav_state.active_tab(),
            nav_state.can_pop(),
            nav_state.can_go_forward(),
            persisted,
        )
    };

    let slot_parent = if world.get_entity(host_snapshot.slot_parent).is_ok() {
        host_snapshot.slot_parent
    } else {
        nav_entity
    };
    let viewport_size = resolve_nav_viewport_size(world, nav_entity, slot_parent);
    let (direction, policy) = resolve_world_direction_and_policy(world);
    let effective_spec = tx
        .transition_override
        .or(explicit_op_spec)
        .or_else(|| {
            builder
                .transition_resolver
                .as_ref()
                .and_then(|res| (res)(&prev_route, &tx.active.route, tx.action))
        })
        .unwrap_or(if matches!(tx.action, NavigationActionKind::TabSwitch) {
            host_snapshot.tab_transition
        } else {
            host_snapshot.default_transition
        });
    let tab_delta = match new_tab.cmp(&prev_tab) {
        core::cmp::Ordering::Less => -1,
        core::cmp::Ordering::Equal => 0,
        core::cmp::Ordering::Greater => 1,
    };
    let vectors =
        effective_spec.solve_with_tab_delta(tx.action, tab_delta, direction, viewport_size);
    let instant = vectors.instant || matches!(policy, MotionPolicy::None);
    let (incoming_z, outgoing_z) = compute_next_z_pair(world, slot_parent, tx.action);

    let keep_old_as_underlay = !instant
        && effective_spec.keeps_underlay
        && matches!(
            tx.action,
            NavigationActionKind::Push | NavigationActionKind::Forward
        );
    // Check whether an existing dimmed modal underlay matches the destination of a `Pop`.
    let reusable_underlay = if matches!(tx.action, NavigationActionKind::Pop) {
        host_snapshot.underlay_slot.filter(|&u| {
            world
                .get::<RouteSlot>(u)
                .is_some_and(|rs| rs.entry_id == tx.active.id)
        })
    } else {
        None
    };
    if let Some(stale_underlay) = host_snapshot.underlay_slot
        && Some(stale_underlay) != reusable_underlay
        && world.get_entity(stale_underlay).is_ok()
    {
        world.despawn(stale_underlay);
    }

    let mut next_underlay_slot = None;
    if let Some(old_slot) = host_snapshot.active_slot
        && world.get_entity(old_slot).is_ok()
    {
        if instant {
            world.despawn(old_slot);
        } else {
            if let Some(mut pres) = world.get_mut::<Presence>(old_slot) {
                pres.hidden_offset =
                    Vec2::new(vectors.outgoing_offset[0], vectors.outgoing_offset[1]);
                pres.hidden_scale = vectors.outgoing_scale;
                pres.envelope = vectors.outgoing_envelope;
                pres.delay_secs = 0.0;
                pres.spec = vectors.spring;
                pres.despawn_on_exit = !keep_old_as_underlay;
                pres.visible = false;
                pres.phase = PresencePhase::Exiting;
                pres.progress.retarget(0.0);
            }
            let mut old_mut = world.entity_mut(old_slot);
            old_mut.remove::<RetainVisibleOnExit>();
            old_mut.insert((
                ZIndex(outgoing_z),
                Pickable::IGNORE,
                FocusScope(INERT_EXITING_FOCUS_SCOPE),
                A11yNode::new(A11yRole::Group).hidden(true),
            ));
            if keep_old_as_underlay {
                old_mut.insert(RetainVisibleOnExit);
                next_underlay_slot = Some(old_slot);
            }
        }
    }

    let ctx = RouteContext::new(
        nav_entity,
        tx.active.id,
        new_depth,
        new_tab,
        new_can_pop,
        new_can_fwd,
    );
    let screen = (builder.build)(&tx.active.route, ctx);
    let slot_env = builder.env.set(ctx);
    let incoming_offset = Vec2::new(vectors.incoming_offset[0], vectors.incoming_offset[1]);

    // C1-continuous mid-flight reversal: mirror both progress AND velocity when popping an entering route.
    let (start_progress, start_velocity) = if matches!(tx.action, NavigationActionKind::Pop)
        && let Some((old_p, old_v)) = interrupted_enter
    {
        (
            (1.0 - old_p).clamp(0.0, MID_FLIGHT_MIRROR_CLAMP_MAX),
            (-old_v).clamp(-8.0, 8.0),
        )
    } else {
        (0.0, 0.0)
    };

    let (initial_presence, initial_tf, initial_opacity) = if instant {
        (
            Presence {
                visible: true,
                phase: PresencePhase::Entered,
                progress: SpringState::settled(1.0),
                spec: vectors.spring,
                hidden_offset: incoming_offset,
                hidden_scale: vectors.incoming_scale,
                envelope: vectors.incoming_envelope,
                delay_secs: 0.0,
                despawn_on_exit: false,
            },
            UiTransform::IDENTITY,
            SubtreeOpacity(1.0),
        )
    } else {
        let pres = Presence {
            visible: true,
            phase: PresencePhase::Entering,
            progress: SpringState {
                value: start_progress,
                velocity: start_velocity,
                target: 1.0,
            },
            spec: vectors.spring,
            hidden_offset: incoming_offset,
            hidden_scale: vectors.incoming_scale.max(MIN_SWIPE_SCALE),
            envelope: vectors.incoming_envelope,
            delay_secs: 0.0,
            despawn_on_exit: false,
        };
        let (tf, op) = pres.evaluate_visuals(policy);
        (pres, tf, op)
    };

    let saved_meta = if new_depth == 1
        && let Some(sh) = world.get::<crate::navigator::SplitNavigatorHost>(nav_entity)
        && sh.breakpoint.mode == vut_core::SplitLayoutMode::Stacked
    {
        sh.master_saved_by_tab
            .get(new_tab)
            .copied()
            .unwrap_or_else(vut_core::SavedRouteMetadata::default)
    } else {
        tx.active.saved
    };
    let needs_restore = saved_meta.scroll_offset_y.abs() > f32::EPSILON
        || saved_meta.focused_child_ordinal.is_some()
        || had_focus_inside
        || host_snapshot.announce_route_changes;
    let entry_id = tx.active.id;
    let announce = host_snapshot.announce_route_changes;

    let mut new_slot = Entity::PLACEHOLDER;
    if let Some(underlay) = reusable_underlay {
        // Re-activate retained modal underlay smoothly in place — zero rebuild or frame jump!
        if instant {
            if let Some(mut pres) = world.get_mut::<Presence>(underlay) {
                pres.visible = true;
                pres.phase = PresencePhase::Entered;
                pres.progress = SpringState::settled(1.0);
                pres.despawn_on_exit = false;
            }
            world
                .entity_mut(underlay)
                .remove::<(FocusScope, RetainVisibleOnExit)>()
                .insert((
                    ZIndex(incoming_z),
                    Pickable::default(),
                    UiTransform::IDENTITY,
                    SubtreeOpacity(1.0),
                    A11yNode::new(A11yRole::Group),
                ));
        } else {
            if let Some(mut pres) = world.get_mut::<Presence>(underlay) {
                pres.hidden_offset = incoming_offset;
                pres.hidden_scale = vectors.incoming_scale.max(MIN_SWIPE_SCALE);
                pres.envelope = vectors.incoming_envelope;
                pres.delay_secs = 0.0;
                pres.spec = vectors.spring;
                pres.despawn_on_exit = false;
                pres.visible = true;
                pres.phase = PresencePhase::Entering;
                pres.progress.retarget(1.0);
            }
            world
                .entity_mut(underlay)
                .remove::<(FocusScope, RetainVisibleOnExit)>()
                .insert((
                    ZIndex(incoming_z),
                    Pickable::default(),
                    A11yNode::new(A11yRole::Group),
                ));
        }
        if needs_restore {
            world.entity_mut(underlay).insert(PendingRouteRestore {
                saved: saved_meta,
                focus_first_if_unfocused: had_focus_inside,
                announce_a11y: announce,
            });
        }
        new_slot = underlay;
    } else {
        world.commands().entity(slot_parent).with_children(|p| {
            let mut slot_cmd = p.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                ZIndex(incoming_z),
                RouteSlot {
                    navigator: nav_entity,
                    entry_id,
                },
                initial_presence,
                initial_tf,
                initial_opacity,
                A11yNode::new(A11yRole::Group),
                Name::new("RouteSlot"),
            ));
            if needs_restore {
                slot_cmd.insert(PendingRouteRestore {
                    saved: saved_meta,
                    focus_first_if_unfocused: had_focus_inside,
                    announce_a11y: announce,
                });
            }
            if !hero_sources.is_empty() {
                slot_cmd.insert(PendingHeroFlights {
                    sources: hero_sources,
                    spec: vectors.spring,
                    ticks_waited: 0,
                });
            }
            new_slot = slot_cmd.id();
            slot_cmd.with_children(|slot_p| {
                screen.spawn(slot_p, &slot_env);
            });
        });
        world.flush();
    }

    if let Some((key, uri_path)) = persisted_uri {
        world.trigger(SaveRouteState { key, uri_path });
    }

    if let Some(mut host) = world.get_mut::<NavigatorHost>(nav_entity) {
        host.active_slot = Some(new_slot);
        host.preview_slot = None;
        host.underlay_slot = next_underlay_slot;
        host.can_pop = new_can_pop;
        host.can_go_forward = new_can_fwd;
        host.depth = new_depth;
        host.active_tab = new_tab;
        host.swipe.cancel();
    }

    sync_bound_signals_after_op(
        world,
        &host_snapshot,
        new_depth,
        new_tab,
        new_can_pop,
        new_can_fwd,
    );

    let navigated_route = tx.active.route;
    let navigated_action = tx.action;
    world
        .entity_mut(nav_entity)
        .trigger(move |navigator| Navigated {
            navigator,
            route: navigated_route,
            action: navigated_action,
            depth: new_depth,
            active_tab: new_tab,
        });
    world.flush();
}

#[derive(bevy::ecs::system::SystemParam)]
struct RestoreSlotQueries<'w, 's> {
    scroll_q: Query<'w, 's, &'static mut ScrollState>,
    widget_scroll_q: Query<'w, 's, &'static mut crate::widgets::scroll_view::ScrollState>,
    announcer: Option<ResMut<'w, A11yAnnouncer>>,
    a11y_nodes: Query<'w, 's, &'static A11yNode>,
    texts: Query<'w, 's, &'static Text>,
}

fn apply_pending_route_restores(
    pending_q: Query<'_, '_, (Entity, &PendingRouteRestore)>,
    children_q: Query<'_, '_, &Children>,
    tab_q: Query<'_, '_, &TabIndex>,
    mut focusables: Local<'_, Vec<(Entity, usize)>>,
    mut slot_q: RestoreSlotQueries<'_, '_>,
    mut focus_mgr: ResMut<'_, FocusManager>,
    mut commands: Commands<'_, '_>,
) {
    for (slot_entity, restore) in &pending_q {
        if restore.saved.scroll_offset_y.abs() > f32::EPSILON {
            restore_first_scroll_in_subtree(
                slot_entity,
                restore.saved.scroll_offset_y,
                &children_q,
                &mut slot_q.scroll_q,
                &mut slot_q.widget_scroll_q,
            );
        }

        if restore.saved.focused_child_ordinal.is_some() || restore.focus_first_if_unfocused {
            focusables.clear();
            collect_tab_focusables_query(slot_entity, &children_q, &tab_q, &mut focusables);
            focusables.sort_by_key(|&(_, idx)| idx);

            if let Some(ordinal) = restore.saved.focused_child_ordinal {
                let idx = (ordinal as usize).min(focusables.len().saturating_sub(1));
                if let Some(&(target, _)) = focusables.get(idx) {
                    set_focus(&mut focus_mgr, &mut commands, target);
                }
            } else if restore.focus_first_if_unfocused
                && focus_mgr.focused_entity.is_none()
                && let Some(&(first, _)) = focusables.first()
            {
                set_focus(&mut focus_mgr, &mut commands, first);
            } else if restore.focus_first_if_unfocused && focusables.is_empty() {
                clear_focus(&mut focus_mgr, &mut commands);
            }
        }

        if restore.announce_a11y
            && let Some(ref mut announcer) = slot_q.announcer
            && let Some(title) = extract_slot_screen_title(
                slot_entity,
                &children_q,
                &slot_q.a11y_nodes,
                &slot_q.texts,
            )
        {
            announcer.0.polite(title);
        }

        commands.entity(slot_entity).remove::<PendingRouteRestore>();
    }
}

fn restore_first_scroll_in_subtree(
    entity: Entity,
    offset_y: f32,
    children_q: &Query<'_, '_, &Children>,
    scroll_q: &mut Query<'_, '_, &'static mut ScrollState>,
    widget_scroll_q: &mut Query<'_, '_, &'static mut crate::widgets::scroll_view::ScrollState>,
) -> bool {
    if let Ok(mut scroll) = scroll_q.get_mut(entity) {
        scroll.offset_y = offset_y;
        return true;
    }
    if let Ok(mut w_scroll) = widget_scroll_q.get_mut(entity) {
        w_scroll.offset.y = offset_y;
        return true;
    }
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            if restore_first_scroll_in_subtree(
                child,
                offset_y,
                children_q,
                scroll_q,
                widget_scroll_q,
            ) {
                return true;
            }
        }
    }
    false
}

fn collect_tab_focusables_query(
    entity: Entity,
    children_q: &Query<'_, '_, &Children>,
    tab_q: &Query<'_, '_, &TabIndex>,
    out: &mut Vec<(Entity, usize)>,
) {
    if let Ok(ti) = tab_q.get(entity) {
        out.push((entity, ti.0));
    }
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            collect_tab_focusables_query(child, children_q, tab_q, out);
        }
    }
}

fn extract_slot_screen_title(
    root: Entity,
    children_q: &Query<'_, '_, &Children>,
    a11y_nodes: &Query<'_, '_, &'static A11yNode>,
    texts: &Query<'_, '_, &'static Text>,
) -> Option<String> {
    find_heading_label_in_subtree(root, children_q, a11y_nodes)
        .or_else(|| find_first_text_in_subtree(root, children_q, texts))
        .map(String::from)
}

fn find_heading_label_in_subtree<'a>(
    entity: Entity,
    children_q: &Query<'_, '_, &Children>,
    a11y_nodes: &'a Query<'_, '_, &'static A11yNode>,
) -> Option<&'a str> {
    if let Ok(node) = a11y_nodes.get(entity)
        && node.role == A11yRole::Heading
        && let Some(label) = node.label.as_deref()
    {
        let trimmed = label.trim();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            if let Some(found) = find_heading_label_in_subtree(child, children_q, a11y_nodes) {
                return Some(found);
            }
        }
    }
    None
}

fn find_first_text_in_subtree<'a>(
    entity: Entity,
    children_q: &Query<'_, '_, &Children>,
    texts: &'a Query<'_, '_, &'static Text>,
) -> Option<&'a str> {
    if let Ok(txt) = texts.get(entity) {
        let trimmed = txt.0.trim();
        if trimmed.chars().count() >= MIN_ANNOUNCED_TEXT_CHARS {
            return Some(trimmed);
        }
    }
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            if let Some(found) = find_first_text_in_subtree(child, children_q, texts) {
                return Some(found);
            }
        }
    }
    None
}
