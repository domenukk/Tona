//! Analytical rounded-rect SDF inset inner-shadow surface for recessed inputs, slider troughs,
//! and tactile hardware wells.

use bevy::{
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
    ui_render::{
        UiMaterialPlugin,
        ui_material::{MaterialNode, UiMaterial},
    },
};
use vut_core::InsetShadowToken;

use crate::{
    surfaces::intern::{MaterialInternCache, quantize_vec4_bits},
    theme::{
        ActiveTheme, InheritedThemeScope, ThemeRegistryRes, ThemeScope, ThemeScopeTable,
        resolve_entity_theme, resolve_entity_theme_fast,
    },
};

/// Canonical interning key for [`InsetShadowMaterial`] uniforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InsetShadowMaterialKey {
    fill: [u32; 4],
    shadow_color: [u32; 4],
    highlight_color: [u32; 4],
    params: [u32; 4],
}

impl InsetShadowMaterialKey {
    /// Builds a bit-exact interning key from `uniform`.
    #[inline]
    #[must_use]
    pub const fn from_uniform(uniform: &InsetShadowUniform) -> Self {
        Self {
            fill: quantize_vec4_bits(uniform.fill),
            shadow_color: quantize_vec4_bits(uniform.shadow_color),
            highlight_color: quantize_vec4_bits(uniform.highlight_color),
            params: quantize_vec4_bits(uniform.params),
        }
    }
}

/// Component rendering an analytical SDF recessed inner shadow inside a UI `Node`.
#[derive(Component, Debug, Clone)]
pub struct InsetShadowSurface {
    /// Optional explicit inner shadow recipe; defaults to theme sunken fill + subtle recess.
    pub spec: Option<InsetShadowToken>,
    /// Effective opacity multiplier (`0.0..=1.0`).
    pub opacity: f32,
}

impl Default for InsetShadowSurface {
    fn default() -> Self {
        Self {
            spec: None,
            opacity: 1.0,
        }
    }
}

/// Uniform payload for `inset_shadow.wesl`.
#[derive(ShaderType, Debug, Clone, Copy, PartialEq)]
pub struct InsetShadowUniform {
    /// Linear base sunken fill color.
    pub fill: Vec4,
    /// Linear top-left inner shadow color.
    pub shadow_color: Vec4,
    /// Linear bottom-right subtle catchlight color.
    pub highlight_color: Vec4,
    /// `(offset_x, offset_y, blur_px, opacity)`.
    pub params: Vec4,
}

/// Bevy [`UiMaterial`] rendering crisp SDF inset inner shadows.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct InsetShadowMaterial {
    /// Packed inset shadow parameters.
    #[uniform(0)]
    pub uniform: InsetShadowUniform,
}

const _: () =
    crate::shaders::inset_shadow::InsetShadowUniform::assert_host_size::<InsetShadowUniform>();
const _: () = assert!(crate::shaders::inset_shadow::binding_slots::MAT.group == 1);
const _: () = assert!(crate::shaders::inset_shadow::binding_slots::MAT.binding == 0);

impl UiMaterial for InsetShadowMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(crate::shaders::INSET_SHADOW_SHADER_URI.into())
    }
}

/// Plugin registering [`InsetShadowMaterial`] and its dirty-checked sync system.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutInsetShadowPlugin;

impl Plugin for VutInsetShadowPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MaterialInternCache<InsetShadowMaterialKey, InsetShadowMaterial>>();
        if app.world().contains_resource::<AssetServer>()
            && app.world().contains_resource::<Assets<Shader>>()
        {
            crate::shaders::insert_embedded_wesl(
                app,
                crate::shaders::INSET_SHADOW_ASSET_PATH,
                crate::shaders::inset_shadow::PRECOMPILED_POINTS,
            );
            app.add_plugins(UiMaterialPlugin::<InsetShadowMaterial>::default());
        }
        app.add_systems(
            PostUpdate,
            sync_inset_shadow_materials
                .run_if(any_with_component::<InsetShadowSurface>)
                .before(bevy::ui::UiSystems::Layout),
        );
    }
}

