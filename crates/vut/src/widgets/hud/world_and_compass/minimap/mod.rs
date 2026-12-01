//! Precision tactical [`MinimapFrame`] with concentric range rings, live FOV sweep cone, and blips.

use core::f32::consts::{FRAC_PI_2, FRAC_PI_4};

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{
    A11yRole, ContourRimSpec, RgbaColor, ShapeContour, StylizedSurfaceSpec, TextRole,
    normalize_degrees,
};

use super::active_accent_color;
use crate::{
    accessibility::A11yNode,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    surfaces::ContourSurface,
    theme::{ActiveTheme, BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    widget::Widget,
};

const MINIMAP_DEFAULT_SIZE_PX: f32 = 160.0;
const MINIMAP_MIN_SIZE_PX: f32 = 96.0;
const MINIMAP_RING_RATIOS: [f32; 2] = [0.38, 0.70];
const MINIMAP_CROSSHAIR_TINT: Color = Color::srgba(0.84, 0.92, 1.0, 0.11);
const MINIMAP_RING_TINT: Color = Color::srgba(0.84, 0.92, 1.0, 0.14);
const MINIMAP_BEZEL_TICK_TINT: Color = Color::srgba(0.86, 0.94, 1.0, 0.34);
const MINIMAP_FOV_SWEEP_RAD: f32 = 1.08;
const MINIMAP_FOV_INNER_RATIO: f32 = 0.08;
const MINIMAP_FOV_FILL: RgbaColor = RgbaColor::new(0.24, 0.84, 0.86, 0.18);
const MINIMAP_HOSTILE_HALO: Color = Color::srgba(1.0, 0.32, 0.28, 0.28);
const MINIMAP_FRIENDLY_RING: Color = Color::srgba(0.32, 0.88, 0.96, 0.36);
const MINIMAP_NORTH_CHIP_BG: Color = Color::srgba(0.03, 0.045, 0.075, 0.88);
const MINIMAP_BLIP_SIZE_PX: f32 = 8.0;
const MINIMAP_BLIP_HALO_PX: f32 = 16.0;

/// Rotation mode for [`MinimapFrame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MinimapOrientation {
    /// North stays fixed at top; player arrow and FOV cone rotate.
    #[default]
    NorthLock,
    /// Map rotates around player heading; player arrow and FOV cone stay pointing up.
    PlayerRotating,
}

/// Normalized radar blip on a [`MinimapFrame`] (`[-1.0, 1.0]` relative to minimap center).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapBlip {
    /// Normalized offset `[x, y]` in `-1.0..=1.0`.
    pub offset: Vec2,
    /// Hostile/warning highlight vs friendly/primary accent.
    pub hostile: bool,
}

/// Live state for [`MinimapFrame`].
#[derive(Component, Debug, Clone)]
pub struct MinimapFrameState {
    /// Player heading in degrees (`0` = North).
    pub heading_deg: f32,
    /// Zoom factor (`1.0` default).
    pub zoom: f32,
    /// Orientation mode (`NorthLock` or `PlayerRotating`).
    pub orientation: MinimapOrientation,
    /// Active radar blips.
    pub blips: Vec<MinimapBlip>,
}

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct MinimapCanvas;

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct MinimapHeadingArrow;

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct MinimapFovCone;

#[derive(Component, Debug, Clone, Copy)]
pub(in crate::widgets::hud) struct MinimapParts {
    canvas: Entity,
    arrow: Entity,
    fov_cone: Entity,
}

