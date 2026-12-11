//! Interactive dual-thumb `[low, high]` [`RangeSlider`] with unified mouse, direct multi-touch
//! (`TouchGestureArena` axis-lock capture + double-tap reset), and keyboard ergonomics.

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::{
        ButtonState,
        keyboard::{KeyCode, KeyboardInput},
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
    ui::RelativeCursorPosition,
};
use bevy_picking::prelude::{PointerDrag, PointerDragEnd, PointerPress, PointerRelease};
use vut_core::{DragAxis, MIN_TOUCH_TARGET_PX, PointerIdKey, TextRole};

use crate::{
    accessibility::{A11yNode, A11yRole},
    environment::VutEnvironment,
    focus::{
        FocusAxisCapture, FocusManager, next_auto_tab_index, reveal_focus_visible,
        set_focus_from_pointer,
    },
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::{
        HapticRequest, TouchGestureArena, TouchTargetMinimum, is_touch_visible,
        window_node_contains_with_slop, window_node_rect,
    },
    widget::Widget,
    widgets::UserManipulating,
};

const RANGE_HIT_HEIGHT_PX: f32 = 24.0;
const RANGE_TRACK_HEIGHT_PX: f32 = 5.0;
const RANGE_THUMB_DIAMETER_PX: f32 = 14.0;
const RANGE_THUMB_HALF_PX: f32 = RANGE_THUMB_DIAMETER_PX * 0.5;
const RANGE_THUMB_ACTIVE_SCALE: f32 = 1.28;
const RANGE_DOUBLE_TAP_SECS: f32 = 0.30;
const RANGE_KEY_COARSE_STEP: f32 = 0.02;
const RANGE_KEY_FINE_STEP: f32 = 0.002;
const RANGE_AXIS_SLOP_PX: f32 = 8.0;

/// Dual-thumb `[low, high]` range slider state.
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeSliderState {
    /// Minimum range bound.
    pub min: f32,
    /// Maximum range bound.
    pub max: f32,
    /// Lower selected bound.
    pub low: f32,
    /// Upper selected bound.
    pub high: f32,
}

/// Internal interaction runtime state (thumb lock, multi-touch capture, double-tap reset) for [`RangeSlider`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeSliderRuntime {
    pub(crate) default_low: f32,
    pub(crate) default_high: f32,
    pub(crate) bind: Option<Entity>,
    pub(crate) active_high: Option<bool>,
    pub(crate) keyboard_high: bool,
    pub(crate) active_touch: Option<u64>,
    pub(crate) touch_origin: Vec2,
    pub(crate) touch_committed: bool,
    pub(crate) last_tap_secs: Option<f32>,
}

/// Marker linking a range slider interactive track to its owning [`RangeSliderState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeTrackMarker(pub Entity);

/// Marker linking a range slider fill bar to its owning [`RangeSliderState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeFillMarker(pub Entity);

/// Marker linking a range slider tabular readout to its owning [`RangeSliderState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeReadoutMarker(pub Entity);

/// Marker linking a range-slider thumb handle (`is_high = false` low, `true` high) to its owner.
#[derive(Component, Debug, Clone, Copy)]
pub struct RangeThumbMarker {
    /// Owning [`RangeSlider`] entity.
    pub owner: Entity,
    /// `false` = lower bound thumb, `true` = upper bound thumb.
    pub is_high: bool,
}

