//! Interactive inline-start touch edge-swipe back preview and velocity-preserving springs.
//!
//! Supports 1:1 finger scrubbing, deepest-nested navigator tie-breaking, and pop-guard interception.

use bevy::{
    ecs::hierarchy::ChildOf,
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
};
use vut_core::{
    A11yRole, DEFAULT_FALLBACK_NAV_HEIGHT_PX, DEFAULT_FALLBACK_NAV_WIDTH_PX, DEFAULT_TOUCH_SLOP_PX,
    EdgeSwipeOutcome, HapticEvent, MotionPolicy, NavigationActionKind, PointerIdKey, PresencePhase,
    SpringState, TextDirection,
};

use super::{
    NavOp, capture_outgoing_slot_metadata, clear_focus_if_inside_slot, inputs::entity_tree_depth,
    perform_nav_op, resolve_nav_viewport_size, resolve_world_direction_and_policy,
    slot_has_active_pop_guard, sync_bound_signals_after_op, wake_throttler,
};
use crate::{
    accessibility::A11yNode,
    animations::Presence,
    bounds::CachedLogicalBounds,
    focus::FocusScope,
    navigator::{
        BASE_ROUTE_Z_INDEX, INERT_EXITING_FOCUS_SCOPE, NavRoute, Navigated, NavigationPopBlocked,
        NavigationPopGuard, NavigatorBuilder, NavigatorHost, NavigatorState, NavigatorSwipeFinish,
        NavigatorSwipePreviewSpawn, PendingRouteRestore, RouteContext, RouteSlot,
    },
    persistence::SaveRouteState,
    responsive::{TextDirectionRes, ViewportMetricsRes},
    surfaces::SubtreeOpacity,
    touch::HapticRequest,
    widget::Widget,
};

pub(super) const MIN_SWIPE_SCALE: f32 = 0.01;
const MIN_TRAVEL_FOR_VELOCITY_PX: f32 = 32.0;

