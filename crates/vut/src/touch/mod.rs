//! First-class multi-touch, stylus, gesture recognition, `48 dp` touch hit-target enforcement,
//! live [`InputModality`] detection, and pluggable [`HapticRequest`] events.

mod lifecycle;

use alloc::vec::Vec;

use bevy::{
    ecs::hierarchy::ChildOf,
    input::{
        mouse::MouseMotion,
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    window::CursorMoved,
};
use vut_core::{
    DEFAULT_TOUCH_SLOP_PX, DensityMode, GestureDecision, HapticEvent, MIN_TOUCH_TARGET_PX,
    PinchState, PointerIdKey, ScrollSlopTracker, SwipeDismissState,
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

/// Number of frames a drag-cancelled or canceled touch pointer suppresses accidental `PointerClick`
/// events (`2` = current release frame `T` plus 1-frame grace for deferred picking delivery `T+1`).
const CANCELLED_TAP_TTL_FRAMES: u8 = 2;

/// Global multi-pointer touch gesture arena keyed strictly by `PointerIdKey` (zero single-cursor lock).
///
/// Stores active fingers and exclusive per-pointer capture claims in small cache-contiguous
/// `Vec`s (typically 0–10 active pointers), avoiding hashing and tree-node allocations on
/// 120–240 Hz touch streams.
#[derive(Resource, Debug, Default)]
pub struct TouchGestureArena {
    trackers: Vec<(PointerIdKey, ScrollSlopTracker)>,
    claims: Vec<(PointerIdKey, Entity)>,
    ended_starts: Vec<(PointerIdKey, Vec2)>,
    cancelled_taps: Vec<(PointerIdKey, u8)>,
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

    /// Returns `true` when `pointer` crossed drag slop or was canceled within the recent
    /// cancellation grace window (or is currently past drag slop), so tap-only widgets suppress
    /// accidental `PointerClick` without affecting other simultaneous fingers.
    #[must_use]
    pub fn was_drag_cancelled(&self, pointer: PointerIdKey) -> bool {
        self.active_axis(pointer).is_some()
            || self
                .cancelled_taps
                .iter()
                .any(|(k, ttl)| *k == pointer && *ttl > 0)
    }

    fn record_cancelled_tap(&mut self, pointer: PointerIdKey) {
        if let Some((_, ttl)) = self.cancelled_taps.iter_mut().find(|(k, _)| *k == pointer) {
            *ttl = CANCELLED_TAP_TTL_FRAMES;
        } else {
            self.cancelled_taps
                .push((pointer, CANCELLED_TAP_TTL_FRAMES));
        }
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

    /// Returns the origin position of an active (or just-ended this frame) `pointer` in logical px.
    #[must_use]
    pub fn start_position(&self, pointer: PointerIdKey) -> Option<Vec2> {
        self.trackers
            .iter()
            .find_map(|(k, t)| (*k == pointer).then(|| Vec2::new(t.start_pos[0], t.start_pos[1])))
            .or_else(|| {
                self.ended_starts
                    .iter()
                    .find_map(|(k, pos)| (*k == pointer).then_some(*pos))
            })
    }

    /// Returns milliseconds remaining until the soonest pending stationary hold triggers `LongPress`.
    ///
    /// Used by `VutAppThrottler` so `EventDriven` (`0 Hz`) apps schedule a single wake-up timer
    /// instead of spinning at 60 Hz or missing stationary long-presses.
    #[cfg(feature = "throttler")]
    #[must_use]
    pub(crate) fn next_pending_long_press_ms(&self) -> Option<u64> {
        let mut soonest_ms: Option<u64> = None;
        for (_, tracker) in &self.trackers {
            if tracker.phase != vut_core::GesturePhase::Pending {
                continue;
            }
            let remaining = (tracker.long_press_secs - tracker.elapsed_secs).max(0.0);
            if !remaining.is_finite() {
                continue;
            }
            let ms_u128 =
                core::time::Duration::from_secs_f32(remaining.clamp(0.016, 10.0)).as_millis();
            let ms = match u64::try_from(ms_u128) {
                Ok(v) => v.max(16),
                Err(err) => {
                    tracing::trace!("long-press remaining ms overflowed u64: {err}");
                    10_000
                }
            };
            soonest_ms = Some(soonest_ms.map_or(ms, |prev| prev.min(ms)));
        }
        soonest_ms
    }

    /// Appends every active or claimed pointer and its last known logical position into `out`.
    pub(crate) fn collect_active_pointers(&self, out: &mut Vec<(PointerIdKey, Vec2)>) {
        for (key, tracker) in &self.trackers {
            if !out.iter().any(|(existing, _)| *existing == *key) {
                out.push((*key, Vec2::new(tracker.last_pos[0], tracker.last_pos[1])));
            }
        }
        for (key, _) in &self.claims {
            if !out.iter().any(|(existing, _)| *existing == *key) {
                out.push((*key, Vec2::ZERO));
            }
        }
    }

    /// Releases any finger from the two-finger pinch tracker once it has been exclusively claimed
    /// by a single-pointer control (preventing concurrent slider/fader drags from firing `Pinch`).
    fn release_claimed_pinch_fingers(&mut self) {
        if let Some((a, _)) = self.pinch.finger_a
            && self.claims.iter().any(|(k, _)| *k == a)
        {
            self.pinch.release_finger(a);
        }
        if let Some((b, _)) = self.pinch.finger_b
            && self.claims.iter().any(|(k, _)| *k == b)
        {
            self.pinch.release_finger(b);
        }
    }
}

/// Computes the ancestor hierarchy depth of `entity` for deepest-child hit-test tie-breaking.
#[must_use]
pub(crate) fn ui_tree_depth(entity: Entity, parents: &Query<'_, '_, &ChildOf>) -> usize {
    let mut depth = 0usize;
    let mut cur = entity;
    while let Ok(parent) = parents.get(cur) {
        depth = depth.saturating_add(1);
        cur = parent.parent();
        if depth >= 128 {
            break;
        }
    }
    depth
}

/// Returns `true` when `node` and `vis` allow a UI widget to receive direct touch input.
#[inline]
#[must_use]
pub(crate) fn is_touch_visible(node: Option<&Node>, vis: Option<&InheritedVisibility>) -> bool {
    node.is_none_or(|n| n.display != Display::None) && vis.is_none_or(|iv| iv.get())
}

/// Extracts the [`PointerIdKey`] for a touch [`bevy_picking::pointer::PointerId`].
#[inline]
#[must_use]
pub(crate) const fn touch_pointer_key(
    pointer_id: bevy_picking::pointer::PointerId,
) -> Option<PointerIdKey> {
    match pointer_id {
        bevy_picking::pointer::PointerId::Touch(id) => Some(PointerIdKey(id)),
        _ => None,
    }
}

/// Returns `true` when a `PointerClick` from a touch finger should be suppressed because the
/// finger crossed drag slop, was canceled, or was exclusively captured by another widget
/// (such as an enclosing `ScrollView`). Mouse clicks always return `false`.
#[inline]
#[must_use]
pub(crate) fn should_suppress_touch_click(
    pointer_id: bevy_picking::pointer::PointerId,
    target: Entity,
    arena: Option<&TouchGestureArena>,
) -> bool {
    let Some(key) = touch_pointer_key(pointer_id) else {
        return false;
    };
    let Some(arena) = arena else {
        return false;
    };
    arena.was_drag_cancelled(key) || arena.is_claimed_by_other(key, target)
}

/// Claims exclusive [`TouchGestureArena`] ownership for a touch drag observer (no-op returning
/// `true` for mouse/pen pointers or when no arena resource is registered).
#[inline]
pub(crate) fn claim_touch_drag(
    pointer_id: bevy_picking::pointer::PointerId,
    owner: Entity,
    arena: Option<&mut TouchGestureArena>,
) -> bool {
    let (Some(key), Some(a)) = (touch_pointer_key(pointer_id), arena) else {
        return true;
    };
    a.claim_pointer(key, owner)
}

/// Canonical primary command/shortcut keys across Windows/Linux (`Ctrl`) and macOS/iPadOS (`Cmd`).
pub(crate) const PRIMARY_SHORTCUT_KEYS: [KeyCode; 4] = [
    KeyCode::ControlLeft,
    KeyCode::ControlRight,
    KeyCode::SuperLeft,
    KeyCode::SuperRight,
];

/// Returns `true` when either platform primary command modifier (`Ctrl` or macOS `Cmd`) is held.
#[inline]
#[must_use]
pub(crate) fn is_primary_shortcut_modifier(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed(PRIMARY_SHORTCUT_KEYS)
}

/// Returns a sanitized, strictly positive inverse DPI/UI scale factor for `computed` (`1.0` fallback).
#[inline]
#[must_use]
pub(crate) const fn safe_inv_scale(computed: &ComputedNode) -> f32 {
    let raw_inv = computed.inverse_scale_factor();
    if raw_inv.is_finite() && raw_inv > f32::EPSILON {
        raw_inv
    } else {
        1.0
    }
}

/// Computes a UI node's logical `(top_left, size)` from its `HiDPI` `ComputedNode` and `UiGlobalTransform`.
#[inline]
#[must_use]
pub(crate) fn logical_node_rect(
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
) -> Option<(Vec2, Vec2)> {
    let inv = safe_inv_scale(computed);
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

/// System set for interactive [`SwipeDismissible`] handling in `Update`.
///
/// Child controls (`Slider`, `RangeSlider`, `Fader`, `Encoder`, `XyPad`) run `.before(SwipeDismissSet)`
/// so dragging a control inside a `BottomSheet`/`Drawer` claims the pointer first and never
/// triggers sheet/drawer dismissal.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SwipeDismissSet;

/// Grace window after the last `TouchInput` during which synthetic OS `CursorMoved` events are
/// ignored so hybrid/mobile touchscreens do not immediately flip back to `InputModality::Pointer`.
const SYNTHETIC_CURSOR_GRACE_SECS: f32 = 0.25;

/// Plugin registering live [`InputModality`] detection, multi-pointer [`TouchGestureArena`],
/// `48 dp` [`TouchTargetMinimum`] enforcement, and [`HapticRequest`] dispatch.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutTouchPlugin;

impl Plugin for VutTouchPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InputModality>()
            .init_resource::<ActiveDensity>()
            .init_resource::<TouchGestureArena>()
            .add_message::<TouchInput>()
            .add_message::<HapticRequest>()
            .add_message::<TouchGestureMessage>()
            .add_systems(
                PreUpdate,
                (
                    detect_input_modality,
                    lifecycle::cancel_active_gestures_on_lifecycle_loss,
                    process_multi_touch_gestures,
                    enforce_touch_target_minimums.run_if(any_with_component::<TouchTargetMinimum>),
                )
                    .chain(),
            )
            .add_systems(
                Update,
                handle_swipe_dismiss_gestures
                    .in_set(SwipeDismissSet)
                    .before(crate::scroll::ScrollTouchSet)
                    .run_if(any_with_component::<SwipeDismissible>),
            );
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct ModalityPointerInputs<'w, 's> {
    mouse_buttons: Option<Res<'w, ButtonInput<MouseButton>>>,
    mouse_motion: Option<MessageReader<'w, 's, MouseMotion>>,
    cursor_moved: Option<MessageReader<'w, 's, CursorMoved>>,
    time: Option<Res<'w, Time<Real>>>,
    arena: Option<Res<'w, TouchGestureArena>>,
}

fn detect_input_modality(
    mut touch_events: MessageReader<'_, '_, TouchInput>,
    mut pointer: ModalityPointerInputs<'_, '_>,
    #[cfg(feature = "gamepad")] gamepads: Query<'_, '_, &Gamepad>,
    mut last_touch_secs: Local<'_, Option<f32>>,
    mut modality: ResMut<'_, InputModality>,
) {
    let now = pointer
        .time
        .as_deref()
        .map(Time::elapsed_secs)
        .filter(|t| t.is_finite())
        .unwrap_or(0.0);
    let mut has_touch = false;
    for ev in touch_events.read() {
        if !matches!(ev.phase, TouchPhase::Canceled) {
            has_touch = true;
        }
    }
    if has_touch {
        *last_touch_secs = Some(now);
    }
    let has_mouse_click = pointer
        .mouse_buttons
        .as_deref()
        .is_some_and(|mb| mb.get_just_pressed().next().is_some());
    let mut has_mouse_motion = false;
    if let Some(ref mut reader) = pointer.mouse_motion {
        for ev in reader.read() {
            if ev.delta.length_squared() > 0.25 {
                has_mouse_motion = true;
            }
        }
    }
    let has_cursor_move = pointer
        .cursor_moved
        .as_mut()
        .is_some_and(|r| r.read().count() > 0);
    let touch_idle = pointer
        .arena
        .as_deref()
        .is_none_or(|a| a.active_pointer_count() == 0 && !a.is_any_captured());
    let past_grace = last_touch_secs
        .is_none_or(|prev| (now - prev) >= SYNTHETIC_CURSOR_GRACE_SECS || now < prev);
    let has_mouse = has_mouse_click
        || (!has_touch && touch_idle && past_grace && (has_mouse_motion || has_cursor_move));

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
    mut updated_this_frame: Local<'_, Vec<PointerIdKey>>,
    mut gestures_out: MessageWriter<'_, TouchGestureMessage>,
    mut haptics: MessageWriter<'_, HapticRequest>,
) {
    let dt = time.as_deref().map_or(0.0, Time::delta_secs);
    updated_this_frame.clear();

    if !arena.as_ref().ended_starts.is_empty() {
        arena.ended_starts.clear();
    }
    if !arena.as_ref().cancelled_taps.is_empty() {
        arena.cancelled_taps.retain_mut(|(_, ttl)| {
            *ttl = ttl.saturating_sub(1);
            *ttl > 0
        });
    }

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
        // Evict any finger claimed during the prior frame's `Update` from the 2-finger pinch solver.
        if !arena.as_ref().claims.is_empty() {
            let a = arena.as_ref();
            let pinch_claimed = a
                .pinch
                .finger_a
                .is_some_and(|(id, _)| a.claims.iter().any(|(k, _)| *k == id))
                || a.pinch
                    .finger_b
                    .is_some_and(|(id, _)| a.claims.iter().any(|(k, _)| *k == id));
            if pinch_claimed {
                arena.release_claimed_pinch_fingers();
            }
        }
    }

    for ev in touch_events.read() {
        let key = PointerIdKey(ev.id);
        let pos = [ev.position.x, ev.position.y];
        match ev.phase {
            TouchPhase::Started => {
                if !ev.position.is_finite() {
                    continue;
                }
                if !updated_this_frame.contains(&key) {
                    updated_this_frame.push(key);
                }
                if let Some(claim_idx) = arena.claims.iter().position(|(k, _)| *k == key) {
                    arena.claims.swap_remove(claim_idx);
                }
                if let Some(end_idx) = arena.ended_starts.iter().position(|(k, _)| *k == key) {
                    arena.ended_starts.swap_remove(end_idx);
                }
                if let Some(cancel_idx) = arena.cancelled_taps.iter().position(|(k, _)| *k == key) {
                    arena.cancelled_taps.swap_remove(cancel_idx);
                }
                let fresh = ScrollSlopTracker::begin(key, pos);
                if let Some((_, slot)) = arena.trackers.iter_mut().find(|(k, _)| *k == key) {
                    *slot = fresh;
                } else {
                    arena.trackers.push((key, fresh));
                }
                if arena.owner_of(key).is_none()
                    && let Some((scale_ratio, pan, focal)) = arena.pinch.update_finger(key, pos)
                {
                    gestures_out.write(TouchGestureMessage::Pinch {
                        scale_ratio,
                        pan_delta: Vec2::new(pan[0], pan[1]),
                        focal_point: Vec2::new(focal[0], focal[1]),
                    });
                }
            }
            TouchPhase::Moved => {
                if !ev.position.is_finite() {
                    continue;
                }
                if let Some((_, tracker)) = arena.trackers.iter_mut().find(|(k, _)| *k == key) {
                    if let Some((delta, vertical)) = tracker.track_drag_motion(pos, dt) {
                        gestures_out.write(TouchGestureMessage::DragMoved {
                            pointer: key,
                            position: ev.position,
                            delta: Vec2::new(delta[0], delta[1]),
                            vertical,
                        });
                    } else {
                        let prev_last = tracker.last_pos;
                        if !updated_this_frame.contains(&key) {
                            updated_this_frame.push(key);
                        }
                        let start_axis = match tracker.update(pos, dt) {
                            GestureDecision::VerticalDrag => Some(true),
                            GestureDecision::HorizontalDrag => Some(false),
                            _ => None,
                        };
                        if let Some(vertical) = start_axis {
                            gestures_out.write(TouchGestureMessage::DragStarted {
                                pointer: key,
                                vertical,
                            });
                            let initial_delta =
                                Vec2::new(pos[0] - prev_last[0], pos[1] - prev_last[1]);
                            if initial_delta.is_finite() && initial_delta.length_squared() > 0.0 {
                                gestures_out.write(TouchGestureMessage::DragMoved {
                                    pointer: key,
                                    position: ev.position,
                                    delta: initial_delta,
                                    vertical,
                                });
                            }
                        }
                    }
                }
                if arena.owner_of(key).is_some() {
                    if arena.pinch.finger_a.is_some_and(|(id, _)| id == key)
                        || arena.pinch.finger_b.is_some_and(|(id, _)| id == key)
                    {
                        arena.pinch.release_finger(key);
                    }
                } else if let Some((scale_ratio, pan, focal)) = arena.pinch.update_finger(key, pos)
                {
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
                    let start = Vec2::new(tracker.start_pos[0], tracker.start_pos[1]);
                    arena.ended_starts.push((key, start));
                    if let Some(axis) = tracker.active_axis {
                        arena.record_cancelled_tap(key);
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
                arena.record_cancelled_tap(key);
                if let Some(idx) = arena.trackers.iter().position(|(k, _)| *k == key) {
                    arena.trackers.swap_remove(idx);
                }
            }
        }
    }

    // Advance stationary holds for long-press detection (`450 ms`), avoiding idle change ticks
    // and skipping pointers started or moved this frame (preventing instant long-press on wake
    // from `0 Hz` sleep and double-ticking `dt` on sub-slop drift).
    if dt > 0.0 && !arena.as_ref().trackers.is_empty() {
        for (key, tracker) in &mut arena.trackers {
            if updated_this_frame.contains(key) {
                continue;
            }
            let last = tracker.last_pos;
            if matches!(tracker.update(last, dt), GestureDecision::LongPress) {
                gestures_out.write(TouchGestureMessage::LongPress {
                    pointer: *key,
                    position: Vec2::new(last[0], last[1]),
                });
                haptics.write(HapticRequest(HapticEvent::LightImpact));
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ActiveSwipeDismiss {
    pointer: PointerIdKey,
    target: Entity,
    start_pos: Vec2,
    last_pos: Vec2,
    vertical: bool,
    engaged: bool,
    horiz_sign: f32,
}

type SwipeDismissQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut SwipeDismissible,
        Option<&'static mut crate::animations::Presence>,
        Option<&'static mut crate::widgets::modern::BottomSheetState>,
        Option<&'static mut crate::widgets::modern::DrawerState>,
        (
            Option<&'static ComputedNode>,
            Option<&'static UiGlobalTransform>,
            Option<&'static mut UiTransform>,
            Option<&'static Node>,
            Option<&'static InheritedVisibility>,
        ),
    ),
>;

#[derive(bevy::ecs::system::SystemParam)]
struct SwipeDismissCtx<'w, 's> {
    arena: Option<ResMut<'w, TouchGestureArena>>,
    time: Option<Res<'w, Time<Real>>>,
    parents: Query<'w, 's, &'static ChildOf>,
    haptics: Option<MessageWriter<'w, HapticRequest>>,
}

fn is_swipe_target_open(
    pres: Option<&crate::animations::Presence>,
    sheet: Option<&crate::widgets::modern::BottomSheetState>,
    drawer: Option<&crate::widgets::modern::DrawerState>,
    node: Option<&Node>,
    vis: Option<&InheritedVisibility>,
) -> bool {
    if !is_touch_visible(node, vis) {
        return false;
    }
    if sheet.is_some_and(|s| !s.open) || drawer.is_some_and(|d| !d.open) {
        return false;
    }
    if pres.is_some_and(|p| !p.visible) {
        return false;
    }
    true
}

fn reset_swipe_dismiss_visual(
    swipe: &mut SwipeDismissible,
    ui_tf_opt: Option<Mut<'_, UiTransform>>,
) {
    swipe.state.offset_px = 0.0;
    swipe.state.velocity_px_per_sec = 0.0;
    if let Some(mut tf) = ui_tf_opt
        && tf.as_ref().translation != Val2::ZERO
    {
        tf.translation = Val2::ZERO;
    }
}

fn apply_swipe_dismiss_visual(
    swipe: &SwipeDismissible,
    horiz_sign: f32,
    ui_tf_opt: Option<Mut<'_, UiTransform>>,
) {
    let Some(mut tf) = ui_tf_opt else {
        return;
    };
    let next = if swipe.vertical {
        Val2::px(0.0, swipe.state.offset_px)
    } else {
        Val2::px(swipe.state.offset_px * horiz_sign, 0.0)
    };
    if tf.as_ref().translation != next {
        tf.translation = next;
    }
}

fn find_swipe_dismiss_target(
    pos: Vec2,
    dismissibles: &SwipeDismissQuery<'_, '_>,
    parents: &Query<'_, '_, &ChildOf>,
) -> Option<(Entity, bool)> {
    let mut best: Option<(usize, Entity, bool)> = None;
    for (ent, swipe, pres, sheet, drawer, (cn_opt, gt_opt, _, node_opt, vis_opt)) in dismissibles {
        if !is_swipe_target_open(pres, sheet, drawer, node_opt, vis_opt) {
            continue;
        }
        let hit = match (cn_opt, gt_opt) {
            (Some(cn), Some(gt)) => {
                logical_node_rect(cn, gt).is_none()
                    || logical_node_contains_with_slop(pos, cn, gt, MIN_TOUCH_TARGET_PX)
            }
            _ => true,
        };
        if !hit {
            continue;
        }
        let depth = ui_tree_depth(ent, parents);
        if best.is_none_or(|(d, _, _)| depth >= d) {
            best = Some((depth, ent, swipe.vertical));
        }
    }
    best.map(|(_, ent, vertical)| (ent, vertical))
}

fn handle_swipe_dismiss_gestures(
    mut touch_events: MessageReader<'_, '_, TouchInput>,
    mut ctx: SwipeDismissCtx<'_, '_>,
    mut active_swipe: Local<'_, Option<ActiveSwipeDismiss>>,
    mut dismissibles: SwipeDismissQuery<'_, '_>,
) {
    if touch_events.is_empty() {
        return;
    }
    let dt = ctx
        .time
        .as_deref()
        .map_or(1.0 / 60.0, Time::delta_secs)
        .max(0.0);

    for ev in touch_events.read() {
        if !ev.position.is_finite() {
            continue;
        }
        let key = PointerIdKey(ev.id);
        match ev.phase {
            TouchPhase::Started => {
                if active_swipe.is_some()
                    || ctx
                        .arena
                        .as_deref()
                        .is_some_and(|a| a.owner_of(key).is_some())
                {
                    continue;
                }
                if let Some((target, vertical)) =
                    find_swipe_dismiss_target(ev.position, &dismissibles, &ctx.parents)
                {
                    *active_swipe = Some(ActiveSwipeDismiss {
                        pointer: key,
                        target,
                        start_pos: ev.position,
                        last_pos: ev.position,
                        vertical,
                        engaged: false,
                        horiz_sign: 1.0,
                    });
                }
            }
            TouchPhase::Moved => {
                let Some(mut cur) = *active_swipe else {
                    continue;
                };
                if cur.pointer != key {
                    continue;
                }
                // Yield immediately if a child control (Slider, Fader, Encoder, XyPad) claimed the pointer.
                if ctx
                    .arena
                    .as_deref()
                    .is_some_and(|a| a.is_claimed_by_other(key, cur.target))
                {
                    if cur.engaged {
                        match dismissibles.get_mut(cur.target) {
                            Ok((_, mut swipe, _, _, _, (_, _, ui_tf, _, _))) => {
                                reset_swipe_dismiss_visual(&mut swipe, ui_tf);
                            }
                            Err(err) => {
                                tracing::debug!(
                                    "swipe dismiss target {:?} gone while yielding: {err}",
                                    cur.target
                                );
                            }
                        }
                    }
                    *active_swipe = None;
                    continue;
                }
                let Ok((_, mut swipe, _, _, _, (_, _, ui_tf, _, _))) =
                    dismissibles.get_mut(cur.target)
                else {
                    *active_swipe = None;
                    continue;
                };
                let step = ev.position - cur.last_pos;
                cur.last_pos = ev.position;

                if cur.engaged {
                    let axis_delta = if cur.vertical {
                        step.y
                    } else {
                        step.x * cur.horiz_sign
                    };
                    swipe.state.drag(axis_delta, dt);
                    apply_swipe_dismiss_visual(&swipe, cur.horiz_sign, ui_tf);
                } else {
                    let total = ev.position - cur.start_pos;
                    if total.length_squared() >= DEFAULT_TOUCH_SLOP_PX * DEFAULT_TOUCH_SLOP_PX {
                        let matches_axis = if cur.vertical {
                            total.y > 0.0 && total.y > total.x.abs() * 1.25
                        } else {
                            total.x.abs() > total.y.abs() * 1.25
                        };
                        if !matches_axis {
                            *active_swipe = None;
                            continue;
                        }
                        let claimed = ctx
                            .arena
                            .as_deref_mut()
                            .is_none_or(|a| a.claim_pointer(key, cur.target));
                        if !claimed {
                            *active_swipe = None;
                            continue;
                        }
                        cur.engaged = true;
                        cur.horiz_sign = if total.x < 0.0 { -1.0 } else { 1.0 };
                        let initial_axis = if cur.vertical { total.y } else { total.x.abs() };
                        swipe.state.offset_px = 0.0;
                        swipe.state.velocity_px_per_sec = 0.0;
                        swipe.state.drag(initial_axis, dt);
                        apply_swipe_dismiss_visual(&swipe, cur.horiz_sign, ui_tf);
                    }
                }
                *active_swipe = Some(cur);
            }
            TouchPhase::Ended => {
                let Some(cur) = *active_swipe else {
                    continue;
                };
                if cur.pointer != key {
                    continue;
                }
                *active_swipe = None;
                if !cur.engaged {
                    continue;
                }
                match dismissibles.get_mut(cur.target) {
                    Ok((_, mut swipe, pres_opt, sheet_opt, drawer_opt, (_, _, ui_tf, _, _))) => {
                        if swipe.state.should_dismiss() {
                            swipe.state.offset_px = swipe.state.travel_px;
                            apply_swipe_dismiss_visual(&swipe, cur.horiz_sign, ui_tf);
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
                            if let Some(ref mut hw) = ctx.haptics {
                                hw.write(HapticRequest(HapticEvent::Selection));
                            }
                        } else {
                            reset_swipe_dismiss_visual(&mut swipe, ui_tf);
                        }
                    }
                    Err(err) => {
                        tracing::debug!(
                            "swipe dismiss target {:?} gone on touch end: {err}",
                            cur.target
                        );
                    }
                }
            }
            TouchPhase::Canceled => {
                let Some(cur) = *active_swipe else {
                    continue;
                };
                if cur.pointer != key {
                    continue;
                }
                *active_swipe = None;
                if cur.engaged {
                    match dismissibles.get_mut(cur.target) {
                        Ok((_, mut swipe, _, _, _, (_, _, ui_tf, _, _))) => {
                            reset_swipe_dismiss_visual(&mut swipe, ui_tf);
                        }
                        Err(err) => {
                            tracing::debug!(
                                "swipe dismiss target {:?} gone on touch cancel: {err}",
                                cur.target
                            );
                        }
                    }
                }
            }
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