/// Dual-thumb `[low, high]` range slider with tabular numeric range display, direct touch drag,
/// double-tap reset, and keyboard precision stepping.
#[derive(Debug)]
pub struct RangeSlider {
    /// Label text.
    pub label: String,
    /// Minimum bound.
    pub min: f32,
    /// Maximum bound.
    pub max: f32,
    /// Initial lower value.
    pub low: f32,
    /// Initial upper value.
    pub high: f32,
    /// Optional default `[low, high]` restored on double-tap.
    pub default_range: Option<(f32, f32)>,
    /// Optional bound `Signal<(f32, f32)>`.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl RangeSlider {
    /// Creates a dual-thumb range slider.
    #[must_use]
    pub fn new(label: impl Into<String>, min: f32, max: f32, low: f32, high: f32) -> Self {
        let (lo_b, hi_b) = if min <= max { (min, max) } else { (max, min) };
        let l = low.clamp(lo_b, hi_b);
        let h = high.clamp(l, hi_b);
        Self {
            label: label.into(),
            min: lo_b,
            max: hi_b,
            low: l,
            high: h,
            default_range: None,
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Overrides the default `[low, high]` range restored on double-tap.
    #[must_use]
    pub const fn default_range(mut self, low: f32, high: f32) -> Self {
        let l = low.clamp(self.min, self.max);
        let h = high.clamp(l, self.max);
        self.default_range = Some((l, h));
        self
    }

    /// Binds `[low, high]` to a reactive `Signal<(f32, f32)>`.
    #[must_use]
    pub const fn bind(mut self, sig: Entity) -> Self {
        self.bind = Some(sig);
        self
    }
}

impl HasModifier for RangeSlider {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[inline]
fn pick_nearest_thumb(st: &RangeSliderState, val: f32) -> bool {
    let d_lo = (val - st.low).abs();
    let d_hi = (val - st.high).abs();
    if (d_lo - d_hi).abs() <= 1.0e-5 {
        val > st.high
    } else {
        d_hi < d_lo
    }
}

fn commit_range_bounds(
    st: &mut Mut<'_, RangeSliderState>,
    new_low: f32,
    new_high: f32,
    bind: Option<Entity>,
    a11y_opt: Option<&mut A11yNode>,
    commands: &mut Commands<'_, '_>,
) -> bool {
    let clamped_lo = new_low.clamp(st.min, st.max);
    let clamped_hi = new_high.clamp(clamped_lo, st.max);
    let changed = st.as_ref().low.to_bits() != clamped_lo.to_bits()
        || st.as_ref().high.to_bits() != clamped_hi.to_bits();
    if changed {
        st.low = clamped_lo;
        st.high = clamped_hi;
        if let Some(a11y) = a11y_opt {
            use core::fmt::Write as _;

            a11y.value_now = Some(clamped_lo);
            let mut stack = crate::widgets::StackFmt::<64>::new();
            let text_val = match write!(&mut stack, "{clamped_lo:.0} - {clamped_hi:.0}") {
                Ok(()) => Some(stack.as_str()),
                Err(err) => {
                    tracing::trace!("StackFmt overflow for RangeSlider a11y: {err}");
                    None
                }
            };
            if let Some(s) = text_val {
                if a11y.value.as_deref() != Some(s) {
                    match a11y.value.as_mut() {
                        Some(existing) => {
                            existing.clear();
                            existing.push_str(s);
                        }
                        None => a11y.value = Some(String::from(s)),
                    }
                }
            } else {
                a11y.value = Some(format!("{clamped_lo:.0} - {clamped_hi:.0}"));
            }
        }
        if let Some(sig) = bind {
            commands.set_signal(sig, (clamped_lo, clamped_hi));
        }
    }
    changed
}

fn apply_fraction_to_thumb(
    st: &mut Mut<'_, RangeSliderState>,
    rt: &mut Mut<'_, RangeSliderRuntime>,
    fraction: f32,
    lock_fresh: bool,
    a11y_opt: Option<&mut A11yNode>,
    commands: &mut Commands<'_, '_>,
) {
    let t = fraction.clamp(0.0, 1.0);
    let val = st.min + t * (st.max - st.min);
    let is_high = match rt.active_high {
        Some(locked) if !lock_fresh => locked,
        _ => {
            let chosen = pick_nearest_thumb(st, val);
            rt.active_high = Some(chosen);
            rt.keyboard_high = chosen;
            chosen
        }
    };
    let (next_lo, next_hi) = if is_high {
        (st.low, val.max(st.low))
    } else {
        (val.min(st.high), st.high)
    };
    commit_range_bounds(st, next_lo, next_hi, rt.bind, a11y_opt, commands);
}

fn resolve_track_fraction(
    track_ent: Entity,
    pointer_pos: Vec2,
    ui_scale: Option<&UiScale>,
    rel_q: &Query<'_, '_, &RelativeCursorPosition>,
    geom_q: &Query<'_, '_, (&ComputedNode, &UiGlobalTransform)>,
) -> Option<f32> {
    if pointer_pos.x.is_finite()
        && let Some((tl, sz)) = match geom_q.get(track_ent) {
            Ok((comp, ugt)) => window_node_rect(comp, ugt, ui_scale),
            Err(err) => {
                tracing::trace!("RangeSlider track {track_ent:?} missing layout geometry: {err}");
                None
            }
        }
    {
        return Some(((pointer_pos.x - tl.x) / sz.x.max(1.0)).clamp(0.0, 1.0));
    }
    let rel = match rel_q.get(track_ent) {
        Ok(r) => r,
        Err(err) => {
            tracing::trace!("RangeSlider track {track_ent:?} missing cursor pos: {err}");
            return None;
        }
    };
    rel.normalized
        .filter(|n| n.x.is_finite())
        .map(|n| (n.x + 0.5).clamp(0.0, 1.0))
}

fn spawn_range_thumb(
    rail: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    left_pct: f32,
    is_high: bool,
) {
    rail.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(left_pct),
            top: Val::Percent(50.0),
            width: Val::Px(RANGE_THUMB_DIAMETER_PX),
            height: Val::Px(RANGE_THUMB_DIAMETER_PX),
            margin: UiRect {
                left: Val::Px(-RANGE_THUMB_HALF_PX),
                top: Val::Px(-RANGE_THUMB_HALF_PX),
                ..UiRect::ZERO
            },
            ..default()
        },
        UiTransform::IDENTITY,
        RangeThumbMarker { owner, is_high },
        ThemedStyle {
            surface: Some(SurfaceRole::Primary),
            radius: Some(RadiusRole::Full),
            elevation: Some(1),
            force_borderless: true,
            ..default()
        },
        Pickable::IGNORE,
    ));
}

type RangeOwnerMutQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut RangeSliderState,
        &'static mut RangeSliderRuntime,
        Option<&'static mut A11yNode>,
    ),
>;

fn attach_range_track_observers(
    p: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    track_ent: Entity,
) {
    p.commands().entity(track_ent).observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              rel_q: Query<'_, '_, &RelativeCursorPosition>,
              geom_q: Query<'_, '_, (&ComputedNode, &UiGlobalTransform)>,
              ui_scale: Option<Res<'_, UiScale>>,
              time: Option<Res<'_, Time>>,
              focus_mgr: Option<ResMut<'_, FocusManager>>,
              mut st_q: RangeOwnerMutQuery<'_, '_>,
              mut commands: Commands<'_, '_>| {
            if trigger.button != PointerButton::Primary {
                return;
            }
            trigger.propagate(false);
            if let Some(mut fm) = focus_mgr {
                set_focus_from_pointer(&mut fm, &mut commands, owner);
            }
            let Ok((mut st, mut rt, mut a11y)) = st_q.get_mut(owner) else {
                return;
            };
            if let Some(now) = time
                .as_deref()
                .map(Time::elapsed_secs)
                .filter(|t| t.is_finite())
            {
                if rt.last_tap_secs.is_some_and(|prev| {
                    (now - prev) >= 0.0 && (now - prev) <= RANGE_DOUBLE_TAP_SECS
                }) {
                    rt.last_tap_secs = None;
                    rt.active_high = None;
                    let (d_lo, d_hi, bind) = (rt.default_low, rt.default_high, rt.bind);
                    commit_range_bounds(
                        &mut st,
                        d_lo,
                        d_hi,
                        bind,
                        a11y.as_deref_mut(),
                        &mut commands,
                    );
                    return;
                }
                rt.last_tap_secs = Some(now);
            }
            if let Some(t) = resolve_track_fraction(
                track_ent,
                trigger.pointer.position,
                ui_scale.as_deref(),
                &rel_q,
                &geom_q,
            ) {
                apply_fraction_to_thumb(
                    &mut st,
                    &mut rt,
                    t,
                    true,
                    a11y.as_deref_mut(),
                    &mut commands,
                );
            }
        },
    );
    p.commands().entity(track_ent).observe(
        move |mut trigger: On<'_, '_, PointerDrag>,
              rel_q: Query<'_, '_, &RelativeCursorPosition>,
              geom_q: Query<'_, '_, (&ComputedNode, &UiGlobalTransform)>,
              ui_scale: Option<Res<'_, UiScale>>,
              mut st_q: RangeOwnerMutQuery<'_, '_>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            if let Ok((mut st, mut rt, mut a11y)) = st_q.get_mut(owner)
                && let Some(t) = resolve_track_fraction(
                    track_ent,
                    trigger.pointer.position,
                    ui_scale.as_deref(),
                    &rel_q,
                    &geom_q,
                )
            {
                apply_fraction_to_thumb(
                    &mut st,
                    &mut rt,
                    t,
                    false,
                    a11y.as_deref_mut(),
                    &mut commands,
                );
            }
        },
    );
    p.commands().entity(track_ent).observe(
        move |_: On<'_, '_, PointerRelease>, mut rt_q: Query<'_, '_, &mut RangeSliderRuntime>| {
            if let Ok(mut rt) = rt_q.get_mut(owner)
                && rt.as_ref().active_high.is_some()
                && rt.as_ref().active_touch.is_none()
            {
                rt.active_high = None;
            }
        },
    );
    p.commands().entity(track_ent).observe(
        move |_: On<'_, '_, PointerDragEnd>, mut rt_q: Query<'_, '_, &mut RangeSliderRuntime>| {
            if let Ok(mut rt) = rt_q.get_mut(owner)
                && rt.as_ref().active_high.is_some()
                && rt.as_ref().active_touch.is_none()
            {
                rt.active_high = None;
            }
        },
    );
}

