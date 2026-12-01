//! Real-time frosted and liquid glass UI surfaces with zero-alloc cached, multi-camera,
//! trilinear mip-LOD Dual-Kawase backdrop blur.
//!
//! Runs over both 2D (`Core2d`) and 3D (`Core3d`) cameras on desktop, native iOS (Metal), Android,
//! WebGPU, and WebGL2 with independent per-panel `blur_px`, automatic `prefers-reduced-transparency`
//! opaque fallback, zero steady-state GPU allocations, and zero GPU cost when unused.

mod helpers;
mod render;
#[cfg(test)]
mod tests;

use bevy::{
    asset::RenderAssetUsages,
    core_pipeline::schedule::{Core2d, Core2dSystems, Core3d, Core3dSystems},
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::{
        ExtractSchedule, RenderApp, RenderStartup,
        render_resource::{
            AsBindGroup, Extent3d, ShaderType, TextureDescriptor, TextureDimension, TextureFormat,
            TextureUsages,
        },
    },
    shader::ShaderRef,
    ui_render::{
        UiMaterialPlugin,
        ui_material::{MaterialNode, UiMaterial},
        ui_pass,
    },
};
pub use helpers::{BackdropActivity, BackdropRefreshMode, GlassMaterialKey, SeeThroughSurface};
use helpers::{animate_glass_vibes, detect_backdrop_scene_changes, sync_camera_backdrop_pyramids};
use render::{
    ExtractedGlassState, KawaseCameraCaches, extract_glass_state, init_kawase_blur_pipeline,
    run_backdrop_blur_pass,
};
use vut_core::{GlassQuality, GlassSpec, GlassVibeKind, RimGradientToken, ShapeContour};

use crate::{
    surfaces::{
        contour::ContourHitMask,
        intern::{MaterialInternCache, is_mid_fade_opacity},
    },
    theme::{
        ActiveTheme, InheritedThemeScope, ThemeRegistryRes, ThemeScope, ThemeScopeTable,
        resolve_entity_theme, resolve_entity_theme_fast, rgba_to_bevy,
    },
};

#[inline]
fn is_animating_vibe(vibe: Option<&GlassVibe>) -> bool {
    vibe.is_some_and(|v| {
        v.kind != GlassVibeKind::None && (v.phase_secs.abs() > 1.0e-6 || v.speed.abs() > 1.0e-4)
    })
}

/// Minimum blur radius in logical pixels mapped to `mip 0` (fine crisp frost).
const MIN_MIP_BLUR_PX: f32 = 5.0;

/// Blur span in logical pixels per mip octave (`5 px` -> `0.0`, `15.5 px` -> `1.0`, `26 px` -> `2.0`).
const BLUR_PX_PER_MIP_LEVEL: f32 = 10.5;

/// Consecutive non-stepping frames after a [`crate::theme::ThemeBlenderRes`] transition before
/// temporary private glass handles settle back into the shared [`MaterialInternCache`].
const BLENDER_SETTLE_COOLDOWN_FRAMES: u8 = 2;

/// Resource controlling global glass blur quality and accessibility transparency fallback.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlassConfig {
    /// Active GPU quality tier (`High` = 3 mips, `Balanced` = 2 mips, `Compat` = 1 mip, or `OpaqueFallback`).
    pub quality: GlassQuality,
    /// When `true` (synced from `A11yPreferences.reduced_transparency`), forces opaque fallback.
    pub reduced_transparency: bool,
}

impl Default for GlassConfig {
    fn default() -> Self {
        Self {
            quality: GlassQuality::High,
            reduced_transparency: false,
        }
    }
}

impl GlassConfig {
    /// Effective resolved quality accounting for accessibility reduced-transparency preference.
    #[must_use]
    pub const fn effective_quality(self) -> GlassQuality {
        if self.reduced_transparency {
            GlassQuality::OpaqueFallback
        } else {
            self.quality
        }
    }

    /// Number of mip levels maintained for the active quality tier (`0` when opaque fallback).
    #[must_use]
    pub const fn mip_levels(self) -> u32 {
        match self.effective_quality() {
            GlassQuality::High => 3,
            GlassQuality::Balanced => 2,
            GlassQuality::Compat => 1,
            GlassQuality::OpaqueFallback => 0,
        }
    }

    /// Returns a recommended [`GlassConfig`] for a host graphics quality level (`0` = low/opaque,
    /// `1` = mobile/Safari compat 1-mip, `2` = balanced 2-mip, `3+` = desktop/Metal high 3-mip).
    #[must_use]
    pub const fn from_quality_level(level: u8, reduced_transparency: bool) -> Self {
        let quality = match level {
            0 => GlassQuality::OpaqueFallback,
            1 => GlassQuality::Compat,
            2 => GlassQuality::Balanced,
            _ => GlassQuality::High,
        };
        Self {
            quality,
            reduced_transparency,
        }
    }

    /// Memory-frugal single-mip preset ideal for WebGL2 and mobile Safari (`< 384 MiB` tab cap).
    #[must_use]
    pub const fn mobile_web_compat() -> Self {
        Self {
            quality: GlassQuality::Compat,
            reduced_transparency: false,
        }
    }
}