pub(super) fn spawn_swipe_preview<R: NavRoute>(world: &mut World, nav_entity: Entity) {
    let (Some(host_snapshot), Some(builder), Some(nav_state)) = (
        world.get::<NavigatorHost>(nav_entity).cloned(),
        world.get::<NavigatorBuilder<R>>(nav_entity).cloned(),
        world.get::<NavigatorState<R>>(nav_entity).cloned(),
    ) else {
        return;
    };

    if host_snapshot.preview_slot.is_some()
        || !nav_state.can_pop()
        || nav_state.depth() <= host_snapshot.min_pop_depth_for_swipe
    {
        return;
    }
    if let Some(active_slot) = host_snapshot.active_slot
        && world.get_entity(active_slot).is_ok()
        && slot_has_active_pop_guard(world, active_slot)
    {
        return;
    }
    let Some(prev_entry) = nav_state.tabs.active_stack().previous().cloned() else {
        return;
    };

    let slot_parent = if world.get_entity(host_snapshot.slot_parent).is_ok() {
        host_snapshot.slot_parent
    } else {
        nav_entity
    };
    let viewport_size = resolve_nav_viewport_size(world, nav_entity, slot_parent);
    let (direction, _) = resolve_world_direction_and_policy(world);
    let active_override = nav_state.current_entry().transition_override;
    let spec = active_override.unwrap_or(host_snapshot.default_transition);
    let vectors = spec.solve(NavigationActionKind::Pop, direction, viewport_size);

    let active_z = host_snapshot
        .active_slot
        .and_then(|s| world.get::<ZIndex>(s))
        .map_or(BASE_ROUTE_Z_INDEX + 1, |z| z.0.max(BASE_ROUTE_Z_INDEX + 1));
    if let Some(active_slot) = host_snapshot.active_slot
        && world.get_entity(active_slot).is_ok()
    {
        world.entity_mut(active_slot).insert(ZIndex(active_z));
    }

    // Reuse an already-mounted modal underlay directly instead of spawning a second copy.
    if let Some(underlay) = host_snapshot.underlay_slot
        && world
            .get::<RouteSlot>(underlay)
            .is_some_and(|rs| rs.entry_id == prev_entry.id)
    {
        world.entity_mut(underlay).insert(ZIndex(active_z - 1));
        if let Some(mut host) = world.get_mut::<NavigatorHost>(nav_entity) {
            host.preview_slot = Some(underlay);
            host.underlay_slot = None;
            host.swipe_vectors = vectors;
        }
        return;
    }

    let prev_depth = nav_state.depth().saturating_sub(1).max(1);
    let active_tab = nav_state.active_tab();
    let ctx = RouteContext::new(
        nav_entity,
        prev_entry.id,
        prev_depth,
        active_tab,
        prev_depth > 1,
        true,
    );
    let screen = (builder.build)(&prev_entry.route, ctx);
    let slot_env = builder.env.set(ctx);
    let incoming_offset = Vec2::new(vectors.incoming_offset[0], vectors.incoming_offset[1]);

    let prev_saved = if prev_depth == 1
        && let Some(sh) = world.get::<crate::navigator::SplitNavigatorHost>(nav_entity)
        && sh.breakpoint.mode == vut_core::SplitLayoutMode::Stacked
    {
        sh.master_saved_by_tab
            .get(active_tab)
            .copied()
            .unwrap_or_else(vut_core::SavedRouteMetadata::default)
    } else {
        prev_entry.saved
    };

    let mut preview_slot = Entity::PLACEHOLDER;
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
            ZIndex(active_z - 1),
            RouteSlot {
                navigator: nav_entity,
                entry_id: prev_entry.id,
            },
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
            UiTransform {
                translation: Val2::px(incoming_offset.x, incoming_offset.y),
                scale: Vec2::splat(vectors.incoming_scale.max(MIN_SWIPE_SCALE)),
                rotation: Rot2::IDENTITY,
            },
            SubtreeOpacity(vectors.incoming_envelope.eval(0.0)),
            Pickable::IGNORE,
            FocusScope(INERT_EXITING_FOCUS_SCOPE),
            A11yNode::new(A11yRole::Group).hidden(true),
            Name::new("RouteSlotSwipePreview"),
        ));
        if prev_saved.scroll_offset_y.abs() > f32::EPSILON {
            slot_cmd.insert(PendingRouteRestore {
                saved: vut_core::SavedRouteMetadata {
                    scroll_offset_y: prev_saved.scroll_offset_y,
                    focused_child_ordinal: None,
                },
                focus_first_if_unfocused: false,
                announce_a11y: false,
            });
        }
        preview_slot = slot_cmd.id();
        slot_cmd.with_children(|slot_p| {
            screen.spawn(slot_p, &slot_env);
        });
    });
    world.flush();

    if let Some(mut host) = world.get_mut::<NavigatorHost>(nav_entity) {
        host.preview_slot = Some(preview_slot);
        host.swipe_vectors = vectors;
    }
}