fn spawn_range_track(
    p: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    start_pct: f32,
    end_pct: f32,
    width_pct: f32,
) {
    let track_ent = p
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(RANGE_HIT_HEIGHT_PX),
                align_items: AlignItems::Center,
                position_type: PositionType::Relative,
                ..default()
            },
            RangeTrackMarker(owner),
            RelativeCursorPosition::default(),
            TouchTargetMinimum {
                pointer_min: Vec2::new(120.0, RANGE_HIT_HEIGHT_PX),
                touch_min: Vec2::new(120.0, MIN_TOUCH_TARGET_PX),
            },
        ))
        .with_children(|hit| {
            hit.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(RANGE_TRACK_HEIGHT_PX),
                    position_type: PositionType::Relative,
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Sunken),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|rail| {
                rail.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(start_pct),
                        top: Val::Px(0.0),
                        width: Val::Percent(width_pct),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    RangeFillMarker(owner),
                    ThemedStyle {
                        surface: Some(SurfaceRole::Primary),
                        radius: Some(RadiusRole::Full),
                        force_borderless: true,
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
                spawn_range_thumb(rail, owner, start_pct, false);
                spawn_range_thumb(rail, owner, end_pct, true);
            });
        })
        .id();

    attach_range_track_observers(p, owner, track_ent);
}

