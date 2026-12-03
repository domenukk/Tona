//! Analytical 2D `SDF` stylized contour surface (`StyledContourMaterial`), [`ContourSurface`],
//! exact contour pointer/touch hit-masking (`ContourHitMask`), and [`MaterialInternCache`] batching.
//!
//! Renders all 15 `#![no_std]` [`ShapeContour`] silhouettes with optional 3-stop perceptual
//! `OKLab` gradients, 80s sun-blind scanlines & 45-degree halftone grain, drawn offset ink
//! drop-shadows, outer stroke, inline double-pinstripe, inner/outer neon rim glow, and directional
//! edge-fade — while filtering `bevy_picking` hits pixel-for-pixel against [`ShapeContour::contains_point`].

use bevy::{
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
    ui_render::{
        UiMaterialPlugin,
        ui_material::{MaterialNode, UiMaterial},
    },
};
use bevy_picking::{PickingSystems, backend::PointerHits};
use vut_core::{RgbaColor, ShapeContour, StylizedSurfaceSpec};

use crate::{
    surfaces::intern::{MaterialInternCache, is_mid_fade_opacity, quantize_vec4_bits},
    theme::{
        ActiveTheme, InheritedThemeScope, SurfaceRole, ThemeRegistryRes, ThemeScope,
        ThemeScopeTable, ThemedStyle, resolve_entity_theme, resolve_entity_theme_fast,
    },
};

/// Resource holding the embedded `contour_sdf.wesl` shared shader library handle alive.
#[derive(Resource, Debug, Clone)]
pub struct ContourSdfShaderLib(pub Handle<Shader>);

/// Uniform payload bound at `@group(1) @binding(0)` inside `contour.wesl`.
#[derive(ShaderType, Debug, Clone, Copy, PartialEq)]
pub struct StyledContourUniform {
    /// Base flat fill color (linear RGBA).
    pub fill: Vec4,
    /// Gradient stop 0 pre-converted to perceptual `OKLab` `(L, a, b, alpha)`.
    pub grad_start: Vec4,
    /// Gradient stop 1 pre-converted to perceptual `OKLab` `(L, a, b, alpha)`.
    pub grad_mid: Vec4,
    /// Gradient stop 2 pre-converted to perceptual `OKLab` `(L, a, b, alpha)`.
    pub grad_end: Vec4,
    /// `(gradient_mode, mid_stop, cos_or_cx, sin_or_cy)`.
    pub gradient_cfg: Vec4,
    /// `(contour_kind_id, opacity, scanline_opacity, scanline_pitch_px)`.
    pub meta: Vec4,
    /// Packed contour `SDF` parameters `[p0, p1, p2, p3]`.
    pub contour_params: Vec4,
    /// Surface pattern tint (linear RGBA).
    pub pattern_tint: Vec4,
    /// `(halftone_opacity, halftone_pitch_px, outer_halo_px, neon_glow_px)`.
    pub pattern_glow: Vec4,
    /// Offset ink drop-shadow color (linear RGBA).
    pub shadow_color: Vec4,
    /// `(shadow_offset_x, shadow_offset_y, shadow_blur_px, shader_phase_secs)`.
    pub shadow_params: Vec4,
    /// Outer silhouette stroke color (linear RGBA).
    pub stroke_color: Vec4,
    /// Art Deco inline pinstripe color (linear RGBA).
    pub pinstripe_color: Vec4,
    /// Inner/outer neon rim glow color (linear RGBA).
    pub neon_color: Vec4,
    /// `(stroke_width_px, pinstripe_width_px, pinstripe_inset_px, 0.0)`.
    pub rim_params: Vec4,
    /// Directional normalized alpha feathering `(left, right, top, bottom)` in `0.0..=1.0`.
    pub edge_fade: Vec4,
}

/// Bevy [`UiMaterial`] rendering all 15 analytical [`ShapeContour`] silhouettes & skins.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct StyledContourMaterial {
    /// Packed stylized contour uniform payload.
    #[uniform(0)]
    pub uniform: StyledContourUniform,
}

const _: () =
    crate::shaders::contour::StyledContourUniform::assert_host_size::<StyledContourUniform>();
const _: () = assert!(crate::shaders::contour::binding_slots::MAT.group == 1);
const _: () = assert!(crate::shaders::contour::binding_slots::MAT.binding == 0);

impl UiMaterial for StyledContourMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(crate::shaders::CONTOUR_SHADER_URI.into())
    }
}

