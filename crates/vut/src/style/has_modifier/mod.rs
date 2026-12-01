//! Fluent [`HasModifier`] builder trait implemented across all VUT widgets.

use alloc::borrow::Cow;

use bevy::prelude::*;
use vut_core::{ShapeContour, StylizedSurfaceSpec};

use super::{
    ALIGN_ITEMS_MASK, ALIGN_ITEMS_SHIFT, ALIGN_SELF_MASK, ALIGN_SELF_SHIFT, BIT_HAS_FLEX_GROW,
    BIT_HAS_UNIFORM_PAD, CompactInteractionPatch, DISPLAY_MASK, DISPLAY_SHIFT, FLEX_DIR_MASK,
    FLEX_DIR_SHIFT, FLEX_WRAP_MASK, FLEX_WRAP_SHIFT, IntoVutVal, JUSTIFY_MASK, JUSTIFY_SHIFT,
    Modifier, ModifierExplicitFlags, OVERFLOW_MASK, OVERFLOW_SHIFT, POS_TYPE_MASK, POS_TYPE_SHIFT,
    TransitionConfig,
};
use crate::{animations::EaseCurve, theme::TactilePalette};

/// Trait allowing any widget owning a [`Modifier`] to inherit ergonomic layout, contour, skin,
/// interaction, and accessibility builder chaining.
pub trait HasModifier: Sized {
    /// Mutable reference to this widget's [`Modifier`].
    fn modifier_mut(&mut self) -> &mut Modifier;

    /// Sets the analytical 2D `SDF` [`ShapeContour`] silhouette (zero heap allocation, inline on [`Modifier`]).
    #[must_use]
    fn contour(mut self, contour: ShapeContour) -> Self {
        self.modifier_mut().contour = Some(contour);
        self
    }

    /// Attaches a full [`StylizedSurfaceSpec`] (contour, 3-stop `OKLab` gradient, scanlines/halftone,
    /// offset ink shadow, outer stroke, pinstripe, and neon rim glow).
    #[must_use]
    fn skin(mut self, skin: StylizedSurfaceSpec) -> Self {
        let m = self.modifier_mut();
        m.contour = Some(skin.contour);
        m.rare_mut().skin = Some(skin);
        self
    }

    /// Configures directional normalized alpha feathering (`fade_right`, `fade_left`, `fade_bottom`, etc.)
    /// in a single GPU pass without extra mask textures.
    #[must_use]
    fn edge_fade(mut self, fade: vut_core::EdgeFadeSpec) -> Self {
        let m = self.modifier_mut();
        let existing_contour = m.contour.unwrap_or(ShapeContour::Rect);
        let skin = m
            .rare_mut()
            .skin
            .get_or_insert_with(|| StylizedSurfaceSpec::from_contour(existing_contour));
        skin.edge_fade = fade;
        self
    }

    /// Promotes any attached [`StylizedSurfaceSpec`] or background color to `1.0` opaque and
    /// disables directional `edge_fade` feathering.
    #[must_use]
    fn opaque_surface(mut self) -> Self {
        let m = self.modifier_mut();
        if let Some(mut bg) = m.bg_color()
            && bg.0.alpha() > 0.05
        {
            bg.0.set_alpha(1.0);
            m.set_bg_color(bg.0);
        }
        if let Some(rare) = m.rare.as_deref_mut()
            && let Some(skin) = rare.skin.take()
        {
            rare.skin = Some(skin.into_opaque());
        }
        self
    }

    /// Attaches contextual [`HudAutoFade`](crate::widgets::hud::HudAutoFade) idle fade-out / wake-up.
    #[must_use]
    fn auto_fade(mut self, fade: crate::widgets::hud::HudAutoFade) -> Self {
        self.modifier_mut().rare_mut().auto_fade = Some(fade);
        self
    }

    /// Equalizes this widget's width reactively with all other widgets sharing `group`.
    #[must_use]
    fn size_group(self, group: crate::size_group::SizeGroupId) -> Self {
        self.size_group_axis(group, crate::size_group::SizeGroupAxis::Width)
    }

    /// Shows this widget only at or above viewport width class `min_class` (`Display::None` below).
    #[must_use]
    fn show_from(mut self, min_class: vut_core::WidthClass) -> Self {
        self.modifier_mut().rare_mut().responsive_vis = Some(
            crate::responsive::ResponsiveVisibility::from_width(min_class),
        );
        self
    }