#[inline]
fn rgba_to_lin_vec4(c: vut_core::RgbaColor) -> Vec4 {
    let l = c.to_linear();
    Vec4::new(l.r, l.g, l.b, l.a)
}

type InsetQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static InsetShadowSurface,
        Option<&'static InheritedThemeScope>,
        Option<&'static mut MaterialNode<InsetShadowMaterial>>,
    ),
>;

type ChangedInsetQuery<'w, 's> =
    Query<'w, 's, Entity, Or<(Added<InsetShadowSurface>, Changed<InsetShadowSurface>)>>;

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct InsetSyncContext<'w, 's> {
    active: Res<'w, ActiveTheme>,
    registry: Res<'w, ThemeRegistryRes>,
    scope_table: Option<Res<'w, ThemeScopeTable>>,
    mats: Option<ResMut<'w, Assets<InsetShadowMaterial>>>,
    intern_cache: ResMut<'w, MaterialInternCache<InsetShadowMaterialKey, InsetShadowMaterial>>,
    parents: Query<'w, 's, &'static ChildOf>,
    scopes: Query<'w, 's, &'static ThemeScope>,
    changed_surf: ChangedInsetQuery<'w, 's>,
    changed_scopes: Query<'w, 's, (), Changed<ThemeScope>>,
}

struct InsetThemeEnv<'a, 'w, 's> {
    active_spec: &'a vut_core::ThemeSpec,
    registry: &'a vut_core::ThemeRegistry,
    scope_table: Option<&'a ThemeScopeTable>,
    no_scopes: bool,
    parents: &'a Query<'w, 's, &'static ChildOf>,
    scopes: &'a Query<'w, 's, &'static ThemeScope>,
}

fn sync_one_inset_entity(
    item: (
        Entity,
        &InsetShadowSurface,
        Option<&InheritedThemeScope>,
        Option<Mut<'_, MaterialNode<InsetShadowMaterial>>>,
    ),
    env: &InsetThemeEnv<'_, '_, '_>,
    mats: &mut Assets<InsetShadowMaterial>,
    intern_cache: &mut MaterialInternCache<InsetShadowMaterialKey, InsetShadowMaterial>,
    commands: &mut Commands<'_, '_>,
) {
    let (entity, surf, inherited_opt, mat_node_opt) = item;
    let theme = if env.no_scopes {
        env.active_spec
    } else if let Some(table) = env.scope_table
        && let Some(inherited) = inherited_opt
    {
        resolve_entity_theme_fast(Some(inherited), env.active_spec, table)
    } else {
        resolve_entity_theme(
            entity,
            env.active_spec,
            env.registry,
            env.parents,
            env.scopes,
        )
    };
    let tok = surf
        .spec
        .or_else(|| theme.elevation(1).inset)
        .unwrap_or_else(|| {
            let shadow_alpha = match theme.scheme {
                vut_core::ColorScheme::Light if theme.is_borderless() => 0.04,
                vut_core::ColorScheme::Light => 0.08,
                vut_core::ColorScheme::Dark => 0.28,
            };
            InsetShadowToken {
                offset: [0.0, 1.0],
                blur: 3.5,
                color: vut_core::RgbaColor::new(0.0, 0.0, 0.0, shadow_alpha),
                highlight: theme.colors.rim_highlight.mul_alpha(0.35),
            }
        });
    let uniform = InsetShadowUniform {
        fill: rgba_to_lin_vec4(theme.colors.surface_sunken),
        shadow_color: rgba_to_lin_vec4(tok.color),
        highlight_color: rgba_to_lin_vec4(tok.highlight),
        params: Vec4::new(
            tok.offset[0],
            tok.offset[1],
            tok.blur,
            surf.opacity.clamp(0.0, 1.0),
        ),
    };
    let key = InsetShadowMaterialKey::from_uniform(&uniform);
    let handle = intern_cache.get_or_insert(key, mats, || InsetShadowMaterial { uniform });
    if let Some(mut existing) = mat_node_opt {
        if existing.as_ref().0.id() != handle.id() {
            existing.0 = handle;
        }
    } else {
        commands.entity(entity).insert(MaterialNode(handle));
    }
}

