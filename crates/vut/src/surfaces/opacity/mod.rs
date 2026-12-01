//! True hierarchical [`SubtreeOpacity`] propagation multiplying alpha cleanly down all
//! descendant fills, borders, text, shadows, and glass surfaces without alpha drift.

use bevy::prelude::*;

#[cfg(feature = "glass")]
use super::glass::GlassSurface;

/// Multiplicative group opacity (`0.0..=1.0`) cascading cleanly across an entity's UI subtree.
#[derive(Component, Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(Component)]
pub struct SubtreeOpacity(pub f32);

impl Default for SubtreeOpacity {
    fn default() -> Self {
        Self(1.0)
    }
}

#[inline]
fn refresh_base_alpha(cached: Option<f32>, live: Option<f32>, last_eff: f32) -> Option<f32> {
    let cur = live?;
    let Some(base) = cached else {
        return Some(cur);
    };
    let expected = (base * last_eff).clamp(0.0, 1.0);
    // If another system (e.g. `sync_themed_styles_system` or `ThemeBlender`) wrote a fresh
    // unscaled color since our last pass, adopt its new base alpha instead of freezing stale alpha.
    if (cur - expected).abs() > 2.0e-3 {
        Some(cur)
    } else {
        Some(base)
    }
}

/// Cached original base alphas prior to [`SubtreeOpacity`] scaling.
#[derive(Component, Debug, Clone, Copy)]
pub struct CachedBaseAlpha {
    bg: Option<f32>,
    text: Option<f32>,
    text_shadow: Option<f32>,
    border: Option<f32>,
    image: Option<f32>,
    contour: Option<f32>,
    last_applied: f32,
}

type OpacityTargetQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut TextColor>,
        Option<&'static mut BorderColor>,
        Option<&'static mut ImageNode>,
        Option<&'static mut CachedBaseAlpha>,
    ),
>;

type ChangedOpacityRoots<'w, 's> =
    Query<'w, 's, Entity, Or<(Added<SubtreeOpacity>, Changed<SubtreeOpacity>)>>;

/// Bundled read-only hierarchy queries for [`propagate_subtree_opacity_system`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct OpacityHierarchy<'w, 's> {
    changed_roots: ChangedOpacityRoots<'w, 's>,
    opacities: Query<'w, 's, &'static SubtreeOpacity>,
    parents: Query<'w, 's, &'static ChildOf>,
    children_q: Query<'w, 's, &'static Children>,
}

impl core::fmt::Debug for OpacityHierarchy<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OpacityHierarchy").finish_non_exhaustive()
    }
}

/// Bundled custom surface opacity queries for [`propagate_subtree_opacity_system`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct CustomSurfaceOpacityQueries<'w, 's> {
    text_shadows: Query<'w, 's, &'static mut bevy::ui::widget::TextShadow>,
    icons: Query<'w, 's, &'static mut crate::surfaces::VutIconSurface>,
    contours: Query<'w, 's, &'static mut crate::surfaces::ContourSurface>,
    shimmers: Query<'w, 's, &'static mut crate::surfaces::ShimmerSurface>,
    segments: Query<'w, 's, &'static mut crate::widgets::hud::SegmentDisplaySurface>,
    #[cfg(feature = "glass")]
    glass: Query<'w, 's, &'static mut GlassSurface>,
    #[cfg(feature = "glass")]
    insets: Query<'w, 's, &'static mut crate::surfaces::InsetShadowSurface>,
}

impl core::fmt::Debug for CustomSurfaceOpacityQueries<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CustomSurfaceOpacityQueries")
            .finish_non_exhaustive()
    }
}

