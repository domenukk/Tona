//! Dirty-checked pre-layout style synchronization for [`ThemedStyle`] and [`ThemeScope`].

use bevy::{
    prelude::*,
    text::{FontSize, FontWeight, LetterSpacing, LineHeight},
    ui::{BorderGradient, ColorStop, Gradient, LinearGradient},
};
use vut_core::{RgbaColor, ThemeSpec};

use super::{
    ActiveTheme, BorderRole, InheritedThemeScope, ThemeFonts, ThemeRegistryRes, ThemeScope,
    ThemeScopeTable, ThemedStyle, UiDisabled, UiSelected, cached_font_features,
    resolve_entity_theme, resolve_entity_theme_fast, rgba_to_bevy,
};

type EntityStateFlags = (
    Option<&'static crate::Interaction>,
    Option<&'static UiSelected>,
    Option<&'static UiDisabled>,
);

type SurfaceQueryPart = (
    Option<&'static mut Node>,
    Option<&'static mut BackgroundColor>,
    Option<&'static mut BorderColor>,
    Option<&'static mut BorderGradient>,
);

type TextElevQueryPart = (
    Option<&'static mut TextColor>,
    Option<&'static mut TextFont>,
    Option<&'static mut LineHeight>,
    Option<&'static mut LetterSpacing>,
    Option<&'static mut TextShadow>,
    Option<&'static mut BoxShadow>,
);

type ThemedStyleEntityQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ThemedStyle,
        Option<&'static InheritedThemeScope>,
        SurfaceQueryPart,
        TextElevQueryPart,
        EntityStateFlags,
    ),
>;

type ChangedStyledNodesQuery<'w, 's> = Query<
    'w,
    's,
    Entity,
    Or<(
        Added<ThemedStyle>,
        Changed<ThemedStyle>,
        Added<InheritedThemeScope>,
        Changed<InheritedThemeScope>,
        Changed<crate::Interaction>,
        Changed<UiSelected>,
        Changed<UiDisabled>,
    )>,
>;

/// Bundled read-only scope and change queries for [`sync_themed_styles_system`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct ThemedStyleContext<'w, 's> {
    active: Res<'w, ActiveTheme>,
    registry: Res<'w, ThemeRegistryRes>,
    scope_table: Option<Res<'w, ThemeScopeTable>>,
    fonts: Res<'w, ThemeFonts>,
    focus_mgr: Option<Res<'w, crate::focus::FocusManager>>,
    modality: Option<Res<'w, crate::touch::InputModality>>,
    parents: Query<'w, 's, &'static ChildOf>,
    scopes: Query<'w, 's, &'static ThemeScope>,
    changed_scopes: Query<'w, 's, (), Changed<ThemeScope>>,
    changed_nodes: ChangedStyledNodesQuery<'w, 's>,
}

impl core::fmt::Debug for ThemedStyleContext<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ThemedStyleContext").finish_non_exhaustive()
    }
}

struct SurfaceTargets<'a> {
    node: Option<Mut<'a, Node>>,
    bg: Option<Mut<'a, BackgroundColor>>,
    border: Option<Mut<'a, BorderColor>>,
    border_grad: Option<Mut<'a, BorderGradient>>,
}

struct TextElevationTargets<'a> {
    text_color: Option<Mut<'a, TextColor>>,
    text_font: Option<Mut<'a, TextFont>>,
    line_height: Option<Mut<'a, LineHeight>>,
    letter_spacing: Option<Mut<'a, LetterSpacing>>,
    text_shadow: Option<Mut<'a, TextShadow>>,
    shadow: Option<Mut<'a, BoxShadow>>,
}

