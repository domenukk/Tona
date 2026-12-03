//! Ergonomic, declarative VUT motion builders and leak-free reactive [`Signal`] spring bindings.
//!
//! Fits naturally into `vut!` trees, [`HasModifier`](crate::style::HasModifier) chains, and
//! [`SignalId`] lenses with zero boilerplate and automatic `MotionPolicy` + RTL compliance.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{
    KeyframeClip, MotionPolicy, MotionPose, MotionPreset, SpringSpec, SpringState, TextDirection,
};

use super::{
    AnimatedNumber, MotionSettings, Presence, SpringTransform,
    simd_tracks::{KeyframePlayer, SLIDING_INDICATOR_REF_PX, SlidingIndicator, SpringColor},
};
use crate::{
    environment::VutEnvironment,
    responsive::TextDirectionRes,
    signals::{OnChange, Signal, SignalCommandsExt, SignalId},
    surfaces::SubtreeOpacity,
    theme::{RadiusRole, SurfaceRole, ThemedStyle},
    widget::{InsertBundle, Widget, WidgetExt},
};

/// Declarative one-shot entrance marker inserted by `.enter(MotionPreset::...)`.
///
/// Hydrated immediately into a GPU [`Presence`] with RTL-mirrored offset and capped stagger delay.
#[derive(Component, Debug, Clone, Copy)]
pub struct EnterMotion(pub MotionPreset);

/// Hydrates newly spawned [`EnterMotion`] markers into live [`Presence`] + initial GPU state.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn init_enter_motions(
    settings: Res<'_, MotionSettings>,
    direction: Option<Res<'_, TextDirectionRes>>,
    query: Query<'_, '_, (Entity, &EnterMotion), Added<EnterMotion>>,
    mut commands: Commands<'_, '_>,
) {
    let policy = settings.policy;
    let dir = direction.as_deref().map_or(TextDirection::Ltr, |d| d.0);
    for (entity, enter) in &query {
        let pres = Presence::entering_preset(enter.0, dir, policy);
        let (tf, op) = pres.evaluate_visuals(policy);
        commands
            .entity(entity)
            .insert((pres, tf, op))
            .remove::<EnterMotion>();
    }
}

/// Spawns a zero-relayout GPU [`SlidingIndicator`] pill child inside `owner`.
pub fn spawn_sliding_pill_child(
    parent: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    active_index: usize,
    surface: SurfaceRole,
    radius: RadiusRole,
) -> Entity {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(SLIDING_INDICATOR_REF_PX),
                height: Val::Px(SLIDING_INDICATOR_REF_PX),
                ..default()
            },
            ZIndex(0),
            Visibility::Hidden,
            UiTransform::IDENTITY,
            SlidingIndicator::pill(owner, active_index),
            ThemedStyle {
                surface: Some(surface),
                radius: Some(radius),
                force_borderless: true,
                ..default()
            },
            Pickable::IGNORE,
            Name::new("VutSlidingPill"),
        ))
        .id()
}

/// Spawns a zero-relayout GPU [`SlidingIndicator`] backed by a non-pill [`ContourSurface`](crate::surfaces::ContourSurface).
///
/// Supports arbitrary analytical contours (chamfered octagons, slanted parallelograms, asymmetric
/// cut cards, chevrons, stepped ziggurats) batched through
/// [`MaterialInternCache`](crate::surfaces::MaterialInternCache).
pub fn spawn_sliding_contour_child(
    parent: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    active_index: usize,
    spec: vut_core::StylizedSurfaceSpec,
    surface: SurfaceRole,
) -> Entity {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(SLIDING_INDICATOR_REF_PX),
                height: Val::Px(SLIDING_INDICATOR_REF_PX),
                ..default()
            },
            ZIndex(0),
            Visibility::Hidden,
            UiTransform::IDENTITY,
            SlidingIndicator::pill(owner, active_index),
            crate::surfaces::ContourSurface::new(spec).with_surface_role(surface),
            Pickable::IGNORE,
            Name::new("VutSlidingContour"),
        ))
        .id()
}