/// Bit-exact GPU material interning key for [`StyledContourMaterial`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StyledContourMaterialKey {
    fill: [u32; 4],
    grad_start: [u32; 4],
    grad_mid: [u32; 4],
    grad_end: [u32; 4],
    gradient_cfg: [u32; 4],
    meta: [u32; 4],
    contour_params: [u32; 4],
    pattern_tint: [u32; 4],
    pattern_glow: [u32; 4],
    shadow_color: [u32; 4],
    shadow_params: [u32; 4],
    stroke_color: [u32; 4],
    pinstripe_color: [u32; 4],
    neon_color: [u32; 4],
    rim_params: [u32; 4],
    edge_fade: [u32; 4],
}

impl StyledContourMaterialKey {
    /// Builds a bit-exact interning key from `uniform`.
    #[inline]
    #[must_use]
    pub const fn from_uniform(uniform: &StyledContourUniform) -> Self {
        Self {
            fill: quantize_vec4_bits(uniform.fill),
            grad_start: quantize_vec4_bits(uniform.grad_start),
            grad_mid: quantize_vec4_bits(uniform.grad_mid),
            grad_end: quantize_vec4_bits(uniform.grad_end),
            gradient_cfg: quantize_vec4_bits(uniform.gradient_cfg),
            meta: quantize_vec4_bits(uniform.meta),
            contour_params: quantize_vec4_bits(uniform.contour_params),
            pattern_tint: quantize_vec4_bits(uniform.pattern_tint),
            pattern_glow: quantize_vec4_bits(uniform.pattern_glow),
            shadow_color: quantize_vec4_bits(uniform.shadow_color),
            shadow_params: quantize_vec4_bits(uniform.shadow_params),
            stroke_color: quantize_vec4_bits(uniform.stroke_color),
            pinstripe_color: quantize_vec4_bits(uniform.pinstripe_color),
            neon_color: quantize_vec4_bits(uniform.neon_color),
            rim_params: quantize_vec4_bits(uniform.rim_params),
            edge_fade: quantize_vec4_bits(uniform.edge_fade),
        }
    }
}

/// Marker component attached to continuously animated [`ContourSurface`] entities.
///
/// Used on 60/120 Hz surfaces (such as [`ArcGauge`](crate::widgets::hud::ArcGauge) fills) so
/// [`StyledContourMaterial`] mutates one private GPU handle in place instead of interning every frame.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DynamicContourMaterial;

/// Component rendering an analytical 2D `SDF` stylized contour surface on any UI `Node`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ContourSurface {
    /// Contour silhouette, optional gradient, scanlines/halftone, offset ink shadow, and rim.
    pub spec: StylizedSurfaceSpec,
    /// Semantic surface role used when `spec.fill` is `None` and `spec.gradient.enabled` is `false`.
    pub surface_role: SurfaceRole,
    /// Effective opacity multiplier (`0.0..=1.0`, updated by `SubtreeOpacity`).
    pub opacity: f32,
    /// Accumulated shader animation phase in seconds (`0.0` for static interned surfaces).
    pub phase_secs: f32,
}

impl Default for ContourSurface {
    fn default() -> Self {
        Self {
            spec: StylizedSurfaceSpec::default(),
            surface_role: SurfaceRole::Container,
            opacity: 1.0,
            phase_secs: 0.0,
        }
    }
}

impl ContourSurface {
    /// Creates a stylized contour surface inheriting fill from `SurfaceRole::Container`.
    #[must_use]
    pub const fn new(spec: StylizedSurfaceSpec) -> Self {
        Self {
            spec,
            surface_role: SurfaceRole::Container,
            opacity: 1.0,
            phase_secs: 0.0,
        }
    }

    /// Creates a minimal contour surface from `contour` alone.
    #[must_use]
    pub fn from_contour(contour: ShapeContour) -> Self {
        Self::new(StylizedSurfaceSpec::from_contour(contour))
    }

    /// Overrides the semantic fallback surface role.
    #[must_use]
    pub const fn with_surface_role(mut self, role: SurfaceRole) -> Self {
        self.surface_role = role;
        self
    }
}

/// Component enabling exact analytical [`ShapeContour::contains_point`] pointer/touch hit-masking.
///
/// Off-contour clicks (for example, the transparent outer corner of a [`ShapeContour::SlantedParallelogram`]
/// or the dead space outside an [`ShapeContour::AnnularSector`] pie wedge) pass straight through
/// to sibling or underlying widgets.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ContourHitMask {
    /// Exact silhouette evaluated against normalized pointer hit coordinates.
    pub contour: ShapeContour,
    /// Optional offset-ink shadow inset used to align hit-mask bounds with rendered contour inset.
    pub ink_shadow: vut_core::OffsetInkShadowSpec,
    /// Optional outer halo inset in logical pixels.
    pub outer_halo_px: f32,
    /// When `true` (default), hits *inside* the contour block entities underneath.
    pub block_lower_when_hit: bool,
}