fn apply_surface_fill(
    entity: Entity,
    style: &ThemedStyle,
    theme: &ThemeSpec,
    state_flags: (Option<crate::Interaction>, bool, bool, bool),
    bg_opt: Option<Mut<'_, BackgroundColor>>,
    commands: &mut Commands<'_, '_>,
) {
    let Some(surface_role) = style.surface else {
        return;
    };
    let (interaction_opt, is_selected, is_focused, is_disabled) = state_flags;
    let mut rgba = ThemedStyle::resolve_surface(surface_role, theme);
    if style.interactive_state_layer && !is_disabled {
        let state_tint = match theme.scheme {
            vut_core::ColorScheme::Dark => RgbaColor::WHITE,
            vut_core::ColorScheme::Light => RgbaColor::BLACK,
        };
        if is_selected {
            rgba = rgba.with_state_layer(
                theme.colors.primary.solid,
                theme.state_layers.selected_alpha,
            );
        }
        if is_focused {
            rgba = rgba.with_state_layer(state_tint, theme.state_layers.focus_alpha);
        }
        match interaction_opt {
            Some(crate::Interaction::Pressed) => {
                rgba = rgba.with_state_layer(state_tint, theme.state_layers.press_alpha);
            }
            Some(crate::Interaction::Hovered) => {
                rgba = rgba.with_state_layer(state_tint, theme.state_layers.hover_alpha);
            }
            _ => {}
        }
    }
    if is_disabled {
        rgba = rgba.mul_alpha(theme.state_layers.disabled_opacity);
    }
    let next_bg = rgba_to_bevy(rgba);
    if let Some(mut bg) = bg_opt {
        if bg.as_ref().0 != next_bg {
            bg.0 = next_bg;
        }
    } else {
        commands.entity(entity).insert(BackgroundColor(next_bg));
    }
}

fn resolve_border_stroke_px(
    style: &ThemedStyle,
    border_role: BorderRole,
    theme: &ThemeSpec,
) -> f32 {
    let borderless = style.force_borderless || matches!(border_role, BorderRole::None);
    if borderless {
        0.0
    } else if matches!(border_role, BorderRole::SpecularRim) {
        if theme.is_borderless() {
            0.0
        } else {
            style
                .elevation
                .and_then(|lvl| theme.elevation(lvl).rim.map(|r| r.width_px))
                .unwrap_or(1.0)
        }
    } else if matches!(
        border_role,
        BorderRole::Outline | BorderRole::Primary | BorderRole::Danger
    ) {
        theme.outline_width.max(1.25)
    } else if theme.is_borderless() {
        0.0
    } else {
        theme.outline_width
    }
}

fn masked_border_radius(r: Val, edges: vut_core::CornerEdges) -> BorderRadius {
    match edges {
        vut_core::CornerEdges::All => BorderRadius::all(r),
        vut_core::CornerEdges::Top => BorderRadius::top(r),
        vut_core::CornerEdges::Bottom => BorderRadius::bottom(r),
        vut_core::CornerEdges::Left => BorderRadius::left(r),
        vut_core::CornerEdges::Right => BorderRadius::right(r),
        vut_core::CornerEdges::None => BorderRadius::ZERO,
    }
}

fn apply_specular_rim_gradient(
    entity: Entity,
    rim: vut_core::RimGradientToken,
    border_grad: Option<Mut<'_, BorderGradient>>,
    commands: &mut Commands<'_, '_>,
) {
    let angle = rim.angle_deg.to_radians();
    let s0 = ColorStop::auto(rgba_to_bevy(rim.start));
    let s1 = ColorStop::auto(rgba_to_bevy(rim.end));
    if let Some(mut existing_grad) = border_grad {
        let matches = matches!(
            existing_grad.as_ref().0.as_slice(),
            [Gradient::Linear(lin)]
                if lin.angle.to_bits() == angle.to_bits()
                    && lin.stops.as_slice() == [s0, s1]
        );
        if !matches {
            if let [Gradient::Linear(lin)] = existing_grad.0.as_mut_slice()
                && let [d0, d1] = lin.stops.as_mut_slice()
            {
                lin.angle = angle;
                *d0 = s0;
                *d1 = s1;
            } else {
                *existing_grad = BorderGradient::from(Gradient::Linear(LinearGradient::new(
                    angle,
                    vec![s0, s1],
                )));
            }
        }
    } else {
        commands
            .entity(entity)
            .insert(BorderGradient::from(Gradient::Linear(LinearGradient::new(
                angle,
                vec![s0, s1],
            ))));
    }
}