/// Spawns a zero-relayout GPU [`SlidingIndicator`] bottom accent bar child inside a `Tabs` bar.
pub fn spawn_sliding_bottom_bar_child(
    parent: &mut ChildSpawnerCommands<'_>,
    owner: Entity,
    active_index: usize,
    thickness_px: f32,
) -> Entity {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(SLIDING_INDICATOR_REF_PX),
                height: Val::Px(SLIDING_INDICATOR_REF_PX),
                ..default()
            },
            ZIndex(2),
            Visibility::Hidden,
            UiTransform::IDENTITY,
            SlidingIndicator::bottom_bar(owner, active_index, thickness_px),
            ThemedStyle {
                surface: Some(SurfaceRole::Primary),
                radius: Some(RadiusRole::Full),
                force_borderless: true,
                ..default()
            },
            Pickable::IGNORE,
            Name::new("VutSlidingTabBar"),
        ))
        .id()
}

/// Wrapper widget attaching a leak-free reactive motion binding after spawning `W`.
pub struct MotionBoundWidget<W: Widget, F: FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
    inner: W,
    attach: F,
}

impl<W: Widget + core::fmt::Debug, F: FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static>
    core::fmt::Debug for MotionBoundWidget<W, F>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MotionBoundWidget")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl<W: Widget, F: FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> Widget
    for MotionBoundWidget<W, F>
{
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let ent = self.inner.spawn(parent, env);
        (self.attach)(&mut parent.commands(), ent);
        ent
    }
}

#[cfg(feature = "throttler")]
fn wake_if_throttled(throttler: &mut Option<ResMut<'_, crate::throttler::VutAppThrottler>>) {
    if let Some(t) = throttler.as_deref_mut() {
        t.wake_up();
    }
}

fn apply_pose_immediate(world: &mut World, owner: Entity, pose: MotionPose, spec: SpringSpec) {
    let policy = world
        .get_resource::<MotionSettings>()
        .map_or(MotionPolicy::Full, |m| m.policy);
    let effective = pose.lerp(pose, 1.0, policy);
    let sp = SpringTransform {
        tx: SpringState::settled(effective.offset[0]),
        ty: SpringState::settled(effective.offset[1]),
        scale: SpringState::settled(effective.scale[0]),
        scale_y: SpringState::settled(effective.scale[1]),
        rotation: SpringState::settled(effective.rotation),
        spec,
        anisotropic_scale: (effective.scale[0] - effective.scale[1]).abs() > 1e-4,
    };
    let tf = sp.current_ui_transform();
    match world.get_entity_mut(owner) {
        Ok(mut e) => {
            e.insert((sp, tf, SubtreeOpacity(effective.opacity)));
        }
        Err(err) => {
            tracing::trace!(
                ?owner,
                "Skipping immediate motion pose on despawned entity: {err}"
            );
        }
    }
}

/// Declarative, zero-boilerplate GPU/SIMD motion & reactive-signal extension trait on every [`Widget`].
///
/// # Example
/// ```no_run
/// use vut::{SignalId, Surface, Widget, WidgetMotionExt};
/// use vut_core::{MotionPose, MotionPreset, SpringSpec};
///
/// fn card(open: SignalId<bool>, highlighted: SignalId<bool>) -> impl Widget {
///     Surface::card(1)
///         .bind_presence_id(open, MotionPreset::pop())
///         .animate_when_id(
///             highlighted,
///             MotionPose::IDENTITY,
///             MotionPose::new().offset(0.0, -3.0).scale(1.02),
///             SpringSpec::SNAPPY,
///         )
/// }
/// ```
pub trait WidgetMotionExt: Widget + Sized {
    /// Plays a declarative [`MotionPreset`] entrance (supports `.stagger(i)` & RTL mirroring).
    fn enter_motion(self, preset: MotionPreset) -> InsertBundle<Self, EnterMotion> {
        self.insert(EnterMotion(preset))
    }

    /// Attaches a multi-stop SIMD/GPU [`KeyframeClip`] timeline on mount.
    fn keyframes(self, clip: KeyframeClip) -> InsertBundle<Self, KeyframePlayer> {
        self.insert(KeyframePlayer::new(clip))
    }

