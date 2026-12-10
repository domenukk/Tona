//! Multi-touch mobile game controls: [`VirtualJoystick`] and [`TouchActionButton`].

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::touch::{TouchInput, TouchPhase},
    prelude::*,
};
use bevy_picking::prelude::{PointerClick, PointerPress, PointerRelease};
use vut_core::{
    A11yRole, HapticEvent, IconGlyph, MIN_TOUCH_TARGET_PX, PointerIdKey, TextRole,
    ThumbstickConfig, solve_thumbstick_input,
};

use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusActivate, next_auto_tab_index},
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    surfaces::VutIconSurface,
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::{HapticRequest, TouchGestureArena, TouchTargetMinimum, is_touch_visible},
    widget::Widget,
};

const ACTION_BUTTON_MIN_PX: f32 = 56.0;
const JOYSTICK_KNOB_RATIO: f32 = 0.42;
const JOYSTICK_RING_BG: Color = Color::srgba(0.035, 0.048, 0.078, 0.56);
const JOYSTICK_RING_BORDER: Color = Color::srgba(0.86, 0.92, 1.0, 0.24);
const JOYSTICK_INNER_GUIDE_BORDER: Color = Color::srgba(0.86, 0.92, 1.0, 0.14);
const JOYSTICK_KNOB_BG: Color = Color::srgba(0.08, 0.12, 0.18, 0.88);
const JOYSTICK_TICK_TINT: Color = Color::srgba(1.0, 1.0, 1.0, 0.36);
const ACTION_DISC_BG: Color = Color::srgba(0.040, 0.052, 0.082, 0.82);

/// Origin anchoring behavior for [`VirtualJoystick`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VirtualJoystickMode {
    /// Fixed anchor centered on the joystick ring.
    #[default]
    Fixed,
    /// Dynamically re-centers on the initial touch-down location within its zone.
    Floating,
}

/// Message emitted whenever a [`VirtualJoystick`]'s normalized axis changes.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct VirtualJoystickMoved {
    /// Joystick entity.
    pub joystick: Entity,
    /// Normalized game axis `[-1.0, 1.0]` (`+y` = up).
    pub axis: Vec2,
    /// Rescaled radial magnitude `0.0..=1.0`.
    pub magnitude: f32,
}

/// Live multi-touch state for [`VirtualJoystick`].
#[derive(Component, Debug, Clone, Copy)]
pub struct VirtualJoystickState {
    /// Anchor mode (`Fixed` or `Floating`).
    pub mode: VirtualJoystickMode,
    /// Radius and radial deadzone configuration.
    pub config: ThumbstickConfig,
    /// Currently captured touch finger ID (independent of other active buttons).
    pub active_pointer: Option<PointerIdKey>,
    /// Capture origin in viewport logical pixels.
    pub origin_px: Vec2,
    /// Solved normalized axis (`+y` = up).
    pub axis: Vec2,
    /// Visual knob offset in logical pixels (`+y` = down).
    pub knob_offset_px: Vec2,
    /// Rescaled magnitude `0.0..=1.0`.
    pub magnitude: f32,
    /// Optional bound `Signal<Vec2>`.
    pub bind: Option<Entity>,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct VirtualJoystickKnob {
    pub joystick: Entity,
}

/// Multi-touch virtual thumbstick supporting simultaneous action buttons, radial deadzone
/// rescaling (`vut_core::solve_thumbstick_input`), and fixed or floating origin modes.
#[derive(Debug)]
pub struct VirtualJoystick {
    /// Accessible control label.
    pub label: String,
    /// Fixed or floating origin mode.
    pub mode: VirtualJoystickMode,
    /// Outer travel radius & deadzone config.
    pub config: ThumbstickConfig,
    /// Optional bound `Signal<Vec2>`.
    pub bind: Option<Entity>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl VirtualJoystick {
    /// Creates a new fixed virtual thumbstick (`56 dp` radius, `0.14` deadzone).
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            mode: VirtualJoystickMode::Fixed,
            config: ThumbstickConfig::default(),
            bind: None,
            modifier: Modifier::new(),
        }
    }