    /// Hides this widget at and above viewport width class `hide_at` (e.g. `Medium` = phone-only).
    #[must_use]
    fn hide_from(mut self, hide_at: vut_core::WidthClass) -> Self {
        self.modifier_mut().rare_mut().responsive_vis = Some(
            crate::responsive::ResponsiveVisibility::below_width(hide_at),
        );
        self
    }

    /// Lays children out as a `Row` (or `RowReverse` in RTL) when this container's own logical
    /// width is `>= min_width_dp`, automatically collapsing to a single `Column` when narrower.
    #[must_use]
    fn responsive_row(mut self, min_width_dp: f32) -> Self {
        self.modifier_mut().rare_mut().responsive_stack =
            Some(crate::responsive::ResponsiveStack::container(min_width_dp));
        self
    }

    /// Marks a translucent surface so event-driven sleep wakes when the underlying layer redraws.
    #[cfg(feature = "glass")]
    #[must_use]
    fn see_through(mut self) -> Self {
        self.modifier_mut().rare_mut().see_through = true;
        self
    }

    /// Equalizes this widget's `axis` (`Width`, `Height`, or `Both`) reactively across `group`.
    #[must_use]
    fn size_group_axis(
        mut self,
        group: crate::size_group::SizeGroupId,
        axis: crate::size_group::SizeGroupAxis,
    ) -> Self {
        self.modifier_mut().rare_mut().size_group =
            Some(crate::size_group::SizeGroupMember { group, axis });
        self
    }

    /// Declares a compact hover state delta override.
    #[must_use]
    fn hover<F>(mut self, f: F) -> Self
    where
        F: FnOnce(Modifier) -> Modifier,
    {
        let h = f(Modifier::new());
        self.modifier_mut().rare_mut().hover =
            Some(Box::new(CompactInteractionPatch::from_modifier(&h)));
        self
    }

    /// Declares a compact pressed state delta override.
    #[must_use]
    fn pressed<F>(mut self, f: F) -> Self
    where
        F: FnOnce(Modifier) -> Modifier,
    {
        let p = f(Modifier::new());
        self.modifier_mut().rare_mut().pressed =
            Some(Box::new(CompactInteractionPatch::from_modifier(&p)));
        self
    }

    /// Declares a compact focused state delta override.
    #[must_use]
    fn focused<F>(mut self, f: F) -> Self
    where
        F: FnOnce(Modifier) -> Modifier,
    {
        let f_mod = f(Modifier::new());
        self.modifier_mut().rare_mut().focused =
            Some(Box::new(CompactInteractionPatch::from_modifier(&f_mod)));
        self
    }

    /// Configures smooth transition duration and easing curve for interaction states.
    #[must_use]
    fn transition(mut self, duration: f32, ease: EaseCurve) -> Self {
        self.modifier_mut().rare_mut().transition = Some(TransitionConfig { duration, ease });
        self
    }

    /// Uniform `UiTransform` scale override.
    #[must_use]
    fn scale(mut self, val: f32) -> Self {
        self.modifier_mut().rare_mut().scale = Some(val);
        self
    }

    /// 2D `UiTransform` translation override in logical pixels.
    #[must_use]
    fn translation(mut self, val: Vec2) -> Self {
        self.modifier_mut().rare_mut().translation = Some(val);
        self
    }

    /// 2D `UiTransform` Z-rotation override in radians.
    #[must_use]
    fn rotation(mut self, val: f32) -> Self {
        self.modifier_mut().rare_mut().rotation = Some(val);
        self
    }

    // --- Sizing ---

    /// Sets logical width.
    #[must_use]
    fn width(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().width = val.into_val();
        self
    }

    /// Sets logical height.
    #[must_use]
    fn height(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().height = val.into_val();
        self
    }

    /// Sets logical width and height together.
    #[must_use]
    fn size(mut self, width: impl IntoVutVal, height: impl IntoVutVal) -> Self {
        let m = self.modifier_mut();
        m.width = width.into_val();
        m.height = height.into_val();
        self
    }

    /// Sets `flex_grow`.
    #[must_use]
    fn flex_grow(mut self, val: f32) -> Self {
        let m = self.modifier_mut();
        m.flex_grow = val;
        m.layout_bits |= BIT_HAS_FLEX_GROW;
        self
    }

    // --- Flex layout ---

    /// Sets vertical column flex direction.
    #[must_use]
    fn column(mut self) -> Self {
        let m = self.modifier_mut();
        m.set_bits(FLEX_DIR_SHIFT, FLEX_DIR_MASK, 2);
        m.explicit_flags.set(ModifierExplicitFlags::ROW, false);
        self
    }