/// Masked circular or contoured [`MinimapFrame`] with concentric radar rings, rotating FOV vision
/// wedge, optional render-target texture, heading chevron, and directional POI blips.
#[derive(Debug)]
pub struct MinimapFrame {
    /// Frame diameter/size in logical px (`160 px` default).
    pub size_px: f32,
    /// Circular radar (`true`) vs rounded tactical square (`false`).
    pub circular: bool,
    /// Optional render-target texture handle.
    pub map_texture: Option<Handle<Image>>,
    /// Initial orientation mode.
    pub orientation: MinimapOrientation,
    /// Initial player heading in degrees.
    pub heading_deg: f32,
    /// Initial radar blips.
    pub blips: Vec<MinimapBlip>,
    /// Optional analytical [`ShapeContour`](vut_core::ShapeContour) frame silhouette.
    pub frame_contour: Option<ShapeContour>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Default for MinimapFrame {
    fn default() -> Self {
        Self::new(MINIMAP_DEFAULT_SIZE_PX)
    }
}

impl MinimapFrame {
    /// Creates a new circular minimap frame of `size_px`.
    #[must_use]
    pub const fn new(size_px: f32) -> Self {
        Self {
            size_px: size_px.max(MINIMAP_MIN_SIZE_PX),
            circular: true,
            map_texture: None,
            orientation: MinimapOrientation::NorthLock,
            heading_deg: 0.0,
            blips: Vec::new(),
            frame_contour: None,
            modifier: Modifier::new(),
        }
    }

    /// Selects circular (`true`) or rounded-square (`false`) mask shape.
    #[must_use]
    pub const fn circular(mut self, circular: bool) -> Self {
        self.circular = circular;
        self
    }

    /// Applies a [`ShapeContour::SunburstArch`] Art Deco crown silhouette.
    #[must_use]
    pub const fn sunburst_arch(mut self, arch_height_ratio: f32, radius_px: f32) -> Self {
        self.circular = false;
        self.frame_contour = Some(ShapeContour::SunburstArch {
            arch_height_ratio,
            radius_px,
        });
        self
    }

    /// Applies an arbitrary analytical [`ShapeContour`] frame mask.
    #[must_use]
    pub const fn frame_contour(mut self, contour: ShapeContour) -> Self {
        self.circular = matches!(contour, ShapeContour::Circle);
        self.frame_contour = Some(contour);
        self
    }

    /// Binds a live render-target `Handle<Image>` to the minimap canvas.
    #[must_use]
    pub fn texture(mut self, handle: Handle<Image>) -> Self {
        self.map_texture = Some(handle);
        self
    }

    /// Sets orientation mode (`NorthLock` or `PlayerRotating`).
    #[must_use]
    pub const fn orientation(mut self, orientation: MinimapOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Sets initial player heading in degrees.
    #[must_use]
    pub fn heading(mut self, deg: f32) -> Self {
        self.heading_deg = normalize_degrees(deg);
        self
    }

    /// Sets initial radar blips.
    #[must_use]
    pub fn blips(mut self, blips: Vec<MinimapBlip>) -> Self {
        self.blips = blips;
        self
    }
}

impl HasModifier for MinimapFrame {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn spawn_minimap_grid_and_rings(c: &mut ChildSpawnerCommands<'_>, half: f32) {
    let diameter = (2.0 * half).max(4.0);
    // Concentric tactical range rings.
    for ratio in MINIMAP_RING_RATIOS {
        let ring_d = (diameter * ratio).round();
        let off = ((diameter - ring_d) * 0.5).round();
        c.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(off),
                top: Val::Px(off),
                width: Val::Px(ring_d),
                height: Val::Px(ring_d),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BorderColor::all(MINIMAP_RING_TINT),
            Pickable::IGNORE,
        ));
    }

