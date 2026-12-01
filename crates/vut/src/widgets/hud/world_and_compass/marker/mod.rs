//! 3D-to-2D diegetic world-space waypoint marker with off-screen edge clamping.

use core::fmt::Write as _;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{
    A11yRole, ContourRimSpec, RgbaColor, ShapeContour, StylizedSurfaceSpec, TextRole,
    solve_screen_edge_marker,
};

use super::active_accent_color;
use crate::{
    accessibility::A11yNode,
    environment::VutEnvironment,
    responsive::ViewportMetricsRes,
    style::{HasModifier, Modifier},
    surfaces::ContourSurface,
    theme::{ActiveTheme, InkRole, SurfaceRole, ThemedStyle},
    widget::Widget,
};

const MARKER_DEFAULT_EDGE_MARGIN_PX: f32 = 36.0;
const MARKER_FALLBACK_WIDTH_PX: f32 = 164.0;
const MARKER_FALLBACK_HEIGHT_PX: f32 = 30.0;
const MARKER_CHAMFER_PX: f32 = 7.0;
const MARKER_DIAMOND_SIZE_PX: f32 = 7.0;
const MARKER_ARROW_SIZE_PX: f32 = 8.0;
const MARKER_OBSIDIAN_FILL: RgbaColor = RgbaColor::new(0.035, 0.045, 0.068, 0.84);
const MARKER_RIM_TINT: RgbaColor = RgbaColor::new(0.84, 0.90, 0.98, 0.24);
const MARKER_DIVIDER_TINT: Color = Color::srgba(1.0, 1.0, 1.0, 0.22);
const MARKER_SUBPIXEL_SNAP_STEPS: f32 = 2.0;

#[inline]
fn quantize_marker_coord(px: f32) -> f32 {
    (px * MARKER_SUBPIXEL_SNAP_STEPS).round() / MARKER_SUBPIXEL_SNAP_STEPS
}

/// Live 3D-to-2D projection state for [`WorldSpaceMarker`].
#[derive(Component, Debug, Clone)]
pub struct WorldSpaceMarkerState {
    /// Target 3D world position.
    pub world_pos: Vec3,
    /// Display tag (e.g., `"Objective"`, `"Extraction"`).
    pub label: String,
    /// Distance in meters from the active 3D camera.
    pub distance_meters: f32,
    /// Safe viewport edge margin in logical px for off-screen clamping.
    pub edge_margin_px: f32,
    /// `true` when target projects inside the viewport margin.
    pub in_bounds: bool,
    /// Clamped screen coordinates `[x, y]` in logical px.
    pub screen_pos: Vec2,
    /// Edge arrow heading angle in radians (`0` = right, `+pi/2` = down).
    pub edge_angle_rad: f32,
}

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct WorldMarkerArrow;

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct WorldMarkerDiamond;

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct WorldMarkerDistanceText;

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct WorldMarkerParts {
    arrow: Entity,
    diamond: Entity,
    dist_text: Entity,
}

/// 3D world-space waypoint marker that automatically projects onto 2D HUD coordinates and
/// clamps off-screen or behind-camera targets to the screen edge with a directional chevron.
#[derive(Debug)]
pub struct WorldSpaceMarker {
    /// Target 3D world coordinates.
    pub world_pos: Vec3,
    /// Waypoint title.
    pub label: String,
    /// Viewport clamping margin in logical px (`36 px` default).
    pub edge_margin_px: f32,
    /// Style modifier.
    pub modifier: Modifier,
}

impl WorldSpaceMarker {
    /// Creates a new world-space waypoint marker at `world_pos`.
    #[must_use]
    pub fn new(world_pos: Vec3, label: impl Into<String>) -> Self {
        Self {
            world_pos,
            label: label.into(),
            edge_margin_px: MARKER_DEFAULT_EDGE_MARGIN_PX,
            modifier: Modifier::new(),
        }
    }

