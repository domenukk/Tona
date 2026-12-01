//! Unobtrusive 3D world-space proximity callouts that float over nearby interactive objects and
//! dissolve smoothly with distance and screen-edge proximity without clamping to viewport borders.

use alloc::borrow::Cow;

use bevy::{
    camera::visibility::Visibility,
    ecs::change_detection::DetectChanges,
    prelude::*,
    ui::{ComputedNode, widget::TextShadow},
};
use vut_core::{ProximityCalloutConfig, TextRole, smooth_screen_anchor, solve_proximity_callout};

use crate::{
    accessibility::{A11yNode, A11yPreferencesRes, A11yRole},
    environment::VutEnvironment,
    responsive::ViewportMetricsRes,
    style::{HasModifier, Modifier},
    surfaces::SubtreeOpacity,
    theme::{InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    widget::Widget,
};

/// Live world-space anchor and solved screen state for a [`WorldProximityCallout`].
#[derive(Component, Debug, Clone, PartialEq)]
#[require(SubtreeOpacity, Visibility, UiTransform)]
pub struct WorldProximityCalloutState {
    /// Target 3D world position in meters.
    pub world_pos: Vec3,
    /// Optional 3D observer/character origin for interaction-distance gating (`None` uses camera position).
    pub observer_pos: Option<Vec3>,
    /// Vertical world-Y offset (meters) added above `world_pos` when projecting onto screen space.
    pub anchor_height_offset_m: f32,
    /// Distance and viewport-feathering envelope configuration.
    pub config: ProximityCalloutConfig,
    /// Screen-space exponential smoothing rate (`1/s`).
    pub smoothing_rate: f32,
    /// Optional gentle organic floating vertical bob amplitude in logical pixels (`0.0` = steady).
    pub bob_amplitude_px: f32,
    /// Organic floating bob frequency in Hertz (default `0.75 Hz`).
    pub bob_hz: f32,
    /// Latest computed distance to target in meters.
    pub distance_meters: f32,
    /// Latest smoothed logical screen anchor `[x, y]`.
    pub smoothed_anchor_px: Option<[f32; 2]>,
    /// Latest solved opacity in `0.0..=1.0`.
    pub current_alpha: f32,
    /// Internal convergence flag avoiding redundant component mutations when stationary.
    pub settled: bool,
}

impl WorldProximityCalloutState {
    /// Updates the 3D world target and optional observer position without spurious churn when unchanged.
    pub fn set_positions(&mut self, world_pos: Vec3, observer_pos: Option<Vec3>) {
        if self.world_pos != world_pos || self.observer_pos != observer_pos {
            self.world_pos = world_pos;
            self.observer_pos = observer_pos;
            self.settled = false;
        }
    }
}

/// Marker on the primary title [`Text`] child inside a [`WorldProximityCallout`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct WorldProximityCalloutTitle;

/// Marker on the optional action-hint [`Text`] child inside a [`WorldProximityCallout`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct WorldProximityCalloutHint;

/// Minimalist borderless 3D-to-2D floating callout for nearby interactive world objects.
///
/// Unlike [`super::WorldSpaceMarker`], which clamps off-screen waypoints to screen borders with
/// directional arrows, [`WorldProximityCallout`] appears strictly within `config.max_radius_m` and
/// dissolves smoothly near screen edges or beyond interaction reach.
#[derive(Debug, Clone)]
pub struct WorldProximityCallout {
    /// Target 3D world coordinate.
    pub world_pos: Vec3,
    /// Optional 3D character/observer position for third-person distance gating.
    pub observer_pos: Option<Vec3>,
    /// Vertical world-Y offset in meters added above `world_pos` for projection.
    pub anchor_height_offset_m: f32,
    /// Primary object/actor display name.
    pub title: Cow<'static, str>,
    /// Optional concise key/gesture hint badge (e.g. `"E"`, `"F"`, `"TAP"`).
    pub hint: Option<Cow<'static, str>>,
    /// Distance and viewport-feathering configuration.
    pub config: ProximityCalloutConfig,
    /// Screen-space anchor damping rate (`1/s`).
    pub smoothing_rate: f32,
    /// Optional gentle organic floating vertical bob amplitude in logical pixels (`0.0` = steady).
    pub bob_amplitude_px: f32,
    /// Organic floating bob frequency in Hertz.
    pub bob_hz: f32,
    /// Whether to render a delicate vertical pointer stem beneath the label.
    pub show_stem: bool,
    /// Layout/style modifier.
    pub modifier: Modifier,
}

impl WorldProximityCallout {
    /// Creates a close-range floating world callout at `world_pos` with `title`.
    #[must_use]
    pub fn new(world_pos: Vec3, title: impl Into<Cow<'static, str>>) -> Self {
        Self {
            world_pos,
            observer_pos: None,
            anchor_height_offset_m: 1.25,
            title: title.into(),
            hint: None,
            config: ProximityCalloutConfig::default(),
            smoothing_rate: 20.0,
            bob_amplitude_px: 0.0,
            bob_hz: 0.75,
            show_stem: true,
            modifier: Modifier::new(),
        }
    }

    /// Sets the 3D observer/player origin used to evaluate interaction distance.
    #[must_use]
    pub const fn observer(mut self, observer_pos: Vec3) -> Self {
        self.observer_pos = Some(observer_pos);
        self
    }

    /// Sets the vertical world-Y offset in meters above `world_pos`.
    #[must_use]
    pub const fn height_offset(mut self, offset_m: f32) -> Self {
        self.anchor_height_offset_m = if offset_m.is_finite() { offset_m } else { 0.0 };
        self
    }

    /// Attaches an understated key or gesture hint pill alongside the title.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<Cow<'static, str>>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Overrides the distance and viewport-margin fade envelope.
    #[must_use]
    pub const fn config(mut self, config: ProximityCalloutConfig) -> Self {
        self.config = config;
        self
    }

    /// Enables or disables the minimalist vertical pointer stem beneath the callout.
    #[must_use]
    pub const fn stem(mut self, show_stem: bool) -> Self {
        self.show_stem = show_stem;
        self
    }

    /// Configures a subtle organic vertical float bob (`amplitude_px > 0.0`; automatically paused
    /// under `A11yPreferences::reduced_motion`).
    #[must_use]
    pub const fn float_bob(mut self, amplitude_px: f32, hz: f32) -> Self {
        self.bob_amplitude_px = if amplitude_px.is_finite() && amplitude_px > 0.0 {
            amplitude_px.clamp(0.0, 16.0)
        } else {
            0.0
        };
        self.bob_hz = if hz.is_finite() && hz > 0.0 {
            hz.clamp(0.1, 4.0)
        } else {
            0.75
        };
        self
    }
}

impl HasModifier for WorldProximityCallout {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for WorldProximityCallout {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let title_str = self.title.into_owned();
        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(3.0),
                ..default()
            },
            SubtreeOpacity(0.0),
            Visibility::Hidden,
            UiTransform::IDENTITY,
            WorldProximityCalloutState {
                world_pos: self.world_pos,
                observer_pos: self.observer_pos,
                anchor_height_offset_m: self.anchor_height_offset_m,
                config: self.config,
                smoothing_rate: self.smoothing_rate,
                bob_amplitude_px: self.bob_amplitude_px,
                bob_hz: self.bob_hz,
                distance_meters: 0.0,
                smoothed_anchor_px: None,
                current_alpha: 0.0,
                settled: false,
            },
            A11yNode::new(A11yRole::Status).label(title_str.clone()),
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);
        let root = cmd.id();

        cmd.with_children(|col| {
            col.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Glass),
                    radius: Some(RadiusRole::Full),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|row| {
                if let Some(hint_label) = self.hint {
                    row.spawn((
                        Node {
                            padding: UiRect::axes(Val::Px(5.0), Val::Px(1.5)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        ThemedStyle {
                            surface: Some(SurfaceRole::Primary),
                            radius: Some(RadiusRole::Sm),
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|cap| {
                        cap.spawn((
                            Text::new(hint_label.into_owned()),
                            ThemedStyle::text(TextRole::Caption, InkRole::OnPrimary),
                            WorldProximityCalloutHint,
                            Pickable::IGNORE,
                        ));
                    });
                }
                row.spawn((
                    Text::new(title_str),
                    ThemedStyle::text(TextRole::Caption, InkRole::OnSurface),
                    TextShadow {
                        offset: Vec2::new(0.0, 1.0),
                        color: Color::srgba(0.0, 0.0, 0.0, 0.68),
                    },
                    WorldProximityCalloutTitle,
                    Pickable::IGNORE,
                ));
            });

            if self.show_stem {
                col.spawn((
                    Node {
                        width: Val::Px(1.5),
                        height: Val::Px(8.0),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::Primary),
                        radius: Some(RadiusRole::Full),
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            }
        });

        root
    }
}

fn callout_logical_size(computed_opt: Option<&ComputedNode>) -> Vec2 {
    computed_opt.map_or(Vec2::new(124.0, 28.0), |c| {
        let inv = c.inverse_scale_factor();
        let safe_inv = if inv.is_finite() && inv > f32::EPSILON {
            inv
        } else {
            1.0
        };
        let s = c.size() * safe_inv;
        if s.x > 4.0 && s.y > 4.0 {
            s
        } else {
            Vec2::new(124.0, 28.0)
        }
    })
}

fn project_world_to_ndc(
    cam: &Camera,
    proj_opt: Option<&Projection>,
    cam_gt: &GlobalTransform,
    world_point: Vec3,
) -> Option<Vec3> {
    if cam.logical_viewport_size().is_some()
        && let Some(ndc) = cam.world_to_ndc(cam_gt, world_point)
        && ndc.is_finite()
    {
        return Some(ndc);
    }
    if let Some(proj) = proj_opt {
        let view_from_world = cam_gt.to_matrix().inverse();
        let clip =
            proj.get_clip_from_view() * view_from_world.transform_point3(world_point).extend(1.0);
        if clip.is_finite() && clip.w > 1e-5 {
            return Some(clip.truncate() / clip.w);
        }
    }
    cam.world_to_ndc(cam_gt, world_point)
        .filter(|ndc| ndc.is_finite())
}

type Camera3dProjectionQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Ref<'static, Camera>,
        Ref<'static, GlobalTransform>,
        Option<&'static Projection>,
    ),
    With<Camera3d>,
>;

type ProximityCalloutQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut WorldProximityCalloutState,
        Ref<'static, Node>,
        &'static mut SubtreeOpacity,
        &'static mut Visibility,
        &'static mut UiTransform,
        Option<Ref<'static, ComputedNode>>,
    ),
>;

/// Bundled read-only projection environment resources for [`update_world_proximity_callouts`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct ProximityCalloutEnv<'w> {
    viewport: Option<Res<'w, ViewportMetricsRes>>,
    ui_scale: Option<Res<'w, UiScale>>,
    time: Option<Res<'w, Time>>,
    a11y: Option<Res<'w, A11yPreferencesRes>>,
}

