//! Analytical [`ShapeContour::AnnularSector`] pie-wedge slices, vector pointer arrow, and
//! SDF / W3C SVG slice icon synchronization for [`RadialMenu`](super::RadialMenu).

use core::f32::consts::{FRAC_PI_2, TAU};

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{
    ColorScheme, ContourRimSpec, GradientFillSpec, RgbaColor, ShapeContour, StylizedSurfaceSpec,
    TextRole, ThemeSpec,
};

use super::{
    RADIAL_POINTER_BOX_W_PX, RadialGeometry, RadialHubDetailText, RadialHubTitleText,
    RadialMenuState, RadialPointerNode, RadialPointerStem, attach_radial_slice_click_observer,
};
use crate::{
    surfaces::{ContourSurface, VutIconSurface},
    theme::{ActiveTheme, InkRole, SurfaceRole, ThemeTokens, ThemedStyle},
};

/// Crisp SDF glyph size inside radial slices (`20 px`).
const RADIAL_PIE_ICON_SIZE_PX: f32 = 20.0;
/// Crisp W3C SVG icon size inside radial slices (`21 px`).
#[cfg(feature = "svg")]
const RADIAL_SVG_ICON_SIZE_PX: f32 = 21.0;
/// Outward radial step (`px`) applied to the highlighted pie wedge for crisp selection feedback.
const RADIAL_WEDGE_POP_PX: f32 = 7.0;
/// Radial gap (`px`) between the concentric circular hub medallion and the inner wedge arcs.
const RADIAL_PIE_HUB_MOAT_PX: f32 = 7.0;
/// Air gap (`px`) between the radial pointer arrowhead tip and the nearest slice card edge.
const RADIAL_POINTER_CARD_GAP_PX: f32 = 10.0;

#[derive(Clone, Copy)]
struct PiePalette {
    inner_fill: RgbaColor,
    mid_fill: RgbaColor,
    outer_fill: RgbaColor,
    idle_rim: RgbaColor,
    inner_collar: RgbaColor,
    hub_inner: RgbaColor,
    hub_outer: RgbaColor,
    primary: RgbaColor,
    is_light: bool,
}

impl PiePalette {
    fn from_theme(spec: Option<&ThemeSpec>) -> Self {
        let Some(t) = spec else {
            return Self::dark_default(RgbaColor::new(0.16, 0.68, 0.92, 1.0));
        };
        let p = t.colors.primary.solid;
        if t.scheme == ColorScheme::Light {
            let base = t.colors.surface_container.with_alpha(0.86);
            let outer = t.colors.surface.with_alpha(0.97);
            let inner = p
                .with_alpha(0.08)
                .over(t.colors.surface_container_high.with_alpha(0.64));
            Self {
                inner_fill: inner,
                mid_fill: base,
                outer_fill: outer,
                idle_rim: t.colors.outline.with_alpha(0.32),
                inner_collar: p.with_alpha(0.14),
                hub_inner: t.colors.surface.with_alpha(0.96),
                hub_outer: t.colors.surface_container_low.with_alpha(0.82),
                primary: p,
                is_light: true,
            }
        } else {
            // Radial translucent-to-opaque ramp: sheer atmospheric inner collar transitioning
            // smoothly into deep high-contrast slate toward the outer rim.
            let c_low = t.colors.surface_container;
            let inner = RgbaColor::new(
                (c_low.r * 0.85 + 0.022).clamp(0.0, 1.0),
                (c_low.g * 0.88 + 0.032).clamp(0.0, 1.0),
                (c_low.b * 0.94 + 0.056).clamp(0.0, 1.0),
                0.44,
            );
            let mid = p.with_alpha(0.08).over(RgbaColor::new(
                (inner.r + 0.024).clamp(0.0, 1.0),
                (inner.g + 0.032).clamp(0.0, 1.0),
                (inner.b + 0.050).clamp(0.0, 1.0),
                0.78,
            ));
            let outer = p.with_alpha(0.14).over(RgbaColor::new(
                (inner.r + 0.046).clamp(0.0, 1.0),
                (inner.g + 0.058).clamp(0.0, 1.0),
                (inner.b + 0.086).clamp(0.0, 1.0),
                0.96,
            ));
            Self {
                inner_fill: inner,
                mid_fill: mid,
                outer_fill: outer,
                idle_rim: RgbaColor::new(0.76, 0.88, 0.98, 0.28),
                inner_collar: p.with_alpha(0.22),
                hub_inner: RgbaColor::new(
                    (c_low.r * 0.70 + 0.020).clamp(0.0, 1.0),
                    (c_low.g * 0.72 + 0.028).clamp(0.0, 1.0),
                    (c_low.b * 0.80 + 0.048).clamp(0.0, 1.0),
                    0.94,
                ),
                hub_outer: RgbaColor::new(
                    (inner.r + 0.035).clamp(0.0, 1.0),
                    (inner.g + 0.048).clamp(0.0, 1.0),
                    (inner.b + 0.078).clamp(0.0, 1.0),
                    0.68,
                ),
                primary: p,
                is_light: false,
            }
        }
    }