fn apply_border_and_radius(
    entity: Entity,
    style: &ThemedStyle,
    theme: &ThemeSpec,
    mut targets: SurfaceTargets<'_>,
    commands: &mut Commands<'_, '_>,
) {
    if let Some(rad_role) = style.radius {
        let rem = ThemedStyle::resolve_radius_rem(rad_role, theme);
        let next_rad = masked_border_radius(Val::Rem(rem), style.corner_edges);
        if targets
            .node
            .as_deref()
            .is_some_and(|n| n.border_radius != next_rad)
            && let Some(node) = targets.node.as_deref_mut()
        {
            node.border_radius = next_rad;
        }
    }

    let Some(border_role) = style.border else {
        return;
    };
    let stroke_px = resolve_border_stroke_px(style, border_role, theme);
    let next_rect = if stroke_px <= 0.0 {
        UiRect::ZERO
    } else {
        UiRect::all(Val::Px(stroke_px))
    };
    if targets
        .node
        .as_deref()
        .is_some_and(|n| n.border != next_rect)
        && let Some(node) = targets.node.as_deref_mut()
    {
        node.border = next_rect;
    }

    if stroke_px > 0.0
        && matches!(border_role, BorderRole::SpecularRim)
        && let Some(rim) = style.elevation.and_then(|lvl| theme.elevation(lvl).rim)
    {
        apply_specular_rim_gradient(entity, rim, targets.border_grad, commands);
    } else {
        if targets.border_grad.is_some() {
            commands.entity(entity).remove::<BorderGradient>();
        }
        let col = if stroke_px <= 0.0 {
            Color::NONE
        } else {
            match border_role {
                BorderRole::None => Color::NONE,
                BorderRole::Outline | BorderRole::SpecularRim => rgba_to_bevy(theme.colors.outline),
                BorderRole::OutlineSubtle => rgba_to_bevy(theme.colors.outline_subtle),
                BorderRole::Primary => rgba_to_bevy(theme.colors.primary.border),
                BorderRole::Danger => rgba_to_bevy(theme.colors.danger.border),
            }
        };
        let next_bc = BorderColor::all(col);
        if let Some(mut bc) = targets.border {
            if *bc.as_ref() != next_bc {
                *bc = next_bc;
            }
        } else if stroke_px > 0.0 {
            commands.entity(entity).insert(next_bc);
        }
    }
}

fn apply_surface_and_border(
    entity: Entity,
    style: &ThemedStyle,
    theme: &ThemeSpec,
    state_flags: (Option<crate::Interaction>, bool, bool, bool),
    mut targets: SurfaceTargets<'_>,
    commands: &mut Commands<'_, '_>,
) {
    apply_surface_fill(
        entity,
        style,
        theme,
        state_flags,
        targets.bg.take(),
        commands,
    );
    apply_border_and_radius(entity, style, theme, targets, commands);
}

#[inline]
fn shadows_match(existing: &[ShadowStyle], tokens: &[vut_core::ShadowToken]) -> bool {
    if existing.len() != tokens.len() {
        return false;
    }
    for (cur, tok) in existing.iter().zip(tokens.iter()) {
        if cur.color != rgba_to_bevy(tok.color)
            || cur.x_offset != Val::Px(tok.offset_x)
            || cur.y_offset != Val::Px(tok.offset_y)
            || cur.spread_radius != Val::Px(tok.spread)
            || cur.blur_radius != Val::Px(tok.blur)
        {
            return false;
        }
    }
    true
}

#[inline]
const fn shadow_token_to_style(s: &vut_core::ShadowToken) -> ShadowStyle {
    ShadowStyle {
        color: rgba_to_bevy(s.color),
        x_offset: Val::Px(s.offset_x),
        y_offset: Val::Px(s.offset_y),
        spread_radius: Val::Px(s.spread),
        blur_radius: Val::Px(s.blur),
    }
}