    /// Sets viewport edge clamping margin in logical px.
    #[must_use]
    pub const fn edge_margin(mut self, margin_px: f32) -> Self {
        self.edge_margin_px = margin_px.max(8.0);
        self
    }
}

impl HasModifier for WorldSpaceMarker {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for WorldSpaceMarker {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let contour_spec = StylizedSurfaceSpec::from_contour(ShapeContour::AsymmetricCutCard {
            cut_tl_px: 0.0,
            cut_tr_px: MARKER_CHAMFER_PX,
            cut_br_px: 0.0,
            cut_bl_px: MARKER_CHAMFER_PX,
        })
        .with_fill(MARKER_OBSIDIAN_FILL)
        .with_rim(ContourRimSpec {
            stroke_color: MARKER_RIM_TINT,
            stroke_width_px: 1.0,
            ..ContourRimSpec::default()
        });

        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                padding: UiRect {
                    left: Val::Px(10.0),
                    right: Val::Px(11.0),
                    top: Val::Px(5.0),
                    bottom: Val::Px(5.0),
                },
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            },
            ContourSurface::new(contour_spec),
            UiTransform::IDENTITY,
            WorldSpaceMarkerState {
                world_pos: self.world_pos,
                label: self.label.clone(),
                distance_meters: 0.0,
                edge_margin_px: self.edge_margin_px,
                in_bounds: true,
                screen_pos: Vec2::ZERO,
                edge_angle_rad: 0.0,
            },
            A11yNode::new(A11yRole::Status).label(self.label.clone()),
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);
        let marker = cmd.id();

        let mut arrow_ent = Entity::PLACEHOLDER;
        let mut diamond_ent = Entity::PLACEHOLDER;
        let mut dist_ent = Entity::PLACEHOLDER;
        cmd.with_children(|tag| {
            // Fixed-size 8x8 reticle slot holding both the on-screen diamond and off-screen
            // directional chevron so boundary crossings toggle `Visibility` with zero Taffy layout
            // churn and zero 1 px pill-width jitter.
            tag.spawn((
                Node {
                    width: Val::Px(MARKER_ARROW_SIZE_PX),
                    height: Val::Px(MARKER_ARROW_SIZE_PX),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|slot| {
                diamond_ent = slot
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            width: Val::Px(MARKER_DIAMOND_SIZE_PX),
                            height: Val::Px(MARKER_DIAMOND_SIZE_PX),
                            ..default()
                        },
                        Visibility::Inherited,
                        ThemedStyle {
                            surface: Some(SurfaceRole::Primary),
                            force_borderless: true,
                            ..default()
                        },
                        UiTransform::from_rotation(Rot2::radians(core::f32::consts::FRAC_PI_4)),
                        WorldMarkerDiamond,
                        Pickable::IGNORE,
                    ))
                    .id();

                arrow_ent = slot
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            width: Val::Px(MARKER_ARROW_SIZE_PX),
                            height: Val::Px(MARKER_ARROW_SIZE_PX),
                            border: UiRect {
                                top: Val::Px(2.0),
                                right: Val::Px(2.0),
                                left: Val::Px(0.0),
                                bottom: Val::Px(0.0),
                            },
                            ..default()
                        },
                        Visibility::Hidden,
                        BorderColor::all(active_accent_color(None)),
                        UiTransform::IDENTITY,
                        WorldMarkerArrow,
                        Pickable::IGNORE,
                    ))
                    .id();
            });

            tag.spawn((
                Text::new(self.label),
                TextLayout::no_wrap(),
                ThemedStyle::text(TextRole::Caption, InkRole::OnSurface),
                Pickable::IGNORE,
            ));

            tag.spawn((
                Node {
                    width: Val::Px(1.0),
                    height: Val::Px(11.0),
                    ..default()
                },
                BackgroundColor(MARKER_DIVIDER_TINT),
                Pickable::IGNORE,
            ));

            dist_ent = tag
                .spawn((
                    Text::new("0m"),
                    TextLayout::no_wrap(),
                    ThemedStyle::text(TextRole::Numeric, InkRole::Accent),
                    WorldMarkerDistanceText,
                    Pickable::IGNORE,
                ))
                .id();
        });
        cmd.insert(WorldMarkerParts {
            arrow: arrow_ent,
            diamond: diamond_ent,
            dist_text: dist_ent,
        });

        marker
    }
}

type WorldMarkerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut WorldSpaceMarkerState,
        &'static Node,
        Option<&'static Visibility>,
        &'static mut UiTransform,
        &'static mut A11yNode,
        Option<Ref<'static, ComputedNode>>,
        Option<Ref<'static, InheritedVisibility>>,
        Option<&'static WorldMarkerParts>,
    ),
    (Without<WorldMarkerArrow>, Without<WorldMarkerDiamond>),
>;

type MarkerArrowQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Visibility,
        &'static mut UiTransform,
        &'static mut BorderColor,
    ),
    (
        With<WorldMarkerArrow>,
        Without<WorldSpaceMarkerState>,
        Without<WorldMarkerDiamond>,
    ),
>;

type MarkerDiamondQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Visibility,
    (
        With<WorldMarkerDiamond>,
        Without<WorldSpaceMarkerState>,
        Without<WorldMarkerArrow>,
    ),
>;

fn marker_logical_size(computed_opt: Option<&ComputedNode>) -> Vec2 {
    computed_opt.map_or(
        Vec2::new(MARKER_FALLBACK_WIDTH_PX, MARKER_FALLBACK_HEIGHT_PX),
        |c| {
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
                Vec2::new(MARKER_FALLBACK_WIDTH_PX, MARKER_FALLBACK_HEIGHT_PX)
            }
        },
    )
}

