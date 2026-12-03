//! Resolution-independent analytical SDF vector icon surface and [`VutIcon`] widget.
//!
//! Renders razor-sharp, subpixel anti-aliased vector icons (`Check`, `Minus`, `Plus`, `Close`,
//! chevrons, `Search`, `Home`, `Grid`, `Sliders`, `Sun`, `Moon`, `Layers`, `Dot`) at any DPI or
//! scale factor with zero font/emoji dependencies, live theme + `ThemeScope` color inheritance,
//! automatic BiDi/RTL directional mirroring, and lossless `SubtreeOpacity` scaling.

use bevy::{
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
    ui_render::{
        UiMaterialPlugin,
        ui_material::{MaterialNode, UiMaterial},
    },
};
use vut_core::{IconGlyph, TextDirection};

use crate::{
    environment::VutEnvironment,
    responsive::TextDirectionRes,
    style::{HasModifier, Modifier},
    surfaces::intern::{MaterialInternCache, is_mid_fade_opacity, quantize_vec4_bits},
    theme::{
        ActiveTheme, InheritedThemeScope, InkRole, ThemeRegistryRes, ThemeScope, ThemeScopeTable,
        ThemedStyle, resolve_entity_theme, resolve_entity_theme_fast, rgba_to_bevy,
    },
    widget::Widget,
};

/// Canonical interning key for [`IconUiMaterial`] uniform payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IconMaterialKey {
    color: [u32; 4],
    params: [u32; 4],
}

impl IconMaterialKey {
    /// Builds a bit-exact interning key for `uniform`.
    #[inline]
    #[must_use]
    pub const fn from_uniform(uniform: &IconUniform) -> Self {
        Self {
            color: quantize_vec4_bits(uniform.color),
            params: quantize_vec4_bits(uniform.params),
        }
    }
}

/// Default logical icon side length in pixels.
const DEFAULT_ICON_SIZE_PX: f32 = 16.0;

/// Default normalized stroke half-width in `[-1, 1]` icon coordinate space.
const DEFAULT_ICON_STROKE: f32 = 0.115;

/// Uniform payload bound at `@group(1) @binding(0)` inside `icon.wesl`.
#[derive(ShaderType, Debug, Clone, Copy, PartialEq)]
pub struct IconUniform {
    /// Linear RGBA ink color.
    pub color: Vec4,
    /// `(glyph_id, stroke_half_width, opacity, 0.0)`.
    pub params: Vec4,
}

/// Bevy [`UiMaterial`] rendering resolution-independent SDF vector icons.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct IconUiMaterial {
    /// Packed color and glyph parameters.
    #[uniform(0)]
    pub uniform: IconUniform,
}

const _: () = crate::shaders::icon::IconUniform::assert_host_size::<IconUniform>();
const _: () = assert!(crate::shaders::icon::binding_slots::ICON.group == 1);
const _: () = assert!(crate::shaders::icon::binding_slots::ICON.binding == 0);

impl UiMaterial for IconUiMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(crate::shaders::ICON_SHADER_URI.into())
    }
}

/// Component driving a live theme-aware analytical SDF vector icon on a UI `Node`.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct VutIconSurface {
    /// Selected vector glyph (or `None` to hide without despawning, e.g., unchecked `Checkbox`).
    pub glyph: Option<IconGlyph>,
    /// Semantic ink token role resolved against the active or scoped theme.
    pub ink: InkRole,
    /// Optional explicit color override (takes precedence over `ink`).
    pub color_override: Option<Color>,
    /// Normalized stroke half-width in `[-1, 1]` icon space (`0.08..=0.20`).
    pub stroke: f32,
    /// Mirrors directional chevrons automatically when `TextDirectionRes` is `Rtl`.
    pub mirror_in_rtl: bool,
    /// Multiplicative opacity (`0.0..=1.0`, driven by `SubtreeOpacity`).
    pub opacity: f32,
}

impl Default for VutIconSurface {
    fn default() -> Self {
        Self {
            glyph: Some(IconGlyph::Dot),
            ink: InkRole::OnSurface,
            color_override: None,
            stroke: DEFAULT_ICON_STROKE,
            mirror_in_rtl: true,
            opacity: 1.0,
        }
    }
}

/// Declarative resolution-independent SDF vector icon widget (`VutIcon(IconGlyph::Search)`).
#[derive(Debug, Clone)]
pub struct VutIcon {
    /// Vector icon glyph.
    pub glyph: IconGlyph,
    /// Logical width and height in pixels.
    pub size_px: f32,
    /// Semantic theme ink role.
    pub ink: InkRole,
    /// Optional explicit color override.
    pub color_override: Option<Color>,
    /// Stroke half-width in `[-1, 1]` icon coordinate space.
    pub stroke: f32,
    /// Mirrors directional chevrons in RTL layouts.
    pub mirror_in_rtl: bool,
    /// Style modifier.
    pub modifier: Modifier,
}