impl ContourHitMask {
    /// Creates an exact hit mask for `contour` blocking lower targets when hit inside the shape.
    #[must_use]
    pub fn new(contour: ShapeContour) -> Self {
        Self {
            contour,
            ink_shadow: vut_core::OffsetInkShadowSpec::default(),
            outer_halo_px: 0.0,
            block_lower_when_hit: true,
        }
    }

    /// Creates an exact hit mask matching a [`StylizedSurfaceSpec`] including shadow/halo insets.
    #[must_use]
    pub const fn from_spec(spec: &StylizedSurfaceSpec) -> Self {
        Self {
            contour: spec.contour,
            ink_shadow: spec.ink_shadow,
            outer_halo_px: spec.rim.outer_halo_px,
            block_lower_when_hit: true,
        }
    }

    /// Evaluates whether a Bevy UI normalized hit point in `[-0.5, +0.5]^2` lies inside this contour.
    #[must_use]
    pub fn contains_normalized_hit(&self, norm_pos: Vec2, logical_size: Vec2) -> bool {
        if !norm_pos.is_finite() || !logical_size.is_finite() {
            return false;
        }
        let size = [logical_size.x, logical_size.y];
        let (_, center_off, contour_size) = self
            .ink_shadow
            .compute_contour_inset(self.outer_halo_px, size);
        let local_x = norm_pos.x * logical_size.x - center_off[0];
        let local_y = norm_pos.y * logical_size.y - center_off[1];
        self.contour
            .contains_point([local_x, local_y], contour_size)
    }
}

/// Plugin registering `contour_sdf.wesl`, [`StyledContourMaterial`], `MaterialInternCache` sync,
/// and exact contour pointer/touch hit-masking.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutContourPlugin;

impl Plugin for VutContourPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MaterialInternCache<StyledContourMaterialKey, StyledContourMaterial>>();
        if app.world().contains_resource::<AssetServer>()
            && app.world().contains_resource::<Assets<Shader>>()
        {
            crate::shaders::insert_embedded_wesl(
                app,
                crate::shaders::CONTOUR_SDF_ASSET_PATH,
                crate::shaders::contour_sdf::PRECOMPILED_POINTS,
            );
            let lib_handle: Handle<Shader> = app
                .world()
                .resource::<AssetServer>()
                .load(crate::shaders::CONTOUR_SDF_SHADER_URI);
            app.insert_resource(ContourSdfShaderLib(lib_handle));
            crate::shaders::insert_embedded_wesl(
                app,
                crate::shaders::CONTOUR_ASSET_PATH,
                crate::shaders::contour::PRECOMPILED_POINTS,
            );
            app.add_plugins(UiMaterialPlugin::<StyledContourMaterial>::default());
        }
        app.add_systems(
            PostUpdate,
            (
                animate_contour_shaders.run_if(any_with_component::<ContourSurface>),
                sync_contour_surface_materials
                    .run_if(any_with_component::<ContourSurface>)
                    .after(animate_contour_shaders)
                    .after(crate::theme::v2::sync_themed_styles_system)
                    .before(bevy::ui::UiSystems::Layout),
            ),
        )
        .add_systems(
            PreUpdate,
            filter_contour_picking_hits
                .run_if(any_with_component::<ContourHitMask>)
                .after(PickingSystems::Backend)
                .before(PickingSystems::Hover),
        );
    }
}

#[inline]
fn rgba_to_linear_vec4(c: RgbaColor) -> Vec4 {
    let lin = c.to_linear();
    Vec4::new(lin.r, lin.g, lin.b, lin.a)
}

#[inline]
fn rgba_to_oklab_vec4(c: RgbaColor) -> Vec4 {
    let lin = c.to_linear();
    let l = (0.412_221_47 * lin.r + 0.536_332_55 * lin.g + 0.051_445_99 * lin.b)
        .max(0.0)
        .cbrt();
    let m = (0.211_903_5 * lin.r + 0.680_699_5 * lin.g + 0.107_396_96 * lin.b)
        .max(0.0)
        .cbrt();
    let s = (0.088_302_46 * lin.r + 0.281_718_84 * lin.g + 0.629_978_7 * lin.b)
        .max(0.0)
        .cbrt();
    Vec4::new(
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_05 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_04 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        lin.a,
    )
}