    /// Sets horizontal row flex direction.
    #[must_use]
    fn row(mut self) -> Self {
        let m = self.modifier_mut();
        m.set_bits(FLEX_DIR_SHIFT, FLEX_DIR_MASK, 1);
        m.explicit_flags.set(ModifierExplicitFlags::ROW, true);
        self
    }

    /// Centers children along both main and cross axes.
    #[must_use]
    fn center(mut self) -> Self {
        let m = self.modifier_mut();
        m.set_bits(JUSTIFY_SHIFT, JUSTIFY_MASK, 3);
        m.set_bits(ALIGN_ITEMS_SHIFT, ALIGN_ITEMS_MASK, 3);
        self
    }

    /// Sets `justify_content: JustifyContent::Center`.
    #[must_use]
    fn justify_center(mut self) -> Self {
        self.modifier_mut().set_bits(JUSTIFY_SHIFT, JUSTIFY_MASK, 3);
        self
    }

    /// Sets `align_items: AlignItems::Center`.
    #[must_use]
    fn align_center(mut self) -> Self {
        self.modifier_mut()
            .set_bits(ALIGN_ITEMS_SHIFT, ALIGN_ITEMS_MASK, 3);
        self
    }

    /// Sets `justify_content: JustifyContent::SpaceBetween`.
    #[must_use]
    fn justify_between(mut self) -> Self {
        self.modifier_mut().set_bits(JUSTIFY_SHIFT, JUSTIFY_MASK, 4);
        self
    }

    /// Sets `justify_content: JustifyContent::SpaceEvenly`.
    #[must_use]
    fn justify_evenly(mut self) -> Self {
        self.modifier_mut().set_bits(JUSTIFY_SHIFT, JUSTIFY_MASK, 6);
        self
    }

    /// Sets `align_items: AlignItems::FlexEnd`.
    #[must_use]
    fn align_end(mut self) -> Self {
        self.modifier_mut()
            .set_bits(ALIGN_ITEMS_SHIFT, ALIGN_ITEMS_MASK, 2);
        self
    }

    /// Shorthand flex grow factor.
    #[must_use]
    fn grow(self, factor: f32) -> Self {
        self.flex_grow(factor)
    }

    // --- Spacing ---

    /// Sets uniform padding on all four edges (inline, zero heap allocation).
    #[must_use]
    fn pad(mut self, val: impl IntoVutVal) -> Self {
        let m = self.modifier_mut();
        m.padding_all = val.into_val();
        m.layout_bits |= BIT_HAS_UNIFORM_PAD;
        if let Some(rare) = m.rare.as_deref_mut() {
            rare.padding_rect = None;
        }
        self
    }

    /// Sets horizontal (`left` and `right`) padding.
    #[must_use]
    fn pad_x(mut self, val: impl IntoVutVal) -> Self {
        let v = val.into_val();
        let rect = self
            .modifier_mut()
            .rare_mut()
            .padding_rect
            .get_or_insert(UiRect::DEFAULT);
        rect.left = v;
        rect.right = v;
        self
    }

    /// Sets vertical (`top` and `bottom`) padding.
    #[must_use]
    fn pad_y(mut self, val: impl IntoVutVal) -> Self {
        let v = val.into_val();
        let rect = self
            .modifier_mut()
            .rare_mut()
            .padding_rect
            .get_or_insert(UiRect::DEFAULT);
        rect.top = v;
        rect.bottom = v;
        self
    }

    /// Sets left padding.
    #[must_use]
    fn pad_left(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .padding_rect
            .get_or_insert(UiRect::DEFAULT)
            .left = val.into_val();
        self
    }

    /// Sets right padding.
    #[must_use]
    fn pad_right(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .padding_rect
            .get_or_insert(UiRect::DEFAULT)
            .right = val.into_val();
        self
    }

    /// Sets top padding.
    #[must_use]
    fn pad_top(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .padding_rect
            .get_or_insert(UiRect::DEFAULT)
            .top = val.into_val();
        self
    }

    /// Sets bottom padding.
    #[must_use]
    fn pad_bottom(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .padding_rect
            .get_or_insert(UiRect::DEFAULT)
            .bottom = val.into_val();
        self
    }

    /// Sets uniform margin on all edges.
    #[must_use]
    fn marg(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().rare_mut().margin = Some(UiRect::all(val.into_val()));
        self
    }