    const fn dark_default(primary: RgbaColor) -> Self {
        Self {
            inner_fill: RgbaColor::new(0.052, 0.072, 0.125, 0.44),
            mid_fill: RgbaColor::new(0.072, 0.096, 0.162, 0.78),
            outer_fill: RgbaColor::new(0.098, 0.130, 0.210, 0.96),
            idle_rim: RgbaColor::new(0.76, 0.88, 0.98, 0.28),
            inner_collar: primary.with_alpha(0.22),
            hub_inner: RgbaColor::new(0.052, 0.068, 0.118, 0.94),
            hub_outer: RgbaColor::new(0.078, 0.106, 0.178, 0.68),
            primary,
            is_light: false,
        }
    }
}

/// Concentric circular [`ShapeContour::Circle`] center medallion for pie-wedge [`RadialMenu`](super::RadialMenu)s.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialPieHubMedallion {
    /// Owning [`RadialMenu`](super::RadialMenu) entity.
    pub menu: Entity,
}

/// Pooled full-ring [`ShapeContour::AnnularSector`] pie-wedge overlay for one radial slot.
#[derive(Component, Debug, Clone, Copy)]
#[require(crate::animations::SpringTransform)]
pub struct RadialWedgeOverlay {
    /// Owning [`RadialMenu`](super::RadialMenu) entity.
    pub menu: Entity,
    /// Zero-based slot index on the page.
    pub slot: usize,
}

/// Pooled analytical SDF [`VutIconSurface`] inside a radial slice card.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialSliceGlyph {
    /// Owning [`RadialMenu`](super::RadialMenu) entity.
    pub menu: Entity,
    /// Zero-based slot index on the page.
    pub slot: usize,
}

/// Pooled `HiDPI`-cached W3C SVG icon inside a radial slice card.
#[cfg(feature = "svg")]
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialSliceSvg {
    /// Owning [`RadialMenu`](super::RadialMenu) entity.
    pub menu: Entity,
    /// Zero-based slot index on the page.
    pub slot: usize,
}

#[inline]
fn color_to_rgba(c: Color) -> RgbaColor {
    let s = c.to_srgba();
    RgbaColor::new(s.red, s.green, s.blue, s.alpha)
}

/// Computes `(inner_r, outer_r)` for the card-mode radial pointer arrow along `angle_rad` using
/// exact ray-to-rectangle intersection so diagonal arrows never touch or overlap slice cards.
#[must_use]
pub(in crate::widgets::radial_menu) fn radial_pointer_radii(
    geom: RadialGeometry,
    angle_rad: f32,
) -> (f32, f32) {
    let dx = angle_rad.sin().abs();
    let dy = angle_rad.cos().abs();
    let tx = if dx > 1.0e-3 {
        (geom.slice_width_px * 0.5) / dx
    } else {
        f32::MAX
    };
    let ty = if dy > 1.0e-3 {
        (geom.slice_height_px * 0.5) / dy
    } else {
        f32::MAX
    };
    let card_inward = tx.min(ty);
    let inner_r = (geom.hub_diameter_px * 0.31).max(40.0);
    let outer_r = (geom.orbit_px - card_inward - RADIAL_POINTER_CARD_GAP_PX).max(inner_r + 18.0);
    (inner_r, outer_r)
}