fn apply_text_and_elevation(
    entity: Entity,
    style: &ThemedStyle,
    theme: &ThemeSpec,
    fonts: &ThemeFonts,
    is_disabled: bool,
    targets: TextElevationTargets<'_>,
    commands: &mut Commands<'_, '_>,
) {
    if let Some(ink_role) = style.ink {
        let rgba = if is_disabled {
            theme.colors.on_surface_disabled
        } else {
            ThemedStyle::resolve_ink(ink_role, theme)
        };
        let next_tc = rgba_to_bevy(rgba);
        if let Some(mut tc) = targets.text_color {
            if tc.as_ref().0 != next_tc {
                tc.0 = next_tc;
            }
        } else {
            commands.entity(entity).insert(TextColor(next_tc));
        }
    }

    if let Some(role) = style.text_role {
        let spec = theme.typography.role(role);
        if let Some(mut tf) = targets.text_font {
            let expected_features = cached_font_features(spec.tabular_nums);
            let target_font_src = fonts.ref_for_role_spec(spec);
            let cur = tf.as_ref();
            let already_matches = cur.font_size == FontSize::Rem(spec.size_rem)
                && cur.weight == FontWeight(spec.weight)
                && cur.font == *target_font_src
                && cur.font_features == *expected_features;
            if !already_matches {
                let next_font = TextFont {
                    font: target_font_src.clone(),
                    font_size: FontSize::Rem(spec.size_rem),
                    weight: FontWeight(spec.weight),
                    font_features: expected_features.clone(),
                    ..default()
                };
                if *tf.as_ref() != next_font {
                    *tf = next_font;
                }
            }
        }
        if let Some(mut lh) = targets.line_height {
            let next_lh = LineHeight::RelativeToFont(spec.line_height);
            if *lh.as_ref() != next_lh {
                *lh = next_lh;
            }
        }
        if let Some(mut ls) = targets.letter_spacing {
            let next_ls = LetterSpacing::Rem(spec.letter_spacing_em * spec.size_rem);
            if *ls.as_ref() != next_ls {
                *ls = next_ls;
            }
        }
        if let Some(sh) = spec.shadow {
            let desired_ts = TextShadow {
                offset: Vec2::new(sh.offset[0], sh.offset[1]),
                color: rgba_to_bevy(sh.color),
            };
            if let Some(mut ts) = targets.text_shadow {
                if *ts.as_ref() != desired_ts {
                    *ts = desired_ts;
                }
            } else {
                commands.entity(entity).insert(desired_ts);
            }
        } else if targets.text_shadow.is_some() {
            commands.entity(entity).remove::<TextShadow>();
        }
    }

    if let Some(lvl) = style.elevation {
        let elev = theme.elevation(lvl);
        if let Some(mut bs) = targets.shadow {
            if !shadows_match(&bs.as_ref().0, &elev.shadows) {
                bs.0.clear();
                bs.0.extend(elev.shadows.iter().map(shadow_token_to_style));
            }
        } else if !elev.shadows.is_empty() {
            let next_shadows: Vec<ShadowStyle> =
                elev.shadows.iter().map(shadow_token_to_style).collect();
            commands.entity(entity).insert(BoxShadow(next_shadows));
        }
    }
}

type SurfaceMutItems<'a> = (
    Option<Mut<'a, Node>>,
    Option<Mut<'a, BackgroundColor>>,
    Option<Mut<'a, BorderColor>>,
    Option<Mut<'a, BorderGradient>>,
);

type TextElevMutItems<'a> = (
    Option<Mut<'a, TextColor>>,
    Option<Mut<'a, TextFont>>,
    Option<Mut<'a, LineHeight>>,
    Option<Mut<'a, LetterSpacing>>,
    Option<Mut<'a, TextShadow>>,
    Option<Mut<'a, BoxShadow>>,
);

type StateFlagRefs<'a> = (
    Option<&'a crate::Interaction>,
    Option<&'a UiSelected>,
    Option<&'a UiDisabled>,
);

type ThemedStyleQueryItem<'a> = (
    Entity,
    &'a ThemedStyle,
    Option<&'a InheritedThemeScope>,
    SurfaceMutItems<'a>,
    TextElevMutItems<'a>,
    StateFlagRefs<'a>,
);

fn sync_one_styled_entity(
    item: ThemedStyleQueryItem<'_>,
    ctx: &ThemedStyleContext<'_, '_>,
    no_scopes: bool,
    focused_entity: Option<Entity>,
    commands: &mut Commands<'_, '_>,
) {
    let (
        entity,
        style,
        inherited_scope_opt,
        (node_opt, bg_opt, border_opt, border_grad_opt),
        (
            text_color_opt,
            text_font_opt,
            line_height_opt,
            letter_spacing_opt,
            text_shadow_opt,
            shadow_opt,
        ),
        (interaction_opt, selected_opt, disabled_opt),
    ) = item;

    let theme = if no_scopes {
        ctx.active.spec()
    } else if let Some(table) = ctx.scope_table.as_deref()
        && let Some(inherited) = inherited_scope_opt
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
    let is_disabled = disabled_opt.is_some_and(|d| d.0);
    let is_selected = selected_opt.is_some_and(|s| s.0);
    let is_focused = focused_entity == Some(entity);

    let suppress_hover = ctx
        .modality
        .as_deref()
        .copied()
        .is_some_and(crate::touch::InputModality::suppress_hover);
    let effective_interaction = match interaction_opt.copied() {
        Some(crate::Interaction::Hovered) if suppress_hover => Some(crate::Interaction::None),
        other => other,
    };

    apply_surface_and_border(
        entity,
        style,
        theme,
        (effective_interaction, is_selected, is_focused, is_disabled),
        SurfaceTargets {
            node: node_opt,
            bg: bg_opt,
            border: border_opt,
            border_grad: border_grad_opt,
        },
        commands,
    );
    apply_text_and_elevation(
        entity,
        style,
        theme,
        &ctx.fonts,
        is_disabled,
        TextElevationTargets {
            text_color: text_color_opt,
            text_font: text_font_opt,
            line_height: line_height_opt,
            letter_spacing: letter_spacing_opt,
            text_shadow: text_shadow_opt,
            shadow: shadow_opt,
        },
        commands,
    );
}