/// Maps a requested per-panel `blur_px` radius to a continuous trilinear mip LOD in `0.0..=max_lod`.
#[inline]
#[must_use]
pub fn compute_blur_mip_lod(blur_px: f32, mip_levels: u32) -> f32 {
    if !blur_px.is_finite() || mip_levels <= 1 {
        return 0.0;
    }
    let [lo, hi, ..] = mip_levels
        .saturating_sub(1)
        .min(u32::from(u16::MAX))
        .to_le_bytes();
    let max_lod = f32::from(u16::from_le_bytes([lo, hi]));
    ((blur_px - MIN_MIP_BLUR_PX) / BLUR_PX_PER_MIP_LEVEL).clamp(0.0, max_lod)
}

/// Computes safe mip level count for a half-resolution `(half_w, half_h)` backdrop texture so
/// every mip level stays at least `2×2` texels.
#[inline]
#[must_use]
pub fn clamped_backdrop_mip_count(half_w: u32, half_h: u32, desired_levels: u32) -> u32 {
    let min_dim = half_w.min(half_h).max(2);
    let max_supported = min_dim.ilog2().max(1);
    desired_levels.clamp(1, max_supported)
}

/// Shared handle to the primary camera's GPU-blurred backdrop mip pyramid.
#[derive(Resource, Debug, Clone)]
pub struct BackdropBlurHandle(pub Handle<Image>);

/// Per-camera component holding an isolated GPU-blurred backdrop mip pyramid so multi-camera UIs
/// (split-screen, picture-in-picture, secondary windows) never clobber one another.
#[derive(Component, Debug, Clone)]
pub struct CameraBackdropBlur(pub Handle<Image>);

/// Component turning any UI `Node` into a real-time frosted or liquid glass panel.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct GlassSurface {
    /// Optional explicit glass recipe; when `None`, pulls from the active theme's `elevation`.
    pub spec: Option<GlassSpec>,
    /// When `true`, overrides `spec.tint` with the active/scoped theme's `surface_glass` color.
    pub inherit_theme_tint: bool,
    /// Theme elevation level (`2..=5`) used when `spec` is `None`.
    pub elevation: u8,
    /// Optional explicit specular rim override.
    pub rim: Option<RimGradientToken>,
    /// Effective opacity multiplier (`0.0..=1.0`, updated by `SubtreeOpacity` and animations).
    pub opacity: f32,
    /// Optional analytical 2D `SDF` [`ShapeContour`] silhouette for non-rectangular glass panels.
    pub contour: Option<ShapeContour>,
    /// Optional directional or radial solidification ramp from sheer blur towards opaque tint.
    pub opacity_ramp: vut_core::GlassOpacityRamp,
}

impl Default for GlassSurface {
    fn default() -> Self {
        Self {
            spec: None,
            inherit_theme_tint: true,
            elevation: 3,
            rim: None,
            opacity: 1.0,
            contour: None,
            opacity_ramp: vut_core::GlassOpacityRamp::None,
        }
    }
}

impl GlassSurface {
    /// Standard frosted acrylic glass panel pulling from the theme's elevation tokens.
    #[must_use]
    pub const fn frosted(elevation: u8) -> Self {
        Self {
            spec: None,
            inherit_theme_tint: true,
            elevation,
            rim: None,
            opacity: 1.0,
            contour: None,
            opacity_ramp: vut_core::GlassOpacityRamp::None,
        }
    }

    /// Frosted glass panel with an explicit independent per-panel blur radius in logical pixels.
    #[must_use]
    pub fn frosted_with_blur(elevation: u8, blur_px: f32) -> Self {
        Self {
            spec: Some(GlassSpec {
                blur_px: blur_px.clamp(0.0, 64.0),
                ..GlassSpec::default()
            }),
            inherit_theme_tint: true,
            elevation,
            rim: None,
            opacity: 1.0,
            contour: None,
            opacity_ramp: vut_core::GlassOpacityRamp::None,
        }
    }

    /// Liquid glass panel with luminous edge bevel refraction adapting live to active theme tint.
    #[must_use]
    pub fn liquid(blur_px: f32, refraction: f32) -> Self {
        Self {
            spec: Some(GlassSpec {
                blur_px: blur_px.clamp(0.0, 64.0),
                vibrancy: 1.48,
                frost_noise: 0.014,
                refraction: refraction.clamp(0.0, 0.5),
                bevel_px: 14.0,
                dispersion: 0.009,
                ..GlassSpec::default()
            }),
            inherit_theme_tint: true,
            elevation: 3,
            rim: None,
            opacity: 1.0,
            contour: None,
            opacity_ramp: vut_core::GlassOpacityRamp::None,
        }
    }

    /// Attaches a non-rectangular analytical [`ShapeContour`] silhouette to this glass panel.
    #[must_use]
    pub const fn with_contour(mut self, contour: ShapeContour) -> Self {
        self.contour = Some(contour);
        self
    }