    /// Sets horizontal margin.
    #[must_use]
    fn marg_x(mut self, val: impl IntoVutVal) -> Self {
        let v = val.into_val();
        let rect = self
            .modifier_mut()
            .rare_mut()
            .margin
            .get_or_insert(UiRect::DEFAULT);
        rect.left = v;
        rect.right = v;
        self
    }

    /// Sets vertical margin.
    #[must_use]
    fn marg_y(mut self, val: impl IntoVutVal) -> Self {
        let v = val.into_val();
        let rect = self
            .modifier_mut()
            .rare_mut()
            .margin
            .get_or_insert(UiRect::DEFAULT);
        rect.top = v;
        rect.bottom = v;
        self
    }

    /// Sets left margin.
    #[must_use]
    fn marg_left(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .margin
            .get_or_insert(UiRect::DEFAULT)
            .left = val.into_val();
        self
    }

    /// Sets right margin.
    #[must_use]
    fn marg_right(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .margin
            .get_or_insert(UiRect::DEFAULT)
            .right = val.into_val();
        self
    }

    /// Sets top margin.
    #[must_use]
    fn marg_top(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .margin
            .get_or_insert(UiRect::DEFAULT)
            .top = val.into_val();
        self
    }

    /// Sets bottom margin.
    #[must_use]
    fn marg_bottom(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .margin
            .get_or_insert(UiRect::DEFAULT)
            .bottom = val.into_val();
        self
    }

    /// Sets an explicit padding [`UiRect`].
    #[must_use]
    fn padding(mut self, rect: UiRect) -> Self {
        let m = self.modifier_mut();
        if rect.left == rect.right && rect.left == rect.top && rect.left == rect.bottom {
            m.padding_all = rect.left;
            m.layout_bits |= BIT_HAS_UNIFORM_PAD;
            if let Some(rare) = m.rare.as_deref_mut() {
                rare.padding_rect = None;
            }
        } else {
            m.layout_bits &= !BIT_HAS_UNIFORM_PAD;
            m.rare_mut().padding_rect = Some(rect);
        }
        self
    }

    /// Sets an explicit margin [`UiRect`].
    #[must_use]
    fn margin(mut self, rect: UiRect) -> Self {
        self.modifier_mut().rare_mut().margin = Some(rect);
        self
    }

    /// Sets an explicit border width [`UiRect`].
    #[must_use]
    fn border(mut self, rect: UiRect) -> Self {
        let m = self.modifier_mut();
        m.explicit_flags
            .set(ModifierExplicitFlags::ZERO_BORDER, rect == UiRect::ZERO);
        m.rare_mut().border = Some(rect);
        self
    }

    // --- Positioning ---

    /// Sets `PositionType::Absolute`.
    #[must_use]
    fn absolute(mut self) -> Self {
        self.modifier_mut()
            .set_bits(POS_TYPE_SHIFT, POS_TYPE_MASK, 2);
        self
    }

    /// Sets `PositionType::Relative`.
    #[must_use]
    fn relative(mut self) -> Self {
        self.modifier_mut()
            .set_bits(POS_TYPE_SHIFT, POS_TYPE_MASK, 1);
        self
    }

    /// Sets `bottom` inset.
    #[must_use]
    fn bottom(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .inset
            .get_or_insert(UiRect::all(Val::Auto))
            .bottom = val.into_val();
        self
    }

    /// Sets `top` inset.
    #[must_use]
    fn top(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .inset
            .get_or_insert(UiRect::all(Val::Auto))
            .top = val.into_val();
        self
    }

    /// Sets `left` inset.
    #[must_use]
    fn left(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .inset
            .get_or_insert(UiRect::all(Val::Auto))
            .left = val.into_val();
        self
    }

    /// Sets `right` inset.
    #[must_use]
    fn right(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut()
            .rare_mut()
            .inset
            .get_or_insert(UiRect::all(Val::Auto))
            .right = val.into_val();
        self
    }

    // --- Colors ---

    /// Sets background fill: accepts solid [`Color`] / [`vut_core::RgbaColor`] (inline, zero heap
    /// allocation) or any [`super::Bg`] gradient, translucent-to-opaque ramp, animated GPU shader
    /// (`Bg::aurora`, `Bg::caustic`, `Bg::pulse`), or frosted/liquid glass (`Bg::glass`, `Bg::liquid`).
    #[must_use]
    fn bg(mut self, bg: impl Into<super::Bg>) -> Self {
        let m = self.modifier_mut();
        match bg.into() {
            super::Bg::Solid(color) => {
                m.set_bg_color(color);
            }
            super::Bg::Gradient(grad) => {
                let existing = m.contour.unwrap_or(ShapeContour::Rect);
                let skin = m
                    .rare_mut()
                    .skin
                    .get_or_insert_with(|| StylizedSurfaceSpec::from_contour(existing));
                skin.gradient = grad;
            }
            super::Bg::Skin(skin) => {
                m.contour = Some(skin.contour);
                m.rare_mut().skin = Some(skin);
            }
            #[cfg(feature = "glass")]
            super::Bg::Glass(glass_bg) => {
                if let Some(c) = glass_bg.surface.contour {
                    m.contour = Some(c);
                }
                m.rare_mut().glass_bg = Some(glass_bg);
            }
        }
        self
    }