impl Widget for RangeSlider {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let span = (self.max - self.min).max(f32::EPSILON);
        let start_pct = ((self.low - self.min) / span * 100.0).clamp(0.0, 100.0);
        let end_pct = ((self.high - self.min) / span * 100.0).clamp(start_pct, 100.0);
        let width_pct = (end_pct - start_pct).max(0.0);
        let init_text = format!("{:.0} - {:.0}", self.low, self.high);
        let (def_lo, def_hi) = self.default_range.unwrap_or((self.low, self.high));
        let bind_sig = self.bind;
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                row_gap: Val::Rem(0.35),
                ..default()
            },
            RangeSliderState {
                min: self.min,
                max: self.max,
                low: self.low,
                high: self.high,
            },
            RangeSliderRuntime {
                default_low: def_lo,
                default_high: def_hi,
                bind: bind_sig,
                active_high: None,
                keyboard_high: false,
                active_touch: None,
                touch_origin: Vec2::ZERO,
                touch_committed: false,
                last_tap_secs: None,
            },
            FocusAxisCapture::Horizontal,
            A11yNode::new(A11yRole::Slider)
                .label(self.label.clone())
                .value(init_text.clone())
                .range(self.min, self.max, self.low),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);
        let owner = cmd.id();

        cmd.with_children(|p| {
            p.spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                width: Val::Percent(100.0),
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new(self.label),
                    ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                    Pickable::IGNORE,
                ));
                hdr.spawn((
                    Text::new(init_text),
                    RangeReadoutMarker(owner),
                    ThemedStyle::text(TextRole::Numeric, InkRole::OnSurface),
                    Pickable::IGNORE,
                ));
            });

            spawn_range_track(p, owner, start_pct, end_pct, width_pct);
        });

        if let Some(sig) = bind_sig {
            cmd.commands().observe_signal_scoped(
                sig,
                owner,
                move |trigger: On<'_, '_, OnChange<(f32, f32)>>,
                      mut q: Query<'_, '_, (&mut RangeSliderState, Option<&mut A11yNode>)>,
                      mut commands: Commands<'_, '_>| {
                    if let Ok((mut st, mut a11y)) = q.get_mut(owner) {
                        commit_range_bounds(
                            &mut st,
                            trigger.new_value.0,
                            trigger.new_value.1,
                            None,
                            a11y.as_deref_mut(),
                            &mut commands,
                        );
                    }
                },
            );
        }

        owner
    }
}

type RangeTrackQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static RangeTrackMarker,
        &'static ComputedNode,
        &'static UiGlobalTransform,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

#[derive(bevy::ecs::system::SystemParam)]
pub struct RangeSliderTouchEnv<'w, 's> {
    arena: Option<ResMut<'w, TouchGestureArena>>,
    time: Option<Res<'w, Time>>,
    ui_scale: Option<Res<'w, UiScale>>,
    focus_mgr: Option<ResMut<'w, FocusManager>>,
    haptics: Option<MessageWriter<'w, HapticRequest>>,
    commands: Commands<'w, 's>,
}

impl core::fmt::Debug for RangeSliderTouchEnv<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RangeSliderTouchEnv")
            .finish_non_exhaustive()
    }
}