    /// Configures a directional glass-to-opaque solidification ramp (`0°` = left-to-right).
    #[must_use]
    pub const fn to_opaque_linear(
        mut self,
        angle_deg: f32,
        start_alpha: f32,
        end_alpha: f32,
    ) -> Self {
        self.opacity_ramp = vut_core::GlassOpacityRamp::linear(angle_deg, start_alpha, end_alpha);
        self
    }

    /// Configures a radial glass-to-opaque (or opaque-core-to-sheer-rim) solidification ramp.
    #[must_use]
    pub const fn to_opaque_radial(mut self, inner_alpha: f32, outer_alpha: f32) -> Self {
        self.opacity_ramp = vut_core::GlassOpacityRamp::radial(inner_alpha, outer_alpha);
        self
    }
}

/// Optional optical glass surface effect (Fresnel studio reflections, optical caustics, or
/// crystalline fractal aurora) attached alongside [`GlassSurface`].
///
/// Strictly opt-in: panels without [`GlassVibe`] incur zero extra CPU or GPU instructions, and
/// animations automatically pause under `prefers-reduced-motion` or `GlassQuality::OpaqueFallback`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct GlassVibe {
    /// Optical effect preset.
    pub kind: GlassVibeKind,
    /// Fresnel studio reflection & prismatic bevel intensity (`0.0..=1.0`).
    pub reflection_intensity: f32,
    /// Procedural caustic/fractal shimmer intensity (`0.0..=1.0`).
    pub fractal_intensity: f32,
    /// Animation speed multiplier (`0.0` = static tilt-only reflections, `1.0` = calm drift).
    pub speed: f32,
    /// Normalized 2.5D/3D tilt vector `(-1.0..=1.0)` steering reflections & specular light angle.
    pub tilt: Vec2,
    /// Normalized floating lift factor (`0.0..=1.0`) boosting overhead reflection when lifted.
    pub lift: f32,
    /// Accumulated animation phase in seconds.
    pub phase_secs: f32,
}

impl Default for GlassVibe {
    fn default() -> Self {
        Self {
            kind: GlassVibeKind::None,
            reflection_intensity: 0.0,
            fractal_intensity: 0.0,
            speed: 0.0,
            tilt: Vec2::ZERO,
            lift: 0.0,
            phase_secs: 0.0,
        }
    }
}

impl GlassVibe {
    /// Crisp Fresnel studio glass reflections + prismatic bevel gleam responding to 3D tilt.
    #[must_use]
    pub const fn prismatic_reflections() -> Self {
        Self {
            kind: GlassVibeKind::PrismaticReflections,
            reflection_intensity: 0.85,
            fractal_intensity: 0.0,
            speed: 0.75,
            tilt: Vec2::ZERO,
            lift: 0.35,
            phase_secs: 0.0,
        }
    }

    /// Liquid-crystal optical caustic filaments drifting softly inside frosted glass.
    #[must_use]
    pub const fn caustic_shimmer() -> Self {
        Self {
            kind: GlassVibeKind::CausticShimmer,
            reflection_intensity: 0.55,
            fractal_intensity: 0.78,
            speed: 0.85,
            tilt: Vec2::ZERO,
            lift: 0.25,
            phase_secs: 0.0,
        }
    }

    /// Iridescent 3-octave crystalline fractal aurora subtly masked to keep UI text razor-sharp.
    #[must_use]
    pub const fn fractal_aurora() -> Self {
        Self {
            kind: GlassVibeKind::FractalAurora,
            reflection_intensity: 0.65,
            fractal_intensity: 0.82,
            speed: 0.65,
            tilt: Vec2::ZERO,
            lift: 0.30,
            phase_secs: 0.0,
        }
    }

    /// Sets the animation speed multiplier (`0.0` freezes shimmer for zero-battery static optics).
    #[must_use]
    pub const fn with_speed(mut self, speed: f32) -> Self {
        self.speed = speed;
        self
    }

    /// Sets the initial 2.5D/3D tilt vector steering specular reflections.
    #[must_use]
    pub const fn with_tilt(mut self, tilt: Vec2) -> Self {
        self.tilt = tilt;
        self
    }
}

/// Uniform payload bound at `@group(1) @binding(0)` inside `glass.wesl`.
#[derive(ShaderType, Debug, Clone, Copy, PartialEq)]
pub struct GlassUniform {
    /// Linear tint color (`rgb` + frost blend `a`).
    pub tint: Vec4,
    /// Specular rim top-left start color.
    pub rim_start: Vec4,
    /// Specular rim bottom-right end color.
    pub rim_end: Vec4,
    /// `(vibrancy, frost_noise, refraction, bevel_px)`.
    pub optics: Vec4,
    /// `(dispersion, rim_width_px, opacity, 0.0 | 1.0 + mip_lod)`.
    pub flags: Vec4,
    /// `(reflection_intensity, fractal_intensity, phase_secs, vibe_mode)`.
    pub vibes: Vec4,
    /// `(tilt_x, tilt_y, lift_01, 0.0)`.
    pub tilt: Vec4,
    /// `(use_custom_contour, contour_kind_id, 0.0, 0.0)`.
    pub contour_meta: Vec4,
    /// Packed [`ShapeContour`] `SDF` parameters `[p0, p1, p2, p3]`.
    pub contour_params: Vec4,
}