    // Orthogonal primary crosshairs.
    c.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px((half - 0.5).round()),
            top: Val::Px(6.0),
            width: Val::Px(1.0),
            height: Val::Px((diameter - 12.0).max(4.0)),
            ..default()
        },
        BackgroundColor(MINIMAP_CROSSHAIR_TINT),
        Pickable::IGNORE,
    ));
    c.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px((half - 0.5).round()),
            left: Val::Px(6.0),
            width: Val::Px((diameter - 12.0).max(4.0)),
            height: Val::Px(1.0),
            ..default()
        },
        BackgroundColor(MINIMAP_CROSSHAIR_TINT),
        Pickable::IGNORE,
    ));

    // Subtle cardinal perimeter tick notches (E, S, W — North gets the crisp 'N' chip).
    let perimeter_ticks: [(Val, Val, Val, Val, f32, f32); 3] = [
        (
            Val::Px((half - 0.5).round()),
            Val::Auto,
            Val::Auto,
            Val::Px(3.0),
            6.0,
            1.5,
        ),
        (
            Val::Auto,
            Val::Px(3.0),
            Val::Px((half - 0.5).round()),
            Val::Auto,
            1.5,
            6.0,
        ),
        (
            Val::Px((half - 0.5).round()),
            Val::Auto,
            Val::Px(3.0),
            Val::Auto,
            6.0,
            1.5,
        ),
    ];
    for (top, bottom, left, right, w, h) in perimeter_ticks {
        c.spawn((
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
            BackgroundColor(MINIMAP_BEZEL_TICK_TINT),
            Pickable::IGNORE,
        ));
    }
}

fn spawn_minimap_blips(
    c: &mut ChildSpawnerCommands<'_>,
    half: f32,
    blips: &[MinimapBlip],
    contour_opt: Option<ShapeContour>,
) {
    let sz = [half * 2.0, half * 2.0];
    for blip in blips {
        let mut ox = blip.offset.x.clamp(-0.82, 0.82) * (half - 14.0);
        let mut oy = -blip.offset.y.clamp(-0.82, 0.82) * (half - 14.0);
        if let Some(contour) = contour_opt {
            for _ in 0..8 {
                if contour.signed_distance([ox, oy], sz) <= -9.0 {
                    break;
                }
                ox *= 0.85;
                oy *= 0.85;
            }
        }
        let halo_x = (half + ox - MINIMAP_BLIP_HALO_PX * 0.5).round();
        let halo_y = (half + oy - MINIMAP_BLIP_HALO_PX * 0.5).round();
        c.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(halo_x),
                top: Val::Px(halo_y),
                width: Val::Px(MINIMAP_BLIP_HALO_PX),
                height: Val::Px(MINIMAP_BLIP_HALO_PX),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::MAX,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(if blip.hostile {
                MINIMAP_HOSTILE_HALO
            } else {
                Color::NONE
            }),
            BorderColor::all(if blip.hostile {
                MINIMAP_HOSTILE_HALO
            } else {
                MINIMAP_FRIENDLY_RING
            }),
            Pickable::IGNORE,
        ))
        .with_children(|slot| {
            let mut pip = slot.spawn((
                Node {
                    width: Val::Px(MINIMAP_BLIP_SIZE_PX),
                    height: Val::Px(MINIMAP_BLIP_SIZE_PX),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(if blip.hostile {
                        SurfaceRole::Danger
                    } else {
                        SurfaceRole::Primary
                    }),
                    radius: Some(if blip.hostile {
                        RadiusRole::None
                    } else {
                        RadiusRole::Full
                    }),
                    force_borderless: true,
                    ..default()
                },
                Pickable::IGNORE,
            ));
            if blip.hostile {
                pip.insert(UiTransform::from_rotation(Rot2::radians(FRAC_PI_4)));
            }
        });
    }
}

impl Widget for MinimapFrame {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let radius = if self.circular {
            RadiusRole::Full
        } else {
            RadiusRole::Lg
        };
        let sz = self.size_px;
        let half = sz * 0.5;
        let blips = self.blips;
        let custom_contour = self
            .frame_contour
            .or_else(|| self.modifier.effective_contour())
            .filter(|c| !matches!(c, ShapeContour::Rect));
        let frame_style = if custom_contour.is_some() {
            ThemedStyle {
                surface: None,
                border: None,
                radius: Some(RadiusRole::None),
                elevation: None,
                force_borderless: true,
                ..default()
            }
        } else {
            ThemedStyle {
                surface: Some(SurfaceRole::Sunken),
                border: Some(BorderRole::Outline),
                radius: Some(radius),
                elevation: Some(3),
                ..default()
            }
        };

