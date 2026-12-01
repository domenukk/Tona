//! Pure-GPU rounded-rect SDF diagonal shimmer surface (`ShimmerUiMaterial` / `shimmer.tmpl.wesl`).
//!
//! Deduplicates all shimmer placeholders sharing a theme palette onto a single GPU material handle,
//! advancing one 48-byte uniform per active palette per frame with zero per-entity ECS writes and
//! automatic calm static fallback under [`MotionPolicy::Reduced`] / [`MotionPolicy::None`].

use bevy::{
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
    ui_render::{
        UiMaterialPlugin,
        ui_material::{MaterialNode, UiMaterial},
    },
};
use vut_core::{MotionPolicy, RgbaColor};

use crate::{
    animations::{MotionClockOverride, MotionSettings, motion_v2::motion_dt_secs},
    surfaces::intern::{quantize_f32_bits, quantize_vec4_bits},
    theme::{
        ActiveTheme, InheritedThemeScope, ThemeRegistryRes, ThemeScope, ThemeScopeTable,
        resolve_entity_theme, resolve_entity_theme_fast,
    },
};

/// Calm cycle rate (sweeps per second) for GPU skeleton shimmer.
const SHIMMER_CYCLES_PER_SEC: f32 = 0.62;
/// Default normalized diagonal band half-width.
const DEFAULT_BAND_HALF_WIDTH: f32 = 0.34;
/// Default subtle peak highlight blend factor.
const DEFAULT_SHEEN_STRENGTH: f32 = 0.68;

/// Palette key deduplicating all [`ShimmerSurface`] nodes of identical colors & opacity onto one GPU handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShimmerPaletteKey {
    base: [u32; 4],
    sheen: [u32; 4],
    band_bits: u32,
    strength_bits: u32,
    opacity_bits: u32,
}

/// GPU uniform payload for `shimmer.tmpl.wesl` (48 bytes, std140-aligned).
#[derive(ShaderType, Debug, Clone, Copy, PartialEq)]
pub struct ShimmerUniform {
    /// Linear RGBA base container color.
    pub base_color: Vec4,
    /// Linear RGBA travelling highlight sheen color.
    pub sheen_color: Vec4,
    /// `(phase [0..1], band_half_width, sheen_strength [0..1], opacity [0..1])`.
    pub params: Vec4,
}

/// Bevy [`UiMaterial`] rendering crisp SDF rounded placeholders with an angled GPU shimmer sweep.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct ShimmerUiMaterial {
    /// Packed GPU shimmer uniform.
    #[uniform(0)]
    pub uniform: ShimmerUniform,
}

const _: () = crate::shaders::shimmer::ShimmerUniform::assert_host_size::<ShimmerUniform>();
const _: () = assert!(crate::shaders::shimmer::binding_slots::MAT.group == 1);
const _: () = assert!(crate::shaders::shimmer::binding_slots::MAT.binding == 0);

impl UiMaterial for ShimmerUiMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(crate::shaders::SHIMMER_SHADER_URI.into())
    }
}

/// Component attaching a zero-reflow pure-GPU diagonal shimmer sweep to any UI `Node`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ShimmerSurface {
    /// Normalized diagonal sheen band half-width (`0.34` default).
    pub band_half_width: f32,
    /// Peak sheen blend factor in `0.0..=1.0` (`0.68` default; `0.0` under `Reduced`/`None`).
    pub strength: f32,
    /// Multiplicative opacity (`0.0..=1.0`, synced by [`SubtreeOpacity`](super::SubtreeOpacity)).
    pub opacity: f32,
}

impl Default for ShimmerSurface {
    fn default() -> Self {
        Self {
            band_half_width: DEFAULT_BAND_HALF_WIDTH,
            strength: DEFAULT_SHEEN_STRENGTH,
            opacity: 1.0,
        }
    }
}

/// Global clock + palette-interned GPU handle table for [`ShimmerUiMaterial`].
#[derive(Resource, Default)]
pub struct ShimmerPool {
    /// Current shared normalized sweep phase in `[0.0, 1.0)`.
    pub phase: f32,
    handles: HashMap<ShimmerPaletteKey, Handle<ShimmerUiMaterial>>,
}

impl core::fmt::Debug for ShimmerPool {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ShimmerPool")
            .field("phase", &self.phase)
            .field("palettes", &self.handles.len())
            .finish_non_exhaustive()
    }
}

impl ShimmerPool {
    /// Number of distinct GPU shimmer material assets shared across all active shimmer nodes.
    #[must_use]
    pub fn palette_count(&self) -> usize {
        self.handles.len()
    }
}

/// Plugin registering [`ShimmerUiMaterial`] and its shared-handle GPU sync systems.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutShimmerPlugin;

impl Plugin for VutShimmerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShimmerPool>();
        if app.world().contains_resource::<AssetServer>()
            && app.world().contains_resource::<Assets<Shader>>()
        {
            crate::shaders::insert_embedded_wesl(
                app,
                crate::shaders::SHIMMER_ASSET_PATH,
                crate::shaders::shimmer::PRECOMPILED_POINTS,
            );
            app.add_plugins(UiMaterialPlugin::<ShimmerUiMaterial>::default());
        }
        app.add_systems(
            PostUpdate,
            (sync_shimmer_surfaces, tick_shared_shimmer_phase)
                .chain()
                .run_if(any_with_component::<ShimmerSurface>)
                .run_if(resource_exists::<Assets<ShimmerUiMaterial>>),
        );
    }
}

