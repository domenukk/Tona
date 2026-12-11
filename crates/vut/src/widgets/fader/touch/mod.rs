//! Direct multi-touch capture for [`Fader`](super::Fader) and [`Encoder`](crate::widgets::encoder::Encoder)
//! backed by [`TouchGestureArena`] so vertical finger drags never scroll parent `ScrollView`s.

use bevy::{
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
};
use vut_core::{MIN_TOUCH_TARGET_PX, PointerIdKey};

use super::{
    FaderBindSignal, FaderFill, FaderMomentum, FaderState, fader_fill_percent, ordered_bounds,
    sync_fader_fill_children, update_a11y_value_if_changed,
};
use crate::{
    accessibility::A11yNode,
    focus::{FocusManager, set_focus_from_pointer},
    signals::SignalCommandsExt,
    theme::UiDisabled,
    touch::{
        TouchGestureArena, is_touch_visible, window_node_contains_with_slop, window_node_rect,
    },
    widgets::{
        UserManipulating,
        encoder::{
            self, EncoderBindSignal, EncoderFill, EncoderMomentum, EncoderState,
            apply_encoder_drag_delta, apply_encoder_fill_rotation, encoder_angle,
        },
    },
};

const FADER_TOUCH_MIN_HEIGHT_PX: f32 = 1.0;

/// Per-pointer active drag bookkeeping for direct fader/encoder touch capture.
#[derive(Default, Debug)]
pub struct FaderEncoderTouchState {
    active: Vec<(u64, Entity, bool, f32)>,
}

type FaderTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut FaderState,
        &'static mut FaderMomentum,
        Option<&'static FaderBindSignal>,
        Option<&'static ComputedNode>,
        Option<&'static UiGlobalTransform>,
        Option<&'static mut A11yNode>,
        &'static Children,
        (
            Option<&'static UiDisabled>,
            Option<&'static Node>,
            Option<&'static InheritedVisibility>,
        ),
    ),
    Without<FaderFill>,
>;

type EncoderTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut EncoderState,
        &'static mut EncoderMomentum,
        Option<&'static EncoderBindSignal>,
        Option<&'static ComputedNode>,
        Option<&'static UiGlobalTransform>,
        Option<&'static mut A11yNode>,
        &'static Children,
        (
            Option<&'static UiDisabled>,
            Option<&'static Node>,
            Option<&'static InheritedVisibility>,
        ),
    ),
    (Without<FaderState>, Without<FaderFill>),
>;

/// Bundled visual fill queries for [`handle_fader_and_encoder_touch_capture`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct FaderEncoderTouchVisuals<'w, 's> {
    fader_fills: Query<'w, 's, &'static mut Node, With<FaderFill>>,
    encoder_fills: Query<
        'w,
        's,
        (&'static mut Transform, Option<&'static mut UiTransform>),
        With<EncoderFill>,
    >,
}

impl core::fmt::Debug for FaderEncoderTouchVisuals<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FaderEncoderTouchVisuals")
            .finish_non_exhaustive()
    }
}

/// Bundled input resources for [`handle_fader_and_encoder_touch_capture`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct FaderEncoderTouchInputs<'w, 's> {
    touch_events: MessageReader<'w, 's, TouchInput>,
    arena: Option<ResMut<'w, TouchGestureArena>>,
    time: Option<Res<'w, Time>>,
    ui_scale: Option<Res<'w, UiScale>>,
    focus_mgr: Option<ResMut<'w, FocusManager>>,
}

impl core::fmt::Debug for FaderEncoderTouchInputs<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FaderEncoderTouchInputs")
            .finish_non_exhaustive()
    }
}