pub(super) fn spawn_radial_pointer_arrow(
    ring: &mut ChildSpawnerCommands<'_>,
    menu: Entity,
    geom: RadialGeometry,
    #[cfg_attr(
        feature = "svg",
        expect(unused_variables, reason = "SVG arrow binds InkRole::Accent")
    )]
    theme: &ThemeTokens,
) {
    let (inner_r, outer_r) = radial_pointer_radii(geom, 0.0);
    let center = geom.diameter_px * 0.5;
    let arrow_h = (outer_r - inner_r).max(18.0);
    ring.spawn((
        RadialPointerNode { menu },
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(center - RADIAL_POINTER_BOX_W_PX * 0.5),
            top: Val::Px(center - outer_r),
            width: Val::Px(RADIAL_POINTER_BOX_W_PX),
            height: Val::Px(outer_r * 2.0),
            display: Display::None,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::FlexStart,
            ..default()
        },
        UiTransform::IDENTITY,
        Visibility::Hidden,
        Pickable::IGNORE,
    ))
    .with_children(|ptr| {
        #[cfg(feature = "svg")]
        {
            ptr.spawn((
                RadialPointerStem { menu },
                Node {
                    width: Val::Px(RADIAL_POINTER_BOX_W_PX),
                    height: Val::Px(arrow_h),
                    ..default()
                },
                ImageNode::default(),
                crate::vector::SvgSurface {
                    source: crate::vector::SvgSource::from_svg_str(
                        vut_core::vector_icons::POINTER_ARROW_UP,
                    ),
                    fit: vut_core::SvgFitMode::Contain,
                    ink: Some(InkRole::Accent),
                    color_override: None,
                    mirror_in_rtl: false,
                    opacity: 0.95,
                    last_key: None,
                },
                Pickable::IGNORE,
            ));
        }
        #[cfg(not(feature = "svg"))]
        {
            ptr.spawn((
                super::RadialPointerHead { menu },
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(2.0),
                    width: Val::Px(9.0),
                    height: Val::Px(9.0),
                    border: UiRect {
                        left: Val::Px(2.5),
                        top: Val::Px(2.5),
                        right: Val::Px(0.0),
                        bottom: Val::Px(0.0),
                    },
                    ..default()
                },
                BorderColor::all(theme.primary),
                UiTransform::from_rotation(Rot2::radians(core::f32::consts::FRAC_PI_4)),
                Pickable::IGNORE,
            ));
            ptr.spawn((
                RadialPointerStem { menu },
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(3.0),
                    width: Val::Px(2.5),
                    height: Val::Px((arrow_h - 4.0).max(10.0)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(theme.primary),
                Pickable::IGNORE,
            ));
        }
    });
}

pub(super) fn spawn_radial_wedge_overlay(
    ring: &mut ChildSpawnerCommands<'_>,
    menu: Entity,
    slot: usize,
    bind_signal: Option<Entity>,
) {
    let wedge_id = ring
        .spawn((
            RadialWedgeOverlay { menu, slot },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                ..default()
            },
            ContourSurface::from_contour(ShapeContour::AnnularSector {
                inner_r_ratio: 0.42,
                start_rad: -FRAC_PI_2,
                sweep_rad: 0.0,
                gap_px: 4.0,
            })
            .with_surface_role(SurfaceRole::ContainerHigh),
            Visibility::Hidden,
            Name::new("RadialPieWedge"),
        ))
        .id();
    attach_radial_slice_click_observer(ring, wedge_id, menu, slot, bind_signal);
}

