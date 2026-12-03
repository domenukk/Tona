//! First-class multi-touch, stylus, gesture recognition, `48 dp` touch hit-target enforcement,
//! live [`InputModality`] detection, and pluggable [`HapticRequest`] events.

use alloc::vec::Vec;

use bevy::{
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
};
use vut_core::{
    DensityMode, GestureDecision, HapticEvent, MIN_TOUCH_TARGET_PX, PinchState, PointerIdKey,
    ScrollSlopTracker, SwipeDismissState,
};

use crate::responsive::ActiveDensity;

/// Active primary human input modality (switches seamlessly mid-session on hybrid devices).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputModality {
    /// Mouse + keyboard desktop interaction.
    #[default]
    Pointer,
    /// Direct multi-touch interaction (phones, tablets, touchscreens).
    Touch,
    /// Stylus / pen interaction.
    Pen,
    /// Gamepad / handheld controller interaction.
    Gamepad,
}

impl InputModality {
    /// Returns `true` when coarse touch ergonomics (`48 dp` hit targets, no sticky hover) apply.
    #[must_use]
    pub const fn is_touch(self) -> bool {
        matches!(self, Self::Touch)
    }

    /// Returns `true` when sticky pointer-hover visuals should be suppressed (touch mode).
    #[must_use]
    pub const fn suppress_hover(self) -> bool {
        self.is_touch()
    }

    /// Returns `true` when keyboard/gamepad `:focus-visible` ring should be prominent.
    #[must_use]
    pub const fn prefers_visible_focus_ring(self) -> bool {
        matches!(self, Self::Gamepad)
    }
}

/// Message emitted whenever a VUT widget requests platform haptic feedback.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HapticRequest(pub HapticEvent);

/// Marker component ensuring an interactive widget meets `>= 48x48 dp` minimum dimensions in touch mode.
#[derive(Component, Debug, Clone, Copy)]
pub struct TouchTargetMinimum {
    /// Desktop visual minimum `[w, h]` in logical px.
    pub pointer_min: Vec2,
    /// Touch-mode minimum `[w, h]` in logical px (defaults to `48x48`).
    pub touch_min: Vec2,
}

impl Default for TouchTargetMinimum {
    fn default() -> Self {
        Self {
            pointer_min: Vec2::new(32.0, 32.0),
            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
        }
    }
}

/// Unified multi-touch gesture message emitted by [`TouchGestureArena`].
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub enum TouchGestureMessage {
    /// Clean tap released within `8 dp` slop.
    Tap {
        /// Finger ID.
        pointer: PointerIdKey,
        /// Position in logical px.
        position: Vec2,
    },
    /// Stationary hold exceeding `450 ms`.
    LongPress {
        /// Finger ID.
        pointer: PointerIdKey,
        /// Position in logical px.
        position: Vec2,
    },
    /// Directional scroll/drag crossed `8 dp` slop (child taps should cancel).
    DragStarted {
        /// Finger ID.
        pointer: PointerIdKey,
        /// `true` for vertical scroll, `false` for horizontal swipe/slider.
        vertical: bool,
    },
    /// Incremental touch drag delta after crossing touch slop.
    DragMoved {
        /// Finger ID.
        pointer: PointerIdKey,
        /// Current touch position in logical px.
        position: Vec2,
        /// Incremental displacement in logical px since the previous sample.
        delta: Vec2,
        /// `true` when locked to vertical scrolling, `false` for horizontal swipes.
        vertical: bool,
    },
    /// Active touch drag released with smoothed flick velocity for kinetic scroll/snap.
    DragEnded {
        /// Finger ID.
        pointer: PointerIdKey,
        /// Final touch position in logical px.
        position: Vec2,
        /// Smoothed release velocity in logical px/sec.
        velocity: Vec2,
        /// `true` for vertical drag, `false` for horizontal drag.
        vertical: bool,
    },
    /// Simultaneous 2-finger pinch-zoom + pan gesture.
    Pinch {
        /// Incremental scale ratio.
        scale_ratio: f32,
        /// Incremental pan delta in logical px.
        pan_delta: Vec2,
        /// Midpoint focal coordinates in logical px.
        focal_point: Vec2,
    },
}