/// Builds a GPU [`StyledContourUniform`] from a [`ContourSurface`] and resolved theme.
#[must_use]
pub fn build_contour_uniform(
    surf: &ContourSurface,
    theme: &vut_core::ThemeSpec,
) -> StyledContourUniform {
    build_contour_uniform_with_a11y(surf, theme, false)
}

/// Builds a GPU [`StyledContourUniform`] honoring optional accessibility `reduced_transparency`
/// (promoting translucent panel fills to `1.0` opaque and suppressing directional `edge_fade`).
#[must_use]
pub fn build_contour_uniform_with_a11y(
    surf: &ContourSurface,
    theme: &vut_core::ThemeSpec,
    reduced_transparency: bool,
) -> StyledContourUniform {
    let spec = &surf.spec;
    let mut fill_rgba = spec
        .fill
        .unwrap_or_else(|| ThemedStyle::resolve_surface(surf.surface_role, theme));
    let mut stops = spec.gradient.stops;
    if reduced_transparency {
        if fill_rgba.a > 0.05 {
            fill_rgba.a = 1.0;
        }
        if spec.gradient.enabled {
            for stop in &mut stops {
                if stop.a > 0.05 {
                    stop.a = 1.0;
                }
            }
        }
    }
    let edge_fade = if reduced_transparency {
        Vec4::ZERO
    } else {
        Vec4::from_array(spec.edge_fade.sanitized_array())
    };
    let packed = spec.contour.pack_shader_params();
    let (grad_start, grad_mid, grad_end, gradient_cfg) = if spec.gradient.enabled {
        let mode_id = spec.gradient.mode.shader_mode_id();
        let (zw0, zw1) = if spec.gradient.mode.uses_center_uv() {
            spec.gradient.center_uv().into()
        } else {
            let (sin_a, cos_a) = spec.gradient.angle_deg.to_radians().sin_cos();
            (cos_a, sin_a)
        };
        (
            rgba_to_oklab_vec4(stops[0]),
            rgba_to_oklab_vec4(stops[1]),
            rgba_to_oklab_vec4(stops[2]),
            Vec4::new(mode_id, spec.gradient.mid_stop.clamp(0.05, 0.95), zw0, zw1),
        )
    } else {
        (Vec4::ZERO, Vec4::ZERO, Vec4::ZERO, Vec4::ZERO)
    };
    let phase_secs = if spec.gradient.is_animated() {
        surf.phase_secs
    } else {
        0.0
    };
    let scan_op = spec.pattern.scanline_opacity.clamp(0.0, 1.0);
    let half_op = spec.pattern.halftone_opacity.clamp(0.0, 1.0);
    let pattern_tint = if scan_op > 0.001 || half_op > 0.001 {
        rgba_to_linear_vec4(spec.pattern.tint)
    } else {
        Vec4::ZERO
    };
    let active_shadow = spec.ink_shadow.color.a > 0.001;
    let (shadow_color, shadow_params) = if active_shadow {
        (
            rgba_to_linear_vec4(spec.ink_shadow.color),
            Vec4::new(
                spec.ink_shadow.offset_px[0],
                spec.ink_shadow.offset_px[1],
                spec.ink_shadow.blur_px.max(0.0),
                phase_secs,
            ),
        )
    } else {
        (Vec4::ZERO, Vec4::new(0.0, 0.0, 0.0, phase_secs))
    };
    let stroke_w = spec.rim.stroke_width_px.max(0.0);
    let stroke_color = if stroke_w > 0.05 && spec.rim.stroke_color.a > 0.001 {
        rgba_to_linear_vec4(spec.rim.stroke_color)
    } else {
        Vec4::ZERO
    };
    let pin_w = spec.rim.pinstripe_width_px.max(0.0);
    let pinstripe_color = if pin_w > 0.05 && spec.rim.pinstripe_color.a > 0.001 {
        rgba_to_linear_vec4(spec.rim.pinstripe_color)
    } else {
        Vec4::ZERO
    };
    let outer_halo = spec.rim.outer_halo_px.max(0.0);
    let inner_glow = spec.rim.neon_glow_px.max(0.0);
    let neon_color = if (outer_halo > 0.1 || inner_glow > 0.1) && spec.rim.neon_glow_color.a > 0.001
    {
        rgba_to_linear_vec4(spec.rim.neon_glow_color)
    } else {
        Vec4::ZERO
    };
    StyledContourUniform {
        fill: rgba_to_linear_vec4(fill_rgba),
        grad_start,
        grad_mid,
        grad_end,
        gradient_cfg,
        meta: Vec4::new(
            packed.kind_id as f32,
            surf.opacity.clamp(0.0, 1.0),
            scan_op,
            if scan_op > 0.001 {
                spec.pattern.scanline_pitch_px.max(2.0)
            } else {
                2.0
            },
        ),
        contour_params: Vec4::from_array(packed.params),
        pattern_tint,
        pattern_glow: Vec4::new(
            half_op,
            if half_op > 0.001 {
                spec.pattern.halftone_pitch_px.max(2.5)
            } else {
                2.5
            },
            outer_halo,
            inner_glow,
        ),
        shadow_color,
        shadow_params,
        stroke_color,
        pinstripe_color,
        neon_color,
        rim_params: Vec4::new(
            stroke_w,
            pin_w,
            if pin_w > 0.05 {
                spec.rim.pinstripe_inset_px.max(0.0)
            } else {
                0.0
            },
            0.0,
        ),
        edge_fade,
    }
}

type ContourQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ContourSurface,
        Has<DynamicContourMaterial>,
        Option<&'static InheritedThemeScope>,
        Option<&'static mut MaterialNode<StyledContourMaterial>>,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut Pickable>,
        Option<&'static mut ContourHitMask>,
    ),
>;

type ChangedContourQuery<'w, 's> =
    Query<'w, 's, Entity, Or<(Added<ContourSurface>, Changed<ContourSurface>)>>;

type RectChromeStripQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        Option<&'static mut BorderColor>,
        Option<&'static mut BoxShadow>,
    ),
>;

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ContourSyncCtx<'w, 's> {
    active: Res<'w, ActiveTheme>,
    registry: Res<'w, ThemeRegistryRes>,
    scope_table: Option<Res<'w, ThemeScopeTable>>,
    a11y_prefs: Option<Res<'w, crate::accessibility::A11yPreferencesRes>>,
    materials: Option<ResMut<'w, Assets<StyledContourMaterial>>>,
    intern_cache: ResMut<'w, MaterialInternCache<StyledContourMaterialKey, StyledContourMaterial>>,
    parents: Query<'w, 's, &'static ChildOf>,
    scopes: Query<'w, 's, &'static ThemeScope>,
    changed_scopes: Query<'w, 's, (), Changed<ThemeScope>>,
    rect_chrome: RectChromeStripQuery<'w, 's>,
}

type ContourEntityItem<'a> = (
    Entity,
    &'a ContourSurface,
    bool,
    Option<&'a InheritedThemeScope>,
    Option<Mut<'a, MaterialNode<StyledContourMaterial>>>,
    Option<Mut<'a, BackgroundColor>>,
    Option<Mut<'a, Pickable>>,
    Option<Mut<'a, ContourHitMask>>,
);

fn sync_one_contour_entity(
    item: ContourEntityItem<'_>,
    no_scopes: bool,
    ctx: &mut ContourSyncCtx<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let (entity, surf, is_dynamic, inherited_opt, mat_opt, bg_opt, pickable_opt, mask_opt) = item;
    let Some(mats) = ctx.materials.as_deref_mut() else {
        return;
    };
    let theme = if no_scopes {
        ctx.active.spec()
    } else if let Some(table) = ctx.scope_table.as_deref()
        && let Some(inherited) = inherited_opt
    {
        resolve_entity_theme_fast(Some(inherited), ctx.active.spec(), table)
    } else {
        resolve_entity_theme(
            entity,
            ctx.active.spec(),
            &ctx.registry.0,
            &ctx.parents,
            &ctx.scopes,
        )
    };
    if let Some(mut bg) = bg_opt {
        if bg.as_ref().0 != Color::NONE {
            bg.0 = Color::NONE;
        }
    } else {
        commands.entity(entity).insert(BackgroundColor(Color::NONE));
    }

    // Non-rectangular contours allow ui_picking to continue collecting lower targets;
    // `filter_contour_picking_hits` enforces exact analytical pass-through + blocking,
    // and any leftover rectangular Node border / BoxShadow is stripped to prevent corner ghosting.
    if !matches!(surf.spec.contour, ShapeContour::Rect) {
        if let Ok((mut node, bc_opt, bs_opt)) = ctx.rect_chrome.get_mut(entity) {
            if node.as_ref().border != UiRect::ZERO {
                node.border = UiRect::ZERO;
            }
            if let Some(mut bc) = bc_opt
                && *bc.as_ref() != BorderColor::all(Color::NONE)
            {
                *bc = BorderColor::all(Color::NONE);
            }
            if let Some(mut bs) = bs_opt
                && !bs.as_ref().0.is_empty()
            {
                bs.0.clear();
            }
        }
        let is_ignored = pickable_opt
            .as_ref()
            .is_some_and(|p| !p.as_ref().is_hoverable && !p.as_ref().should_block_lower);
        if !is_ignored {
            if let Some(mut pickable) = pickable_opt {
                if pickable.as_ref().is_hoverable && pickable.as_ref().should_block_lower {
                    pickable.should_block_lower = false;
                }
            } else {
                commands.entity(entity).insert(Pickable {
                    should_block_lower: false,
                    is_hoverable: true,
                });
            }
        }
        let mut desired_mask = ContourHitMask::from_spec(&surf.spec);
        if is_ignored {
            desired_mask.block_lower_when_hit = false;
        }
        if let Some(mut existing_mask) = mask_opt {
            if *existing_mask.as_ref() != desired_mask {
                *existing_mask = desired_mask;
            }
        } else {
            commands.entity(entity).insert(desired_mask);
        }
    }

    let reduced_transparency = ctx
        .a11y_prefs
        .as_deref()
        .is_some_and(|p| p.0.reduced_transparency);
    let uniform = build_contour_uniform_with_a11y(surf, theme, reduced_transparency);
    let dynamic_private =
        is_dynamic || surf.spec.gradient.is_animated() || is_mid_fade_opacity(surf.opacity);
    let key = StyledContourMaterialKey::from_uniform(&uniform);
    ctx.intern_cache.sync_material_handle(
        (entity, dynamic_private, key),
        mat_opt,
        mats,
        (
            || StyledContourMaterial { uniform },
            |m| m.uniform != uniform,
            |m| m.uniform = uniform,
        ),
        commands,
    );
}

type AnimContourShaderQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ContourSurface,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn animate_contour_shaders(
    time: Option<Res<'_, Time>>,
    motion: Option<Res<'_, crate::animations::MotionSettings>>,
    a11y: Option<Res<'_, crate::accessibility::A11yPreferencesRes>>,
    mut surfaces: AnimContourShaderQuery<'_, '_>,
) {
    if motion
        .as_deref()
        .is_some_and(|m| m.policy != vut_core::MotionPolicy::Full)
        || a11y.as_deref().is_some_and(|p| p.0.reduced_motion)
    {
        return;
    }
    let dt = time
        .as_deref()
        .map_or(0.0, |t| t.delta_secs().clamp(0.0, 0.1));
    if dt <= 0.0 {
        return;
    }
    for (mut surf, node_opt, vis_opt) in &mut surfaces {
        if !surf.as_ref().spec.gradient.is_animated() || surf.as_ref().opacity <= 0.01 {
            continue;
        }
        if node_opt.is_some_and(|n| n.display == Display::None) || vis_opt.is_some_and(|v| !v.get())
        {
            continue;
        }
        let speed = surf.as_ref().spec.gradient.speed;
        surf.phase_secs = (surf.as_ref().phase_secs + dt * speed).rem_euclid(10_000.0);
    }
}

pub(crate) fn sync_contour_surface_materials(
    mut ctx: ContourSyncCtx<'_, '_>,
    changed_contours: ChangedContourQuery<'_, '_>,
    mut query: ContourQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    if ctx.materials.is_none() || query.is_empty() {
        return;
    }
    let a11y_dirty = ctx
        .a11y_prefs
        .as_ref()
        .is_some_and(DetectChanges::is_changed);
    let global_dirty = ctx.active.is_changed() || !ctx.changed_scopes.is_empty() || a11y_dirty;
    if !global_dirty && changed_contours.is_empty() {
        return;
    }
    let no_scopes = ctx.scopes.is_empty();
    if global_dirty {
        for item in &mut query {
            sync_one_contour_entity(item, no_scopes, &mut ctx, &mut commands);
        }
    } else {
        for entity in &changed_contours {
            if let Ok(item) = query.get_mut(entity) {
                sync_one_contour_entity(item, no_scopes, &mut ctx, &mut commands);
            }
        }
    }
}

