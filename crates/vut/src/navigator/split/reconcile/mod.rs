//! Breakpoint synchronization and Master–Detail slot reconciliation for [`SplitNavigator`](super::SplitNavigator).

use core::sync::atomic::Ordering;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{A11yRole, SavedRouteMetadata, SplitLayoutMode, SpringSpec, TextDirection};

use super::{
    SplitMasterResizeHandle, SplitModeChanged, SplitModeReconcile, SplitNavigatorBuilders,
    SplitNavigatorHost, min_swipe_depth_for_mode, mode_to_u8,
};
use crate::{
    accessibility::A11yNode,
    bounds::CachedLogicalBounds,
    environment::VutEnvironment,
    navigator::{
        NavRoute, NavigatorHost, NavigatorState, PendingRouteRestore, RouteContext, Screen,
        spawn_settled_route_slot, systems,
    },
    responsive::{TextDirectionRes, ViewportMetricsRes},
    widget::Widget,
};

pub(super) fn spawn_master_slot_child(
    mp: &mut ChildSpawnerCommands<'_>,
    screen: Screen,
    slot_env: &VutEnvironment,
    saved: SavedRouteMetadata,
) -> Entity {
    let mut m_slot = mp.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            ..default()
        },
        A11yNode::new(A11yRole::Group),
        Name::new("SplitMasterSlot"),
    ));
    if saved.scroll_offset_y.abs() > f32::EPSILON || saved.focused_child_ordinal.is_some() {
        m_slot.insert(PendingRouteRestore {
            saved,
            focus_first_if_unfocused: false,
            announce_a11y: false,
        });
    }
    let id = m_slot.id();
    m_slot.with_children(|sp| {
        screen.spawn(sp, slot_env);
    });
    id
}

pub(super) fn refresh_side_by_side_master_on_tab_switch<R: NavRoute>(
    world: &mut World,
    nav_entity: Entity,
) {
    let (Some(split_snapshot), Some(builders)) = (
        world.get::<SplitNavigatorHost>(nav_entity).cloned(),
        world.get::<SplitNavigatorBuilders<R>>(nav_entity).cloned(),
    ) else {
        return;
    };
    if split_snapshot.breakpoint.mode != SplitLayoutMode::SideBySide {
        return;
    }

    let mut updated_master_saved = split_snapshot.master_saved_by_tab;
    if let Some(old_m) = split_snapshot.master_slot
        && world.get_entity(old_m).is_ok()
    {
        let (saved_out, _) = systems::capture_outgoing_slot_metadata(world, old_m);
        if let Some(entry) = updated_master_saved.get_mut(split_snapshot.mounted_master_tab) {
            *entry = saved_out;
        }
        systems::clear_focus_if_inside_slot(world, old_m);
        world.despawn(old_m);
    }

    let (root_entry, active_tab, can_fwd) = {
        let Some(nav_state) = world.get::<NavigatorState<R>>(nav_entity) else {
            return;
        };
        (
            nav_state.stack().root_entry().clone(),
            nav_state.active_tab(),
            nav_state.can_go_forward(),
        )
    };

    let m_ctx = RouteContext::new(nav_entity, root_entry.id, 1, active_tab, false, can_fwd);
    let m_screen = (builders.master)(m_ctx);
    let m_env = builders.env.set(m_ctx);
    let saved = updated_master_saved
        .get(active_tab)
        .copied()
        .unwrap_or_else(SavedRouteMetadata::default);

    let mut new_m_slot = Entity::PLACEHOLDER;
    world
        .commands()
        .entity(split_snapshot.master_pane)
        .with_children(|mp| {
            new_m_slot = spawn_master_slot_child(mp, m_screen, &m_env, saved);
        });
    world.flush();
    match world.get_entity_mut(new_m_slot) {
        Ok(mut slot_mut) => {
            slot_mut.insert(crate::animations::EnterMotion(
                vut_core::MotionPreset::fade().spring(SpringSpec::SNAPPY),
            ));
        }
        Err(err) => {
            tracing::debug!(
                slot = ?new_m_slot,
                "Master slot unavailable for fade entrance motion: {err}"
            );
        }
    }

    if let Some(mut split_mut) = world.get_mut::<SplitNavigatorHost>(nav_entity) {
        split_mut.master_slot = Some(new_m_slot);
        split_mut.mounted_master_tab = active_tab;
        split_mut.master_saved_by_tab = updated_master_saved;
    }
}

type SplitHostQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut SplitNavigatorHost,
        &'static mut Node,
        Option<Ref<'static, CachedLogicalBounds>>,
    ),
>;