/// Bevy [`UiMaterial`] rendering rounded-rect SDF frosted & liquid glass over `backdrop`.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct GlassUiMaterial {
    /// Packed glass optical parameters.
    #[uniform(0)]
    pub uniform: GlassUniform,
    /// Live Dual-Kawase blurred scene backdrop mip pyramid texture.
    #[texture(1)]
    #[sampler(2)]
    pub backdrop: Handle<Image>,
}

const _: () = crate::shaders::glass::GlassUniform::assert_host_size::<GlassUniform>();
const _: () = assert!(crate::shaders::glass::binding_slots::MAT.group == 1);
const _: () = assert!(crate::shaders::glass::binding_slots::MAT.binding == 0);
const _: () = assert!(crate::shaders::glass::binding_slots::BACKDROP_TEX.binding == 1);
const _: () = assert!(crate::shaders::glass::binding_slots::BACKDROP_SAMPLER.binding == 2);

impl UiMaterial for GlassUiMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(crate::shaders::GLASS_SHADER_URI.into())
    }
}

fn create_backdrop_mip_image(half_w: u32, half_h: u32, desired_mips: u32) -> Image {
    let w = half_w.max(2);
    let h = half_h.max(2);
    let mip_level_count = clamped_backdrop_mip_count(w, h, desired_mips);
    Image {
        data: None,
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        texture_descriptor: TextureDescriptor {
            label: Some("vut_backdrop_blur_pyramid"),
            size: Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        },
        sampler: ImageSampler::Descriptor(ImageSamplerDescriptor {
            label: Some("vut_backdrop_trilinear_sampler".into()),
            address_mode_u: ImageAddressMode::ClampToEdge,
            address_mode_v: ImageAddressMode::ClampToEdge,
            address_mode_w: ImageAddressMode::ClampToEdge,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            ..default()
        }),
        ..default()
    }
}

/// Plugin wiring [`GlassUiMaterial`] and the zero-alloc per-camera Dual-Kawase pre-UI blur pass.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutGlassPlugin;

impl Plugin for VutGlassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GlassConfig>();
        app.init_resource::<BackdropActivity>();
        app.init_resource::<MaterialInternCache<GlassMaterialKey, GlassUiMaterial>>();
        let has_render_shaders = app.world().contains_resource::<AssetServer>()
            && app.world().contains_resource::<Assets<Shader>>();
        if has_render_shaders {
            crate::shaders::insert_embedded_wesl(
                app,
                crate::shaders::KAWASE_ASSET_PATH,
                crate::shaders::kawase::PRECOMPILED_POINTS,
            );
            crate::shaders::insert_embedded_wesl(
                app,
                crate::shaders::GLASS_ASSET_PATH,
                crate::shaders::glass::PRECOMPILED_POINTS,
            );
            app.add_plugins(UiMaterialPlugin::<GlassUiMaterial>::default());
        }

        if let Some(mut images) = app.world_mut().get_resource_mut::<Assets<Image>>() {
            let handle = images.add(create_backdrop_mip_image(4, 4, 1));
            app.insert_resource(BackdropBlurHandle(handle));
        }

        let has_backdrop_consumer =
            |glass: Query<'_, '_, (), With<GlassSurface>>,
             see_through: Query<'_, '_, (), With<SeeThroughSurface>>| {
                !glass.is_empty() || !see_through.is_empty()
            };

        app.add_systems(
            PostUpdate,
            (
                detect_backdrop_scene_changes
                    .run_if(has_backdrop_consumer)
                    .after(bevy::transform::TransformSystems::Propagate),
                animate_glass_vibes.run_if(any_with_component::<GlassVibe>),
                sync_glass_surface_materials
                    .run_if(any_with_component::<GlassSurface>)
                    .after(animate_glass_vibes)
                    .after(crate::theme::v2::sync_themed_styles_system)
                    .before(bevy::ui::UiSystems::Layout),
            ),
        );

        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .init_resource::<ExtractedGlassState>()
                .init_resource::<KawaseCameraCaches>()
                .add_systems(RenderStartup, init_kawase_blur_pipeline)
                .add_systems(ExtractSchedule, extract_glass_state)
                .add_systems(
                    Core2d,
                    run_backdrop_blur_pass
                        .after(Core2dSystems::PostProcess)
                        .before(ui_pass),
                )
                .add_systems(
                    Core3d,
                    run_backdrop_blur_pass
                        .after(Core3dSystems::PostProcess)
                        .before(ui_pass),
                );
        }
    }
}

#[inline]
fn rgba_to_linear_vec4(c: vut_core::RgbaColor) -> Vec4 {
    let lin = c.to_linear();
    Vec4::new(lin.r, lin.g, lin.b, lin.a)
}