/// Captures finger presses inside `48 dp` slop on [`FaderState`] and [`EncoderState`] widgets,
/// exclusively locking [`TouchGestureArena`] so vertical/diagonal drags never scroll parent views.
///
/// Always drains `touch_events` even when zero faders/encoders exist so newly spawned screens
/// never replay stale 2-frame double-buffered touch events.
pub fn handle_fader_and_encoder_touch_capture(
    mut inputs: FaderEncoderTouchInputs<'_, '_>,
    mut faders: FaderTouchQuery<'_, '_>,
    mut encoders: EncoderTouchQuery<'_, '_>,
    mut visuals: FaderEncoderTouchVisuals<'_, '_>,
    mut local: Local<'_, FaderEncoderTouchState>,
    mut commands: Commands<'_, '_>,
) {
    if inputs.touch_events.is_empty() {
        return;
    }
    if faders.is_empty() && encoders.is_empty() {
        inputs.touch_events.clear();
        local.active.clear();
        return;
    }
    let dt = inputs.time.as_deref().map_or(1.0 / 60.0, Time::delta_secs);

    for ev in inputs.touch_events.read() {
        let pos = ev.position;
        if !pos.is_finite() {
            continue;
        }
        let key = PointerIdKey(ev.id);
        match ev.phase {
            TouchPhase::Started => {
                if inputs
                    .arena
                    .as_deref()
                    .is_some_and(|ar| ar.owner_of(key).is_some())
                {
                    continue;
                }
                let us = inputs.ui_scale.as_deref();
                let best_fader = faders
                    .iter()
                    .filter_map(|(e, _, _, _, c, gt, _, _, (disabled, node, vis))| {
                        if disabled.is_some_and(|d| d.0) || !is_touch_visible(node, vis) {
                            return None;
                        }
                        let (c, gt) = (c?, gt?);
                        window_node_contains_with_slop(pos, c, gt, us, MIN_TOUCH_TARGET_PX).then(
                            || {
                                let (tl, sz) = window_node_rect(c, gt, us)?;
                                Some((e, (pos - (tl + sz * 0.5)).length_squared()))
                            },
                        )?
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                let best_enc = encoders
                    .iter()
                    .filter_map(|(e, _, _, _, c, gt, _, _, (disabled, node, vis))| {
                        if disabled.is_some_and(|d| d.0) || !is_touch_visible(node, vis) {
                            return None;
                        }
                        let (c, gt) = (c?, gt?);
                        window_node_contains_with_slop(pos, c, gt, us, MIN_TOUCH_TARGET_PX).then(
                            || {
                                let (tl, sz) = window_node_rect(c, gt, us)?;
                                Some((e, (pos - (tl + sz * 0.5)).length_squared()))
                            },
                        )?
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1));

                let chosen = match (best_fader, best_enc) {
                    (Some((fe, fd)), Some((ee, ed))) => {
                        if fd <= ed {
                            Some((fe, true))
                        } else {
                            Some((ee, false))
                        }
                    }
                    (Some((fe, _)), None) => Some((fe, true)),
                    (None, Some((ee, _))) => Some((ee, false)),
                    (None, None) => None,
                };

                if let Some((owner, is_fader)) = chosen {
                    if let Some(ar) = inputs.arena.as_deref_mut()
                        && !ar.claim_pointer(key, owner)
                    {
                        continue;
                    }
                    if let Some(fm) = inputs.focus_mgr.as_deref_mut() {
                        set_focus_from_pointer(fm, &mut commands, owner);
                    }
                    commands.entity(owner).try_insert(UserManipulating);
                    local.active.retain(|(id, _, _, _)| *id != ev.id);
                    local.active.push((ev.id, owner, is_fader, pos.y));
                }
            }
            TouchPhase::Moved => {
                let Some(entry) = local.active.iter_mut().find(|(id, _, _, _)| *id == ev.id) else {
                    continue;
                };
                let (_, owner, is_fader, ref mut prev_y) = *entry;
                let dy = pos.y - *prev_y;
                *prev_y = pos.y;
                if inputs
                    .arena
                    .as_deref()
                    .is_some_and(|ar| ar.is_claimed_by_other(key, owner))
                {
                    continue;
                }
                if is_fader {
                    match faders.get_mut(owner) {
                        Ok((_, mut st, mut mom, bind, comp, ugt, a11y, children, _)) => {
                            if let Some((c, g)) = comp.zip(ugt)
                                && let Some((_, sz)) =
                                    window_node_rect(c, g, inputs.ui_scale.as_deref())
                            {
                                let (lo, hi) = ordered_bounds(st.as_ref().min, st.as_ref().max);
                                let range = hi - lo;
                                let height = sz.y.max(FADER_TOUCH_MIN_HEIGHT_PX);
                                let next =
                                    (st.as_ref().current - (dy / height) * range).clamp(lo, hi);
                                if st.as_ref().current.to_bits() != next.to_bits() {
                                    st.current = next;
                                    mom.velocity = 0.0;
                                    update_a11y_value_if_changed(a11y, next);
                                    let pct = fader_fill_percent(st.as_ref());
                                    sync_fader_fill_children(
                                        children,
                                        pct,
                                        &mut visuals.fader_fills,
                                    );
                                    if let Some(sig) = bind {
                                        commands.set_signal(sig.0, next);
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            tracing::debug!("Active touch fader {owner:?} despawned: {err}");
                        }
                    }
                } else {
                    match encoders.get_mut(owner) {
                        Ok((_, mut st, mut mom, bind, _, _, a11y, children, _)) => {
                            if let Some((clamped, next_vel)) = apply_encoder_drag_delta(
                                st.as_ref().current,
                                mom.as_ref().velocity,
                                st.as_ref().min,
                                st.as_ref().max,
                                dy,
                                dt,
                            ) {
                                mom.velocity = next_vel;
                                if st.as_ref().current.to_bits() != clamped.to_bits() {
                                    st.current = clamped;
                                    encoder::update_a11y_value_if_changed(a11y, clamped);
                                    let angle =
                                        encoder_angle(clamped, st.as_ref().min, st.as_ref().max);
                                    apply_encoder_fill_rotation(
                                        children,
                                        angle,
                                        &mut visuals.encoder_fills,
                                    );
                                    if let Some(sig) = bind {
                                        commands.set_signal(sig.0, clamped);
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            tracing::debug!("Active touch encoder {owner:?} despawned: {err}");
                        }
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Canceled => {
                // Retain the `TouchGestureArena` claim until next `PreUpdate` on `Ended` so
                // downstream `ScrollView`/`Carousel` suppress flick momentum; release immediately
                // on `Canceled` so OS/focus-loss cancellations clear ownership right away.
                if let Some(idx) = local.active.iter().position(|(id, _, _, _)| *id == ev.id) {
                    let (_, owner, _, _) = local.active.swap_remove(idx);
                    if matches!(ev.phase, TouchPhase::Canceled)
                        && let Some(ar) = inputs.arena.as_deref_mut()
                    {
                        ar.release_pointer(key, owner);
                    }
                    match commands.get_entity(owner) {
                        Ok(mut ecmd) => {
                            ecmd.try_remove::<UserManipulating>();
                        }
                        Err(err) => {
                            tracing::trace!(
                                ?owner,
                                "Fader/Encoder despawned prior to touch end: {err}"
                            );
                        }
                    }
                }
            }
        }
    }
}