    /// Sets background color from [`TactilePalette`].
    #[must_use]
    fn bg_theme(mut self, theme: TactilePalette) -> Self {
        self.modifier_mut().set_bg_color(theme.into());
        self
    }

    /// Sets uniform border color.
    #[must_use]
    fn border_color(mut self, color: impl Into<Color>) -> Self {
        self.modifier_mut().rare_mut().border_color = Some(BorderColor::all(color.into()));
        self
    }

    /// Sets border color from [`TactilePalette`].
    #[must_use]
    fn border_theme(mut self, theme: TactilePalette) -> Self {
        self.modifier_mut().rare_mut().border_color =
            Some(BorderColor::all(Into::<Color>::into(theme)));
        self
    }

    // --- Sizing constraints ---

    /// Sets `min_width`.
    #[must_use]
    fn min_width(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().rare_mut().min_width = val.into_val();
        self
    }

    /// Sets `max_width`.
    #[must_use]
    fn max_width(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().rare_mut().max_width = val.into_val();
        self
    }

    /// Sets `min_height`.
    #[must_use]
    fn min_height(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().rare_mut().min_height = val.into_val();
        self
    }

    /// Sets `max_height`.
    #[must_use]
    fn max_height(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().rare_mut().max_height = val.into_val();
        self
    }

    /// Sets `aspect_ratio`.
    #[must_use]
    fn aspect_ratio(mut self, ratio: f32) -> Self {
        self.modifier_mut().rare_mut().aspect_ratio = Some(ratio);
        self
    }

    /// Sets width to `100%`.
    #[must_use]
    fn fill_width(mut self) -> Self {
        self.modifier_mut().width = Val::Percent(100.0);
        self
    }

    /// Sets height to `100%`.
    #[must_use]
    fn fill_height(mut self) -> Self {
        self.modifier_mut().height = Val::Percent(100.0);
        self
    }

    /// Sets both width and height to `100%`.
    #[must_use]
    fn fill(mut self) -> Self {
        let m = self.modifier_mut();
        m.width = Val::Percent(100.0);
        m.height = Val::Percent(100.0);
        self
    }

    // --- Advanced flex ---

    /// Sets `flex_wrap: FlexWrap::Wrap`.
    #[must_use]
    fn wrap(mut self) -> Self {
        self.modifier_mut()
            .set_bits(FLEX_WRAP_SHIFT, FLEX_WRAP_MASK, 2);
        self
    }

    /// Sets `flex_wrap: FlexWrap::NoWrap`.
    #[must_use]
    fn no_wrap(mut self) -> Self {
        self.modifier_mut()
            .set_bits(FLEX_WRAP_SHIFT, FLEX_WRAP_MASK, 1);
        self
    }

    /// Sets both `row_gap` and `column_gap` inline.
    #[must_use]
    fn gap(mut self, val: impl IntoVutVal) -> Self {
        let v = val.into_val();
        let m = self.modifier_mut();
        m.row_gap = v;
        m.column_gap = v;
        self
    }

    /// Sets `row_gap` inline.
    #[must_use]
    fn row_gap(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().row_gap = val.into_val();
        self
    }

    /// Sets `column_gap` inline.
    #[must_use]
    fn col_gap(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().column_gap = val.into_val();
        self
    }

    /// Sets `align_self: AlignSelf::Center`.
    #[must_use]
    fn align_self_center(mut self) -> Self {
        self.modifier_mut()
            .set_bits(ALIGN_SELF_SHIFT, ALIGN_SELF_MASK, 4);
        self
    }

    /// Sets `align_self: AlignSelf::Stretch`.
    #[must_use]
    fn align_self_stretch(mut self) -> Self {
        self.modifier_mut()
            .set_bits(ALIGN_SELF_SHIFT, ALIGN_SELF_MASK, 5);
        self
    }