fn resolve_target_camera(
    entity: Entity,
    computed_cam: Option<&ComputedUiTargetCamera>,
    explicit_cams: &Query<'_, '_, &UiTargetCamera>,
    parents: &Query<'_, '_, &ChildOf>,
) -> Option<Entity> {
    if let Some(cam) = computed_cam.and_then(ComputedUiTargetCamera::get) {
        return Some(cam);
    }
    let mut cur = Some(entity);
    let mut hops: u8 = 0;
    while let Some(e) = cur {
        if let Ok(tc) = explicit_cams.get(e) {
            return Some(tc.0);
        }
        hops = hops.saturating_add(1);
        if hops > 32 {
            break;
        }
        cur = parents.get(e).map_or(None, |p| Some(p.0));
    }
    None
}

type GlassSyncQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static GlassSurface,
        Option<&'static GlassVibe>,
        Option<&'static InheritedThemeScope>,
        Option<&'static ComputedUiTargetCamera>,
        Option<&'static mut MaterialNode<GlassUiMaterial>>,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut Pickable>,
        Option<&'static mut ContourHitMask>,
    ),
>;

type ChangedGlassQuery<'w, 's> = Query<
    'w,
    's,
    Entity,
    Or<(
        Added<GlassSurface>,
        Changed<GlassSurface>,
        Added<GlassVibe>,
        Changed<GlassVibe>,
        Changed<ComputedUiTargetCamera>,
    )>,
>;

type ChangedGlassCamerasQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        With<Camera>,
        Or<(Added<Camera>, Changed<Camera>, Without<CameraBackdropBlur>)>,
    ),
>;

/// System parameter bundle for [`sync_glass_surface_materials`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct GlassSyncContext<'w, 's> {
    active: Res<'w, ActiveTheme>,
    blender: Option<Res<'w, crate::theme::ThemeBlenderRes>>,
    registry: Res<'w, ThemeRegistryRes>,
    scope_table: Option<Res<'w, ThemeScopeTable>>,
    config: Res<'w, GlassConfig>,
    backdrop: Option<Res<'w, BackdropBlurHandle>>,
    images: Option<ResMut<'w, Assets<Image>>>,
    glass_materials: Option<ResMut<'w, Assets<GlassUiMaterial>>>,
    intern_cache: ResMut<'w, MaterialInternCache<GlassMaterialKey, GlassUiMaterial>>,
    cameras: Query<'w, 's, (Entity, &'static Camera, Option<&'static CameraBackdropBlur>)>,
    changed_cams: ChangedGlassCamerasQuery<'w, 's>,
    explicit_cams: Query<'w, 's, &'static UiTargetCamera>,
    parents: Query<'w, 's, &'static ChildOf>,
    scopes: Query<'w, 's, &'static ThemeScope>,
    changed_glass: ChangedGlassQuery<'w, 's>,
    changed_scopes: Query<'w, 's, (), Changed<ThemeScope>>,
    rect_chrome: Query<
        'w,
        's,
        (
            &'static mut Node,
            Option<&'static mut BorderColor>,
            Option<&'static mut BoxShadow>,
        ),
    >,
}

impl core::fmt::Debug for GlassSyncContext<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("GlassSyncContext").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy)]
struct GlassSyncFrame {
    quality: GlassQuality,
    opaque_mode: bool,
    blender_active: bool,
    blender_stepping: bool,
    no_scopes: bool,
    desired_mips: u32,
    backdrop_changed: bool,
    primary_cam: Option<Entity>,
}

struct GlassEntitySyncDeps<'a, 'w, 's> {
    active: &'a ActiveTheme,
    registry: &'a ThemeRegistryRes,
    scope_table: Option<&'a ThemeScopeTable>,
    backdrop: Option<&'a BackdropBlurHandle>,
    images: Option<&'a Assets<Image>>,
    glass_materials: Option<&'a mut Assets<GlassUiMaterial>>,
    intern_cache: &'a mut MaterialInternCache<GlassMaterialKey, GlassUiMaterial>,
    explicit_cams: &'a Query<'w, 's, &'static UiTargetCamera>,
    parents: &'a Query<'w, 's, &'static ChildOf>,
    scopes: &'a Query<'w, 's, &'static ThemeScope>,
    rect_chrome: &'a mut Query<
        'w,
        's,
        (
            &'static mut Node,
            Option<&'static mut BorderColor>,
            Option<&'static mut BoxShadow>,
        ),
    >,
    camera_handles: &'a [(Entity, Handle<Image>)],
    frame: GlassSyncFrame,
}

type GlassSyncEntityItem<'a> = (
    Entity,
    &'a GlassSurface,
    Option<&'a GlassVibe>,
    Option<&'a InheritedThemeScope>,
    Option<&'a ComputedUiTargetCamera>,
    Option<Mut<'a, MaterialNode<GlassUiMaterial>>>,
    Option<Mut<'a, BackgroundColor>>,
    Option<Mut<'a, Pickable>>,
    Option<Mut<'a, ContourHitMask>>,
);