#[inline]
fn rgba_to_linear_vec4(c: RgbaColor) -> Vec4 {
    let lin = Color::srgba(c.r, c.g, c.b, c.a).to_linear();
    Vec4::new(lin.red, lin.green, lin.blue, lin.alpha)
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct ShimmerThemeLookup<'w, 's> {
    active: Option<Res<'w, ActiveTheme>>,
    registry: Option<Res<'w, ThemeRegistryRes>>,
    scope_table: Option<Res<'w, ThemeScopeTable>>,
    scopes: Query<'w, 's, &'static ThemeScope>,
    changed_scopes: Query<'w, 's, Entity, Changed<ThemeScope>>,
    parents: Query<'w, 's, &'static ChildOf>,
    motion: Option<Res<'w, MotionSettings>>,
}

type ShimmerNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Ref<'static, ShimmerSurface>,
        Option<Ref<'static, InheritedThemeScope>>,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut MaterialNode<ShimmerUiMaterial>>,
    ),
>;

/// Binds [`ShimmerSurface`] nodes to deduplicated [`ShimmerUiMaterial`] handles only on state/theme changes.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn sync_shimmer_surfaces(
    lookup: ShimmerThemeLookup<'_, '_>,
    mut pool: ResMut<'_, ShimmerPool>,
    mut materials: ResMut<'_, Assets<ShimmerUiMaterial>>,
    mut query: ShimmerNodeQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let Some(active) = lookup.active.as_ref() else {
        return;
    };
    let policy = lookup
        .motion
        .as_deref()
        .map_or(MotionPolicy::Full, |m| m.policy);
    let global_dirty = active.is_changed()
        || !lookup.changed_scopes.is_empty()
        || lookup
            .motion
            .as_ref()
            .is_some_and(DetectChanges::is_changed);
    let global_spec = active.spec();

    for (entity, surf, scope, bg_opt, mat_opt) in &mut query {
        let local_dirty = surf.is_changed()
            || mat_opt.is_none()
            || scope.as_ref().is_some_and(DetectChanges::is_changed);
        if !global_dirty && !local_dirty {
            continue;
        }
        let spec = if let (Some(inh), Some(tbl)) = (scope.as_deref(), lookup.scope_table.as_deref())
            && inh.0 != 0
        {
            resolve_entity_theme_fast(Some(inh), global_spec, tbl)
        } else if let Some(reg) = lookup.registry.as_deref() {
            resolve_entity_theme(entity, global_spec, &reg.0, &lookup.parents, &lookup.scopes)
        } else {
            global_spec
        };

        let base = rgba_to_linear_vec4(spec.colors.surface_container_high);
        let sheen = rgba_to_linear_vec4(spec.colors.surface_bright);
        let eff_strength = if matches!(policy, MotionPolicy::Full) {
            surf.strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let band = surf.band_half_width.clamp(0.08, 1.0);
        let op = surf.opacity.clamp(0.0, 1.0);
        let key = ShimmerPaletteKey {
            base: quantize_vec4_bits(base),
            sheen: quantize_vec4_bits(sheen),
            band_bits: quantize_f32_bits(band),
            strength_bits: quantize_f32_bits(eff_strength),
            opacity_bits: quantize_f32_bits(op),
        };
        let phase = pool.phase;
        let handle = if let Some(existing) = pool.handles.get(&key)
            && materials.contains(existing)
        {
            existing.clone()
        } else {
            if pool.handles.len() >= 64 {
                pool.handles.clear();
            }
            let h = materials.add(ShimmerUiMaterial {
                uniform: ShimmerUniform {
                    base_color: base,
                    sheen_color: sheen,
                    params: Vec4::new(phase, band, eff_strength, op),
                },
            });
            pool.handles.insert(key, h.clone());
            h
        };

        // Clear flat BackgroundColor so the GPU SDF material owns anti-aliased rendering cleanly.
        if let Some(mut bg) = bg_opt
            && bg.as_ref().0 != Color::NONE
        {
            bg.0 = Color::NONE;
        }
        if let Some(mut mat_node) = mat_opt {
            if mat_node.as_ref().0 != handle {
                mat_node.0 = handle;
            }
        } else {
            commands.entity(entity).insert(MaterialNode(handle));
        }
    }
}

/// Advances the single shared GPU uniform per active shimmer palette (zero per-entity ECS writes).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn tick_shared_shimmer_phase(
    clock_override: Option<Res<'_, MotionClockOverride>>,
    real_time: Option<Res<'_, Time<Real>>>,
    virt_time: Option<Res<'_, Time>>,
    motion: Option<Res<'_, MotionSettings>>,
    visible_q: Query<'_, '_, (&ShimmerSurface, &Node, Option<&InheritedVisibility>)>,
    mut pool: ResMut<'_, ShimmerPool>,
    mut materials: ResMut<'_, Assets<ShimmerUiMaterial>>,
) {
    let policy = motion.as_deref().map_or(MotionPolicy::Full, |m| m.policy);
    if !matches!(policy, MotionPolicy::Full) || pool.handles.is_empty() {
        return;
    }
    let any_visible = visible_q.iter().any(|(s, n, v)| {
        n.display != Display::None
            && v.is_none_or(|iv| iv.get())
            && s.opacity > 0.002
            && s.strength > 0.001
    });
    if !any_visible {
        return;
    }
    let dt = motion_dt_secs(
        clock_override.as_deref(),
        real_time.as_deref(),
        virt_time.as_deref(),
    );
    if dt <= 0.0 {
        return;
    }
    let next_phase = (pool.phase + dt.min(0.1) * SHIMMER_CYCLES_PER_SEC).rem_euclid(1.0);
    pool.phase = next_phase;
    for handle in pool.handles.values() {
        let needs_update = materials
            .get(handle)
            .is_some_and(|m| m.uniform.params.z > 0.0);
        if needs_update && let Some(mut mat) = materials.get_mut(handle) {
            mat.uniform.params.x = next_phase;
        }
    }
}