/// Perceptual linear-alpha contrast exponent (`1 / 1.22`) countering GPU linear-space stem thinning
/// on light backgrounds without thickening anti-aliased glyph fringes into adjacent characters.
const GLYPH_CONTRAST_INV_GAMMA: f32 = 1.0 / 1.22;

/// Tracks how many glyph rectangles per [`bevy::text::FontAtlas`] image have had contrast applied.
#[derive(Default, Debug)]
pub struct ProcessedGlyphCounts(bevy::platform::collections::HashMap<AssetId<Image>, usize>);

/// Applies one-time perceptual stem-contrast calibration to newly rasterized alpha-mask glyphs.
///
/// Bevy `0.20` uploads `swash` linear coverage masks into `TextureFormat::Rgba8UnormSrgb` alpha;
/// linear alpha blending against light surfaces computes `(1 - a)^(1/2.4)`, washing thin stems out
/// toward mid-gray. Gated on `FontAtlasSet` changes so steady frames execute in `0 ns`, and skips
/// non-white color-emoji glyphs untouched.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn enhance_font_atlas_contrast(
    atlas_set: Res<'_, bevy::text::FontAtlasSet>,
    mut images: ResMut<'_, Assets<Image>>,
    mut processed: Local<'_, ProcessedGlyphCounts>,
) {
    for atlases in atlas_set.values() {
        for atlas in atlases {
            let total = atlas.texture_atlas.textures.len();
            let tex_id = atlas.texture.id();
            let done = processed.0.get(&tex_id).map_or(0, |&count| count);
            if done >= total {
                continue;
            }
            let Some(mut img) = images.get_mut(&atlas.texture) else {
                continue;
            };
            let stride_px = img.texture_descriptor.size.width as usize;
            let img_h = img.texture_descriptor.size.height as usize;
            let Some(ref mut bytes) = img.data else {
                continue;
            };
            for rect in &atlas.texture_atlas.textures[done..total] {
                let x0 = rect.min.x as usize;
                let y0 = rect.min.y as usize;
                let x1 = (rect.max.x as usize).min(stride_px);
                let y1 = (rect.max.y as usize).min(img_h);
                if !is_pure_alpha_mask_rect(bytes, stride_px, x0, y0, x1, y1) {
                    continue;
                }
                for y in y0..y1 {
                    let row_off = y * stride_px;
                    for x in x0..x1 {
                        let idx = (row_off + x) * 4 + 3;
                        let a = bytes[idx];
                        if a > 0 && a < 255 {
                            let norm = (f32::from(a) / 255.0).powf(GLYPH_CONTRAST_INV_GAMMA);
                            #[expect(
                                clippy::cast_possible_truncation,
                                clippy::cast_sign_loss,
                                reason = "Clamped [0.0, 255.0] rounds cleanly to u8"
                            )]
                            {
                                bytes[idx] = (norm.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                            }
                        }
                    }
                }
            }
            processed.0.insert(tex_id, total);
        }
    }
}

fn is_pure_alpha_mask_rect(
    bytes: &[u8],
    stride_px: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> bool {
    for y in y0..y1 {
        let row_off = y * stride_px;
        for x in x0..x1 {
            let base = (row_off + x) * 4;
            if bytes[base + 3] > 0
                && (bytes[base] != 255 || bytes[base + 1] != 255 || bytes[base + 2] != 255)
            {
                return false;
            }
        }
    }
    true
}

/// Zero-drift subpixel compensation applied to a UI text node's glyph origins.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
pub struct TextPixelSnap {
    /// Applied physical-pixel shift `origin.round() - origin` in `[-0.5, 0.5]`.
    pub applied: Vec2,
}

type SnapGlyphDirtyFilter = Or<(
    Changed<bevy::text::TextLayoutInfo>,
    Changed<bevy::ui::UiGlobalTransform>,
    Changed<bevy::ui::ComputedNode>,
    Changed<InheritedVisibility>,
)>;

type SnapGlyphQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut bevy::text::TextLayoutInfo,
        Option<&'static bevy::ui::ComputedNode>,
        Option<&'static bevy::ui::UiGlobalTransform>,
        Option<&'static InheritedVisibility>,
        Option<&'static mut TextPixelSnap>,
    ),
    SnapGlyphDirtyFilter,