    /// Sets `align_self: AlignSelf::FlexEnd`.
    #[must_use]
    fn align_self_end(mut self) -> Self {
        self.modifier_mut()
            .set_bits(ALIGN_SELF_SHIFT, ALIGN_SELF_MASK, 3);
        self
    }

    /// Sets `align_self: AlignSelf::FlexStart`.
    #[must_use]
    fn align_self_start(mut self) -> Self {
        self.modifier_mut()
            .set_bits(ALIGN_SELF_SHIFT, ALIGN_SELF_MASK, 2);
        self
    }

    /// Sets `justify_content: JustifyContent::FlexEnd`.
    #[must_use]
    fn justify_end(mut self) -> Self {
        self.modifier_mut().set_bits(JUSTIFY_SHIFT, JUSTIFY_MASK, 2);
        self
    }

    /// Sets `justify_content: JustifyContent::FlexStart`.
    #[must_use]
    fn justify_start(mut self) -> Self {
        self.modifier_mut().set_bits(JUSTIFY_SHIFT, JUSTIFY_MASK, 1);
        self
    }

    /// Sets `align_items: AlignItems::FlexStart`.
    #[must_use]
    fn align_start(mut self) -> Self {
        self.modifier_mut()
            .set_bits(ALIGN_ITEMS_SHIFT, ALIGN_ITEMS_MASK, 1);
        self
    }

    /// Sets `flex_shrink`.
    #[must_use]
    fn flex_shrink(mut self, val: f32) -> Self {
        let m = self.modifier_mut();
        m.explicit_flags
            .set(ModifierExplicitFlags::FLEX_SHRINK, true);
        m.rare_mut().flex_shrink = Some(val);
        self
    }

    /// Sets `flex_basis`.
    #[must_use]
    fn flex_basis(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().rare_mut().flex_basis = val.into_val();
        self
    }

    /// Sets `overflow: Overflow::clip()`.
    #[must_use]
    fn overflow_clip(mut self) -> Self {
        let m = self.modifier_mut();
        m.set_bits(OVERFLOW_SHIFT, OVERFLOW_MASK, 2);
        m.explicit_flags
            .set(ModifierExplicitFlags::OVERFLOW_VISIBLE, false);
        self
    }

    /// Sets `overflow: Overflow::visible()`.
    #[must_use]
    fn overflow_visible(mut self) -> Self {
        let m = self.modifier_mut();
        m.set_bits(OVERFLOW_SHIFT, OVERFLOW_MASK, 1);
        m.explicit_flags
            .set(ModifierExplicitFlags::OVERFLOW_VISIBLE, true);
        self
    }

    // --- Visual ---

    /// Assigns this widget to a modal/overlay [`FocusScope`](crate::focus::FocusScope).
    #[must_use]
    fn focus_scope(mut self, scope_id: u32) -> Self {
        self.modifier_mut().rare_mut().focus_scope = Some(scope_id);
        self
    }

    /// Explicitly removes any default widget border (`border == UiRect::ZERO`).
    #[must_use]
    fn no_border(mut self) -> Self {
        let m = self.modifier_mut();
        m.explicit_flags
            .set(ModifierExplicitFlags::ZERO_BORDER, true);
        if let Some(rare) = m.rare.as_deref_mut() {
            rare.border = Some(UiRect::ZERO);
            rare.border_color = None;
        }
        self
    }

    /// Sets a uniform border radius on all corners.
    #[must_use]
    fn corner_radius(mut self, val: f32) -> Self {
        self.modifier_mut().rare_mut().border_radius = Some(BorderRadius::all(Val::Px(val)));
        self
    }

    /// Sets border radius on top-left and top-right corners.
    #[must_use]
    fn corner_radius_top(mut self, val: f32) -> Self {
        let r = self
            .modifier_mut()
            .rare_mut()
            .border_radius
            .get_or_insert(BorderRadius::DEFAULT);
        r.top_left = Val::Px(val).into();
        r.top_right = Val::Px(val).into();
        self
    }

    /// Sets border radius on bottom-left and bottom-right corners.
    #[must_use]
    fn corner_radius_bottom(mut self, val: f32) -> Self {
        let r = self
            .modifier_mut()
            .rare_mut()
            .border_radius
            .get_or_insert(BorderRadius::DEFAULT);
        r.bottom_left = Val::Px(val).into();
        r.bottom_right = Val::Px(val).into();
        self
    }

    /// Pill shape — very large border radius.
    #[must_use]
    fn rounded(mut self) -> Self {
        self.modifier_mut().rare_mut().border_radius = Some(BorderRadius::all(Val::Px(9999.0)));
        self
    }