fn pack_glass_contour(
    contour: Option<ShapeContour>,
    ramp_start: f32,
    ramp_end: f32,
) -> (Vec4, Vec4) {
    contour.map_or_else(
        || (Vec4::new(0.0, 0.0, ramp_start, ramp_end), Vec4::ZERO),
        |c| {
            let packed = c.pack_shader_params();
            (
                Vec4::new(1.0, packed.kind_id as f32, ramp_start, ramp_end),
                Vec4::from_array(packed.params),
            )
        },
    )
}

fn build_glass_uniform(
    spec: &GlassSpec,
    rim: Option<RimGradientToken>,
    quality: GlassQuality,
    surf: &GlassSurface,
    mip_lod: f32,
    vibe: Option<&GlassVibe>,
) -> GlassUniform {
    let opacity = surf.opacity;
    let contour = surf.contour;
    let (rim_start, rim_end, rim_w) = rim.map_or((Vec4::ZERO, Vec4::ZERO, 0.0), |r| {
        (
            rgba_to_linear_vec4(r.start),
            rgba_to_linear_vec4(r.end),
            r.width_px,
        )
    });
    let high_tier = matches!(quality, GlassQuality::High);
    let has_blur = spec.blur_px > 0.5;
    let (ramp_mode, ramp_start, ramp_end) = if has_blur {
        surf.opacity_ramp.pack_shader_lanes()
    } else {
        (0.0, 0.0, 0.0)
    };
    let (vibes_vec, tilt_vec) = if has_blur {
        vibe.map_or_else(
            || (Vec4::ZERO, Vec4::new(0.0, 0.0, 0.0, ramp_mode)),
            |v| {
                (
                    Vec4::new(
                        v.reflection_intensity.clamp(0.0, 1.0),
                        v.fractal_intensity.clamp(0.0, 1.0),
                        v.phase_secs,
                        v.kind.shader_mode_f32(),
                    ),
                    Vec4::new(
                        v.tilt.x.clamp(-1.0, 1.0),
                        v.tilt.y.clamp(-1.0, 1.0),
                        v.lift.clamp(0.0, 1.0),
                        ramp_mode,
                    ),
                )
            },
        )
    } else {
        (Vec4::ZERO, Vec4::ZERO)
    };
    let (contour_meta, contour_params) = pack_glass_contour(contour, ramp_start, ramp_end);
    GlassUniform {
        tint: rgba_to_linear_vec4(spec.tint),
        rim_start,
        rim_end,
        optics: Vec4::new(
            spec.vibrancy,
            spec.frost_noise,
            if high_tier { spec.refraction } else { 0.0 },
            spec.bevel_px,
        ),
        flags: Vec4::new(
            if high_tier { spec.dispersion } else { 0.0 },
            rim_w,
            opacity.clamp(0.0, 1.0),
            if has_blur { 1.0 + mip_lod } else { 0.0 },
        ),
        vibes: vibes_vec,
        tilt: tilt_vec,
        contour_meta,
        contour_params,
    }
}

fn build_solid_fallback_uniform(
    base_color: vut_core::RgbaColor,
    opacity: f32,
    contour: Option<ShapeContour>,
) -> GlassUniform {
    let (contour_meta, contour_params) = pack_glass_contour(contour, 0.0, 0.0);
    GlassUniform {
        tint: rgba_to_linear_vec4(base_color.with_alpha(1.0)),
        rim_start: Vec4::ZERO,
        rim_end: Vec4::ZERO,
        optics: Vec4::ZERO,
        flags: Vec4::new(0.0, 0.0, opacity.clamp(0.0, 1.0), 0.0),
        vibes: Vec4::ZERO,
        tilt: Vec4::ZERO,
        contour_meta,
        contour_params,
    }
}

fn apply_flat_or_opaque_glass(
    deps: &mut GlassEntitySyncDeps<'_, '_, '_>,
    entity: Entity,
    solid_base: vut_core::RgbaColor,
    surf: &GlassSurface,
    mat_node_opt: Option<Mut<'_, MaterialNode<GlassUiMaterial>>>,
    bg_opt: Option<Mut<'_, BackgroundColor>>,
    commands: &mut Commands<'_, '_>,
) {
    let opacity = surf.opacity;
    let contour = surf.contour;
    // Fast zero-hitch path: when a MaterialNode already exists and we switch between a glass
    // theme and a flat theme (e.g. mobile_native_light/dark), switch to the 0-texture-sample
    // solid branch without removing/re-inserting MaterialNode. Private handles mutate in place;
    // shared interned handles swap to the shared solid fallback handle without mutating peers.
    let has_material = mat_node_opt.is_some();
    if !deps.frame.opaque_mode
        && let (Some(mut existing), Some(mats)) =
            (mat_node_opt, deps.glass_materials.as_deref_mut())
    {
        if let Some(mut bg) = bg_opt
            && bg.as_ref().0 != Color::NONE
        {
            bg.0 = Color::NONE;
        }
        let solid_uniform = build_solid_fallback_uniform(solid_base, opacity, contour);
        let existing_id = existing.as_ref().0.id();
        if deps.intern_cache.is_interned(existing_id) {
            let bd_handle = mats
                .get(&existing.as_ref().0)
                .map(|m| m.backdrop.clone())
                .or_else(|| deps.backdrop.map(|b| b.0.clone()));
            if let Some(bd) = bd_handle {
                let key = GlassMaterialKey::from_parts(bd.id(), &solid_uniform);
                let handle = deps
                    .intern_cache
                    .get_or_insert(key, mats, || GlassUiMaterial {
                        uniform: solid_uniform,
                        backdrop: bd,
                    });
                if existing.as_ref().0.id() != handle.id() {
                    existing.0 = handle;
                }
            }
        } else if mats
            .get(&existing.as_ref().0)
            .is_none_or(|m| m.uniform != solid_uniform)
            && let Some(mut mat) = mats.get_mut(&existing.as_ref().0)
        {
            mat.uniform = solid_uniform;
        }
        return;
    }
    apply_opaque_fallback(entity, solid_base, opacity, has_material, bg_opt, commands);
}