/// Filters `bevy_picking` UI [`PointerHits`] against [`ContourHitMask`] silhouettes so dead
/// corners outside non-square contours pass clicks/touches straight through to underlying nodes.
pub fn filter_contour_picking_hits(
    mut hits: Option<ResMut<'_, Messages<PointerHits>>>,
    masks: Query<'_, '_, (&ContourHitMask, Option<&ComputedNode>)>,
    mut scratch: Local<'_, Vec<PointerHits>>,
) {
    let Some(messages) = hits.as_deref_mut() else {
        return;
    };
    let any_contoured = messages
        .iter_current_update_messages()
        .any(|m| m.picks.iter().any(|(e, _)| masks.contains(*e)));
    if !any_contoured {
        return;
    }
    let cur_len = messages.iter_current_update_messages().len();
    let skip_prev = messages.len().saturating_sub(cur_len);
    scratch.clear();
    scratch.extend(messages.drain().skip(skip_prev));
    for msg in &mut *scratch {
        let mut blocked = false;
        msg.picks.retain(|(entity, hit_data)| {
            if blocked {
                return false;
            }
            let Ok((mask, computed_opt)) = masks.get(*entity) else {
                return true;
            };
            let Some(pos) = hit_data.position else {
                return true;
            };
            let logical_size = computed_opt.map_or(Vec2::splat(100.0), |c| {
                let inv = c.inverse_scale_factor();
                let scale = if inv.is_finite() && inv > f32::EPSILON {
                    inv
                } else {
                    1.0
                };
                c.size() * scale
            });
            let inside = mask.contains_normalized_hit(pos.truncate(), logical_size);
            if inside && mask.block_lower_when_hit {
                blocked = true;
            }
            inside
        });
    }
    messages.write_batch(scratch.drain(..));
}

#[cfg(test)]
mod tests {
    use bevy_picking::{backend::HitData, pointer::PointerId};

    use super::*;

    #[test]
    fn identical_contour_surfaces_share_one_interned_material_asset() {
        let mut app = App::new();
        app.init_resource::<Assets<StyledContourMaterial>>()
            .add_plugins((crate::theme::VutThemePlugin, VutContourPlugin));

        let spec = StylizedSurfaceSpec::from_contour(ShapeContour::SlantedParallelogram {
            skew_tan: 0.3,
            radius_px: 6.0,
        });
        let mut entities = Vec::with_capacity(30);
        for _ in 0..30 {
            entities.push(
                app.world_mut()
                    .spawn((Node::default(), ContourSurface::new(spec.clone())))
                    .id(),
            );
        }

        app.update();

        let shared_id = app
            .world()
            .get::<MaterialNode<StyledContourMaterial>>(entities[0])
            .expect("contour material")
            .0
            .id();
        for &e in &entities[1..] {
            assert_eq!(
                app.world()
                    .get::<MaterialNode<StyledContourMaterial>>(e)
                    .expect("peer contour material")
                    .0
                    .id(),
                shared_id
            );
        }
        assert_eq!(
            app.world()
                .resource::<Assets<StyledContourMaterial>>()
                .len(),
            1
        );
    }

    #[test]
    fn contour_hit_mask_drops_dead_corner_and_passes_click_through_to_underneath() {
        #[derive(Resource, Default)]
        struct TestHitPos(Vec3);

        let mut app = App::new();
        app.add_message::<PointerHits>();
        app.add_systems(PostUpdate, filter_contour_picking_hits);

        let slanted = app
            .world_mut()
            .spawn(ContourHitMask::new(ShapeContour::SlantedParallelogram {
                skew_tan: 0.45,
                radius_px: 4.0,
            }))
            .id();
        let underneath = app.world_mut().spawn(Node::default()).id();
        let cam = app.world_mut().spawn_empty().id();

        app.insert_resource(TestHitPos(Vec3::new(-0.48, -0.46, 0.0)));
        app.add_systems(
            Update,
            move |pos: Res<'_, TestHitPos>, mut writer: MessageWriter<'_, PointerHits>| {
                writer.write(PointerHits::new(
                    PointerId::Mouse,
                    vec![
                        (slanted, HitData::new(cam, 0.0, Some(pos.0), None)),
                        (underneath, HitData::new(cam, 1.0, Some(Vec3::ZERO), None)),
                    ],
                    0.0,
                ));
            },
        );

        // Dead top-left corner (-0.48, -0.46) -> outside slanted parallelogram -> passes through!
        app.update();
        let hits: Vec<Entity> = app
            .world()
            .resource::<Messages<PointerHits>>()
            .iter_current_update_messages()
            .flat_map(|m| m.picks.iter().map(|(e, _)| *e))
            .collect();
        assert_eq!(hits, vec![underneath]);

        // Center (0.0, 0.0) -> inside slanted parallelogram -> hits slanted and blocks underneath!
        app.world_mut().resource_mut::<TestHitPos>().0 = Vec3::ZERO;
        app.update();
        let center_hits: Vec<Entity> = app
            .world()
            .resource::<Messages<PointerHits>>()
            .iter_current_update_messages()
            .flat_map(|m| m.picks.iter().map(|(e, _)| *e))
            .collect();
        assert_eq!(center_hits, vec![slanted]);
    }