pub(super) fn spawn_radial_slice_glyph(
    card: &mut ChildSpawnerCommands<'_>,
    menu: Entity,
    slot: usize,
) {
    card.spawn((
        RadialSliceGlyph { menu, slot },
        Node {
            display: Display::None,
            width: Val::Px(RADIAL_PIE_ICON_SIZE_PX),
            height: Val::Px(RADIAL_PIE_ICON_SIZE_PX),
            margin: UiRect::bottom(Val::Px(2.0)),
            flex_shrink: 0.0,
            ..default()
        },
        VutIconSurface {
            glyph: None,
            ink: InkRole::OnSurface,
            opacity: 0.90,
            ..default()
        },
        Pickable::IGNORE,
    ));
}

#[cfg(feature = "svg")]
pub(super) fn spawn_radial_slice_svg(
    card: &mut ChildSpawnerCommands<'_>,
    menu: Entity,
    slot: usize,
) {
    card.spawn((
        RadialSliceSvg { menu, slot },
        Node {
            display: Display::None,
            width: Val::Px(RADIAL_SVG_ICON_SIZE_PX),
            height: Val::Px(RADIAL_SVG_ICON_SIZE_PX),
            margin: UiRect::bottom(Val::Px(2.0)),
            flex_shrink: 0.0,
            ..default()
        },
        ImageNode::default(),
        crate::vector::SvgSurface::from_svg_str(""),
        Pickable::IGNORE,
    ));
}

#[cfg(not(feature = "svg"))]
pub(super) const fn spawn_radial_slice_svg(
    _card: &mut ChildSpawnerCommands<'_>,
    _menu: Entity,
    _slot: usize,
) {
}

pub(super) fn spawn_radial_pie_center_hub(
    ring: &mut ChildSpawnerCommands<'_>,
    menu: Entity,
    geom: RadialGeometry,
    inner_ratio: f32,
) {
    let hub_d = (geom.diameter_px * inner_ratio.clamp(0.15, 0.85) - RADIAL_PIE_HUB_MOAT_PX * 2.0)
        .max(96.0)
        .floor();
    #[cfg(feature = "glass")]
    let hub_surface = {
        let mut glass = crate::surfaces::GlassSurface::liquid(24.0, 0.22)
            .with_contour(ShapeContour::Circle)
            .to_opaque_radial(0.965, 0.86);
        glass.inherit_theme_tint = false;
        if let Some(spec) = &mut glass.spec {
            spec.tint = RgbaColor::new(0.045, 0.102, 0.175, 0.95);
            spec.vibrancy = 1.18;
        }
        (
            glass,
            crate::surfaces::GlassVibe {
                kind: vut_core::GlassVibeKind::CausticShimmer,
                reflection_intensity: 0.14,
                fractal_intensity: 0.24,
                speed: 0.55,
                tilt: Vec2::new(0.14, -0.18),
                lift: 0.15,
                phase_secs: 0.0,
            },
        )
    };
    #[cfg(not(feature = "glass"))]
    let hub_surface = {
        let pal = PiePalette::dark_default(RgbaColor::new(0.16, 0.68, 0.92, 1.0));
        ContourSurface::new(
            StylizedSurfaceSpec::from_contour(ShapeContour::Circle)
                .with_gradient(GradientFillSpec::pulse(
                    pal.hub_inner,
                    pal.hub_inner,
                    pal.hub_outer,
                    0.7,
                ))
                .with_rim(ContourRimSpec {
                    stroke_color: pal.idle_rim,
                    stroke_width_px: 1.5,
                    ..ContourRimSpec::default()
                }),
        )
    };

    ring.spawn((
        RadialPieHubMedallion { menu },
        Node {
            width: Val::Px(hub_d),
            height: Val::Px(hub_d),
            padding: UiRect::all(Val::Px(14.0)),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: Val::Px(3.0),
            ..default()
        },
        hub_surface,
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
    ))
    .with_children(|inner| {
        inner.spawn((
            RadialHubTitleText(menu),
            Text::new(""),
            ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
            Pickable::IGNORE,
        ));
        inner.spawn((
            RadialHubDetailText(menu),
            Text::new(""),
            ThemedStyle::text(TextRole::Caption, InkRole::Accent),
            Pickable::IGNORE,
        ));
    });
}

type PieWedgeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static RadialWedgeOverlay,
        &'static mut Node,
        &'static mut Visibility,
        &'static mut ContourSurface,
        &'static mut crate::animations::SpringTransform,
    ),
    (Without<RadialSliceGlyph>, Without<RadialPieHubMedallion>),
>;

type PieGlyphQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static RadialSliceGlyph,
        &'static mut Node,
        &'static mut VutIconSurface,
    ),
    (Without<RadialWedgeOverlay>, Without<RadialPieHubMedallion>),
>;

#[cfg(feature = "svg")]
type PieSvgQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static RadialSliceSvg,
        &'static mut Node,
        &'static mut crate::vector::SvgSurface,
    ),
    (
        Without<RadialWedgeOverlay>,
        Without<RadialSliceGlyph>,
        Without<RadialPieHubMedallion>,
    ),
>;

#[cfg(feature = "glass")]
type HubGlassOpt = Option<&'static mut crate::surfaces::GlassSurface>;
#[cfg(not(feature = "glass"))]
type HubGlassOpt = ();

#[cfg(feature = "svg")]
type PieHubQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static RadialPieHubMedallion,
        &'static mut Node,
        Option<&'static mut ContourSurface>,
        HubGlassOpt,
    ),
    (
        Without<RadialWedgeOverlay>,
        Without<RadialSliceGlyph>,
        Without<RadialSliceSvg>,
    ),
>;
#[cfg(not(feature = "svg"))]
type PieHubQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static RadialPieHubMedallion,
        &'static mut Node,
        Option<&'static mut ContourSurface>,
        HubGlassOpt,
    ),
    (Without<RadialWedgeOverlay>, Without<RadialSliceGlyph>),
>;

/// Synchronizes [`RadialWedgeOverlay`] contours and slice SDF / SVG icons.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_radial_wedges_and_glyphs(
    active_theme: Option<Res<'_, ActiveTheme>>,
    all_menus: Query<'_, '_, &RadialMenuState>,
    changed_menus: Query<'_, '_, Entity, Changed<RadialMenuState>>,
    mut wedges: PieWedgeQuery<'_, '_>,
    mut glyphs: PieGlyphQuery<'_, '_>,
    #[cfg(feature = "svg")] mut svgs: PieSvgQuery<'_, '_>,
    mut hubs: PieHubQuery<'_, '_>,
) {
    let theme_changed = active_theme.as_ref().is_some_and(DetectChanges::is_changed);
    if changed_menus.is_empty() && !theme_changed {
        return;
    }
    let pal = PiePalette::from_theme(active_theme.as_deref().map(ActiveTheme::spec));

    sync_wedges(&all_menus, &changed_menus, theme_changed, pal, &mut wedges);
    sync_hubs(&all_menus, &changed_menus, theme_changed, pal, &mut hubs);
    sync_glyphs(&all_menus, &changed_menus, theme_changed, pal, &mut glyphs);
    #[cfg(feature = "svg")]
    sync_slice_svgs(&all_menus, &changed_menus, theme_changed, pal, &mut svgs);
}