pub fn sync_split_navigator_breakpoints(
    direction_res: Option<Res<'_, TextDirectionRes>>,
    viewport_res: Option<Res<'_, ViewportMetricsRes>>,
    mut split_q: SplitHostQuery<'_, '_>,
    mut master_nodes: Query<
        '_,
        '_,
        &mut Node,
        (
            Without<SplitNavigatorHost>,
            Without<SplitMasterResizeHandle>,
        ),
    >,
    mut handle_nodes: Query<
        '_,
        '_,
        (&SplitMasterResizeHandle, &mut Node),
        Without<SplitNavigatorHost>,
    >,
    mut commands: Commands<'_, '_>,
) {
    let dir_changed = direction_res.as_ref().is_some_and(Res::is_changed);
    let vp_changed = viewport_res.as_ref().is_some_and(Res::is_changed);
    let any_split_dirty = split_q.iter_mut().any(|(_, host, _, bounds)| {
        host.is_added() || bounds.as_ref().is_some_and(DetectChanges::is_changed)
    });
    if !dir_changed && !vp_changed && !any_split_dirty {
        return;
    }

    let dir = direction_res.as_deref().map_or(TextDirection::Ltr, |d| d.0);
    let desired_row = match dir {
        TextDirection::Ltr => FlexDirection::Row,
        TextDirection::Rtl => FlexDirection::RowReverse,
    };
    let desired_border = match dir {
        TextDirection::Ltr => UiRect::right(Val::Px(1.0)),
        TextDirection::Rtl => UiRect::left(Val::Px(1.0)),
    };

    for (_, mut h_node) in &mut handle_nodes {
        match dir {
            TextDirection::Ltr => {
                if h_node.as_ref().right != Val::Px(0.0) {
                    h_node.right = Val::Px(0.0);
                    h_node.left = Val::Auto;
                }
            }
            TextDirection::Rtl => {
                if h_node.as_ref().left != Val::Px(0.0) {
                    h_node.left = Val::Px(0.0);
                    h_node.right = Val::Auto;
                }
            }
        }
    }

    for (nav_ent, mut split_host, mut root_node, bounds_opt) in &mut split_q {
        if root_node.as_ref().flex_direction != desired_row {
            root_node.flex_direction = desired_row;
        }
        if let Ok(mut mp_node) = master_nodes.get_mut(split_host.master_pane) {
            if mp_node.as_ref().border != desired_border {
                mp_node.border = desired_border;
            }
            // Foldable hinge alignment: when a separating vertical fold cuts through a
            // `SideBySide` split container, snap the master width to the inline-start segment and
            // reserve exact hinge-width clearance so zero controls or text straddle the crease.
            if split_host.breakpoint.mode == SplitLayoutMode::SideBySide {
                let fold_spec = viewport_res
                    .as_deref()
                    .and_then(|vp| vp.0.fold)
                    .filter(|f| {
                        matches!(f.axis, vut_core::FoldAxis::Vertical) && f.separates_content()
                    });
                let (want_w, want_margin) = if let Some(fold) = fold_spec {
                    let container_left = bounds_opt
                        .as_deref()
                        .filter(|b| b.valid)
                        .map_or(0.0, |b| b.min.x);
                    let container_w = bounds_opt
                        .as_deref()
                        .filter(|b| b.valid && b.size.x > 1.0)
                        .map_or_else(
                            || {
                                viewport_res
                                    .as_deref()
                                    .map_or(0.0, |vp| vp.0.logical_size[0])
                            },
                            |b| b.size.x,
                        );
                    let hinge_w = fold.bounds_px[2].max(0.0);
                    let local_fx = fold.bounds_px[0] - container_left;
                    let start_seg_w = match dir {
                        TextDirection::Ltr => local_fx,
                        TextDirection::Rtl => container_w - (local_fx + hinge_w),
                    };
                    if start_seg_w >= 140.0 && container_w - start_seg_w - hinge_w >= 140.0 {
                        let gap_margin = match dir {
                            TextDirection::Ltr => UiRect::right(Val::Px(hinge_w)),
                            TextDirection::Rtl => UiRect::left(Val::Px(hinge_w)),
                        };
                        (Val::Px(start_seg_w), gap_margin)
                    } else {
                        (Val::Px(split_host.master_width_px), UiRect::ZERO)
                    }
                } else {
                    (Val::Px(split_host.master_width_px), UiRect::ZERO)
                };
                let prev_had_fold_margin = mp_node.as_ref().margin != UiRect::ZERO;
                if mp_node.as_ref().margin != want_margin {
                    mp_node.margin = want_margin;
                }
                if (want_margin != UiRect::ZERO || prev_had_fold_margin)
                    && mp_node.as_ref().width != want_w
                {
                    mp_node.width = want_w;
                }
            }
        }

        let width_px = bounds_opt
            .filter(|b| b.valid && b.size.x > 1.0)
            .map(|b| b.size.x)
            .or_else(|| {
                viewport_res
                    .as_deref()
                    .map(|vp| vp.0.logical_size[0])
                    .filter(|&w| w > 1.0)
            });

        if let Some(w) = width_px
            && let Some(next_mode) = split_host.breakpoint.update(w)
        {
            commands
                .entity(nav_ent)
                .trigger(move |navigator| SplitModeReconcile {
                    navigator,
                    next_mode,
                });
        }
    }
}