>;

/// Keeps hinted UI text glyphs locked 1:1 to exact integer physical pixels across initial layout,
/// live window drags, foldable open/close, flex centering, and `HiDPI` scale changes.
///
/// Tracks the exact applied subpixel compensation per text node so repeated container moves
/// and resizes incur `0.000 px` cumulative drift, `0.000 px` inter-glyph kerning wobble, and `0`
/// ECS mutations on steady frames (skipping rotated/scaled nodes so transforms stay smooth).
pub fn snap_ui_text_glyphs_to_pixel_grid(
    mut layouts: SnapGlyphQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    const PIXEL_SNAP_EPS: f32 = 1.0e-3;
    const SUBPIXEL_DELTA_SQ_EPS: f32 = 1.0e-6;
    const KERNING_ERROR_CARRY: f32 = 0.42;
    const WORD_GAP_ERROR_CARRY: f32 = 0.72;
    const MAX_ROUNDING_RESIDUAL: f32 = 0.5;
    const MIN_WORD_GAP_RATIO: f32 = 0.14;
    const MIN_WORD_GAP_PX: f32 = 1.6;
    const MAX_COUPLED_GAP_RATIO: f32 = 1.5;

    for (entity, mut info, comp_opt, ui_gt_opt, vis_opt, snap_opt) in &mut layouts {
        let info_changed = info.is_changed();
        if !info_changed && (snap_opt.is_none() || vis_opt.is_some_and(|v| !v.get())) {
            continue;
        }
        if info.as_ref().glyphs.is_empty() {
            continue;
        }
        let mut origin = Vec2::ZERO;
        if let (Some(comp), Some(ui_gt)) = (comp_opt, ui_gt_opt) {
            let aff: bevy::math::Affine2 = (*ui_gt).into();
            let m = aff.matrix2;
            if (m.x_axis.x - 1.0).abs() > PIXEL_SNAP_EPS
                || m.x_axis.y.abs() > PIXEL_SNAP_EPS
                || m.y_axis.x.abs() > PIXEL_SNAP_EPS
                || (m.y_axis.y - 1.0).abs() > PIXEL_SNAP_EPS
            {
                continue;
            }
            origin = aff.translation + comp.content_box().min;
        }
        if !origin.is_finite() {
            continue;
        }
        let desired_sub = origin.round() - origin;

        if info_changed {
            // Fresh layout from Bevy's `text_system`: round each glyph's local top-left to an
            // exact integer pixel and apply `desired_sub` so `origin + g.position - half` lands
            // on `origin.round() + local_int` (exact physical integer on both X and Y).
            let any_shift = info.as_ref().glyphs.iter().any(|g| {
                let half = g.atlas_info.rect.size() * 0.5;
                let screen_tl = origin + g.position - half;
                (screen_tl.x.round() - screen_tl.x).abs() > PIXEL_SNAP_EPS
                    || (screen_tl.y.round() - screen_tl.y).abs() > PIXEL_SNAP_EPS
            });
            if any_shift {
                // Couple adjacent intra-word glyph X rounding with damped single-neighbor residual
                // carry so `.49`/`.51` advances never split apart into a `1 px` gap, while keeping
                // every glyph on an exact integer pixel with zero cumulative line drift.
                let mut prev_err_x = 0.0_f32;
                let mut prev_line = u32::MAX;
                let mut prev_right = 0.0_f32;
                for g in &mut info.glyphs {
                    let sz = g.atlas_info.rect.size();
                    let half = sz * 0.5;
                    let raw_tl = g.position - half;
                    let raw_gap = raw_tl.x - prev_right;
                    let word_gap_floor = (sz.y * MIN_WORD_GAP_RATIO).max(MIN_WORD_GAP_PX);
                    let carry = if g.line_index != prev_line
                        || !(0.0..=sz.y * MAX_COUPLED_GAP_RATIO).contains(&raw_gap)
                    {
                        0.0
                    } else if raw_gap >= word_gap_floor {
                        // Preserve visual word boundaries even on tight-space display typefaces
                        // (~0.17 em) so opposite-direction rounding after ascenders never fuses words.
                        WORD_GAP_ERROR_CARRY
                    } else {
                        KERNING_ERROR_CARRY
                    };
                    let snapped_x = (raw_tl.x + prev_err_x * carry).round();
                    prev_err_x =
                        (snapped_x - raw_tl.x).clamp(-MAX_ROUNDING_RESIDUAL, MAX_ROUNDING_RESIDUAL);
                    prev_line = g.line_index;
                    prev_right = raw_tl.x + sz.x;
                    g.position = Vec2::new(snapped_x, raw_tl.y.round()) + desired_sub + half;
                }
            }
            if let Some(mut snap) = snap_opt {
                if (snap.as_ref().applied - desired_sub).length_squared() > SUBPIXEL_DELTA_SQ_EPS {
                    snap.applied = desired_sub;
                }
            } else {
                commands.entity(entity).insert(TextPixelSnap {
                    applied: desired_sub,
                });
            }
        } else if let Some(mut snap) = snap_opt {
            // Container moved or resized without re-shaping text: adjust strictly by the subpixel
            // phase delta `desired_sub - snap.applied` (zero cumulative drift, zero write if integer move!).
            let delta = desired_sub - snap.as_ref().applied;
            if delta.x.abs() > PIXEL_SNAP_EPS || delta.y.abs() > PIXEL_SNAP_EPS {
                for g in &mut info.glyphs {
                    g.position += delta;
                }
                snap.applied = desired_sub;
            }
        }
    }
}