pub(super) fn finish_swipe<R: NavRoute>(
    world: &mut World,
    nav_entity: Entity,
    outcome: EdgeSwipeOutcome,
) {
    let Some(host_snapshot) = world.get::<NavigatorHost>(nav_entity).cloned() else {
        return;
    };
    let (_, policy) = resolve_world_direction_and_policy(world);
    let instant = host_snapshot.swipe_vectors.instant || matches!(policy, MotionPolicy::None);
    let vectors = host_snapshot.swipe_vectors;
    let travel = vectors.outgoing_offset[0]
        .hypot(vectors.outgoing_offset[1])
        .max(MIN_TRAVEL_FOR_VELOCITY_PX);

    match outcome {
        EdgeSwipeOutcome::CommitPop {
            progress,
            velocity_px_per_sec,
        } => {
            let Some(preview_slot) = host_snapshot.preview_slot else {
                perform_nav_op::<R>(world, nav_entity, NavOp::Pop { force: false });
                return;
            };
            let mut had_focus_inside = false;
            if let Some(old_active) = host_snapshot.active_slot
                && world.get_entity(old_active).is_ok()
            {
                let (saved, focused_in_slot) = capture_outgoing_slot_metadata(world, old_active);
                had_focus_inside = focused_in_slot;
                if let Some(mut nav_state) = world.get_mut::<NavigatorState<R>>(nav_entity) {
                    nav_state.tabs.active_stack_mut().current_mut().saved = saved;
                }
                if clear_focus_if_inside_slot(world, old_active) {
                    had_focus_inside = true;
                }
            }
            wake_throttler(world);
            let persist_cfg = world
                .get::<NavigatorBuilder<R>>(nav_entity)
                .and_then(|b| b.persist.clone());
            let (tx, new_depth, new_tab, new_can_pop, new_can_fwd, persisted_uri) = {
                let Some(mut nav_state) = world.get_mut::<NavigatorState<R>>(nav_entity) else {
                    return;
                };
                let Some(tx) = nav_state.tabs.active_stack_mut().pop() else {
                    return;
                };
                let persisted = persist_cfg.map(|(k, enc)| (k, (enc)(&nav_state.tabs)));
                (
                    tx,
                    nav_state.depth(),
                    nav_state.active_tab(),
                    nav_state.can_pop(),
                    nav_state.can_go_forward(),
                    persisted,
                )
            };

            let norm_vel = (velocity_px_per_sec / travel).clamp(-12.0, 12.0);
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
                        pres.despawn_on_exit = true;
                        pres.visible = false;
                        pres.phase = PresencePhase::Exiting;
                        pres.progress = SpringState {
                            value: (1.0 - progress).clamp(0.0, 1.0),
                            velocity: -norm_vel,
                            target: 0.0,
                        };
                    }
                    world.entity_mut(old_slot).insert((
                        Pickable::IGNORE,
                        FocusScope(INERT_EXITING_FOCUS_SCOPE),
                        A11yNode::new(A11yRole::Group).hidden(true),
                    ));
                }
            }

            if world.get_entity(preview_slot).is_ok() {
                if instant {
                    if let Some(mut pres) = world.get_mut::<Presence>(preview_slot) {
                        pres.visible = true;
                        pres.phase = PresencePhase::Entered;
                        pres.progress = SpringState::settled(1.0);
                    }
                    world
                        .entity_mut(preview_slot)
                        .remove::<(FocusScope, crate::animations::RetainVisibleOnExit)>()
                        .insert((
                            Pickable::default(),
                            UiTransform::IDENTITY,
                            SubtreeOpacity(1.0),
                            A11yNode::new(A11yRole::Group),
                        ));
                } else {
                    if let Some(mut pres) = world.get_mut::<Presence>(preview_slot) {
                        pres.hidden_offset =
                            Vec2::new(vectors.incoming_offset[0], vectors.incoming_offset[1]);
                        pres.hidden_scale = vectors.incoming_scale;
                        pres.envelope = vectors.incoming_envelope;
                        pres.delay_secs = 0.0;
                        pres.spec = vectors.spring;
                        pres.despawn_on_exit = false;
                        pres.visible = true;
                        pres.phase = PresencePhase::Entering;
                        pres.progress = SpringState {
                            value: progress.clamp(0.0, 1.0),
                            velocity: norm_vel,
                            target: 1.0,
                        };
                    }
                    world
                        .entity_mut(preview_slot)
                        .remove::<(FocusScope, crate::animations::RetainVisibleOnExit)>()
                        .insert((Pickable::default(), A11yNode::new(A11yRole::Group)));
                }
                let committed_saved = if new_depth == 1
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
                if let Some(mut pending_restore) =
                    world.get_mut::<PendingRouteRestore>(preview_slot)
                {
                    pending_restore.saved.focused_child_ordinal =
                        committed_saved.focused_child_ordinal;
                    pending_restore.focus_first_if_unfocused = had_focus_inside;
                    pending_restore.announce_a11y = host_snapshot.announce_route_changes;
                } else if committed_saved.focused_child_ordinal.is_some()
                    || had_focus_inside
                    || host_snapshot.announce_route_changes
                {
                    world.entity_mut(preview_slot).insert(PendingRouteRestore {
                        saved: vut_core::SavedRouteMetadata {
                            scroll_offset_y: 0.0,
                            focused_child_ordinal: committed_saved.focused_child_ordinal,
                        },
                        focus_first_if_unfocused: had_focus_inside,
                        announce_a11y: host_snapshot.announce_route_changes,
                    });
                }
            }

            if let Some(mut host) = world.get_mut::<NavigatorHost>(nav_entity) {
                host.active_slot = Some(preview_slot);
                host.preview_slot = None;
                host.can_pop = new_can_pop;
                host.can_go_forward = new_can_fwd;
                host.depth = new_depth;
                host.active_tab = new_tab;
            }
            sync_bound_signals_after_op(
                world,
                &host_snapshot,
                new_depth,
                new_tab,
                new_can_pop,
                new_can_fwd,
            );
            if let Some((key, uri_path)) = persisted_uri {
                world.trigger(SaveRouteState { key, uri_path });
            }
            let navigated_route = tx.active.route;
            world
                .entity_mut(nav_entity)
                .trigger(move |navigator| Navigated {
                    navigator,
                    route: navigated_route,
                    action: NavigationActionKind::Pop,
                    depth: new_depth,
                    active_tab: new_tab,
                });
            world.flush();
        }
        EdgeSwipeOutcome::Cancel { progress } => {
            if let Some(active_slot) = host_snapshot.active_slot
                && world.get_entity(active_slot).is_ok()
            {
                if instant {
                    world
                        .entity_mut(active_slot)
                        .insert((UiTransform::IDENTITY, SubtreeOpacity(1.0)));
                } else if let Some(mut pres) = world.get_mut::<Presence>(active_slot) {
                    pres.hidden_offset =
                        Vec2::new(vectors.outgoing_offset[0], vectors.outgoing_offset[1]);
                    pres.hidden_scale = vectors.outgoing_scale;
                    pres.spec = vectors.spring;
                    pres.despawn_on_exit = false;
                    pres.visible = true;
                    pres.phase = PresencePhase::Entering;
                    pres.progress = SpringState {
                        value: (1.0 - progress).clamp(0.0, 1.0),
                        velocity: 0.0,
                        target: 1.0,
                    };
                }
            }
            if let Some(preview_slot) = host_snapshot.preview_slot
                && world.get_entity(preview_slot).is_ok()
            {
                if instant {
                    world.despawn(preview_slot);
                } else if let Some(mut pres) = world.get_mut::<Presence>(preview_slot) {
                    pres.hidden_offset =
                        Vec2::new(vectors.incoming_offset[0], vectors.incoming_offset[1]);
                    pres.hidden_scale = vectors.incoming_scale;
                    pres.spec = vectors.spring;
                    pres.despawn_on_exit = true;
                    pres.visible = false;
                    pres.phase = PresencePhase::Exiting;
                    pres.progress = SpringState {
                        value: progress.clamp(0.0, 1.0),
                        velocity: 0.0,
                        target: 0.0,
                    };
                }
            }
            if let Some(mut host) = world.get_mut::<NavigatorHost>(nav_entity) {
                host.preview_slot = None;
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct PendingEdgeTouch {
    navigator: Entity,
    pointer: PointerIdKey,
    start_pos: Vec2,
    last_pos: Vec2,
    engaged: bool,
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct EdgeSwipeEnv<'w, 's> {
    real_time: Option<Res<'w, Time<Real>>>,
    virt_time: Option<Res<'w, Time>>,
    direction: Option<Res<'w, TextDirectionRes>>,
    viewport: Option<Res<'w, ViewportMetricsRes>>,
    parents: Query<'w, 's, &'static ChildOf>,
    children_q: Query<'w, 's, &'static Children>,
    guards_q: Query<'w, 's, &'static NavigationPopGuard>,
    bounds_q: Query<'w, 's, &'static CachedLogicalBounds>,
    arena: Option<ResMut<'w, crate::touch::TouchGestureArena>>,
    haptics: Option<MessageWriter<'w, HapticRequest>>,
}

fn resolve_swipe_rect(
    nav_ent: Entity,
    slot_parent: Entity,
    bounds_q: &Query<'_, '_, &'static CachedLogicalBounds>,
    fallback_rect: [f32; 4],
) -> [f32; 4] {
    if let Ok(b) = bounds_q.get(slot_parent)
        && b.valid
        && b.size.x > 1.0
        && b.size.y > 1.0
    {
        return [b.min.x, b.min.y, b.size.x, b.size.y];
    }
    if let Ok(b) = bounds_q.get(nav_ent)
        && b.valid
        && b.size.x > 1.0
        && b.size.y > 1.0
    {
        return [b.min.x, b.min.y, b.size.x, b.size.y];
    }
    fallback_rect
}

fn subtree_has_blocked_guard(
    root: Entity,
    children_q: &Query<'_, '_, &'static Children>,
    guards_q: &Query<'_, '_, &'static NavigationPopGuard>,
) -> bool {
    if guards_q.get(root).is_ok_and(|g| g.blocked) {
        return true;
    }
    if let Ok(children) = children_q.get(root) {
        for child in children.iter() {
            if subtree_has_blocked_guard(child, children_q, guards_q) {
                return true;
            }
        }
    }
    false
}

pub(super) fn handle_navigator_edge_swipe(
    mut touch_events: MessageReader<'_, '_, TouchInput>,
    mut env: EdgeSwipeEnv<'_, '_>,
    mut pending: Local<'_, Option<PendingEdgeTouch>>,
    mut navigators: Query<'_, '_, (Entity, &mut NavigatorHost)>,
    mut transforms: Query<'_, '_, (&mut UiTransform, &mut SubtreeOpacity)>,
    mut commands: Commands<'_, '_>,
) {
    if touch_events.is_empty() {
        return;
    }
    if navigators.is_empty() && pending.is_none() {
        touch_events.clear();
        return;
    }
    let dt = env
        .real_time
        .as_deref()
        .map(Time::delta_secs)
        .filter(|&d| d > 0.0)
        .unwrap_or_else(|| env.virt_time.as_deref().map_or(0.0, Time::delta_secs));
    let dir = env.direction.as_deref().map_or(TextDirection::Ltr, |d| d.0);
    let fallback_rect = env.viewport.as_deref().map_or(
        [
            0.0,
            0.0,
            DEFAULT_FALLBACK_NAV_WIDTH_PX,
            DEFAULT_FALLBACK_NAV_HEIGHT_PX,
        ],
        |vp| [0.0, 0.0, vp.0.logical_size[0], vp.0.logical_size[1]],
    );

    for ev in touch_events.read() {
        let key = PointerIdKey(ev.id);
        match ev.phase {
            TouchPhase::Started => {
                if pending.is_some()
                    || env
                        .arena
                        .as_deref()
                        .is_some_and(|a| a.owner_of(key).is_some())
                {
                    continue;
                }
                // Among all eligible navigators whose inline-start edge zone captures `ev.position`,
                // select the deepest nested navigator (`entity_tree_depth`).
                let mut best: Option<(usize, Entity)> = None;
                for (nav_ent, mut host) in &mut navigators {
                    if !host.edge_swipe_back
                        || !host.can_pop
                        || host.depth <= host.min_pop_depth_for_swipe
                    {
                        continue;
                    }
                    let rect =
                        resolve_swipe_rect(nav_ent, host.slot_parent, &env.bounds_q, fallback_rect);
                    let can_pop = host.can_pop;
                    if host
                        .swipe
                        .try_begin(key, [ev.position.x, ev.position.y], rect, dir, can_pop)
                    {
                        host.swipe.cancel();
                        let depth = entity_tree_depth(nav_ent, &env.parents);
                        if best.is_none_or(|(prev_d, _)| depth >= prev_d) {
                            best = Some((depth, nav_ent));
                        }
                    }
                }
                if let Some((_, nav_ent)) = best {
                    *pending = Some(PendingEdgeTouch {
                        navigator: nav_ent,
                        pointer: key,
                        start_pos: ev.position,
                        last_pos: ev.position,
                        engaged: false,
                    });
                }
            }
            TouchPhase::Moved => {
                let Some(mut cur) = *pending else {
                    continue;
                };
                if cur.pointer != key {
                    continue;
                }
                let delta = ev.position - cur.last_pos;
                cur.last_pos = ev.position;

                if !cur.engaged {
                    let total = ev.position - cur.start_pos;
                    let inline_travel = total.x * dir.inline_sign();
                    if total.length_squared() >= DEFAULT_TOUCH_SLOP_PX * DEFAULT_TOUCH_SLOP_PX {
                        if inline_travel > total.y.abs()
                            && !env
                                .arena
                                .as_deref()
                                .is_some_and(|a| a.is_claimed_by_other(key, cur.navigator))
                            && let Ok((nav_ent, mut host)) = navigators.get_mut(cur.navigator)
                        {
                            if let Some(active_slot) = host.active_slot
                                && subtree_has_blocked_guard(
                                    active_slot,
                                    &env.children_q,
                                    &env.guards_q,
                                )
                            {
                                *pending = None;
                                if let Some(ref mut haptics) = env.haptics {
                                    haptics.write(HapticRequest(HapticEvent::Warning));
                                }
                                commands
                                    .entity(nav_ent)
                                    .trigger(|navigator| NavigationPopBlocked { navigator });
                                continue;
                            }

                            let rect = resolve_swipe_rect(
                                nav_ent,
                                host.slot_parent,
                                &env.bounds_q,
                                fallback_rect,
                            );
                            let can_pop = host.can_pop;
                            if host.swipe.try_begin(
                                key,
                                [cur.start_pos.x, cur.start_pos.y],
                                rect,
                                dir,
                                can_pop,
                            ) {
                                if let Some(a) = env.arena.as_deref_mut() {
                                    a.claim_pointer(key, nav_ent);
                                }
                                host.swipe.update_drag(key, [total.x, total.y], dt, dir);
                                cur.engaged = true;
                                *pending = Some(cur);
                                commands
                                    .entity(nav_ent)
                                    .trigger(|navigator| NavigatorSwipePreviewSpawn { navigator });
                            } else {
                                *pending = None;
                            }
                        } else {
                            *pending = None;
                        }
                    } else {
                        *pending = Some(cur);
                    }
                    continue;
                }

                *pending = Some(cur);
                if let Ok((_, mut host)) = navigators.get_mut(cur.navigator)
                    && let Some(p) = host.swipe.update_drag(key, [delta.x, delta.y], dt, dir)
                {
                    let vecs = host.swipe_vectors;
                    let active_slot = host.active_slot;
                    let preview_slot = host.preview_slot;

                    if let Some(act) = active_slot
                        && let Ok((mut tf, mut op)) = transforms.get_mut(act)
                    {
                        let off = Vec2::new(vecs.outgoing_offset[0], vecs.outgoing_offset[1]) * p;
                        let sc = 1.0 + (vecs.outgoing_scale - 1.0) * p;
                        *tf = UiTransform {
                            translation: Val2::px(off.x, off.y),
                            scale: Vec2::splat(sc.max(MIN_SWIPE_SCALE)),
                            rotation: Rot2::IDENTITY,
                        };
                        op.0 = vecs.outgoing_envelope.eval(1.0 - p);
                    }
                    if let Some(prev) = preview_slot
                        && let Ok((mut tf, mut op)) = transforms.get_mut(prev)
                    {
                        let inv_p = 1.0 - p;
                        let off =
                            Vec2::new(vecs.incoming_offset[0], vecs.incoming_offset[1]) * inv_p;
                        let sc = vecs.incoming_scale + (1.0 - vecs.incoming_scale) * p;
                        *tf = UiTransform {
                            translation: Val2::px(off.x, off.y),
                            scale: Vec2::splat(sc.max(MIN_SWIPE_SCALE)),
                            rotation: Rot2::IDENTITY,
                        };
                        op.0 = vecs.incoming_envelope.eval(p);
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Canceled => {
                let Some(cur) = *pending else {
                    continue;
                };
                if cur.pointer != key {
                    continue;
                }
                *pending = None;
                if !cur.engaged {
                    continue;
                }
                if let Ok((nav_ent, mut host)) = navigators.get_mut(cur.navigator) {
                    let outcome = if matches!(ev.phase, TouchPhase::Canceled) {
                        let p = host.swipe.dismiss.progress();
                        host.swipe.cancel();
                        Some(EdgeSwipeOutcome::Cancel { progress: p })
                    } else {
                        host.swipe.end_drag(key)
                    };
                    if let Some(outcome) = outcome {
                        commands
                            .entity(nav_ent)
                            .trigger(move |navigator| NavigatorSwipeFinish { navigator, outcome });
                    }
                }
            }
        }
    }
}