    /// Selects fixed or floating origin mode.
    #[must_use]
    pub const fn mode(mut self, mode: VirtualJoystickMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets outer travel radius in logical px and normalized deadzone `0.0..0.9`.
    #[must_use]
    pub const fn config(mut self, radius_px: f32, deadzone: f32) -> Self {
        self.config = ThumbstickConfig {
            radius_px: radius_px.max(24.0),
            deadzone: deadzone.clamp(0.0, 0.9),
        };
        self
    }

    /// Binds output axis to a `Signal<Vec2>`.
    #[must_use]
    pub const fn bind(mut self, signal: Entity) -> Self {
        self.bind = Some(signal);
        self
    }
}

impl HasModifier for VirtualJoystick {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for VirtualJoystick {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let diameter = self.config.radius_px * 2.0;
        let knob_diam = (diameter * JOYSTICK_KNOB_RATIO).max(36.0);
        let guide_diam = (diameter * 0.62).round();
        let mut cmd = parent.spawn((
            Node {
                width: Val::Px(diameter),
                height: Val::Px(diameter),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(JOYSTICK_RING_BG),
            BorderColor::all(JOYSTICK_RING_BORDER),
            VirtualJoystickState {
                mode: self.mode,
                config: self.config,
                active_pointer: None,
                origin_px: Vec2::ZERO,
                axis: Vec2::ZERO,
                knob_offset_px: Vec2::ZERO,
                magnitude: 0.0,
                bind: self.bind,
            },
            A11yNode::new(A11yRole::Group).label(self.label),
        ));
        self.modifier.apply(&mut cmd);
        let joystick = cmd.id();

        cmd.with_children(|ring| {
            // Concentric deadzone / inner travel guide ring.
            ring.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(guide_diam),
                    height: Val::Px(guide_diam),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BorderColor::all(JOYSTICK_INNER_GUIDE_BORDER),
                Pickable::IGNORE,
            ));
            // Precision cardinal notches inside the outer bezel.
            let ticks: [(Val, Val, Val, Val, f32, f32); 4] = [
                (Val::Px(5.0), Val::Auto, Val::Auto, Val::Auto, 2.0, 5.0),
                (Val::Auto, Val::Px(5.0), Val::Auto, Val::Auto, 2.0, 5.0),
                (Val::Auto, Val::Auto, Val::Px(5.0), Val::Auto, 5.0, 2.0),
                (Val::Auto, Val::Auto, Val::Auto, Val::Px(5.0), 5.0, 2.0),
            ];
            for (top, bottom, left, right, w, h) in ticks {
                ring.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        top,
                        bottom,
                        left,
                        right,
                        width: Val::Px(w),
                        height: Val::Px(h),
                        ..default()
                    },
                    BackgroundColor(JOYSTICK_TICK_TINT),
                    Pickable::IGNORE,
                ));
            }
            ring.spawn((
                Node {
                    width: Val::Px(knob_diam),
                    height: Val::Px(knob_diam),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(JOYSTICK_KNOB_BG),
                ThemedStyle {
                    border: Some(BorderRole::Primary),
                    radius: Some(RadiusRole::Full),
                    elevation: Some(2),
                    ..default()
                },
                UiTransform::IDENTITY,
                VirtualJoystickKnob { joystick },
                Pickable::IGNORE,
            ))
            .with_children(|puck| {
                puck.spawn((
                    Node {
                        width: Val::Px(8.0),
                        height: Val::Px(8.0),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Primary),
                        radius: Some(RadiusRole::Full),
                        force_borderless: true,
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            });
        });

        joystick
    }
}