    #[test]
    fn opacity_fade_does_not_churn_hit_mask_and_preserves_pickable_ignore() {
        let mut app = App::new();
        app.init_resource::<Assets<StyledContourMaterial>>()
            .add_plugins((crate::theme::VutThemePlugin, VutContourPlugin));

        let ignored = app
            .world_mut()
            .spawn((
                Node::default(),
                Pickable::IGNORE,
                ContourSurface::from_contour(ShapeContour::ChamferedOctagon { chamfer_px: 10.0 }),
            ))
            .id();

        app.update();
        let pickable = app.world().get::<Pickable>(ignored).expect("pickable");
        assert!(!pickable.is_hoverable && !pickable.should_block_lower);
        let mask = app.world().get::<ContourHitMask>(ignored).expect("mask");
        assert!(!mask.block_lower_when_hit);

        // Mutate only opacity (e.g., SubtreeOpacity fade): ContourHitMask must NOT be marked changed.
        app.world_mut().clear_trackers();
        app.world_mut()
            .get_mut::<ContourSurface>(ignored)
            .expect("surface")
            .opacity = 0.5;
        app.update();

        assert!(
            !app.world()
                .entity(ignored)
                .get_ref::<ContourHitMask>()
                .expect("mask ref")
                .is_changed(),
            "Opacity-only ContourSurface update must not churn ContourHitMask"
        );
    }

    #[test]
    fn disabled_contour_features_canonicalize_to_one_interned_asset() {
        let mut app = App::new();
        app.init_resource::<Assets<StyledContourMaterial>>()
            .add_plugins((crate::theme::VutThemePlugin, VutContourPlugin));

        let mut spec_a =
            StylizedSurfaceSpec::from_contour(ShapeContour::ChamferedOctagon { chamfer_px: 10.0 })
                .with_fill(RgbaColor::new(0.15, 0.25, 0.35, 1.0));
        spec_a.gradient.enabled = false;
        spec_a.gradient.angle_deg = 12.0;
        spec_a.gradient.stops[0] = RgbaColor::new(1.0, 0.0, 0.0, 1.0);
        spec_a.ink_shadow.color = RgbaColor::new(0.0, 0.0, 0.0, 0.0);
        spec_a.ink_shadow.offset_px = [10.0, 10.0];

        let mut spec_b =
            StylizedSurfaceSpec::from_contour(ShapeContour::ChamferedOctagon { chamfer_px: 10.0 })
                .with_fill(RgbaColor::new(0.15, 0.25, 0.35, 1.0));
        spec_b.gradient.enabled = false;
        spec_b.gradient.angle_deg = 240.0;
        spec_b.gradient.stops[0] = RgbaColor::new(0.0, 1.0, 0.0, 1.0);
        spec_b.ink_shadow.color = RgbaColor::new(0.0, 0.0, 0.0, 0.0);
        spec_b.ink_shadow.offset_px = [2.0, 3.0];

        let a = app
            .world_mut()
            .spawn((Node::default(), ContourSurface::new(spec_a)))
            .id();
        let b = app
            .world_mut()
            .spawn((Node::default(), ContourSurface::new(spec_b)))
            .id();
        app.update();

        let id_a = app
            .world()
            .get::<MaterialNode<StyledContourMaterial>>(a)
            .expect("mat a")
            .0
            .id();
        let id_b = app
            .world()
            .get::<MaterialNode<StyledContourMaterial>>(b)
            .expect("mat b")
            .0
            .id();
        assert_eq!(
            id_a, id_b,
            "Disabled gradient/shadow noise must canonicalize into one shared AssetId"
        );
        assert_eq!(
            app.world()
                .resource::<Assets<StyledContourMaterial>>()
                .len(),
            1
        );

        let contour_src =
            crate::shaders::primary_wesl_source(crate::shaders::contour::PRECOMPILED_POINTS);
        assert!(contour_src.contains("if shape_alpha > 0.001"));
        assert!(contour_src.contains("if fg_a < 0.999"));
        assert!(contour_src.contains("length(s_off) + s_aa + 1.0"));
        const { assert!(crate::shaders::contour::HAS_PORTABLE_FALLBACK) };
        let sdf_src =
            crate::shaders::primary_wesl_source(crate::shaders::contour_sdf::PRECOMPILED_POINTS);
        assert!(sdf_src.contains("sqrt(sqrt(dot(q2, q2)))"));
        const { assert!(crate::shaders::contour_sdf::HAS_PORTABLE_FALLBACK) };
    }
}