/// Propagates [`SubtreeOpacity`] downwards cleanly only when opacity values change (zero idle churn).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn propagate_subtree_opacity_system(
    tree: OpacityHierarchy<'_, '_>,
    mut targets: OpacityTargetQuery<'_, '_>,
    mut custom: CustomSurfaceOpacityQueries<'_, '_>,
    mut stack: Local<'_, Vec<(Entity, f32)>>,
    mut commands: Commands<'_, '_>,
) {
    if tree.changed_roots.is_empty() {
        return;
    }

    stack.clear();
    for root in &tree.changed_roots {
        // Compute effective parent multiplier above `root`
        let mut parent_mul = 1.0_f32;
        let mut ancestor = tree.parents.get(root).map_or(None, |p| Some(p.0));
        while let Some(a) = ancestor {
            if let Ok(op) = tree.opacities.get(a) {
                parent_mul *= op.0.clamp(0.0, 1.0);
            }
            ancestor = tree.parents.get(a).map_or(None, |p| Some(p.0));
        }
        let root_op = tree
            .opacities
            .get(root)
            .map_or(1.0, |o| o.0.clamp(0.0, 1.0));
        stack.push((root, parent_mul * root_op));
    }

    while let Some((ent, eff)) = stack.pop() {
        let live_contour_op = custom.contours.get(ent).map_or(None, |c| Some(c.opacity));
        let live_shadow_op = custom
            .text_shadows
            .get(ent)
            .map_or(None, |s| Some(s.color.alpha()));
        if let Ok((_, bg_opt, text_opt, border_opt, img_opt, cache_opt)) = targets.get_mut(ent) {
            let live_bg = bg_opt.as_deref().map(|b| b.0.alpha());
            let live_text = text_opt.as_deref().map(|t| t.0.alpha());
            let live_border = border_opt.as_deref().map(|b| b.top.alpha());
            let live_img = img_opt.as_deref().map(|i| i.color.alpha());
            let (
                base_bg,
                base_text,
                base_shadow,
                base_border,
                base_img,
                base_contour,
                needs_update,
            ) = if let Some(cache) = cache_opt.as_deref() {
                let nb_bg = refresh_base_alpha(cache.bg, live_bg, cache.last_applied);
                let nb_tx = refresh_base_alpha(cache.text, live_text, cache.last_applied);
                let nb_sh =
                    refresh_base_alpha(cache.text_shadow, live_shadow_op, cache.last_applied);
                let nb_bd = refresh_base_alpha(cache.border, live_border, cache.last_applied);
                let nb_im = refresh_base_alpha(cache.image, live_img, cache.last_applied);
                let nb_ct = refresh_base_alpha(cache.contour, live_contour_op, cache.last_applied);
                let base_refreshed = nb_bg != cache.bg
                    || nb_tx != cache.text
                    || nb_sh != cache.text_shadow
                    || nb_bd != cache.border
                    || nb_im != cache.image
                    || nb_ct != cache.contour;
                (
                    nb_bg,
                    nb_tx,
                    nb_sh,
                    nb_bd,
                    nb_im,
                    nb_ct,
                    (cache.last_applied - eff).abs() > 1e-4 || base_refreshed,
                )
            } else {
                (
                    live_bg,
                    live_text,
                    live_shadow_op,
                    live_border,
                    live_img,
                    live_contour_op,
                    (1.0 - eff).abs() > 1e-4,
                )
            };

            if needs_update {
                if let (Some(mut bg), Some(a0)) = (bg_opt, base_bg) {
                    bg.0.set_alpha((a0 * eff).clamp(0.0, 1.0));
                }
                if let (Some(mut tc), Some(a0)) = (text_opt, base_text) {
                    tc.0.set_alpha((a0 * eff).clamp(0.0, 1.0));
                }
                if let Some(a0) = base_shadow
                    && let Ok(mut sh) = custom.text_shadows.get_mut(ent)
                {
                    let target = (a0 * eff).clamp(0.0, 1.0);
                    if (sh.as_ref().color.alpha() - target).abs() > 1e-4 {
                        sh.color.set_alpha(target);
                    }
                }
                if let (Some(mut bc), Some(a0)) = (border_opt, base_border) {
                    let a = (a0 * eff).clamp(0.0, 1.0);
                    bc.top.set_alpha(a);
                    bc.right.set_alpha(a);
                    bc.bottom.set_alpha(a);
                    bc.left.set_alpha(a);
                }
                if let (Some(mut img), Some(a0)) = (img_opt, base_img) {
                    img.color.set_alpha((a0 * eff).clamp(0.0, 1.0));
                }
                if let Some(a0) = base_contour
                    && let Ok(mut contour) = custom.contours.get_mut(ent)
                {
                    let target = (a0 * eff).clamp(0.0, 1.0);
                    if (contour.as_ref().opacity - target).abs() > 1e-4 {
                        contour.opacity = target;
                    }
                }
                let next_cache = CachedBaseAlpha {
                    bg: base_bg,
                    text: base_text,
                    text_shadow: base_shadow,
                    border: base_border,
                    image: base_img,
                    contour: base_contour,
                    last_applied: eff,
                };
                if let Some(mut cache) = cache_opt {
                    *cache = next_cache;
                } else {
                    commands.entity(ent).insert(next_cache);
                }
            }
        }
        if let Ok(mut ic) = custom.icons.get_mut(ent)
            && (ic.as_ref().opacity - eff).abs() > 1e-4
        {
            ic.opacity = eff;
        }
        if let Ok(mut seg) = custom.segments.get_mut(ent)
            && (seg.as_ref().opacity - eff).abs() > 1e-4
        {
            seg.opacity = eff;
        }
        if let Ok(mut sh) = custom.shimmers.get_mut(ent)
            && (sh.as_ref().opacity - eff).abs() > 1e-4
        {
            sh.opacity = eff;
        }
        #[cfg(feature = "glass")]
        if let Ok(mut glass) = custom.glass.get_mut(ent)
            && (glass.as_ref().opacity - eff).abs() > 1e-4
        {
            glass.opacity = eff;
        }
        #[cfg(feature = "glass")]
        if let Ok(mut ins) = custom.insets.get_mut(ent)
            && (ins.as_ref().opacity - eff).abs() > 1e-4
        {
            ins.opacity = eff;
        }
        if let Ok(kids) = tree.children_q.get(ent) {
            for &kid in kids {
                // Avoid visiting a changed descendant subtree twice in the same tick (before
                // deferred `CachedBaseAlpha` inserts apply): it is already queued as its own root.
                if tree.changed_roots.contains(kid) {
                    continue;
                }
                let local = tree.opacities.get(kid).map_or(1.0, |o| o.0.clamp(0.0, 1.0));
                stack.push((kid, eff * local));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui::widget::TextShadow;

    use super::*;

    #[test]
    fn subtree_opacity_scales_and_restores_text_shadow_alpha_losslessly() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_systems(PostUpdate, propagate_subtree_opacity_system);

        let root = app
            .world_mut()
            .spawn((Node::default(), SubtreeOpacity(1.0)))
            .id();
        let child = app
            .world_mut()
            .spawn((
                Text::new("Coral Roadster"),
                TextColor(Color::srgba(1.0, 0.96, 0.90, 0.95)),
                TextShadow {
                    offset: Vec2::new(1.0, 1.0),
                    color: Color::srgba(0.0, 0.0, 0.0, 0.80),
                },
                ChildOf(root),
            ))
            .id();

        app.update();
        app.world_mut()
            .entity_mut(root)
            .insert(SubtreeOpacity(0.25));
        app.update();

        let tc = app.world().get::<TextColor>(child).map(|c| c.0.alpha());
        let sh = app
            .world()
            .get::<TextShadow>(child)
            .map(|s| s.color.alpha());
        assert!((tc.unwrap_or(0.0) - 0.95 * 0.25).abs() < 1e-3);
        assert!((sh.unwrap_or(0.0) - 0.80 * 0.25).abs() < 1e-3);

        app.world_mut().entity_mut(root).insert(SubtreeOpacity(1.0));
        app.update();

        let tc_restored = app.world().get::<TextColor>(child).map(|c| c.0.alpha());
        let sh_restored = app
            .world()
            .get::<TextShadow>(child)
            .map(|s| s.color.alpha());
        assert!((tc_restored.unwrap_or(0.0) - 0.95).abs() < 1e-3);
        assert!((sh_restored.unwrap_or(0.0) - 0.80).abs() < 1e-3);
    }
}