    /// Binds a `Signal<bool>` to smoothly enter and exit this widget using `preset`
    /// (hydrating the initial visibility on frame 0 without flashing).
    fn bind_presence(
        self,
        signal: Entity,
        preset: MotionPreset,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        MotionBoundWidget {
            inner: self,
            attach: move |commands, owner| {
                commands.queue(move |world: &mut World| {
                    let vis = world.get::<Signal<bool>>(signal).is_none_or(|s| s.value);
                    let dir = world
                        .get_resource::<TextDirectionRes>()
                        .map_or(TextDirection::Ltr, |d| d.0);
                    let policy = world
                        .get_resource::<MotionSettings>()
                        .map_or(MotionPolicy::Full, |m| m.policy);
                    let (off, sc, _) = preset.resolve(dir, policy);
                    let init_p = if vis { 1.0 } else { 0.0 };
                    let pres = Presence {
                        visible: vis,
                        phase: if vis {
                            vut_core::PresencePhase::Entered
                        } else {
                            vut_core::PresencePhase::Exited
                        },
                        progress: SpringState::settled(init_p),
                        spec: preset.spring,
                        hidden_offset: Vec2::new(off[0], off[1]),
                        hidden_scale: sc,
                        envelope: preset.envelope,
                        delay_secs: 0.0,
                        despawn_on_exit: false,
                    };
                    let (tf, op) = pres.evaluate_visuals(policy);
                    match world.get_entity_mut(owner) {
                        Ok(mut e) => {
                            if let Some(mut node) = e.get_mut::<Node>() {
                                node.display = if vis { Display::Flex } else { Display::None };
                            }
                            e.insert((pres, tf, op));
                        }
                        Err(err) => {
                            tracing::trace!(
                                ?owner,
                                "Skipping presence hydration on despawned entity: {err}"
                            );
                        }
                    }
                });
                commands.observe_signal_scoped(
                    signal,
                    owner,
                    move |trigger: On<'_, '_, OnChange<bool>>,
                          mut q: Query<'_, '_, &mut Presence>,
                          #[cfg(feature = "throttler")] mut throttler: Option<
                        ResMut<'_, crate::throttler::VutAppThrottler>,
                    >| {
                        if let Ok(mut pres) = q.get_mut(owner)
                            && pres.as_ref().visible != trigger.new_value
                        {
                            pres.visible = trigger.new_value;
                            #[cfg(feature = "throttler")]
                            wake_if_throttled(&mut throttler);
                        }
                    },
                );
            },
        }
    }

    /// Strongly-typed [`SignalId<bool>`] variant of [`Self::bind_presence`].
    fn bind_presence_id(
        self,
        signal: SignalId<bool>,
        preset: MotionPreset,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        self.bind_presence(signal.entity(), preset)
    }

    /// Declaratively springs between `off_pose` and `on_pose` whenever a `Signal<bool>` toggles
    /// (frame-0 hydrated, 4-lane SIMD GPU `UiTransform`, zero Taffy layout reflow).
    fn animate_when(
        self,
        signal: Entity,
        off_pose: MotionPose,
        on_pose: MotionPose,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        MotionBoundWidget {
            inner: self,
            attach: move |commands, owner| {
                commands.queue(move |world: &mut World| {
                    let active = world.get::<Signal<bool>>(signal).is_some_and(|s| s.value);
                    apply_pose_immediate(
                        world,
                        owner,
                        if active { on_pose } else { off_pose },
                        spec,
                    );
                });
                commands.observe_signal_scoped(
                    signal,
                    owner,
                    move |trigger: On<'_, '_, OnChange<bool>>,
                          mut q: Query<
                        '_,
                        '_,
                        (&mut SpringTransform, Option<&mut SubtreeOpacity>),
                    >,
                          #[cfg(feature = "throttler")] mut throttler: Option<
                        ResMut<'_, crate::throttler::VutAppThrottler>,
                    >| {
                        let goal = if trigger.new_value { on_pose } else { off_pose };
                        if let Ok((mut sp, op_opt)) = q.get_mut(owner) {
                            sp.spec = spec;
                            sp.retarget_offset(Vec2::new(goal.offset[0], goal.offset[1]));
                            if (goal.scale[0] - goal.scale[1]).abs() > 1e-4 {
                                sp.retarget_scale_2d(Vec2::new(goal.scale[0], goal.scale[1]));
                            } else {
                                sp.retarget_scale(goal.scale[0]);
                            }
                            sp.retarget_rotation(goal.rotation);
                            if let Some(mut op) = op_opt
                                && (op.as_ref().0 - goal.opacity).abs() > 1e-4
                            {
                                op.0 = goal.opacity;
                            }
                            #[cfg(feature = "throttler")]
                            wake_if_throttled(&mut throttler);
                        }
                    },
                );
            },
        }
    }