impl core::fmt::Debug for ProximityCalloutEnv<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ProximityCalloutEnv")
            .finish_non_exhaustive()
    }
}

/// Projects [`WorldProximityCalloutState`] anchors from 3D world space into logical UI coordinates.
///
/// Applies `UiScale` normalization, smooth distance/edge feathering, optional float-bob, and
/// zero-churn settling.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_world_proximity_callouts(
    cameras: Camera3dProjectionQuery<'_, '_>,
    env: ProximityCalloutEnv<'_>,
    mut callouts: ProximityCalloutQuery<'_, '_>,
    mut last_cam_and_a11y: Local<'_, (Option<Entity>, bool, bool, u32)>,
) {
    let primary_cam = cameras
        .iter()
        .filter(|(_, c, _, _)| c.is_active && c.order >= 0)
        .min_by_key(|(_, c, _, _)| c.order)
        .or_else(|| cameras.iter().find(|(_, c, _, _)| c.is_active))
        .or_else(|| cameras.iter().next());

    let Some((cam_ent, cam, cam_gt, proj_opt)) = primary_cam else {
        for (mut st, _, mut opacity, mut vis, _, _) in &mut callouts {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            if opacity.as_ref().0 != 0.0 {
                opacity.0 = 0.0;
            }
            if !st.as_ref().settled {
                st.settled = true;
            }
        }
        return;
    };

    let reduced_transparency = env
        .a11y
        .as_deref()
        .is_some_and(|prefs| prefs.0.reduced_transparency);
    let reduced_motion = env
        .a11y
        .as_deref()
        .is_some_and(|prefs| prefs.0.reduced_motion);
    let safe_ui_scale = env.ui_scale.as_deref().map_or(1.0, |u| {
        if u.0.is_finite() {
            u.0.clamp(0.25, 4.0)
        } else {
            1.0
        }
    });
    let state_tuple = (
        Some(cam_ent),
        reduced_transparency,
        reduced_motion,
        safe_ui_scale.to_bits(),
    );
    let globals_changed = *last_cam_and_a11y != state_tuple;
    if globals_changed {
        *last_cam_and_a11y = state_tuple;
    }

    let env_changed = globals_changed
        || cam.is_changed()
        || cam_gt.is_changed()
        || env.viewport.as_ref().is_some_and(DetectChanges::is_changed);
    let raw_vp = cam.logical_viewport_size().unwrap_or_else(|| {
        env.viewport.as_ref().map_or(Vec2::new(1280.0, 720.0), |v| {
            Vec2::new(v.0.logical_size[0], v.0.logical_size[1])
        })
    });
    let vp_size = raw_vp / safe_ui_scale;
    let raw_dt = env.time.as_deref().map_or(1.0 / 60.0, Time::delta_secs);
    let dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, 0.25)
    } else {
        0.0
    };
    let elapsed_secs = env.time.as_deref().map_or(0.0, Time::elapsed_secs);
    let cam_pos = cam_gt.translation();
    let cam_forward = cam_gt.forward().as_vec3();

    for (mut st, node, mut opacity, mut vis, mut ui_tf, computed_opt) in &mut callouts {
        if node.display == Display::None {
            continue;
        }
        let bob_active = !reduced_motion && st.as_ref().bob_amplitude_px > 1e-3;
        let layout_changed =
            node.is_changed() || computed_opt.as_ref().is_some_and(DetectChanges::is_changed);
        if !env_changed && !st.is_changed() && !layout_changed && st.as_ref().settled && !bob_active
        {
            continue;
        }

        let cfg = st.as_ref().config;
        let world_pos = st.as_ref().world_pos;
        let anchor_world = world_pos + Vec3::Y * st.as_ref().anchor_height_offset_m;
        let origin = st.as_ref().observer_pos.unwrap_or(cam_pos);
        let distance_m = (world_pos - origin).length();
        let to_anchor = anchor_world - cam_pos;
        let behind = to_anchor.dot(cam_forward) <= 0.05;
        let ndc_opt = if behind {
            None
        } else {
            project_world_to_ndc(&cam, proj_opt, &cam_gt, anchor_world)
        };
        let sol = ndc_opt.map_or_else(
            || solve_proximity_callout(0.0, 0.0, true, distance_m, [vp_size.x, vp_size.y], cfg),
            |ndc| {
                solve_proximity_callout(
                    ndc.x,
                    ndc.y,
                    behind || ndc.z <= 0.0,
                    distance_m,
                    [vp_size.x, vp_size.y],
                    cfg,
                )
            },
        );

        if !sol.visible {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            if opacity.as_ref().0 != 0.0 {
                opacity.0 = 0.0;
            }
            if st.as_ref().smoothed_anchor_px.is_some()
                || st.as_ref().current_alpha != 0.0
                || !st.as_ref().settled
            {
                st.distance_meters = distance_m;
                st.smoothed_anchor_px = None;
                st.current_alpha = 0.0;
                st.settled = true;
            }
            continue;
        }

        let smoothed = if reduced_motion {
            sol.screen_pos
        } else {
            smooth_screen_anchor(
                st.as_ref().smoothed_anchor_px,
                sol.screen_pos,
                dt,
                st.as_ref().smoothing_rate,
            )
        };
        let dx = sol.screen_pos[0] - smoothed[0];
        let dy = sol.screen_pos[1] - smoothed[1];
        let anchor_converged = dx * dx + dy * dy <= 0.04;
        let final_anchor = if anchor_converged {
            sol.screen_pos
        } else {
            smoothed
        };

        let target_alpha = if reduced_transparency { 1.0 } else { sol.alpha };
        // `ComputedNode::inverse_scale_factor` already equals `(window_scale * UiScale).recip()`,
        // so `callout_logical_size` is already expressed in `Val::Px` UI layout units.
        let size = callout_logical_size(computed_opt.as_deref());
        let bob_offset_y = if bob_active {
            let phase = elapsed_secs * st.as_ref().bob_hz * core::f32::consts::TAU;
            phase.sin() * st.as_ref().bob_amplitude_px
        } else {
            0.0
        };
        let next_translation = Val2::px(
            (final_anchor[0] - size.x * 0.5).round(),
            (final_anchor[1] - size.y + bob_offset_y).round(),
        );
        if ui_tf.as_ref().translation != next_translation {
            ui_tf.translation = next_translation;
        }
        if (opacity.as_ref().0 - target_alpha).abs() > 1e-4 {
            opacity.0 = target_alpha;
        }
        let desired_scale = Vec2::splat(sol.scale);
        if (ui_tf.as_ref().scale - desired_scale).length_squared() > 1e-6 {
            ui_tf.scale = desired_scale;
        }
        if *vis != Visibility::Visible {
            *vis = Visibility::Visible;
        }

        if (st.as_ref().distance_meters - distance_m).abs() > 1e-3
            || st.as_ref().smoothed_anchor_px != Some(final_anchor)
            || (st.as_ref().current_alpha - target_alpha).abs() > 1e-4
            || st.as_ref().settled != anchor_converged
        {
            st.distance_meters = distance_m;
            st.smoothed_anchor_px = Some(final_anchor);
            st.current_alpha = target_alpha;
            st.settled = anchor_converged;
        }
    }
}