fn hit_joystick(
    pos: Vec2,
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
    radius_px: f32,
) -> Option<Vec2> {
    let inv = computed.inverse_scale_factor();
    let safe_inv = if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    };
    let size = computed.size() * safe_inv;
    if size.length_squared() <= 1.0 {
        return Some(pos);
    }
    let center = gt.translation * safe_inv;
    let half = (size * 0.5).max(Vec2::splat(radius_px));
    if pos.x >= center.x - half.x
        && pos.x <= center.x + half.x
        && pos.y >= center.y - half.y
        && pos.y <= center.y + half.y
    {
        Some(center)
    } else {
        None
    }
}

type JoystickQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut VirtualJoystickState,
        Option<(&'static ComputedNode, &'static UiGlobalTransform)>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

pub(crate) fn update_virtual_joysticks(
    mut touches: MessageReader<'_, '_, TouchInput>,
    mut arena: Option<ResMut<'_, TouchGestureArena>>,
    mut sticks: JoystickQuery<'_, '_>,
    mut knobs: Query<'_, '_, (&VirtualJoystickKnob, &mut UiTransform)>,
    mut moved_out: MessageWriter<'_, VirtualJoystickMoved>,
    mut commands: Commands<'_, '_>,
) {
    let mut any_touch = false;
    for ev in touches.read() {
        any_touch = true;
        let key = PointerIdKey(ev.id);
        match ev.phase {
            TouchPhase::Started => {
                if !ev.position.is_finite()
                    || arena.as_deref().is_some_and(|a| a.owner_of(key).is_some())
                {
                    continue;
                }
                for (entity, mut st, bounds, node_opt, vis_opt) in &mut sticks {
                    if st.active_pointer.is_some() || !is_touch_visible(node_opt, vis_opt) {
                        continue;
                    }
                    let hit_center = bounds.map_or(Some(ev.position), |(c, gt)| {
                        hit_joystick(ev.position, c, gt, st.config.radius_px)
                    });
                    if let Some(center) = hit_center {
                        if let Some(ar) = arena.as_deref_mut()
                            && !ar.claim_pointer(key, entity)
                        {
                            continue;
                        }
                        st.active_pointer = Some(key);
                        st.origin_px = match st.mode {
                            VirtualJoystickMode::Fixed => center,
                            VirtualJoystickMode::Floating => ev.position,
                        };
                        let sample = solve_thumbstick_input(
                            [st.origin_px.x, st.origin_px.y],
                            [ev.position.x, ev.position.y],
                            st.config,
                        );
                        st.axis = Vec2::new(sample.axis[0], sample.axis[1]);
                        st.knob_offset_px =
                            Vec2::new(sample.knob_offset_px[0], sample.knob_offset_px[1]);
                        st.magnitude = sample.magnitude;
                        if let Some(sig) = st.bind {
                            commands.set_signal(sig, st.axis);
                        }
                        moved_out.write(VirtualJoystickMoved {
                            joystick: entity,
                            axis: st.axis,
                            magnitude: st.magnitude,
                        });
                        break;
                    }
                }
            }
            TouchPhase::Moved => {
                if !ev.position.is_finite() {
                    continue;
                }
                for (entity, mut st, _, _, _) in &mut sticks {
                    if st.active_pointer != Some(key) {
                        continue;
                    }
                    let sample = solve_thumbstick_input(
                        [st.origin_px.x, st.origin_px.y],
                        [ev.position.x, ev.position.y],
                        st.config,
                    );
                    st.axis = Vec2::new(sample.axis[0], sample.axis[1]);
                    st.knob_offset_px =
                        Vec2::new(sample.knob_offset_px[0], sample.knob_offset_px[1]);
                    st.magnitude = sample.magnitude;
                    if let Some(sig) = st.bind {
                        commands.set_signal(sig, st.axis);
                    }
                    moved_out.write(VirtualJoystickMoved {
                        joystick: entity,
                        axis: st.axis,
                        magnitude: st.magnitude,
                    });
                }
            }
            TouchPhase::Ended | TouchPhase::Canceled => {
                for (entity, mut st, _, _, _) in &mut sticks {
                    if st.active_pointer != Some(key) {
                        continue;
                    }
                    st.active_pointer = None;
                    st.axis = Vec2::ZERO;
                    st.knob_offset_px = Vec2::ZERO;
                    st.magnitude = 0.0;
                    if matches!(ev.phase, TouchPhase::Canceled)
                        && let Some(ar) = arena.as_deref_mut()
                    {
                        ar.release_pointer(key, entity);
                    }
                    if let Some(sig) = st.bind {
                        commands.set_signal(sig, Vec2::ZERO);
                    }
                    moved_out.write(VirtualJoystickMoved {
                        joystick: entity,
                        axis: Vec2::ZERO,
                        magnitude: 0.0,
                    });
                }
            }
        }
    }

    // Release any joystick hidden mid-drag (e.g., pause menu opened without window blur).
    for (entity, mut st, _, node_opt, vis_opt) in &mut sticks {
        if let Some(active_key) = st.as_ref().active_pointer
            && !is_touch_visible(node_opt, vis_opt)
        {
            st.active_pointer = None;
            st.axis = Vec2::ZERO;
            st.knob_offset_px = Vec2::ZERO;
            st.magnitude = 0.0;
            if let Some(ar) = arena.as_deref_mut() {
                ar.release_pointer(active_key, entity);
            }
            if let Some(sig) = st.bind {
                commands.set_signal(sig, Vec2::ZERO);
            }
            moved_out.write(VirtualJoystickMoved {
                joystick: entity,
                axis: Vec2::ZERO,
                magnitude: 0.0,
            });
            any_touch = true;
        }
    }

    if !any_touch && !sticks.iter_mut().any(|(_, st, _, _, _)| st.is_changed()) {
        return;
    }

    for (knob, mut tf) in &mut knobs {
        match sticks.get(knob.joystick) {
            Ok((_, st, _, _, _)) => {
                let next_tr = Val2::px(st.knob_offset_px.x, st.knob_offset_px.y);
                if tf.as_ref().translation != next_tr {
                    tf.translation = next_tr;
                }
            }
            Err(err) => {
                tracing::trace!(
                    joystick = ?knob.joystick,
                    "VirtualJoystick owner absent during knob sync: {err}"
                );
            }
        }
    }
}