        let mut cmd = parent.spawn((
            Node {
                width: Val::Px(sz),
                height: Val::Px(sz),
                overflow: Overflow::clip(),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            frame_style,
            MinimapFrameState {
                heading_deg: self.heading_deg,
                zoom: 1.0,
                orientation: self.orientation,
                blips: blips.clone(),
            },
            A11yNode::new(A11yRole::Image).label("Minimap"),
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);
        if let Some(contour) = self.frame_contour
            && self.modifier.contour_value().is_none()
            && self.modifier.skin_spec().is_none()
        {
            let spec = StylizedSurfaceSpec::from_contour(contour).with_rim(ContourRimSpec {
                stroke_color: RgbaColor::new(0.72, 0.80, 0.92, 0.42),
                stroke_width_px: 1.5,
                ..ContourRimSpec::default()
            });
            cmd.insert(ContourSurface::new(spec).with_surface_role(SurfaceRole::Sunken));
        }
        let minimap = cmd.id();

        let fov_spec = StylizedSurfaceSpec::from_contour(ShapeContour::AnnularSector {
            inner_r_ratio: MINIMAP_FOV_INNER_RATIO,
            start_rad: -FRAC_PI_2 - MINIMAP_FOV_SWEEP_RAD * 0.5,
            sweep_rad: MINIMAP_FOV_SWEEP_RAD,
            gap_px: 0.0,
        })
        .with_fill(MINIMAP_FOV_FILL);
        let cone_size = (sz * 0.72).round();
        let cone_off = ((sz - cone_size) * 0.5).round();

        let mut canvas_ent = Entity::PLACEHOLDER;
        let mut arrow_ent = Entity::PLACEHOLDER;
        let mut fov_ent = Entity::PLACEHOLDER;
        cmd.with_children(|frame| {
            let mut canvas = frame.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                UiTransform::IDENTITY,
                MinimapCanvas,
                Pickable::IGNORE,
            ));
            if let Some(tex) = self.map_texture {
                canvas.insert(ImageNode::new(tex));
            }
            canvas.with_children(|c| {
                spawn_minimap_grid_and_rings(c, half);
                spawn_minimap_blips(c, half, &blips, custom_contour);
            });
            canvas_ent = canvas.id();

            // Analytical GPU radar vision cone rotating cleanly with heading.
            fov_ent = frame
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(cone_off),
                        top: Val::Px(cone_off),
                        width: Val::Px(cone_size),
                        height: Val::Px(cone_size),
                        ..default()
                    },
                    ContourSurface::new(fov_spec),
                    UiTransform::IDENTITY,
                    MinimapFovCone,
                    Pickable::IGNORE,
                ))
                .id();

            // Crisp player directional chevron + centered anchor dot.
            frame.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(5.0),
                    height: Val::Px(5.0),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(Color::WHITE),
                Pickable::IGNORE,
            ));
            arrow_ent = frame
                .spawn((
                    Node {
                        width: Val::Px(11.0),
                        height: Val::Px(11.0),
                        border: UiRect {
                            left: Val::Px(2.5),
                            top: Val::Px(2.5),
                            right: Val::Px(0.0),
                            bottom: Val::Px(0.0),
                        },
                        ..default()
                    },
                    BorderColor::all(active_accent_color(None)),
                    UiTransform::from_rotation(Rot2::radians(FRAC_PI_4)),
                    MinimapHeadingArrow,
                    Pickable::IGNORE,
                ))
                .id();

            frame
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(4.0),
                        padding: UiRect::axes(Val::Px(5.0), Val::Px(1.0)),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundColor(MINIMAP_NORTH_CHIP_BG),
                    Pickable::IGNORE,
                ))
                .with_children(|n| {
                    n.spawn((
                        Text::new("N"),
                        TextLayout::no_wrap(),
                        ThemedStyle::text(TextRole::Caption, InkRole::Accent),
                        Pickable::IGNORE,
                    ));
                });
        });
        cmd.insert(MinimapParts {
            canvas: canvas_ent,
            arrow: arrow_ent,
            fov_cone: fov_ent,
        });

        minimap
    }
}

type MinimapChangedQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static MinimapFrameState,
        &'static Node,
        Option<&'static Visibility>,
        Option<Ref<'static, InheritedVisibility>>,
        Option<&'static MinimapParts>,
    ),
    Or<(
        Added<MinimapFrameState>,
        Changed<MinimapFrameState>,
        Changed<InheritedVisibility>,
    )>,
>;

type MinimapCanvasQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut UiTransform,
    (
        With<MinimapCanvas>,
        Without<MinimapHeadingArrow>,
        Without<MinimapFovCone>,
    ),
>;

type MinimapFovQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut UiTransform, &'static mut ContourSurface),
    (
        With<MinimapFovCone>,
        Without<MinimapCanvas>,
        Without<MinimapHeadingArrow>,
    ),
>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(in crate::widgets::hud) fn sync_minimap_frames(
    theme: Option<Res<'_, ActiveTheme>>,
    minimaps: MinimapChangedQuery<'_, '_>,
    mut canvases: MinimapCanvasQuery<'_, '_>,
    mut fov_cones: MinimapFovQuery<'_, '_>,
    mut arrows: Query<'_, '_, (&mut UiTransform, &mut BorderColor), With<MinimapHeadingArrow>>,
) {
    let theme_changed = theme.as_ref().is_some_and(DetectChanges::is_changed);
    if minimaps.is_empty() && !theme_changed {
        return;
    }
    let accent_color = active_accent_color(theme.as_deref());
    let accent = BorderColor::all(accent_color);
    let accent_srgba = accent_color.to_srgba();
    let fov_tint = RgbaColor::new(
        accent_srgba.red,
        accent_srgba.green,
        accent_srgba.blue,
        0.20,
    );

    if theme_changed {
        for (_, mut bc) in &mut arrows {
            if *bc.as_ref() != accent {
                *bc = accent;
            }
        }
        for (_, mut cs) in &mut fov_cones {
            if cs.as_ref().spec.fill != Some(fov_tint) {
                cs.spec.fill = Some(fov_tint);
            }
        }
    }
    for (st, node, vis_self, vis_opt, parts_opt) in &minimaps {
        if crate::widgets::hud::is_hud_node_hidden(Some(node), vis_self, vis_opt.as_ref()) {
            continue;
        }
        let Some(parts) = parts_opt else {
            continue;
        };
        let heading_rad = st.heading_deg.to_radians();
        if let Ok(mut tf) = canvases.get_mut(parts.canvas) {
            let next_rot = match st.orientation {
                MinimapOrientation::NorthLock => Rot2::IDENTITY,
                MinimapOrientation::PlayerRotating => Rot2::radians(-heading_rad),
            };
            if tf.as_ref().rotation != next_rot {
                tf.rotation = next_rot;
            }
        }
        if let Ok((mut tf, mut cs)) = fov_cones.get_mut(parts.fov_cone) {
            let next_rot = match st.orientation {
                MinimapOrientation::NorthLock => Rot2::radians(heading_rad),
                MinimapOrientation::PlayerRotating => Rot2::IDENTITY,
            };
            if tf.as_ref().rotation != next_rot {
                tf.rotation = next_rot;
            }
            if cs.as_ref().spec.fill != Some(fov_tint) {
                cs.spec.fill = Some(fov_tint);
            }
        }
        if let Ok((mut tf, mut bc)) = arrows.get_mut(parts.arrow) {
            let next_rot = match st.orientation {
                MinimapOrientation::NorthLock => Rot2::radians(FRAC_PI_4 + heading_rad),
                MinimapOrientation::PlayerRotating => Rot2::radians(FRAC_PI_4),
            };
            if tf.as_ref().rotation != next_rot {
                tf.rotation = next_rot;
            }
            if *bc.as_ref() != accent {
                *bc = accent;
            }
        }
    }
}