impl VutIcon {
    /// Creates an SDF vector icon at `16 px` using `InkRole::OnSurface`.
    #[must_use]
    pub const fn new(glyph: IconGlyph) -> Self {
        Self {
            glyph,
            size_px: DEFAULT_ICON_SIZE_PX,
            ink: InkRole::OnSurface,
            color_override: None,
            stroke: DEFAULT_ICON_STROKE,
            mirror_in_rtl: true,
            modifier: Modifier::new(),
        }
    }

    /// Sets uniform logical width and height in pixels.
    #[must_use]
    pub const fn size(mut self, px: f32) -> Self {
        self.size_px = px;
        self
    }

    /// Sets semantic theme ink token role.
    #[must_use]
    pub const fn ink(mut self, role: InkRole) -> Self {
        self.ink = role;
        self
    }

    /// Overrides the icon ink with an explicit Bevy `Color`.
    #[must_use]
    pub const fn color(mut self, color: Color) -> Self {
        self.color_override = Some(color);
        self
    }

    /// Adjusts normalized stroke weight (`0.09` hairline .. `0.15` bold).
    #[must_use]
    pub const fn stroke(mut self, stroke: f32) -> Self {
        self.stroke = stroke;
        self
    }

    /// Enables or disables automatic horizontal mirroring in RTL layouts.
    #[must_use]
    pub const fn mirror_rtl(mut self, mirror: bool) -> Self {
        self.mirror_in_rtl = mirror;
        self
    }
}

impl HasModifier for VutIcon {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for VutIcon {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let sz = self.size_px.max(6.0);
        let mut cmd = parent.spawn((
            Node {
                width: Val::Px(sz),
                height: Val::Px(sz),
                flex_shrink: 0.0,
                ..default()
            },
            VutIconSurface {
                glyph: Some(self.glyph),
                ink: self.ink,
                color_override: self.color_override,
                stroke: self.stroke,
                mirror_in_rtl: self.mirror_in_rtl,
                opacity: 1.0,
            },
            Pickable::IGNORE,
        ));
        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// Plugin registering [`IconUiMaterial`] and zero-churn icon theme/RTL synchronization.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutIconPlugin;

impl Plugin for VutIconPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MaterialInternCache<IconMaterialKey, IconUiMaterial>>();
        if app.world().contains_resource::<AssetServer>()
            && app.world().contains_resource::<Assets<Shader>>()
        {
            crate::shaders::insert_embedded_wesl(
                app,
                crate::shaders::ICON_ASSET_PATH,
                crate::shaders::icon::PRECOMPILED_POINTS,
            );
            app.add_plugins(UiMaterialPlugin::<IconUiMaterial>::default());
        }
        app.add_systems(
            PostUpdate,
            sync_vut_icon_materials
                .run_if(any_with_component::<VutIconSurface>)
                .after(crate::theme::v2::sync_themed_styles_system)
                .before(bevy::ui::UiSystems::Layout),
        );
    }
}

type ChangedIconQuery<'w, 's> =
    Query<'w, 's, Entity, Or<(Added<VutIconSurface>, Changed<VutIconSurface>)>>;

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct IconSyncCtx<'w, 's> {
    active: Res<'w, ActiveTheme>,
    registry: Res<'w, ThemeRegistryRes>,
    scope_table: Option<Res<'w, ThemeScopeTable>>,
    text_dir: Option<Res<'w, TextDirectionRes>>,
    materials: Option<ResMut<'w, Assets<IconUiMaterial>>>,
    intern_cache: ResMut<'w, MaterialInternCache<IconMaterialKey, IconUiMaterial>>,
    parents: Query<'w, 's, &'static ChildOf>,
    scopes: Query<'w, 's, &'static ThemeScope>,
    changed_scopes: Query<'w, 's, (), Changed<ThemeScope>>,
}

const HIDDEN_ICON_UNIFORM: IconUniform = IconUniform {
    color: Vec4::ZERO,
    params: Vec4::new(0.0, DEFAULT_ICON_STROKE, 0.0, 0.0),
};

type IconEntityItem<'a> = (
    Entity,
    &'a VutIconSurface,
    Option<&'a InheritedThemeScope>,
    Option<Mut<'a, MaterialNode<IconUiMaterial>>>,
);