    /// Sets a local [`ZIndex`].
    #[must_use]
    fn z(mut self, val: i32) -> Self {
        self.modifier_mut().rare_mut().z_index = Some(ZIndex(val));
        self
    }

    /// Appends a [`ShadowStyle`] to this element.
    #[must_use]
    fn shadow(mut self, x: f32, y: f32, blur: f32, spread: f32, color: Color) -> Self {
        self.modifier_mut().rare_mut().box_shadow.push(ShadowStyle {
            x_offset: Val::Px(x),
            y_offset: Val::Px(y),
            blur_radius: Val::Px(blur),
            spread_radius: Val::Px(spread),
            color,
        });
        self
    }

    /// Sets `Visibility::Visible`.
    #[must_use]
    fn visible(mut self) -> Self {
        self.modifier_mut().rare_mut().visibility = Some(Visibility::Visible);
        self
    }

    /// Sets `Visibility::Hidden`.
    #[must_use]
    fn hidden(mut self) -> Self {
        self.modifier_mut().rare_mut().visibility = Some(Visibility::Hidden);
        self
    }

    /// Sets `Display::None`.
    #[must_use]
    fn display_none(mut self) -> Self {
        let m = self.modifier_mut();
        m.set_bits(DISPLAY_SHIFT, DISPLAY_MASK, 3);
        m.explicit_flags
            .set(ModifierExplicitFlags::DISPLAY_FLEX, false);
        self
    }

    /// Sets `Display::Flex`.
    #[must_use]
    fn display_flex(mut self) -> Self {
        let m = self.modifier_mut();
        m.set_bits(DISPLAY_SHIFT, DISPLAY_MASK, 1);
        m.explicit_flags
            .set(ModifierExplicitFlags::DISPLAY_FLEX, true);
        self
    }

    // --- Convenience ---

    /// Sets equal width and height.
    #[must_use]
    fn square(mut self, val: impl IntoVutVal) -> Self {
        let v = val.into_val();
        let m = self.modifier_mut();
        m.width = v;
        m.height = v;
        self
    }

    /// Adds a 1px red debug border.
    #[must_use]
    fn debug_border(mut self) -> Self {
        let rare = self.modifier_mut().rare_mut();
        rare.border = Some(UiRect::all(Val::Px(1.0)));
        rare.border_color = Some(BorderColor::all(Color::srgb(1.0, 0.0, 0.0)));
        self
    }

    // --- Accessibility ---

    /// Sets `AccessKit` role.
    #[must_use]
    fn a11y_role(mut self, role: crate::accessibility::A11yRole) -> Self {
        self.modifier_mut().rare_mut().a11y_role = Some(role);
        self
    }

    /// Sets `AccessKit` label (zero-alloc for `'static` string literals).
    #[must_use]
    fn a11y_label(mut self, label: impl Into<Cow<'static, str>>) -> Self {
        self.modifier_mut().rare_mut().a11y_label = Some(label.into());
        self
    }

    /// Sets `AccessKit` value (zero-alloc for `'static` string literals).
    #[must_use]
    fn a11y_value(mut self, value: impl Into<Cow<'static, str>>) -> Self {
        self.modifier_mut().rare_mut().a11y_value = Some(value.into());
        self
    }

    /// Sets keyboard focus tab order.
    #[must_use]
    fn tab_index(mut self, index: usize) -> Self {
        self.modifier_mut().rare_mut().tab_index = Some(index);
        self
    }

    // --- Ergonomic shorthands ---

    /// Shorthand width setter accepting `f32` (px) or any [`Val`].
    #[must_use]
    fn w(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().width = val.into_val();
        self
    }

    /// Shorthand height setter accepting `f32` (px) or any [`Val`].
    #[must_use]
    fn h(mut self, val: impl IntoVutVal) -> Self {
        self.modifier_mut().height = val.into_val();
        self
    }

    /// Shorthand uniform padding in `rem`.
    #[must_use]
    fn pad_rem(self, rem: f32) -> Self {
        self.pad(Val::Rem(rem))
    }

    /// Shorthand horizontal/vertical padding in `rem`.
    #[must_use]
    fn pad_xy_rem(self, x_rem: f32, y_rem: f32) -> Self {
        self.padding(UiRect::axes(Val::Rem(x_rem), Val::Rem(y_rem)))
    }

    /// Sets horizontal and vertical padding accepting `f32` (px) or any [`Val`].
    #[must_use]
    fn pad_axes(self, x: impl IntoVutVal, y: impl IntoVutVal) -> Self {
        self.padding(UiRect::axes(x.into_val(), y.into_val()))
    }