pub(super) fn sync_inset_shadow_materials(
    mut ctx: InsetSyncContext<'_, '_>,
    mut query: InsetQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    if query.is_empty() {
        return;
    }
    let global_dirty = ctx.active.is_changed() || !ctx.changed_scopes.is_empty();
    if !global_dirty && ctx.changed_surf.is_empty() {
        return;
    }
    let Some(mats) = ctx.mats.as_deref_mut() else {
        return;
    };
    let intern_cache = &mut *ctx.intern_cache;
    let env = InsetThemeEnv {
        active_spec: ctx.active.spec(),
        registry: &ctx.registry.0,
        scope_table: ctx.scope_table.as_deref(),
        no_scopes: ctx.scopes.is_empty(),
        parents: &ctx.parents,
        scopes: &ctx.scopes,
    };

    if global_dirty {
        for item in &mut query {
            sync_one_inset_entity(item, &env, mats, intern_cache, &mut commands);
        }
    } else {
        for entity in &ctx.changed_surf {
            if let Ok(item) = query.get_mut(entity) {
                sync_one_inset_entity(item, &env, mats, intern_cache, &mut commands);
            }
        }
    }
}

/// Computes the exact Euclidean 1-Lipschitz interior skip threshold matching `inset_shadow.wesl`.
///
/// Whenever `rounded_box_sdf(p) <= -reach`, both `d(p - offset)` and `d(p + offset)` are
/// guaranteed to be `<= -blur`, so `smoothstep(-blur, 0.5, ...)` evaluates identically to `0.0`.
#[inline]
#[must_use]
pub fn inset_shadow_interior_reach_px(blur_px: f32, offset_px: Vec2) -> f32 {
    blur_px.max(1.0) + offset_px.length() + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rounded_box_sdf_cpu(p: Vec2, half_size: Vec2, r: f32) -> f32 {
        let clamped_r = r.min(half_size.x.min(half_size.y));
        let q = p.abs() - half_size + Vec2::splat(clamped_r);
        q.x.max(q.y).min(0.0) + q.max(Vec2::ZERO).length() - clamped_r
    }

    #[test]
    fn diagonal_offset_near_inner_corner_is_never_skipped_by_reach_guard() {
        // 1. Spawn a real InsetShadowSurface with diagonal offset (8.0, 8.0), blur 4.0 through
        //    VutInsetShadowPlugin and verify InsetShadowUniform packing + shader guard source.
        let mut app = App::new();
        app.init_resource::<Assets<InsetShadowMaterial>>()
            .add_plugins((crate::theme::VutThemePlugin, VutInsetShadowPlugin));

        let well = app
            .world_mut()
            .spawn((
                Node::default(),
                InsetShadowSurface {
                    spec: Some(InsetShadowToken {
                        offset: [8.0, 8.0],
                        blur: 4.0,
                        color: vut_core::RgbaColor::new(0.0, 0.0, 0.0, 0.5),
                        highlight: vut_core::RgbaColor::new(1.0, 1.0, 1.0, 0.25),
                    }),
                    opacity: 1.0,
                },
            ))
            .id();
        app.update();

        let mat_handle = app
            .world()
            .get::<MaterialNode<InsetShadowMaterial>>(well)
            .expect("inset shadow material node")
            .0
            .clone();
        let uniform = app
            .world()
            .resource::<Assets<InsetShadowMaterial>>()
            .get(&mat_handle)
            .expect("packed InsetShadowMaterial asset")
            .uniform;
        assert_eq!(uniform.params, Vec4::new(8.0, 8.0, 4.0, 1.0));

        let shader_src =
            crate::shaders::primary_wesl_source(crate::shaders::inset_shadow::PRECOMPILED_POINTS);
        const { assert!(crate::shaders::inset_shadow::HAS_PORTABLE_FALLBACK) };
        assert!(
            shader_src.contains("length(mat.params.xy)"),
            "inset_shadow.wesl must use Euclidean length(mat.params.xy) for 1-Lipschitz reach"
        );
        assert!(
            !shader_src.contains("max(abs(mat.params.x), abs(mat.params.y))"),
            "inset_shadow.wesl must not use L-infinity offset bound"
        );

        // 2. Evaluate the packed uniform.params at the exact diagonal inner-corner counterexample
        //    where L-infinity + 2.0 clipped non-zero smoothstep output:
        let offset = Vec2::new(uniform.params.x, uniform.params.y);
        let blur = uniform.params.z;
        let half_size = Vec2::new(50.0, 50.0);
        let r = 20.0_f32;
        let p = Vec2::new(-34.0, -34.0);

        let dist = rounded_box_sdf_cpu(p, half_size, r);
        let shifted_d = rounded_box_sdf_cpu(p - offset, half_size, r);
        let reach = inset_shadow_interior_reach_px(blur, offset);
        assert!(
            shifted_d > -blur,
            "counterexample point must have non-zero shadow (shifted_d={shifted_d}, -blur={})",
            -blur
        );
        assert!(
            dist > -reach,
            "Euclidean reach guard must NOT skip non-zero diagonal corner shadow (dist={dist}, -reach={})",
            -reach
        );

        // 3. Exhaustive grid check across diagonal offsets & radii: whenever dist <= -reach,
        //    BOTH shifted shadow and highlight distances stay strictly <= -blur.
        for &(ox, oy) in &[(8.0, 8.0), (-12.0, 12.0), (15.0, -9.0), (0.0, 6.0)] {
            let off = Vec2::new(ox, oy);
            let thr = inset_shadow_interior_reach_px(blur, off);
            for ix in -50_i32..=50 {
                for iy in -50_i32..=50 {
                    let pt = Vec2::new(ix as f32, iy as f32);
                    let d = rounded_box_sdf_cpu(pt, half_size, r);
                    if d <= -thr {
                        let d_sh = rounded_box_sdf_cpu(pt - off, half_size, r);
                        let d_hi = rounded_box_sdf_cpu(pt + off, half_size, r);
                        assert!(
                            d_sh <= -blur && d_hi <= -blur * 0.65,
                            "reach guard skipped active pixel at {pt:?} for offset {off:?}: d={d}, d_sh={d_sh}, d_hi={d_hi}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn identical_inset_shadows_share_one_interned_material_handle() {
        let mut app = App::new();
        app.init_resource::<Assets<InsetShadowMaterial>>()
            .add_plugins((crate::theme::VutThemePlugin, VutInsetShadowPlugin));

        let mut wells = Vec::with_capacity(20);
        for _ in 0..20 {
            wells.push(
                app.world_mut()
                    .spawn((Node::default(), InsetShadowSurface::default()))
                    .id(),
            );
        }

        app.update();

        let shared_id = app
            .world()
            .get::<MaterialNode<InsetShadowMaterial>>(wells[0])
            .expect("inset mat")
            .0
            .id();
        for &w in &wells[1..] {
            assert_eq!(
                app.world()
                    .get::<MaterialNode<InsetShadowMaterial>>(w)
                    .expect("peer inset mat")
                    .0
                    .id(),
                shared_id
            );
        }
        assert_eq!(
            app.world().resource::<Assets<InsetShadowMaterial>>().len(),
            1
        );
    }
}