fn sync_one_icon_material(
    item: IconEntityItem<'_>,
    is_rtl: bool,
    no_scopes: bool,
    ctx: &mut IconSyncCtx<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let (entity, surf, inherited_opt, mat_opt) = item;
    let Some(mats) = ctx.materials.as_deref_mut() else {
        return;
    };
    let uniform = if let Some(raw_glyph) = surf.glyph {
        let glyph = if is_rtl && surf.mirror_in_rtl {
            raw_glyph.rtl_mirrored()
        } else {
            raw_glyph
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
        let resolved_color = surf
            .color_override
            .unwrap_or_else(|| rgba_to_bevy(ThemedStyle::resolve_ink(surf.ink, theme)));
        let lin = resolved_color.to_linear();
        IconUniform {
            color: Vec4::new(lin.red, lin.green, lin.blue, lin.alpha),
            params: Vec4::new(
                f32::from(glyph.shader_id_u16()),
                surf.stroke.clamp(0.06, 0.22),
                surf.opacity.clamp(0.0, 1.0),
                0.0,
            ),
        }
    } else {
        HIDDEN_ICON_UNIFORM
    };

    let key = IconMaterialKey::from_uniform(&uniform);
    ctx.intern_cache.sync_material_handle(
        (entity, is_mid_fade_opacity(surf.opacity), key),
        mat_opt,
        mats,
        (
            || IconUiMaterial { uniform },
            |m| m.uniform != uniform,
            |m| m.uniform = uniform,
        ),
        commands,
    );
}

type IconMaterialQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static VutIconSurface,
        Option<&'static InheritedThemeScope>,
        Option<&'static mut MaterialNode<IconUiMaterial>>,
    ),
>;

pub(super) fn sync_vut_icon_materials(
    mut ctx: IconSyncCtx<'_, '_>,
    changed_icons: ChangedIconQuery<'_, '_>,
    mut query: IconMaterialQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    if ctx.materials.is_none() {
        return;
    }
    let dir_changed = ctx.text_dir.as_ref().is_some_and(DetectChanges::is_changed);
    let global_dirty = ctx.active.is_changed() || dir_changed || !ctx.changed_scopes.is_empty();
    if !global_dirty && changed_icons.is_empty() {
        return;
    }
    let is_rtl = ctx
        .text_dir
        .as_deref()
        .is_some_and(|d| d.0 == TextDirection::Rtl);
    let no_scopes = ctx.scopes.is_empty();

    if global_dirty {
        for item in &mut query {
            sync_one_icon_material(item, is_rtl, no_scopes, &mut ctx, &mut commands);
        }
    } else {
        for entity in &changed_icons {
            if let Ok(item) = query.get_mut(entity) {
                sync_one_icon_material(item, is_rtl, no_scopes, &mut ctx, &mut commands);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hundred_identical_icons_share_one_interned_material_handle() {
        let mut app = App::new();
        app.init_resource::<Assets<IconUiMaterial>>()
            .add_plugins((crate::theme::VutThemePlugin, VutIconPlugin));

        let mut entities = Vec::with_capacity(100);
        for _ in 0..100 {
            entities.push(
                app.world_mut()
                    .spawn((
                        Node::default(),
                        VutIconSurface {
                            glyph: Some(IconGlyph::Search),
                            ink: InkRole::OnSurface,
                            ..default()
                        },
                    ))
                    .id(),
            );
        }

        app.update();

        let first_id = app
            .world()
            .get::<MaterialNode<IconUiMaterial>>(entities[0])
            .expect("first icon material")
            .0
            .id();
        for &ent in &entities[1..] {
            let id = app
                .world()
                .get::<MaterialNode<IconUiMaterial>>(ent)
                .expect("icon material")
                .0
                .id();
            assert_eq!(id, first_id, "identical icons must share 1 AssetId");
        }
        assert_eq!(app.world().resource::<Assets<IconUiMaterial>>().len(), 1);

        // Mutating one icon's glyph detaches it cleanly to a second interned handle without
        // disturbing the remaining 99 icons.
        if let Some(mut surf) = app.world_mut().get_mut::<VutIconSurface>(entities[0]) {
            surf.glyph = Some(IconGlyph::Check);
        }
        app.update();

        let mutated_id = app
            .world()
            .get::<MaterialNode<IconUiMaterial>>(entities[0])
            .expect("mutated icon material")
            .0
            .id();
        let intact_id = app
            .world()
            .get::<MaterialNode<IconUiMaterial>>(entities[1])
            .expect("intact icon material")
            .0
            .id();
        assert_ne!(mutated_id, intact_id);
        assert_eq!(intact_id, first_id);
        assert_eq!(app.world().resource::<Assets<IconUiMaterial>>().len(), 2);
    }
}