/// Message emitted when a [`TouchActionButton`] is pressed, released, or activated.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct TouchActionEvent {
    /// Button entity.
    pub button: Entity,
    /// Action identifier string (e.g., `"jump"`, `"dash"`, `"interact"`).
    pub action: String,
    /// `true` on press/activate, `false` on release.
    pub pressed: bool,
}

/// Live state for [`TouchActionButton`].
#[derive(Component, Debug, Clone)]
pub struct TouchActionButtonState {
    /// Action identifier.
    pub action: String,
    /// Currently held state.
    pub pressed: bool,
}

/// Ergonomic `>= 56 dp` circular mobile game action pad with haptic feedback and hold tracking.
#[derive(Debug)]
pub struct TouchActionButton {
    /// Action identifier emitted in [`TouchActionEvent`].
    pub action: String,
    /// Short visible label (e.g., `"A"`, `"JUMP"`).
    pub label: String,
    /// Optional vector icon rendered above or instead of text.
    pub icon: Option<IconGlyph>,
    /// Diameter in logical px (`60 dp` default).
    pub diameter_px: f32,
    /// Style modifier.
    pub modifier: Modifier,
}

impl TouchActionButton {
    /// Creates a new circular game action button (`60 dp` default).
    #[must_use]
    pub fn new(action: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            label: label.into(),
            icon: None,
            diameter_px: 60.0,
            modifier: Modifier::new(),
        }
    }

    /// Sets an optional vector glyph.
    #[must_use]
    pub const fn icon(mut self, icon: IconGlyph) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Sets circular diameter in logical px (clamped `>= 56 dp`).
    #[must_use]
    pub const fn diameter(mut self, px: f32) -> Self {
        self.diameter_px = px.max(ACTION_BUTTON_MIN_PX);
        self
    }
}