/// Captures horizontal finger drags, single-tap jumps, and double-tap resets on [`RangeSlider`],
/// yielding vertical scrolls cleanly to parent [`ScrollView`](crate::widgets::scroll_view::ScrollView)s.
pub fn handle_range_slider_touch_capture(
    mut touch_events: MessageReader<'_, '_, TouchInput>,
    mut env: RangeSliderTouchEnv<'_, '_>,
    tracks: RangeTrackQuery<'_, '_>,
    mut sliders: RangeOwnerMutQuery<'_, '_>,
) {
    if touch_events.is_empty() {
        return;
    }
    let now = env
        .time
        .as_deref()
        .map(Time::elapsed_secs)
        .filter(|t| t.is_finite());

    for ev in touch_events.read() {
        let pos = ev.position;
        if !pos.is_finite() {
            continue;
        }
        let key = PointerIdKey(ev.id);
        match ev.phase {
            TouchPhase::Started => {
                if env
                    .arena
                    .as_deref()
                    .is_some_and(|ar| ar.owner_of(key).is_some())
                {
                    continue;
                }
                let us = env.ui_scale.as_deref();
                let best = tracks
                    .iter()
                    .filter(|(_, c, gt, n, v)| {
                        is_touch_visible(*n, *v)
                            && window_node_contains_with_slop(pos, c, gt, us, MIN_TOUCH_TARGET_PX)
                    })
                    .filter_map(|(m, c, gt, _, _)| {
                        let (tl, sz) = window_node_rect(c, gt, us)?;
                        Some((m.0, (pos.y - (tl.y + sz.y * 0.5)).abs()))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((owner, _)) = best
                    && let Ok((_, mut rt, _)) = sliders.get_mut(owner)
                    && rt.active_touch.is_none()
                {
                    rt.active_touch = Some(ev.id);
                    rt.touch_origin = pos;
                    rt.touch_committed = false;
                    rt.active_high = None;
                }
            }
            TouchPhase::Moved => {
                for (marker, comp, ugt, _, _) in &tracks {
                    let owner = marker.0;
                    let Ok((mut st, mut rt, mut a11y)) = sliders.get_mut(owner) else {
                        continue;
                    };
                    if rt.active_touch != Some(ev.id) {
                        continue;
                    }
                    let Some((tl, sz)) = window_node_rect(comp, ugt, env.ui_scale.as_deref())
                    else {
                        break;
                    };
                    if env
                        .arena
                        .as_deref()
                        .is_some_and(|ar| ar.is_claimed_by_other(key, owner))
                    {
                        rt.active_touch = None;
                        rt.active_high = None;
                        break;
                    }
                    if !rt.touch_committed {
                        let d = pos - rt.touch_origin;
                        let axis = env.arena.as_deref().and_then(|ar| ar.active_axis(key));
                        if matches!(axis, Some(DragAxis::Vertical))
                            || (d.y.abs() >= RANGE_AXIS_SLOP_PX && d.y.abs() > d.x.abs())
                        {
                            rt.active_touch = None;
                            rt.active_high = None;
                            break;
                        }
                        if matches!(axis, Some(DragAxis::Horizontal))
                            || (d.x.abs() >= RANGE_AXIS_SLOP_PX && d.x.abs() >= d.y.abs())
                        {
                            if let Some(ar) = env.arena.as_deref_mut()
                                && !ar.claim_pointer(key, owner)
                            {
                                rt.active_touch = None;
                                break;
                            }
                            rt.touch_committed = true;
                            env.commands.entity(owner).try_insert(UserManipulating);
                            if let Some(fm) = env.focus_mgr.as_deref_mut() {
                                set_focus_from_pointer(fm, &mut env.commands, owner);
                            }
                            let init_t =
                                ((rt.touch_origin.x - tl.x) / sz.x.max(1.0)).clamp(0.0, 1.0);
                            apply_fraction_to_thumb(
                                &mut st,
                                &mut rt,
                                init_t,
                                true,
                                a11y.as_deref_mut(),
                                &mut env.commands,
                            );
                        }
                    }
                    if rt.touch_committed {
                        let t = ((pos.x - tl.x) / sz.x.max(1.0)).clamp(0.0, 1.0);
                        apply_fraction_to_thumb(
                            &mut st,
                            &mut rt,
                            t,
                            false,
                            a11y.as_deref_mut(),
                            &mut env.commands,
                        );
                    }
                    break;
                }
            }
            TouchPhase::Ended => {
                for (marker, comp, ugt, _, _) in &tracks {
                    let owner = marker.0;
                    let Ok((mut st, mut rt, mut a11y)) = sliders.get_mut(owner) else {
                        continue;
                    };
                    if rt.active_touch != Some(ev.id) {
                        continue;
                    }
                    // Leave any `TouchGestureArena` claim intact through the remainder of this
                    // `Update` tick so sibling `ScrollView`/`Carousel` `DragEnded` readers suppress
                    // flick momentum; `process_multi_touch_gestures` reclaims it next `PreUpdate`.
                    let was_committed = rt.touch_committed;
                    let origin = rt.touch_origin;
                    rt.active_touch = None;
                    rt.touch_committed = false;
                    rt.active_high = None;
                    if was_committed {
                        env.commands.entity(owner).try_remove::<UserManipulating>();
                    }
                    if !was_committed
                        && (pos - origin).length() < RANGE_AXIS_SLOP_PX
                        && !env
                            .arena
                            .as_deref()
                            .is_some_and(|ar| ar.is_claimed_by_other(key, owner))
                        && let Some((tl, sz)) = window_node_rect(comp, ugt, env.ui_scale.as_deref())
                    {
                        if let Some(fm) = env.focus_mgr.as_deref_mut() {
                            set_focus_from_pointer(fm, &mut env.commands, owner);
                        }
                        if let Some(ts) = now {
                            if rt.last_tap_secs.is_some_and(|prev| {
                                (ts - prev) >= 0.0 && (ts - prev) <= RANGE_DOUBLE_TAP_SECS
                            }) {
                                rt.last_tap_secs = None;
                                let (d_lo, d_hi, bind) = (rt.default_low, rt.default_high, rt.bind);
                                if commit_range_bounds(
                                    &mut st,
                                    d_lo,
                                    d_hi,
                                    bind,
                                    a11y.as_deref_mut(),
                                    &mut env.commands,
                                ) && let Some(ref mut hw) = env.haptics
                                {
                                    hw.write(HapticRequest(vut_core::HapticEvent::DetentSnap));
                                }
                                break;
                            }
                            rt.last_tap_secs = Some(ts);
                        }
                        let t = ((pos.x - tl.x) / sz.x.max(1.0)).clamp(0.0, 1.0);
                        apply_fraction_to_thumb(
                            &mut st,
                            &mut rt,
                            t,
                            true,
                            a11y.as_deref_mut(),
                            &mut env.commands,
                        );
                        if let Some(ref mut hw) = env.haptics {
                            hw.write(HapticRequest(vut_core::HapticEvent::Selection));
                        }
                        rt.active_high = None;
                    }
                    break;
                }
            }
            TouchPhase::Canceled => {
                for (marker, _, _, _, _) in &tracks {
                    if let Ok((_, mut rt, _)) = sliders.get_mut(marker.0)
                        && rt.active_touch == Some(ev.id)
                    {
                        let was_committed = rt.touch_committed;
                        rt.active_touch = None;
                        rt.touch_committed = false;
                        rt.active_high = None;
                        if was_committed {
                            env.commands
                                .entity(marker.0)
                                .try_remove::<UserManipulating>();
                        }
                        if let Some(ar) = env.arena.as_deref_mut() {
                            ar.release_pointer(key, marker.0);
                        }
                        break;
                    }
                }
            }
        }
    }
}

/// Steps the active thumb of a focused [`RangeSlider`] on `ArrowLeft`/`ArrowRight` (including OS
/// key-repeat and `Shift` fine precision), `Home`/`End`, and switches thumbs on `PageDown`/`PageUp`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_range_slider_keyboard(
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    keys: Option<Res<'_, ButtonInput<KeyCode>>>,
    mut focus_mgr: Option<ResMut<'_, FocusManager>>,
    mut sliders: RangeOwnerMutQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let Some(focused) = focus_mgr.as_deref().and_then(|fm| fm.focused_entity) else {
        key_events.clear();
        return;
    };
    let Ok((mut st, mut rt, mut a11y)) = sliders.get_mut(focused) else {
        key_events.clear();
        return;
    };
    let shift = keys
        .as_deref()
        .is_some_and(|kb| kb.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]));
    let delta = (st.max - st.min)
        * if shift {
            RANGE_KEY_FINE_STEP
        } else {
            RANGE_KEY_COARSE_STEP
        };

    for ev in key_events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        let mut handled = true;
        let (mut next_lo, mut next_hi) = (st.low, st.high);
        match ev.key_code {
            KeyCode::ArrowLeft => {
                if rt.keyboard_high {
                    next_hi = (st.high - delta).max(st.low);
                } else {
                    next_lo = (st.low - delta).max(st.min);
                }
            }
            KeyCode::ArrowRight => {
                if rt.keyboard_high {
                    next_hi = (st.high + delta).min(st.max);
                } else {
                    next_lo = (st.low + delta).min(st.high);
                }
            }
            KeyCode::Home => {
                if rt.keyboard_high {
                    next_hi = st.low;
                } else {
                    next_lo = st.min;
                }
            }
            KeyCode::End => {
                if rt.keyboard_high {
                    next_hi = st.max;
                } else {
                    next_lo = st.high;
                }
            }
            KeyCode::PageUp => rt.keyboard_high = true,
            KeyCode::PageDown => rt.keyboard_high = false,
            _ => handled = false,
        }
        if handled {
            if let Some(fm) = focus_mgr.as_deref_mut() {
                reveal_focus_visible(fm);
            }
            let bind = rt.bind;
            commit_range_bounds(
                &mut st,
                next_lo,
                next_hi,
                bind,
                a11y.as_deref_mut(),
                &mut commands,
            );
        }
    }
}

type RangeThumbSyncQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static RangeThumbMarker,
        &'static mut Node,
        Option<&'static mut UiTransform>,
    ),
    Without<RangeFillMarker>,
>;

type RangeDirtyFilter = Or<(Changed<RangeSliderState>, Changed<RangeSliderRuntime>)>;

/// Syncs [`RangeSlider`] fill bars, dual thumbs (including GPU active-drag scale), and readouts.
pub fn sync_range_slider_visuals(
    changed: Query<'_, '_, Entity, RangeDirtyFilter>,
    states: Query<'_, '_, (&RangeSliderState, Option<&RangeSliderRuntime>)>,
    mut fills: Query<'_, '_, (&RangeFillMarker, &mut Node), Without<RangeThumbMarker>>,
    mut thumbs: RangeThumbSyncQuery<'_, '_>,
    mut readouts: Query<'_, '_, (&RangeReadoutMarker, &mut Text)>,
) {
    if changed.is_empty() {
        return;
    }
    for (m, mut node) in &mut fills {
        if changed.contains(m.0)
            && let Ok((st, _)) = states.get(m.0)
        {
            let span = (st.max - st.min).max(f32::EPSILON);
            let start_pct = ((st.low - st.min) / span * 100.0).clamp(0.0, 100.0);
            let width_pct = ((st.high - st.low) / span * 100.0).clamp(0.0, 100.0 - start_pct);
            let next_left = Val::Percent(start_pct);
            let next_width = Val::Percent(width_pct);
            if node.as_ref().left != next_left {
                node.left = next_left;
            }
            if node.as_ref().width != next_width {
                node.width = next_width;
            }
        }
    }
    for (thumb, mut node, tf_opt) in &mut thumbs {
        if changed.contains(thumb.owner)
            && let Ok((st, rt_opt)) = states.get(thumb.owner)
        {
            let span = (st.max - st.min).max(f32::EPSILON);
            let val = if thumb.is_high { st.high } else { st.low };
            let next_left = Val::Percent(((val - st.min) / span * 100.0).clamp(0.0, 100.0));
            if node.as_ref().left != next_left {
                node.left = next_left;
            }
            if let Some(mut tf) = tf_opt {
                let active = rt_opt
                    .and_then(|rt| rt.active_high)
                    .is_some_and(|h| h == thumb.is_high);
                let target_scale = Vec2::splat(if active {
                    RANGE_THUMB_ACTIVE_SCALE
                } else {
                    1.0
                });
                if tf.as_ref().scale != target_scale {
                    tf.scale = target_scale;
                }
            }
        }
    }
    for (m, mut txt) in &mut readouts {
        if changed.contains(m.0)
            && let Ok((st, _)) = states.get(m.0)
        {
            use core::fmt::Write as _;

            let mut stack = crate::widgets::StackFmt::<64>::new();
            match write!(&mut stack, "{:.0} - {:.0}", st.low, st.high) {
                Ok(()) => {
                    crate::widgets::sync_text_in_place(&mut txt, stack.as_str());
                }
                Err(err) => {
                    tracing::trace!("StackFmt overflow for RangeSlider readout: {err}");
                    let heap = format!("{:.0} - {:.0}", st.low, st.high);
                    crate::widgets::sync_text_in_place(&mut txt, heap.as_str());
                }
            }
        }
    }
}