#[derive(bevy::ecs::system::SystemParam)]
pub(in crate::widgets::hud) struct WorldMarkerEnv<'w> {
    viewport: Option<Res<'w, ViewportMetricsRes>>,
    ui_scale: Option<Res<'w, UiScale>>,
    theme: Option<Res<'w, ActiveTheme>>,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(in crate::widgets::hud) fn update_world_space_markers(
    cameras: Query<'_, '_, (Entity, Ref<'_, Camera>, Ref<'_, GlobalTransform>), With<Camera3d>>,
    env: WorldMarkerEnv<'_>,
    mut markers: WorldMarkerQuery<'_, '_>,
    mut arrows: MarkerArrowQuery<'_, '_>,
    mut diamonds: MarkerDiamondQuery<'_, '_>,
    mut distances: Query<'_, '_, &mut Text, With<WorldMarkerDistanceText>>,
    mut cache: Local<'_, (Option<Entity>, u32, String)>,
) {
    let Some((cam_ent, cam, cam_gt)) = cameras.iter().next() else {
        return;
    };
    let safe_ui_scale = env.ui_scale.as_deref().map_or(1.0, |u| {
        if u.0.is_finite() {
            u.0.clamp(0.25, 4.0)
        } else {
            1.0
        }
    });
    let (last_cam, last_scale_bits, dist_buf) = &mut *cache;
    let cam_or_scale_swapped =
        *last_cam != Some(cam_ent) || *last_scale_bits != safe_ui_scale.to_bits();
    if cam_or_scale_swapped {
        *last_cam = Some(cam_ent);
        *last_scale_bits = safe_ui_scale.to_bits();
    }
    let env_changed = cam_or_scale_swapped
        || cam.is_changed()
        || cam_gt.is_changed()
        || env.viewport.as_ref().is_some_and(DetectChanges::is_changed)
        || env.theme.as_ref().is_some_and(DetectChanges::is_changed);
    let accent = BorderColor::all(active_accent_color(env.theme.as_deref()));
    let raw_vp = cam.logical_viewport_size().unwrap_or_else(|| {
        env.viewport.as_ref().map_or(Vec2::new(1280.0, 720.0), |v| {
            Vec2::new(v.0.logical_size[0], v.0.logical_size[1])
        })
    });
    let vp_size = raw_vp / safe_ui_scale;
    let cam_pos = cam_gt.translation();
    let cam_forward = cam_gt.forward().as_vec3();

    for (mut st, node, vis_self, mut ui_tf, mut a11y, computed_opt, vis_opt, parts_opt) in
        &mut markers
    {
        if crate::widgets::hud::is_hud_node_hidden(Some(node), vis_self, vis_opt.as_ref()) {
            continue;
        }
        let dirty = env_changed
            || st.is_changed()
            || vis_opt.as_ref().is_some_and(DetectChanges::is_changed)
            || computed_opt.as_ref().is_some_and(DetectChanges::is_changed);
        if !dirty {
            continue;
        }
        let world_pos = st.as_ref().world_pos;
        let edge_margin = st.as_ref().edge_margin_px;
        let to_target = world_pos - cam_pos;
        let distance_meters = to_target.length();
        let behind = to_target.dot(cam_forward) < 0.0;
        let ndc = cam.world_to_ndc(&cam_gt, world_pos).unwrap_or(Vec3::ZERO);
        let sol =
            solve_screen_edge_marker(ndc.x, ndc.y, behind, [vp_size.x, vp_size.y], edge_margin);
        let next_screen_pos = Vec2::new(sol.screen_pos[0], sol.screen_pos[1]);
        if st.as_ref().distance_meters.to_bits() != distance_meters.to_bits()
            || st.as_ref().in_bounds != sol.in_bounds
            || st.as_ref().screen_pos != next_screen_pos
            || st.as_ref().edge_angle_rad.to_bits() != sol.edge_angle_rad.to_bits()
        {
            st.distance_meters = distance_meters;
            st.in_bounds = sol.in_bounds;
            st.screen_pos = next_screen_pos;
            st.edge_angle_rad = sol.edge_angle_rad;
        }

        let marker_size = marker_logical_size(computed_opt.as_deref());
        let max_left = (vp_size.x - marker_size.x - 10.0).max(6.0);
        let max_top = (vp_size.y - marker_size.y - 10.0).max(6.0);
        let next_translation = Val2::px(
            quantize_marker_coord((sol.screen_pos[0] - marker_size.x * 0.5).clamp(6.0, max_left)),
            quantize_marker_coord((sol.screen_pos[1] - marker_size.y * 0.5).clamp(6.0, max_top)),
        );
        if ui_tf.as_ref().translation != next_translation {
            ui_tf.translation = next_translation;
        }

        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "Distance in meters is non-negative and clamped before integer readout"
        )]
        let dist_m = distance_meters.clamp(0.0, 99_999.0).round() as u32;
        dist_buf.clear();
        if let Err(err) = write!(dist_buf, "{dist_m}m") {
            tracing::warn!("WorldSpaceMarker distance formatting failed: {err}");
        }
        if a11y.as_ref().value.as_deref() != Some(dist_buf.as_str()) {
            a11y.value = Some(dist_buf.clone());
        }
        let Some(parts) = parts_opt else {
            continue;
        };
        if let Ok(mut txt) = distances.get_mut(parts.dist_text)
            && txt.as_ref().0 != *dist_buf
        {
            txt.0.clone_from(dist_buf);
        }
        if let Ok(mut diamond_vis) = diamonds.get_mut(parts.diamond) {
            let next_vis = if sol.in_bounds {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if *diamond_vis.as_ref() != next_vis {
                *diamond_vis = next_vis;
            }
        }
        if let Ok((mut arrow_vis, mut tf, mut bc)) = arrows.get_mut(parts.arrow) {
            let next_vis = if sol.in_bounds {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
            if *arrow_vis.as_ref() != next_vis {
                *arrow_vis = next_vis;
            }
            let next_rot = Rot2::radians(sol.edge_angle_rad + core::f32::consts::FRAC_PI_4);
            if tf.as_ref().rotation != next_rot {
                tf.rotation = next_rot;
            }
            if *bc.as_ref() != accent {
                *bc = accent;
            }
        }
    }
}