/// Global multi-pointer touch gesture arena keyed strictly by `PointerIdKey` (zero single-cursor lock).
///
/// Stores active fingers and exclusive per-pointer capture claims in small cache-contiguous
/// `Vec`s (typically 0–10 active pointers), avoiding hashing and tree-node allocations on
/// 120–240 Hz touch streams.
#[derive(Resource, Debug, Default)]
pub struct TouchGestureArena {
    trackers: Vec<(PointerIdKey, ScrollSlopTracker)>,
    claims: Vec<(PointerIdKey, Entity)>,
    pinch: PinchState,
}

impl TouchGestureArena {
    /// Returns the number of currently active touch pointers tracked in the arena.
    #[must_use]
    pub const fn active_pointer_count(&self) -> usize {
        self.trackers.len()
    }

    /// Attempts to claim exclusive ownership of `pointer` for `owner`.
    ///
    /// Returns `true` if `pointer` was unclaimed or already owned by `owner`, and `false` if a
    /// different widget already owns `pointer`.
    pub fn claim_pointer(&mut self, pointer: PointerIdKey, owner: Entity) -> bool {
        if let Some((_, existing)) = self.claims.iter().find(|(k, _)| *k == pointer) {
            return *existing == owner;
        }
        self.claims.push((pointer, owner));
        true
    }

    /// Releases `pointer` if currently owned by `owner`.
    pub fn release_pointer(&mut self, pointer: PointerIdKey, owner: Entity) {
        if let Some(idx) = self
            .claims
            .iter()
            .position(|(k, e)| *k == pointer && *e == owner)
        {
            self.claims.swap_remove(idx);
        }
    }

    /// Releases every pointer claim currently held by `owner` (e.g., on blur or cancel).
    pub fn release_owner(&mut self, owner: Entity) {
        self.claims.retain(|(_, e)| *e != owner);
    }

    /// Returns the widget entity that currently owns `pointer`, if any.
    #[must_use]
    pub fn owner_of(&self, pointer: PointerIdKey) -> Option<Entity> {
        self.claims
            .iter()
            .find_map(|(k, e)| (*k == pointer).then_some(*e))
    }

    /// Returns `true` when `pointer` is exclusively claimed by an entity other than `candidate`.
    #[must_use]
    pub fn is_claimed_by_other(&self, pointer: PointerIdKey, candidate: Entity) -> bool {
        self.owner_of(pointer)
            .is_some_and(|owner| owner != candidate)
    }

    /// Returns `true` when at least one touch pointer is exclusively captured.
    #[must_use]
    pub const fn is_any_captured(&self) -> bool {
        !self.claims.is_empty()
    }

    /// Returns the resolved dominant [`vut_core::DragAxis`] of `pointer`, once past touch slop.
    #[must_use]
    pub fn active_axis(&self, pointer: PointerIdKey) -> Option<vut_core::DragAxis> {
        self.trackers
            .iter()
            .find_map(|(k, t)| (*k == pointer).then_some(t.active_axis))
            .flatten()
    }

    /// Returns the origin position of an active `pointer` in logical pixels.
    #[must_use]
    pub fn start_position(&self, pointer: PointerIdKey) -> Option<Vec2> {
        self.trackers
            .iter()
            .find_map(|(k, t)| (*k == pointer).then(|| Vec2::new(t.start_pos[0], t.start_pos[1])))
    }
}

/// Computes a UI node's logical `(top_left, size)` from its `HiDPI` `ComputedNode` and `UiGlobalTransform`.
#[inline]
#[must_use]
pub(crate) fn logical_node_rect(
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
) -> Option<(Vec2, Vec2)> {
    let raw_inv = computed.inverse_scale_factor();
    let inv = if raw_inv.is_finite() && raw_inv > f32::EPSILON {
        raw_inv
    } else {
        1.0
    };
    let size = computed.size() * inv;
    if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0.5 || size.y <= 0.5 {
        return None;
    }
    let center = gt.translation * inv;
    if !center.x.is_finite() || !center.y.is_finite() {
        return None;
    }
    Some((center - size * 0.5, size))
}