fn sync_wedges(
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_menus: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    theme_changed: bool,
    pal: PiePalette,
    wedges: &mut PieWedgeQuery<'_, '_>,
) {
    for (wedge, mut node, mut vis, mut surf, mut sp) in wedges {
        if !theme_changed && !changed_menus.contains(wedge.menu) {
            continue;
        }
        let Ok(state) = all_menus.get(wedge.menu) else {
            continue;
        };
        let Some(page) = state
            .current_page()
            .filter(|_| state.open && state.pie_wedges)
        else {
            hide_wedge(&mut node, &mut vis);
            continue;
        };
        let count = page.items.len();
        let Some(item) = page.items.get(wedge.slot) else {
            hide_wedge(&mut node, &mut vis);
            continue;
        };

        let is_hi = state.highlighted_index == Some(wedge.slot);
        let geom = RadialGeometry::for_viewport(state.viewport_size.x, state.viewport_size.y);
        let base_inner = state.wedge_inner_ratio.clamp(0.15, 0.85);
        let (target_lt, target_wh, effective_inner) = if is_hi {
            let expanded = geom.diameter_px + RADIAL_WEDGE_POP_PX * 2.0;
            let adj_inner = ((geom.diameter_px * base_inner) / expanded).clamp(0.12, 0.85);
            (Val::Px(-RADIAL_WEDGE_POP_PX), Val::Px(expanded), adj_inner)
        } else {
            (Val::Px(0.0), Val::Percent(100.0), base_inner)
        };
        if node.as_ref().display != Display::Flex
            || node.as_ref().left != target_lt
            || node.as_ref().top != target_lt
            || node.as_ref().width != target_wh
            || node.as_ref().height != target_wh
        {
            node.display = Display::Flex;
            node.left = target_lt;
            node.top = target_lt;
            node.width = target_wh;
            node.height = target_wh;
        }
        if *vis.as_ref() != Visibility::Visible {
            *vis = Visibility::Visible;
        }

        let [slo, shi, ..] = wedge.slot.min(usize::from(u16::MAX)).to_le_bytes();
        let [clo, chi, ..] = count.min(usize::from(u16::MAX)).to_le_bytes();
        let slot_f32 = f32::from(u16::from_le_bytes([slo, shi]));
        let count_f32 = f32::from(u16::from_le_bytes([clo, chi])).max(1.0);
        let sweep = TAU / count_f32;
        let center_rad = -FRAC_PI_2 + slot_f32 * sweep;
        // Smooth radial pop glide via zero-relayout GPU `SpringTransform`.
        let pop_target = if is_hi {
            Vec2::new(center_rad.cos(), center_rad.sin()) * 3.5
        } else {
            Vec2::ZERO
        };
        sp.spec = vut_core::SpringSpec::SNAPPY;
        sp.retarget_offset(pop_target);
        let contour = ShapeContour::AnnularSector {
            inner_r_ratio: effective_inner,
            start_rad: center_rad - 0.5 * sweep,
            sweep_rad: sweep,
            gap_px: state.wedge_gap_px.max(0.0),
        };

        let accent = item.accent.map_or(pal.primary, color_to_rgba);
        let spec = if is_hi {
            // Active wedge: animated liquid-caustic shader sweeping from sheer inner collar
            // towards rich illuminated outer rim, with single crisp specular rim & inner glow.
            let inner_hi = accent
                .with_alpha(if pal.is_light { 0.22 } else { 0.34 })
                .over(pal.inner_fill)
                .with_alpha(if pal.is_light { 0.72 } else { 0.56 });
            let mid_hi = accent
                .with_alpha(if pal.is_light { 0.32 } else { 0.58 })
                .over(pal.mid_fill)
                .with_alpha(if pal.is_light { 0.88 } else { 0.84 });
            let outer_hi = accent
                .with_alpha(if pal.is_light { 0.44 } else { 0.78 })
                .over(pal.outer_fill)
                .with_alpha(0.97);
            let grad = GradientFillSpec::caustic(
                center_rad.to_degrees(),
                inner_hi,
                mid_hi,
                outer_hi,
                0.72,
            )
            .with_mid_stop(0.54);
            StylizedSurfaceSpec::from_contour(contour)
                .with_gradient(grad)
                .with_rim(ContourRimSpec {
                    stroke_color: accent.with_alpha(0.95),
                    stroke_width_px: 1.75,
                    neon_glow_color: accent.with_alpha(if pal.is_light { 0.22 } else { 0.44 }),
                    neon_glow_px: if pal.is_light { 4.0 } else { 7.0 },
                    ..ContourRimSpec::default()
                })
        } else {
            // Idle wedges: radial translucent-to-opaque gradient (sheer inner collar -> rich
            // near-opaque outer rim) with a single clean specular stroke (no double pinstripe).
            let eq_boost = if item.is_active { 0.14 } else { 0.0 };
            let s_in = pal
                .primary
                .with_alpha(eq_boost * 0.5)
                .over(pal.inner_fill)
                .with_alpha(pal.inner_fill.a);
            let s_mid = pal
                .primary
                .with_alpha(eq_boost * 0.8)
                .over(pal.mid_fill)
                .with_alpha(pal.mid_fill.a);
            let s_out = pal
                .primary
                .with_alpha(eq_boost)
                .over(pal.outer_fill)
                .with_alpha(pal.outer_fill.a);
            let grad = GradientFillSpec::radial(s_in, s_mid, s_out).with_mid_stop(0.66);
            let rim_col = if item.is_active {
                pal.primary.with_alpha(0.58)
            } else {
                pal.idle_rim
            };
            StylizedSurfaceSpec::from_contour(contour)
                .with_gradient(grad)
                .with_rim(ContourRimSpec {
                    stroke_color: rim_col,
                    stroke_width_px: 1.15,
                    neon_glow_color: pal.inner_collar.with_alpha(0.14),
                    neon_glow_px: 3.0,
                    ..ContourRimSpec::default()
                })
        };
        let next_surf = ContourSurface::new(spec);
        if *surf.as_ref() != next_surf {
            *surf = next_surf;
        }
    }
}