fn sync_single_glass_entity(
    deps: &mut GlassEntitySyncDeps<'_, '_, '_>,
    item: GlassSyncEntityItem<'_>,
    commands: &mut Commands<'_, '_>,
) {
    let (
        entity,
        surf,
        vibe_opt,
        inherited_opt,
        computed_cam,
        mat_node_opt,
        bg_opt,
        pickable_opt,
        mask_opt,
    ) = item;
    let theme = if deps.frame.no_scopes {
        deps.active.spec()
    } else if let Some(table) = deps.scope_table
        && let Some(inherited) = inherited_opt
    {
        resolve_entity_theme_fast(Some(inherited), deps.active.spec(), table)
    } else {
        resolve_entity_theme(
            entity,
            deps.active.spec(),
            &deps.registry.0,
            deps.parents,
            deps.scopes,
        )
    };
    let elev = theme.elevation(surf.elevation);
    let flat_theme_opaque = surf.spec.is_none() && elev.glass.is_none();

    if deps.frame.opaque_mode
        || flat_theme_opaque
        || deps.glass_materials.is_none()
        || deps.backdrop.is_none()
    {
        let solid_base = if flat_theme_opaque {
            theme.colors.surface_container
        } else {
            theme.colors.surface_container_high
        };
        apply_flat_or_opaque_glass(
            deps,
            entity,
            solid_base,
            surf,
            mat_node_opt,
            bg_opt,
            commands,
        );
        return;
    }

    if let Some(contour) = surf.contour
        && !matches!(contour, ShapeContour::Rect)
    {
        if let Ok((mut node, bc_opt, bs_opt)) = deps.rect_chrome.get_mut(entity) {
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
        let mut desired_mask = ContourHitMask::new(contour);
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

    let mut spec = surf.spec.or(elev.glass).unwrap_or_else(|| GlassSpec {
        tint: theme.colors.surface_glass,
        ..GlassSpec::default()
    });
    if surf.inherit_theme_tint {
        let mut tint = theme.colors.surface_glass;
        if surf.spec.is_none()
            && deps.frame.blender_active
            && let Some(eg) = elev.glass
            && eg.tint.a > tint.a + 1.0e-3
        {
            let k = ((eg.tint.a - tint.a) / (1.0 - tint.a).max(1.0e-3)).clamp(0.0, 1.0);
            tint = tint.lerp_oklab(eg.tint, k);
        }
        spec.tint = tint;
    }
    let rim = surf
        .rim
        .or_else(|| (!theme.is_borderless()).then_some(elev.rim).flatten());

    if let Some(mut bg) = bg_opt {
        if bg.as_ref().0 != Color::NONE {
            bg.0 = Color::NONE;
        }
    } else {
        commands.entity(entity).insert(BackgroundColor(Color::NONE));
    }

    let target_cam = resolve_target_camera(entity, computed_cam, deps.explicit_cams, deps.parents)
        .or(deps.frame.primary_cam);
    let chosen_bd = target_cam
        .and_then(|c| {
            deps.camera_handles
                .iter()
                .find_map(|(k, h)| (*k == c).then_some(h))
        })
        .cloned()
        .or_else(|| deps.backdrop.map(|b| b.0.clone()));

    let actual_mips = chosen_bd
        .as_ref()
        .and_then(|h| deps.images.and_then(|imgs| imgs.get(h)))
        .map_or(deps.frame.desired_mips, |img| {
            img.texture_descriptor.mip_level_count
        });
    let mip_lod = compute_blur_mip_lod(spec.blur_px, actual_mips);
    let uniform = build_glass_uniform(&spec, rim, deps.frame.quality, surf, mip_lod, vibe_opt);

    if let (Some(mats), Some(bd_handle)) = (deps.glass_materials.as_deref_mut(), chosen_bd) {
        let dynamic_private = deps.frame.blender_stepping
            || is_animating_vibe(vibe_opt)
            || is_mid_fade_opacity(surf.opacity);
        let backdrop_changed = deps.frame.backdrop_changed;
        let bd_id = bd_handle.id();
        let key = GlassMaterialKey::from_parts(bd_id, &uniform);
        deps.intern_cache.sync_material_handle(
            (entity, dynamic_private, key),
            mat_node_opt,
            mats,
            (
                || GlassUiMaterial {
                    uniform,
                    backdrop: bd_handle.clone(),
                },
                |m| backdrop_changed || m.uniform != uniform || m.backdrop.id() != bd_id,
                |m| {
                    m.uniform = uniform;
                    if m.backdrop.id() != bd_id {
                        m.backdrop = bd_handle.clone();
                    }
                },
            ),
            commands,
        );
    }
}

/// Synchronizes per-camera backdrop mip pyramids and [`GlassSurface`] materials (or opaque fallback).
pub fn sync_glass_surface_materials(
    mut ctx: GlassSyncContext<'_, '_>,
    mut query: GlassSyncQuery<'_, '_>,
    mut camera_handles: Local<'_, Vec<(Entity, Handle<Image>)>>,
    mut blender_cooldown: Local<'_, u8>,
    mut commands: Commands<'_, '_>,
) {
    if query.is_empty() {
        *blender_cooldown = 0;
        return;
    }
    let quality = ctx.config.effective_quality();
    let opaque_mode = matches!(quality, GlassQuality::OpaqueFallback);
    let blender_active = ctx.blender.as_deref().is_some_and(|b| b.0.enabled);
    let blender_step_now = blender_active && ctx.active.is_changed() && !ctx.active.is_added();
    let mut blender_just_settled = false;
    if blender_step_now {
        *blender_cooldown = BLENDER_SETTLE_COOLDOWN_FRAMES;
    } else if *blender_cooldown > 0 {
        *blender_cooldown = blender_cooldown.saturating_sub(1);
        if *blender_cooldown == 0 {
            blender_just_settled = true;
        }
    }
    let blender_stepping = blender_active && *blender_cooldown > 0;
    let cams_dirty = !opaque_mode && !ctx.changed_cams.is_empty();
    let pre_dirty = cams_dirty
        || blender_just_settled
        || ctx.active.is_changed()
        || ctx.config.is_changed()
        || !ctx.changed_scopes.is_empty()
        || !ctx.changed_glass.is_empty();
    if !pre_dirty {
        return;
    }
    let desired_mips = ctx.config.mip_levels();
    camera_handles.clear();

    let (primary_cam, backdrop_changed) = if !opaque_mode
        && let (Some(shared_bd), Some(images)) =
            (ctx.backdrop.as_deref(), ctx.images.as_deref_mut())
    {
        sync_camera_backdrop_pyramids(
            &ctx.cameras,
            shared_bd,
            images,
            desired_mips,
            &mut camera_handles,
            &mut commands,
        )
    } else {
        (None, false)
    };

    let global_dirty = backdrop_changed
        || blender_just_settled
        || ctx.active.is_changed()
        || ctx.config.is_changed()
        || !ctx.changed_scopes.is_empty();
    if !global_dirty && ctx.changed_glass.is_empty() {
        return;
    }

    let no_scopes = ctx.scopes.is_empty();
    let mut deps = GlassEntitySyncDeps {
        active: ctx.active.as_ref(),
        registry: ctx.registry.as_ref(),
        scope_table: ctx.scope_table.as_deref(),
        backdrop: ctx.backdrop.as_deref(),
        images: ctx.images.as_deref(),
        glass_materials: ctx.glass_materials.as_deref_mut(),
        intern_cache: &mut ctx.intern_cache,
        explicit_cams: &ctx.explicit_cams,
        parents: &ctx.parents,
        scopes: &ctx.scopes,
        rect_chrome: &mut ctx.rect_chrome,
        camera_handles: &camera_handles,
        frame: GlassSyncFrame {
            quality,
            opaque_mode,
            blender_active,
            blender_stepping,
            no_scopes,
            desired_mips,
            backdrop_changed,
            primary_cam,
        },
    };

    if global_dirty {
        for item in &mut query {
            sync_single_glass_entity(&mut deps, item, &mut commands);
        }
    } else {
        for entity in &ctx.changed_glass {
            if let Ok(item) = query.get_mut(entity) {
                sync_single_glass_entity(&mut deps, item, &mut commands);
            }
        }
    }
}

fn apply_opaque_fallback(
    entity: Entity,
    base_color: vut_core::RgbaColor,
    opacity: f32,
    has_material: bool,
    bg_opt: Option<Mut<'_, BackgroundColor>>,
    commands: &mut Commands<'_, '_>,
) {
    let fallback_col = rgba_to_bevy(base_color.with_alpha(opacity.clamp(0.0, 1.0)));
    if let Some(mut bg) = bg_opt {
        if bg.as_ref().0 != fallback_col {
            bg.0 = fallback_col;
        }
    } else {
        commands
            .entity(entity)
            .insert(BackgroundColor(fallback_col));
    }
    if has_material {
        commands
            .entity(entity)
            .remove::<MaterialNode<GlassUiMaterial>>();
    }
}