/// Tests whether logical `pos` hits a UI node's bounds, optionally expanded by symmetric
/// [`vut_core::HitSlop`] to guarantee at least `min_target_px` (e.g., `48.0 dp` in touch mode).
#[inline]
#[must_use]
pub(crate) fn logical_node_contains_with_slop(
    pos: Vec2,
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
    min_target_px: f32,
) -> bool {
    if !pos.x.is_finite() || !pos.y.is_finite() {
        return false;
    }
    let Some((tl, size)) = logical_node_rect(computed, gt) else {
        return false;
    };
    let slop = vut_core::HitSlop::ensure_min_target([size.x, size.y], min_target_px);
    slop.contains_point([tl.x, tl.y, size.x, size.y], [pos.x, pos.y])
}

/// Interactive swipe-to-dismiss component for `BottomSheet`, `Drawer`, and `Toast`.
#[derive(Component, Debug, Clone, Copy)]
pub struct SwipeDismissible {
    /// Current swipe tracker state.
    pub state: SwipeDismissState,
    /// `true` for vertical downward dismiss (sheets); `false` for horizontal dismiss (drawers/toasts).
    pub vertical: bool,
}

impl SwipeDismissible {
    /// Creates a downward swipe-to-dismiss behavior for bottom sheets.
    #[must_use]
    pub const fn bottom_sheet(height_px: f32) -> Self {
        Self {
            state: SwipeDismissState::new(height_px),
            vertical: true,
        }
    }

    /// Creates a horizontal swipe-to-dismiss behavior for drawers and toasts.
    #[must_use]
    pub const fn horizontal(width_px: f32) -> Self {
        Self {
            state: SwipeDismissState::new(width_px),
            vertical: false,
        }
    }
}

/// Plugin registering live [`InputModality`] detection, multi-pointer [`TouchGestureArena`],
/// `48 dp` [`TouchTargetMinimum`] enforcement, and [`HapticRequest`] dispatch.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutTouchPlugin;