fn hide_wedge(node: &mut Mut<'_, Node>, vis: &mut Mut<'_, Visibility>) {
    if node.as_ref().display != Display::None {
        node.display = Display::None;
    }
    if *vis.as_ref() != Visibility::Hidden {
        **vis = Visibility::Hidden;
    }
}

fn sync_hubs(
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_menus: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    theme_changed: bool,
    pal: PiePalette,
    hubs: &mut PieHubQuery<'_, '_>,
) {
    for (hub, mut node, surf_opt, glass_opt) in hubs {
        #[cfg(not(feature = "glass"))]
        let () = glass_opt;
        if !theme_changed && !changed_menus.contains(hub.menu) {
            continue;
        }
        let Ok(state) = all_menus.get(hub.menu) else {
            continue;
        };
        let geom = RadialGeometry::for_viewport(state.viewport_size.x, state.viewport_size.y);
        let hub_d = (geom.diameter_px * state.wedge_inner_ratio.clamp(0.15, 0.85)
            - RADIAL_PIE_HUB_MOAT_PX * 2.0)
            .max(96.0)
            .floor();
        let d_val = Val::Px(hub_d);
        if node.as_ref().width != d_val || node.as_ref().height != d_val {
            node.width = d_val;
            node.height = d_val;
        }
        let hi_accent = state
            .highlighted_item()
            .and_then(|it| it.accent)
            .map_or(pal.primary, color_to_rgba);
        #[cfg(feature = "glass")]
        if let Some(mut g) = glass_opt {
            let desired_rim = Some(vut_core::RimGradientToken {
                angle_deg: 135.0,
                start: hi_accent.with_alpha(0.92),
                end: pal.idle_rim.with_alpha(0.40),
                width_px: 1.7,
            });
            let (desired_ramp, desired_tint) = if pal.is_light {
                (
                    vut_core::GlassOpacityRamp::radial(0.96, 0.84),
                    pal.hub_inner.with_alpha(0.95),
                )
            } else {
                let tinted_hub = pal
                    .primary
                    .with_alpha(0.14)
                    .over(pal.hub_inner.with_alpha(1.0))
                    .with_alpha(0.95);
                (vut_core::GlassOpacityRamp::radial(0.965, 0.86), tinted_hub)
            };
            let tint_dirty = g.as_ref().spec.is_some_and(|s| s.tint != desired_tint);
            if g.as_ref().rim != desired_rim
                || g.as_ref().opacity_ramp != desired_ramp
                || tint_dirty
            {
                g.rim = desired_rim;
                g.opacity_ramp = desired_ramp;
                g.inherit_theme_tint = false;
                if let Some(spec) = &mut g.spec {
                    spec.tint = desired_tint;
                }
            }
        }
        if let Some(mut surf) = surf_opt {
            let hub_grad =
                GradientFillSpec::pulse(pal.hub_inner, pal.hub_inner, pal.hub_outer, 0.7);
            let next_hub = ContourSurface::new(
                StylizedSurfaceSpec::from_contour(ShapeContour::Circle)
                    .with_gradient(hub_grad)
                    .with_rim(ContourRimSpec {
                        stroke_color: hi_accent.with_alpha(0.82),
                        stroke_width_px: 1.6,
                        neon_glow_color: hi_accent.with_alpha(if pal.is_light {
                            0.16
                        } else {
                            0.32
                        }),
                        neon_glow_px: 4.5,
                        ..ContourRimSpec::default()
                    }),
            );
            if surf.as_ref().spec != next_hub.spec {
                surf.spec = next_hub.spec;
            }
        }
    }
}