pub(super) fn reconcile_split_mode<R: NavRoute>(
    world: &mut World,
    nav_entity: Entity,
    next_mode: SplitLayoutMode,
) {
    let (Some(split_snapshot), Some(builders), Some(host_snapshot)) = (
        world.get::<SplitNavigatorHost>(nav_entity).cloned(),
        world.get::<SplitNavigatorBuilders<R>>(nav_entity).cloned(),
        world.get::<NavigatorHost>(nav_entity).cloned(),
    ) else {
        return;
    };

    builders
        .mode_flag
        .store(mode_to_u8(next_mode), Ordering::Relaxed);
    systems::wake_throttler(world);

    if let Some(prev_underlay) = host_snapshot.underlay_slot
        && world.get_entity(prev_underlay).is_ok()
    {
        world.despawn(prev_underlay);
    }
    if let Some(mut host) = world.get_mut::<NavigatorHost>(nav_entity) {
        host.min_pop_depth_for_swipe = min_swipe_depth_for_mode(next_mode);
        host.underlay_slot = None;
    }

    match next_mode {
        SplitLayoutMode::SideBySide => {
            if let Some(mut mp_node) = world.get_mut::<Node>(split_snapshot.master_pane) {
                mp_node.display = Display::Flex;
            }
            let (root_entry, depth, active_tab, can_fwd, current_entry) = {
                let Some(nav_state) = world.get::<NavigatorState<R>>(nav_entity) else {
                    return;
                };
                (
                    nav_state.stack().root_entry().clone(),
                    nav_state.depth(),
                    nav_state.active_tab(),
                    nav_state.can_go_forward(),
                    nav_state.current_entry().clone(),
                )
            };

            let mut updated_master_saved = split_snapshot.master_saved_by_tab;
            let mut new_master_slot = split_snapshot.master_slot;
            if new_master_slot.is_none_or(|e| world.get_entity(e).is_err()) {
                let saved = if depth == 1 {
                    let captured = host_snapshot
                        .active_slot
                        .filter(|&s| world.entities().contains(s))
                        .map_or(root_entry.saved, |s| {
                            systems::capture_outgoing_slot_metadata(world, s).0
                        });
                    if let Some(entry) = updated_master_saved.get_mut(active_tab) {
                        *entry = captured;
                    }
                    captured
                } else {
                    updated_master_saved
                        .get(active_tab)
                        .copied()
                        .unwrap_or(root_entry.saved)
                };
                let m_ctx =
                    RouteContext::new(nav_entity, root_entry.id, 1, active_tab, false, can_fwd);
                let m_screen = (builders.master)(m_ctx);
                let m_env = builders.env.clone().set(m_ctx);
                let mut spawned_m = Entity::PLACEHOLDER;
                world
                    .commands()
                    .entity(split_snapshot.master_pane)
                    .with_children(|mp| {
                        spawned_m = spawn_master_slot_child(mp, m_screen, &m_env, saved);
                    });
                world.flush();
                new_master_slot = Some(spawned_m);
            }

            if let Some(mut split_mut) = world.get_mut::<SplitNavigatorHost>(nav_entity) {
                split_mut.master_slot = new_master_slot;
                split_mut.mounted_master_tab = active_tab;
                split_mut.master_saved_by_tab = updated_master_saved;
            }

            if depth <= 2 {
                let saved_detail = if depth == 1 {
                    root_entry.saved
                } else {
                    host_snapshot
                        .active_slot
                        .filter(|&s| world.entities().contains(s))
                        .map_or_else(SavedRouteMetadata::default, |s| {
                            systems::capture_outgoing_slot_metadata(world, s).0
                        })
                };
                let d_ctx = RouteContext::new(
                    nav_entity,
                    current_entry.id,
                    depth,
                    active_tab,
                    false,
                    can_fwd,
                );
                replace_detail_slot_in_place(
                    world,
                    DetailSlotSwap {
                        nav_entity,
                        detail_pane: split_snapshot.detail_pane,
                        old_slot: host_snapshot.active_slot,
                        entry_id: current_entry.id,
                        spring: host_snapshot.default_transition.spring,
                        saved: saved_detail,
                    },
                    (builders.detail)(&current_entry.route, d_ctx),
                    builders.env.set(d_ctx),
                );
            }
        }
        SplitLayoutMode::Stacked => {
            let mut updated_master_saved = split_snapshot.master_saved_by_tab;
            if let Some(m_slot) = split_snapshot.master_slot
                && world.get_entity(m_slot).is_ok()
            {
                let (saved, _) = systems::capture_outgoing_slot_metadata(world, m_slot);
                systems::clear_focus_if_inside_slot(world, m_slot);
                if let Some(entry) = updated_master_saved.get_mut(split_snapshot.mounted_master_tab)
                {
                    *entry = saved;
                }
                world.despawn(m_slot);
            }
            if let Some(mut mp_node) = world.get_mut::<Node>(split_snapshot.master_pane) {
                mp_node.display = Display::None;
            }

            let (depth, active_tab, can_fwd, root_entry, current_entry) = {
                let Some(nav_state) = world.get::<NavigatorState<R>>(nav_entity) else {
                    return;
                };
                (
                    nav_state.depth(),
                    nav_state.active_tab(),
                    nav_state.can_go_forward(),
                    nav_state.stack().root_entry().clone(),
                    nav_state.current_entry().clone(),
                )
            };
            let master_saved = updated_master_saved
                .get(active_tab)
                .copied()
                .unwrap_or_else(SavedRouteMetadata::default);
            if let Some(mut split_mut) = world.get_mut::<SplitNavigatorHost>(nav_entity) {
                split_mut.master_slot = None;
                split_mut.master_saved_by_tab = updated_master_saved;
            }

            if depth == 1 {
                if let Some(old_detail) = host_snapshot.active_slot
                    && world.get_entity(old_detail).is_ok()
                {
                    let (saved_d, _) = systems::capture_outgoing_slot_metadata(world, old_detail);
                    if let Some(mut nav_state) = world.get_mut::<NavigatorState<R>>(nav_entity) {
                        nav_state.tabs.active_stack_mut().root_entry_mut().saved = saved_d;
                    }
                }
                let m_ctx =
                    RouteContext::new(nav_entity, root_entry.id, 1, active_tab, false, can_fwd);
                replace_detail_slot_in_place(
                    world,
                    DetailSlotSwap {
                        nav_entity,
                        detail_pane: split_snapshot.detail_pane,
                        old_slot: host_snapshot.active_slot,
                        entry_id: root_entry.id,
                        spring: host_snapshot.default_transition.spring,
                        saved: master_saved,
                    },
                    (builders.master)(m_ctx),
                    builders.env.set(m_ctx),
                );
            } else if depth == 2 {
                let saved_detail = host_snapshot
                    .active_slot
                    .filter(|&s| world.entities().contains(s))
                    .map_or_else(SavedRouteMetadata::default, |s| {
                        systems::capture_outgoing_slot_metadata(world, s).0
                    });
                let d_ctx =
                    RouteContext::new(nav_entity, current_entry.id, 2, active_tab, true, can_fwd);
                replace_detail_slot_in_place(
                    world,
                    DetailSlotSwap {
                        nav_entity,
                        detail_pane: split_snapshot.detail_pane,
                        old_slot: host_snapshot.active_slot,
                        entry_id: current_entry.id,
                        spring: host_snapshot.default_transition.spring,
                        saved: saved_detail,
                    },
                    (builders.detail)(&current_entry.route, d_ctx),
                    builders.env.set(d_ctx),
                );
            }
        }
    }

    world
        .entity_mut(nav_entity)
        .trigger(move |navigator| SplitModeChanged {
            navigator,
            mode: next_mode,
        });
    world.flush();
}

#[derive(Clone, Copy)]
struct DetailSlotSwap {
    nav_entity: Entity,
    detail_pane: Entity,
    old_slot: Option<Entity>,
    entry_id: u64,
    spring: SpringSpec,
    saved: SavedRouteMetadata,
}

fn replace_detail_slot_in_place(
    world: &mut World,
    swap: DetailSlotSwap,
    screen: Screen,
    slot_env: VutEnvironment,
) {
    if let Some(old) = swap.old_slot
        && world.get_entity(old).is_ok()
    {
        world.despawn(old);
    }
    let mut new_slot = Entity::PLACEHOLDER;
    world
        .commands()
        .entity(swap.detail_pane)
        .with_children(|dp| {
            new_slot = spawn_settled_route_slot(
                dp,
                swap.nav_entity,
                swap.entry_id,
                swap.spring,
                swap.saved,
                screen,
                &slot_env,
            );
        });
    world.flush();
    if let Some(mut host) = world.get_mut::<NavigatorHost>(swap.nav_entity) {
        host.active_slot = Some(new_slot);
    }
}