    /// Positions this node absolutely anchored to the top-left corner `(left, top)`.
    #[must_use]
    fn pos_tl(self, left: impl IntoVutVal, top: impl IntoVutVal) -> Self {
        self.absolute().left(left).top(top)
    }

    /// Positions this node absolutely anchored to the top-right corner `(right, top)`.
    #[must_use]
    fn pos_tr(self, right: impl IntoVutVal, top: impl IntoVutVal) -> Self {
        self.absolute().right(right).top(top)
    }

    /// Positions this node absolutely anchored to the bottom-left corner `(left, bottom)`.
    #[must_use]
    fn pos_bl(self, left: impl IntoVutVal, bottom: impl IntoVutVal) -> Self {
        self.absolute().left(left).bottom(bottom)
    }

    /// Positions this node absolutely anchored to the bottom-right corner `(right, bottom)`.
    #[must_use]
    fn pos_br(self, right: impl IntoVutVal, bottom: impl IntoVutVal) -> Self {
        self.absolute().right(right).bottom(bottom)
    }

    /// Shorthand uniform row + column gap in `rem`.
    #[must_use]
    fn gap_rem(mut self, rem: f32) -> Self {
        let m = self.modifier_mut();
        m.row_gap = Val::Rem(rem);
        m.column_gap = Val::Rem(rem);
        self
    }

    /// Shorthand uniform corner radius in `rem`.
    #[must_use]
    fn corner_radius_rem(mut self, rem: f32) -> Self {
        self.modifier_mut().rare_mut().border_radius = Some(BorderRadius::all(Val::Rem(rem)));
        self
    }

    // --- Declarative GPU/SIMD motion ---

    /// Plays a declarative GPU [`MotionPreset`](vut_core::MotionPreset) entrance on mount
    /// (e.g. `.enter(MotionPreset::fade_up().stagger(i))`; honors `MotionPolicy` and RTL).
    #[must_use]
    fn enter(mut self, preset: vut_core::MotionPreset) -> Self {
        self.modifier_mut().rare_mut().enter_motion = Some(preset);
        self
    }

    /// Attaches a full enter/exit [`Presence`](crate::animations::Presence) lifecycle controller.
    #[must_use]
    fn presence(mut self, presence: crate::animations::Presence) -> Self {
        self.modifier_mut().rare_mut().presence = Some(presence);
        self
    }

    /// Attaches a restrained critically-damped GPU hover/press spring (`1.015` hover / `0.975` press).
    #[must_use]
    fn hover_spring(mut self) -> Self {
        self.modifier_mut().rare_mut().interaction_spring =
            Some(crate::animations::InteractionSpring::default());
        self
    }

    /// Attaches an understated GPU hover/press spring (`1.008` hover / `0.985` press) for compact controls.
    #[must_use]
    fn subtle_spring(mut self) -> Self {
        self.modifier_mut().rare_mut().interaction_spring =
            Some(crate::animations::InteractionSpring::subtle());
        self
    }

    /// Smoothly glides this element via post-layout GPU `FLIP` whenever siblings insert, remove, or reorder.
    #[must_use]
    fn flip_layout(mut self) -> Self {
        self.modifier_mut().rare_mut().flip_layout = Some(crate::animations::FlipLayout::new());
        self
    }

    /// Smoothly glides both 2D position and size via post-layout GPU `FLIP` (`SpringSpec::SNAPPY`).
    #[must_use]
    fn flip_layout_scaled(mut self) -> Self {
        self.modifier_mut().rare_mut().flip_layout = Some(crate::animations::FlipLayout::scaled());
        self
    }

    /// Marks this element as a cross-route shared-element [`HeroTag`](crate::navigator::HeroTag)
    /// (smoothly morphs position and 2D size between outgoing and incoming screens).
    #[must_use]
    fn hero(mut self, tag: impl AsRef<str>) -> Self {
        self.modifier_mut().rare_mut().hero_tag = Some(crate::navigator::HeroTag::new(tag));
        self
    }

    /// Attaches a pure-GPU diagonal highlight sweep ([`ShimmerSurface`](crate::surfaces::ShimmerSurface);
    /// shared GPU material per theme palette, calm static fallback under reduced motion).
    #[must_use]
    fn shimmer(mut self) -> Self {
        self.modifier_mut().rare_mut().shimmer = Some(crate::surfaces::ShimmerSurface::default());
        self
    }
}