impl Plugin for VutTouchPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InputModality>()
            .init_resource::<TouchGestureArena>()
            .add_message::<TouchInput>()
            .add_message::<HapticRequest>()
            .add_message::<TouchGestureMessage>()
            .add_systems(
                PreUpdate,
                (
                    detect_input_modality,
                    process_multi_touch_gestures,
                    handle_swipe_dismiss_gestures.run_if(any_with_component::<SwipeDismissible>),
                    enforce_touch_target_minimums.run_if(any_with_component::<TouchTargetMinimum>),
                )
                    .chain(),
            );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn detect_input_modality(
    mut touch_events: MessageReader<'_, '_, TouchInput>,
    mouse_buttons: Option<Res<'_, ButtonInput<MouseButton>>>,
    #[cfg(feature = "gamepad")] gamepads: Query<'_, '_, &Gamepad>,
    mut modality: ResMut<'_, InputModality>,
) {
    let has_touch = touch_events.read().count() > 0;
    let has_mouse = mouse_buttons
        .as_deref()
        .is_some_and(|mb| mb.get_just_pressed().next().is_some());

    let next = if has_touch {
        Some(InputModality::Touch)
    } else if has_mouse {
        Some(InputModality::Pointer)
    } else {
        #[cfg(feature = "gamepad")]
        {
            gamepads
                .iter()
                .any(|g| {
                    g.get_just_pressed().next().is_some() || g.left_stick().length_squared() > 0.25
                })
                .then_some(InputModality::Gamepad)
        }
        #[cfg(not(feature = "gamepad"))]
        {
            None
        }
    };
    if let Some(m) = next
        && *modality.as_ref() != m
    {
        *modality = m;
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn process_multi_touch_gestures(
    mut touch_events: MessageReader<'_, '_, TouchInput>,
    time: Option<Res<'_, Time<Real>>>,
    mut arena: ResMut<'_, TouchGestureArena>,
    mut gestures_out: MessageWriter<'_, TouchGestureMessage>,
    mut haptics: MessageWriter<'_, HapticRequest>,
) {
    let dt = time.as_deref().map_or(0.0, Time::delta_secs);

    // Reclaim pointer claims whose touch ended on the previous frame (after `Update` systems saw
    // `DragEnded`), preventing any stale claim even if an owning widget despawned mid-drag.
    if !arena.as_ref().claims.is_empty() {
        let arena_ref = arena.as_ref();
        let has_stale = arena_ref
            .claims
            .iter()
            .any(|(p, _)| !arena_ref.trackers.iter().any(|(k, _)| *k == *p));
        if has_stale {
            let arena_mut = arena.as_mut();
            let trackers = &arena_mut.trackers;
            arena_mut
                .claims
                .retain(|(p, _)| trackers.iter().any(|(k, _)| *k == *p));
        }
    }

    for ev in touch_events.read() {
        let key = PointerIdKey(ev.id);
        let pos = [ev.position.x, ev.position.y];
        match ev.phase {
            TouchPhase::Started => {
                if let Some(claim_idx) = arena.claims.iter().position(|(k, _)| *k == key) {
                    arena.claims.swap_remove(claim_idx);
                }
                let fresh = ScrollSlopTracker::begin(key, pos);
                if let Some((_, slot)) = arena.trackers.iter_mut().find(|(k, _)| *k == key) {
                    *slot = fresh;
                } else {
                    arena.trackers.push((key, fresh));
                }
                if let Some((scale_ratio, pan, focal)) = arena.pinch.update_finger(key, pos) {
                    gestures_out.write(TouchGestureMessage::Pinch {
                        scale_ratio,
                        pan_delta: Vec2::new(pan[0], pan[1]),
                        focal_point: Vec2::new(focal[0], focal[1]),
                    });
                }
            }
            TouchPhase::Moved => {
                if let Some((_, tracker)) = arena.trackers.iter_mut().find(|(k, _)| *k == key) {
                    if let Some((delta, vertical)) = tracker.track_drag_motion(pos, dt) {
                        gestures_out.write(TouchGestureMessage::DragMoved {
                            pointer: key,
                            position: ev.position,
                            delta: Vec2::new(delta[0], delta[1]),
                            vertical,
                        });
                    } else {
                        match tracker.update(pos, dt) {
                            GestureDecision::VerticalDrag => {
                                gestures_out.write(TouchGestureMessage::DragStarted {
                                    pointer: key,
                                    vertical: true,
                                });
                            }
                            GestureDecision::HorizontalDrag => {
                                gestures_out.write(TouchGestureMessage::DragStarted {
                                    pointer: key,
                                    vertical: false,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                if let Some((scale_ratio, pan, focal)) = arena.pinch.update_finger(key, pos) {
                    gestures_out.write(TouchGestureMessage::Pinch {
                        scale_ratio,
                        pan_delta: Vec2::new(pan[0], pan[1]),
                        focal_point: Vec2::new(focal[0], focal[1]),
                    });
                }
            }
            TouchPhase::Ended => {
                arena.pinch.release_finger(key);
                if let Some(idx) = arena.trackers.iter().position(|(k, _)| *k == key) {
                    let (_, mut tracker) = arena.trackers.swap_remove(idx);
                    if let Some(axis) = tracker.active_axis {
                        gestures_out.write(TouchGestureMessage::DragEnded {
                            pointer: key,
                            position: ev.position,
                            velocity: Vec2::new(tracker.velocity[0], tracker.velocity[1]),
                            vertical: matches!(axis, vut_core::DragAxis::Vertical),
                        });
                    } else if matches!(tracker.finish(), GestureDecision::Tap) {
                        gestures_out.write(TouchGestureMessage::Tap {
                            pointer: key,
                            position: ev.position,
                        });
                    }
                }
            }
            TouchPhase::Canceled => {
                arena.pinch.release_finger(key);
                if let Some(idx) = arena.trackers.iter().position(|(k, _)| *k == key) {
                    arena.trackers.swap_remove(idx);
                }
            }
        }
    }

    // Advance stationary holds for long-press detection (`450 ms`), avoiding idle change ticks.
    if dt > 0.0 && !arena.as_ref().trackers.is_empty() {
        for (key, tracker) in &mut arena.trackers {
            let start = tracker.start_pos;
            if matches!(tracker.update(start, dt), GestureDecision::LongPress) {
                gestures_out.write(TouchGestureMessage::LongPress {
                    pointer: *key,
                    position: Vec2::new(start[0], start[1]),
                });
                haptics.write(HapticRequest(HapticEvent::LightImpact));
            }
        }
    }
}

type SwipeDismissQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SwipeDismissible,
        Option<&'static mut crate::animations::Presence>,
        Option<&'static mut crate::widgets::modern::BottomSheetState>,
        Option<&'static mut crate::widgets::modern::DrawerState>,
    ),
>;

fn handle_swipe_dismiss_gestures(
    mut touch_events: MessageReader<'_, '_, TouchInput>,
    mut active_swipe: Local<'_, Option<(u64, Vec2)>>,
    mut dismissibles: SwipeDismissQuery<'_, '_>,
) {
    let mut dismiss_vertical = false;
    let mut dismiss_horizontal = false;

    for ev in touch_events.read() {
        match ev.phase {
            TouchPhase::Started => {
                if active_swipe.is_none() {
                    *active_swipe = Some((ev.id, ev.position));
                }
            }
            TouchPhase::Moved => {
                if let Some((id, start)) = *active_swipe
                    && id == ev.id
                {
                    let delta = ev.position - start;
                    if delta.y > 56.0 && delta.y > delta.x.abs() * 1.25 {
                        dismiss_vertical = true;
                    } else if delta.x.abs() > 72.0 && delta.x.abs() > delta.y.abs() * 1.25 {
                        dismiss_horizontal = true;
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Canceled => {
                if let Some((id, _)) = *active_swipe
                    && id == ev.id
                {
                    *active_swipe = None;
                }
            }
        }
    }

    if !dismiss_vertical && !dismiss_horizontal {
        return;
    }

    for (mut swipe, pres_opt, sheet_opt, drawer_opt) in &mut dismissibles {
        let should_dismiss =
            (swipe.vertical && dismiss_vertical) || (!swipe.vertical && dismiss_horizontal);
        if !should_dismiss {
            continue;
        }
        swipe.state.offset_px = swipe.state.travel_px;
        if let Some(mut pres) = pres_opt
            && pres.as_ref().visible
        {
            pres.visible = false;
        }
        if let Some(mut sheet) = sheet_opt
            && sheet.as_ref().open
        {
            sheet.open = false;
        }
        if let Some(mut drawer) = drawer_opt
            && drawer.as_ref().open
        {
            drawer.open = false;
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn enforce_touch_target_minimums(
    modality: Res<'_, InputModality>,
    density: Res<'_, ActiveDensity>,
    mut q: Query<'_, '_, (&TouchTargetMinimum, &mut Node)>,
    added_q: Query<'_, '_, (), Added<TouchTargetMinimum>>,
) {
    if !modality.is_changed() && !density.is_changed() && added_q.is_empty() {
        return;
    }
    let use_touch = match density.0 {
        DensityMode::Touch => true,
        DensityMode::Auto => modality.is_touch(),
        _ => false,
    };
    for (spec, mut node) in &mut q {
        let target = if use_touch {
            spec.touch_min
        } else {
            spec.pointer_min
        };
        if target.x > 0.0 {
            let next_w = Val::Px(target.x);
            if node.as_ref().min_width != next_w {
                node.min_width = next_w;
            }
        }
        if target.y > 0.0 {
            let next_h = Val::Px(target.y);
            if node.as_ref().min_height != next_h {
                node.min_height = next_h;
            }
        }
    }
}