fn sync_glyphs(
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_menus: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    theme_changed: bool,
    pal: PiePalette,
    glyphs: &mut PieGlyphQuery<'_, '_>,
) {
    for (glyph_marker, mut node, mut icon_surf) in glyphs {
        if !theme_changed && !changed_menus.contains(glyph_marker.menu) {
            continue;
        }
        let (glyph_opt, is_hi) = all_menus
            .get(glyph_marker.menu)
            .map_or((None, false), |st| {
                let g = st
                    .current_page()
                    .and_then(|p| p.items.get(glyph_marker.slot))
                    .filter(|it| cfg!(not(feature = "svg")) || it.svg.is_none())
                    .and_then(|it| it.glyph);
                (g, st.highlighted_index == Some(glyph_marker.slot))
            });
        let (target_color, target_opacity) = if is_hi && !pal.is_light {
            (Some(Color::WHITE), 1.0_f32)
        } else {
            (None, 0.88_f32)
        };
        if let Some(g) = glyph_opt {
            if node.as_ref().display != Display::Flex {
                node.display = Display::Flex;
            }
            if icon_surf.as_ref().glyph != Some(g) {
                icon_surf.glyph = Some(g);
            }
            if icon_surf.as_ref().color_override != target_color {
                icon_surf.color_override = target_color;
            }
            if (icon_surf.as_ref().opacity - target_opacity).abs() > 1e-4 {
                icon_surf.opacity = target_opacity;
            }
        } else {
            if node.as_ref().display != Display::None {
                node.display = Display::None;
            }
            if icon_surf.as_ref().glyph.is_some() {
                icon_surf.glyph = None;
            }
        }
    }
}

#[cfg(feature = "svg")]
fn sync_slice_svgs(
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_menus: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    theme_changed: bool,
    pal: PiePalette,
    svgs: &mut PieSvgQuery<'_, '_>,
) {
    for (marker, mut node, mut svg_surf) in svgs {
        if !theme_changed && !changed_menus.contains(marker.menu) {
            continue;
        }
        let Ok(st) = all_menus.get(marker.menu) else {
            continue;
        };
        let svg_opt = st
            .current_page()
            .filter(|_| st.open)
            .and_then(|p| p.items.get(marker.slot))
            .and_then(|it| it.svg.as_deref());
        let is_hi = st.highlighted_index == Some(marker.slot);
        let (target_color, target_opacity) = if is_hi && !pal.is_light {
            (Some(Color::WHITE), 1.0_f32)
        } else if is_hi {
            (None, 1.0_f32)
        } else {
            (None, 0.90_f32)
        };
        if let Some(markup) = svg_opt {
            if node.as_ref().display != Display::Flex {
                node.display = Display::Flex;
            }
            svg_surf.set_svg_str(markup);
            if svg_surf.as_ref().color_override != target_color {
                svg_surf.color_override = target_color;
            }
            if (svg_surf.as_ref().opacity - target_opacity).abs() > 1.0e-4 {
                svg_surf.opacity = target_opacity;
            }
        } else if node.as_ref().display != Display::None {
            node.display = Display::None;
        }
    }
}