impl HasModifier for TouchActionButton {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_action_press(
    trigger: On<'_, '_, PointerPress>,
    mut btns: Query<'_, '_, &mut TouchActionButtonState>,
    mut out: MessageWriter<'_, TouchActionEvent>,
    mut haptics: MessageWriter<'_, HapticRequest>,
) {
    if let Ok(mut st) = btns.get_mut(trigger.entity) {
        st.pressed = true;
        out.write(TouchActionEvent {
            button: trigger.entity,
            action: st.action.clone(),
            pressed: true,
        });
        haptics.write(HapticRequest(HapticEvent::LightImpact));
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_action_release(
    trigger: On<'_, '_, PointerRelease>,
    mut btns: Query<'_, '_, &mut TouchActionButtonState>,
    mut out: MessageWriter<'_, TouchActionEvent>,
) {
    if let Ok(mut st) = btns.get_mut(trigger.entity)
        && st.pressed
    {
        st.pressed = false;
        out.write(TouchActionEvent {
            button: trigger.entity,
            action: st.action.clone(),
            pressed: false,
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_action_click_fallback(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    btns: Query<'_, '_, &TouchActionButtonState>,
    mut out: MessageWriter<'_, TouchActionEvent>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(st) = btns.get(trigger.entity)
        && !st.pressed
    {
        out.write(TouchActionEvent {
            button: trigger.entity,
            action: st.action.clone(),
            pressed: true,
        });
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_action_activate(
    trigger: On<'_, '_, FocusActivate>,
    btns: Query<'_, '_, &TouchActionButtonState>,
    mut out: MessageWriter<'_, TouchActionEvent>,
) {
    if let Ok(st) = btns.get(trigger.target) {
        out.write(TouchActionEvent {
            button: trigger.target,
            action: st.action.clone(),
            pressed: true,
        });
    }
}

impl Widget for TouchActionButton {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let diam = self.diameter_px.max(ACTION_BUTTON_MIN_PX);
        let mut cmd = parent.spawn((
            Button,
            Node {
                width: Val::Px(diam),
                height: Val::Px(diam),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(2.0),
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(ACTION_DISC_BG),
            TouchTargetMinimum {
                pointer_min: Vec2::splat(diam),
                touch_min: Vec2::splat(diam.max(MIN_TOUCH_TARGET_PX)),
            },
            Interaction::None,
            ThemedStyle {
                border: Some(BorderRole::Primary),
                radius: Some(RadiusRole::Full),
                elevation: Some(2),
                interactive_state_layer: true,
                ..default()
            },
            TouchActionButtonState {
                action: self.action,
                pressed: false,
            },
            A11yNode::new(A11yRole::Button).label(self.label.clone()),
            next_auto_tab_index(),
        ));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|btn| {
            if let Some(glyph) = self.icon {
                btn.spawn((
                    Node {
                        width: Val::Px(20.0),
                        height: Val::Px(20.0),
                        ..default()
                    },
                    VutIconSurface {
                        glyph: Some(glyph),
                        ink: InkRole::Accent,
                        color_override: None,
                        stroke: 0.13,
                        mirror_in_rtl: false,
                        opacity: 1.0,
                    },
                    Pickable::IGNORE,
                ));
            }
            if !self.label.is_empty() {
                btn.spawn((
                    Text::new(self.label),
                    TextLayout::no_wrap(),
                    ThemedStyle::text(TextRole::Caption, InkRole::OnSurface),
                    Pickable::IGNORE,
                ));
            }
        });

        cmd.observe(on_action_press)
            .observe(on_action_release)
            .observe(on_action_click_fallback)
            .observe(on_action_activate);
        cmd.id()
    }
}