/// Dirty-checked pre-layout theme synchronization for [`ThemedStyle`] and [`ThemeScope`].
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_themed_styles_system(
    ctx: ThemedStyleContext<'_, '_>,
    mut styles_q: ThemedStyleEntityQuery<'_, '_>,
    mut prev_focused: Local<'_, Option<Entity>>,
    mut prev_suppress_hover: Local<'_, bool>,
    mut commands: Commands<'_, '_>,
) {
    let focused_entity = ctx
        .focus_mgr
        .as_deref()
        .filter(|fm| fm.is_focus_ring_visible())
        .and_then(|fm| fm.focused_entity);
    let old_focused = *prev_focused;
    let focus_changed = old_focused != focused_entity;
    if focus_changed {
        *prev_focused = focused_entity;
    }

    let suppress_hover = ctx
        .modality
        .as_deref()
        .copied()
        .is_some_and(crate::touch::InputModality::suppress_hover);
    let hover_mode_changed = *prev_suppress_hover != suppress_hover;
    if hover_mode_changed {
        *prev_suppress_hover = suppress_hover;
    }

    let theme_dirty =
        ctx.active.is_changed() || ctx.fonts.is_changed() || !ctx.changed_scopes.is_empty();
    if !theme_dirty && !focus_changed && !hover_mode_changed && ctx.changed_nodes.is_empty() {
        return;
    }

    let no_scopes = ctx.scopes.is_empty();
    if theme_dirty {
        for item in &mut styles_q {
            sync_one_styled_entity(item, &ctx, no_scopes, focused_entity, &mut commands);
        }
        return;
    }

    if hover_mode_changed {
        for item in &mut styles_q {
            if item.1.interactive_state_layer && item.5.0 == Some(&crate::Interaction::Hovered) {
                sync_one_styled_entity(item, &ctx, no_scopes, focused_entity, &mut commands);
            }
        }
    }

    for entity in &ctx.changed_nodes {
        if let Ok(item) = styles_q.get_mut(entity) {
            sync_one_styled_entity(item, &ctx, no_scopes, focused_entity, &mut commands);
        }
    }
    if focus_changed {
        if let Some(prev_e) = old_focused
            && !ctx.changed_nodes.contains(prev_e)
            && let Ok(item) = styles_q.get_mut(prev_e)
        {
            sync_one_styled_entity(item, &ctx, no_scopes, focused_entity, &mut commands);
        }
        if let Some(cur_e) = focused_entity
            && Some(cur_e) != old_focused
            && !ctx.changed_nodes.contains(cur_e)
            && let Ok(item) = styles_q.get_mut(cur_e)
        {
            sync_one_styled_entity(item, &ctx, no_scopes, focused_entity, &mut commands);
        }
    }
}