    /// Strongly-typed [`SignalId<bool>`] variant of [`Self::animate_when`].
    fn animate_when_id(
        self,
        signal: SignalId<bool>,
        off_pose: MotionPose,
        on_pose: MotionPose,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        self.animate_when(signal.entity(), off_pose, on_pose, spec)
    }

    /// Binds a `Signal<Vec2>` to smoothly spring this widget's GPU `UiTransform` translation.
    fn bind_spring_offset(
        self,
        signal: Entity,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        MotionBoundWidget {
            inner: self,
            attach: move |commands, owner| {
                commands.queue(move |world: &mut World| {
                    let init = world
                        .get::<Signal<Vec2>>(signal)
                        .map_or(Vec2::ZERO, |s| s.value);
                    apply_pose_immediate(
                        world,
                        owner,
                        MotionPose::new().offset(init.x, init.y),
                        spec,
                    );
                });
                commands.observe_signal_scoped(
                    signal,
                    owner,
                    move |trigger: On<'_, '_, OnChange<Vec2>>,
                          mut q: Query<'_, '_, &mut SpringTransform>,
                          #[cfg(feature = "throttler")] mut throttler: Option<
                        ResMut<'_, crate::throttler::VutAppThrottler>,
                    >| {
                        if let Ok(mut sp) = q.get_mut(owner) {
                            sp.retarget_offset(trigger.new_value);
                            #[cfg(feature = "throttler")]
                            wake_if_throttled(&mut throttler);
                        }
                    },
                );
            },
        }
    }

    /// Strongly-typed [`SignalId<Vec2>`] variant of [`Self::bind_spring_offset`].
    fn bind_spring_offset_id(
        self,
        signal: SignalId<Vec2>,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        self.bind_spring_offset(signal.entity(), spec)
    }

    /// Binds a `Signal<f32>` to smoothly spring this widget's uniform GPU `UiTransform::scale`.
    fn bind_spring_scale(
        self,
        signal: Entity,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        MotionBoundWidget {
            inner: self,
            attach: move |commands, owner| {
                commands.queue(move |world: &mut World| {
                    let init = world.get::<Signal<f32>>(signal).map_or(1.0, |s| s.value);
                    apply_pose_immediate(world, owner, MotionPose::new().scale(init), spec);
                });
                commands.observe_signal_scoped(
                    signal,
                    owner,
                    move |trigger: On<'_, '_, OnChange<f32>>,
                          mut q: Query<'_, '_, &mut SpringTransform>,
                          #[cfg(feature = "throttler")] mut throttler: Option<
                        ResMut<'_, crate::throttler::VutAppThrottler>,
                    >| {
                        if let Ok(mut sp) = q.get_mut(owner) {
                            sp.retarget_scale(trigger.new_value);
                            #[cfg(feature = "throttler")]
                            wake_if_throttled(&mut throttler);
                        }
                    },
                );
            },
        }
    }

    /// Strongly-typed [`SignalId<f32>`] variant of [`Self::bind_spring_scale`].
    fn bind_spring_scale_id(
        self,
        signal: SignalId<f32>,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        self.bind_spring_scale(signal.entity(), spec)
    }

    /// Binds a `Signal<f32>` (radians) to smoothly spring this widget's GPU `UiTransform::rotation`.
    fn bind_spring_rotation(
        self,
        signal: Entity,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        MotionBoundWidget {
            inner: self,
            attach: move |commands, owner| {
                commands.queue(move |world: &mut World| {
                    let init = world.get::<Signal<f32>>(signal).map_or(0.0, |s| s.value);
                    apply_pose_immediate(world, owner, MotionPose::new().rotate_rad(init), spec);
                });
                commands.observe_signal_scoped(
                    signal,
                    owner,
                    move |trigger: On<'_, '_, OnChange<f32>>,
                          mut q: Query<'_, '_, &mut SpringTransform>,
                          #[cfg(feature = "throttler")] mut throttler: Option<
                        ResMut<'_, crate::throttler::VutAppThrottler>,
                    >| {
                        if let Ok(mut sp) = q.get_mut(owner) {
                            sp.retarget_rotation(trigger.new_value);
                            #[cfg(feature = "throttler")]
                            wake_if_throttled(&mut throttler);
                        }
                    },
                );
            },
        }
    }

    /// Strongly-typed [`SignalId<f32>`] variant of [`Self::bind_spring_rotation`].
    fn bind_spring_rotation_id(
        self,
        signal: SignalId<f32>,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        self.bind_spring_rotation(signal.entity(), spec)
    }

    /// Binds a `Signal<Color>` to smoothly transition `BackgroundColor` via 4-lane SIMD `OKLab`.
    fn bind_spring_bg(
        self,
        signal: Entity,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        MotionBoundWidget {
            inner: self,
            attach: move |commands, owner| {
                commands.queue(move |world: &mut World| {
                    let init = world
                        .get::<Signal<Color>>(signal)
                        .map_or(Color::NONE, |s| s.value);
                    match world.get_entity_mut(owner) {
                        Ok(mut e) => {
                            e.insert((BackgroundColor(init), SpringColor::background(init, spec)));
                        }
                        Err(err) => {
                            tracing::trace!(
                                ?owner,
                                "Skipping spring background hydration on despawned entity: {err}"
                            );
                        }
                    }
                });
                commands.observe_signal_scoped(
                    signal,
                    owner,
                    move |trigger: On<'_, '_, OnChange<Color>>,
                          mut q: Query<'_, '_, &mut SpringColor>,
                          #[cfg(feature = "throttler")] mut throttler: Option<
                        ResMut<'_, crate::throttler::VutAppThrottler>,
                    >| {
                        if let Ok(mut sc) = q.get_mut(owner) {
                            sc.retarget(trigger.new_value);
                            #[cfg(feature = "throttler")]
                            wake_if_throttled(&mut throttler);
                        }
                    },
                );
            },
        }
    }

    /// Strongly-typed [`SignalId<Color>`] variant of [`Self::bind_spring_bg`].
    fn bind_spring_bg_id(
        self,
        signal: SignalId<Color>,
        spec: SpringSpec,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        self.bind_spring_bg(signal.entity(), spec)
    }

    /// Binds a `Signal<f32>` to smoothly roll an [`AnimatedNumber`] text widget.
    fn bind_animated_number_id(
        self,
        signal: SignalId<f32>,
    ) -> MotionBoundWidget<Self, impl FnOnce(&mut Commands<'_, '_>, Entity) + Send + 'static> {
        let sig_ent = signal.entity();
        MotionBoundWidget {
            inner: self,
            attach: move |commands, owner| {
                commands.queue(move |world: &mut World| {
                    let init = world.get::<Signal<f32>>(sig_ent).map(|s| s.value);
                    if let Some(val) = init {
                        if let Some(mut num) = world.get_mut::<AnimatedNumber>(owner) {
                            num.spring = SpringState::settled(val);
                        } else {
                            match world.get_entity_mut(owner) {
                                Ok(mut e) => {
                                    e.insert(AnimatedNumber::new(val));
                                }
                                Err(err) => {
                                    tracing::trace!(
                                        ?owner,
                                        "Skipping animated number hydration on despawned entity: {err}"
                                    );
                                }
                            }
                        }
                    }
                });
                commands.observe_signal_scoped(
                    sig_ent,
                    owner,
                    move |trigger: On<'_, '_, OnChange<f32>>,
                          mut q: Query<'_, '_, &mut AnimatedNumber>,
                          #[cfg(feature = "throttler")] mut throttler: Option<
                        ResMut<'_, crate::throttler::VutAppThrottler>,
                    >| {
                        if let Ok(mut num) = q.get_mut(owner) {
                            num.set_target(trigger.new_value);
                            #[cfg(feature = "throttler")]
                            wake_if_throttled(&mut throttler);
                        }
                    },
                );
            },
        }
    }
}

impl<W: Widget> WidgetMotionExt for W {}
