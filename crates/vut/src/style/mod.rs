//! Stack-lean (`<= 96 B`) declarative layout & appearance [`Modifier`], [`HasModifier`] builder
//! trait, and compact delta [`StatefulStyles`] (`<= 96 B`).

pub mod bg;
mod has_modifier;

use alloc::borrow::Cow;

use bevy::prelude::*;
#[cfg(feature = "glass")]
pub use bg::GlassBg;
pub use bg::{Bg, IntoBgColor, IntoBgStops};
pub use has_modifier::HasModifier;
use vut_core::{ShapeContour, StylizedSurfaceSpec};

use crate::{Interaction, animations::EaseCurve, focus::TabIndex};

/// Trait to allow passing both `f32` (interpreted as Pixels) and explicit `Val` into layout methods.
pub trait IntoVutVal {
    /// Converts `self` into a Bevy [`Val`].
    fn into_val(self) -> Val;
}

impl IntoVutVal for f32 {
    fn into_val(self) -> Val {
        Val::Px(self)
    }
}

impl IntoVutVal for Val {
    fn into_val(self) -> Val {
        self
    }
}

/// Syntactic extensions for `f32` to easily define percentages and other layout units inline.
pub trait VutValExt {
    /// Logical pixels.
    fn px(self) -> Val;
    /// Percentage of parent dimension.
    fn pct(self) -> Val;
    /// Percentage of viewport width.
    fn vw(self) -> Val;
    /// Percentage of viewport height.
    fn vh(self) -> Val;
}

impl VutValExt for f32 {
    fn px(self) -> Val {
        Val::Px(self)
    }
    fn pct(self) -> Val {
        Val::Percent(self)
    }
    fn vw(self) -> Val {
        Val::Vw(self)
    }
    fn vh(self) -> Val {
        Val::Vh(self)
    }
}

/// Helper function to create a Percentage value without explicit type suffixes.
#[must_use]
pub const fn pct(val: f32) -> Val {
    Val::Percent(val)
}

/// Helper function to create a Pixel value without explicit type suffixes.
#[must_use]
pub const fn px(val: f32) -> Val {
    Val::Px(val)
}

/// Helper function to create a Viewport Width value without explicit type suffixes.
#[must_use]
pub const fn vw(val: f32) -> Val {
    Val::Vw(val)
}

/// Helper function to create a Viewport Height value without explicit type suffixes.
#[must_use]
pub const fn vh(val: f32) -> Val {
    Val::Vh(val)
}

/// Transition duration and easing curve for [`StatefulStyles`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransitionConfig {
    /// Transition duration in seconds.
    pub duration: f32,
    /// Easing curve.
    pub ease: EaseCurve,
}

/// Compact bitfield tracking layout properties explicitly set on a [`Modifier`].
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModifierExplicitFlags(u8);

impl ModifierExplicitFlags {
    /// No explicit overrides set.
    pub const NONE: Self = Self(0);
    /// Explicitly requested zero border (`no_border`).
    pub const ZERO_BORDER: Self = Self(1 << 0);
    /// Explicitly requested row direction (`row`).
    pub const ROW: Self = Self(1 << 1);
    /// Explicitly requested visible overflow (`overflow_visible`).
    pub const OVERFLOW_VISIBLE: Self = Self(1 << 2);
    /// Explicitly requested flex display (`display_flex`).
    pub const DISPLAY_FLEX: Self = Self(1 << 3);
    /// Explicitly requested flex shrink (`flex_shrink`).
    pub const FLEX_SHRINK: Self = Self(1 << 4);

    /// Returns `true` if all bits in `flag` are set.
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Sets or clears `flag` in place.
    pub const fn set(&mut self, flag: Self, enabled: bool) {
        if enabled {
            self.0 |= flag.0;
        } else {
            self.0 &= !flag.0;
        }
    }
}

// Bitfield packing constants for `Modifier::layout_bits` (`u32`).
const FLEX_DIR_SHIFT: u32 = 0;
const FLEX_DIR_MASK: u32 = 0b111;
const JUSTIFY_SHIFT: u32 = 3;
const JUSTIFY_MASK: u32 = 0b111;
const ALIGN_ITEMS_SHIFT: u32 = 6;
const ALIGN_ITEMS_MASK: u32 = 0b111;
const ALIGN_SELF_SHIFT: u32 = 9;
const ALIGN_SELF_MASK: u32 = 0b111;
const DISPLAY_SHIFT: u32 = 12;
const DISPLAY_MASK: u32 = 0b11;
const POS_TYPE_SHIFT: u32 = 14;
const POS_TYPE_MASK: u32 = 0b11;
const OVERFLOW_SHIFT: u32 = 16;
const OVERFLOW_MASK: u32 = 0b11;
const FLEX_WRAP_SHIFT: u32 = 18;
const FLEX_WRAP_MASK: u32 = 0b11;
const BIT_HAS_BG: u32 = 1 << 20;
const BIT_HAS_UNIFORM_PAD: u32 = 1 << 21;
const BIT_HAS_FLEX_GROW: u32 = 1 << 22;

const PATCH_HAS_BG: u16 = 1 << 0;
const PATCH_HAS_BORDER_COLOR: u16 = 1 << 1;
const PATCH_HAS_WIDTH: u16 = 1 << 2;
const PATCH_HAS_HEIGHT: u16 = 1 << 3;
const PATCH_HAS_SCALE: u16 = 1 << 4;
const PATCH_HAS_TRANSLATION: u16 = 1 << 5;
const PATCH_HAS_ROTATION: u16 = 1 << 6;
const PATCH_HAS_BORDER_RADIUS: u16 = 1 << 7;
const PATCH_HAS_Z_INDEX: u16 = 1 << 8;
const PATCH_HAS_VISIBILITY: u16 = 1 << 9;

/// Stack-lean (`<= 96 B`) interaction delta patch for hover/pressed/focused/base states.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompactInteractionPatch {
    flags: u16,
    visibility: Visibility,
    bg_linear: [f32; 4],
    border_linear: [f32; 4],
    width: Val,
    height: Val,
    scale: f32,
    translation: Vec2,
    rotation: f32,
    border_radius_px: f32,
    z_index: i32,
}

impl Default for CompactInteractionPatch {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl CompactInteractionPatch {
    /// Empty patch overriding zero properties.
    pub const EMPTY: Self = Self {
        flags: 0,
        visibility: Visibility::Inherited,
        bg_linear: [0.0; 4],
        border_linear: [0.0; 4],
        width: Val::Auto,
        height: Val::Auto,
        scale: 1.0,
        translation: Vec2::ZERO,
        rotation: 0.0,
        border_radius_px: 0.0,
        z_index: 0,
    };

    /// Extracts a compact interaction delta patch from a [`Modifier`].
    #[must_use]
    pub fn from_modifier(m: &Modifier) -> Self {
        let mut patch = Self::EMPTY;
        if let Some(bg) = m.bg_color() {
            let lin = bg.0.to_linear();
            patch.bg_linear = [lin.red, lin.green, lin.blue, lin.alpha];
            patch.flags |= PATCH_HAS_BG;
        }
        if m.width != Val::Auto {
            patch.width = m.width;
            patch.flags |= PATCH_HAS_WIDTH;
        }
        if m.height != Val::Auto {
            patch.height = m.height;
            patch.flags |= PATCH_HAS_HEIGHT;
        }
        if let Some(rare) = m.rare.as_deref() {
            if let Some(bc) = rare.border_color {
                let lin = bc.top.to_linear();
                patch.border_linear = [lin.red, lin.green, lin.blue, lin.alpha];
                patch.flags |= PATCH_HAS_BORDER_COLOR;
            }
            if let Some(s) = rare.scale {
                patch.scale = s;
                patch.flags |= PATCH_HAS_SCALE;
            }
            if let Some(t) = rare.translation {
                patch.translation = t;
                patch.flags |= PATCH_HAS_TRANSLATION;
            }
            if let Some(r) = rare.rotation {
                patch.rotation = r;
                patch.flags |= PATCH_HAS_ROTATION;
            }
            if let Some(rad) = rare.border_radius
                && let Val::Px(px_val) = rad.top_left.x
            {
                patch.border_radius_px = px_val;
                patch.flags |= PATCH_HAS_BORDER_RADIUS;
            }
            if let Some(z) = rare.z_index {
                patch.z_index = z.0;
                patch.flags |= PATCH_HAS_Z_INDEX;
            }
            if let Some(vis) = rare.visibility {
                patch.visibility = vis;
                patch.flags |= PATCH_HAS_VISIBILITY;
            }
        }
        patch
    }

    /// Background color override, if present.
    #[must_use]
    pub fn bg_color(&self) -> Option<BackgroundColor> {
        ((self.flags & PATCH_HAS_BG) != 0).then(|| {
            let [r, g, b, a] = self.bg_linear;
            BackgroundColor(Color::linear_rgba(r, g, b, a))
        })
    }

    /// Border color override, if present.
    #[must_use]
    pub fn border_color(&self) -> Option<BorderColor> {
        ((self.flags & PATCH_HAS_BORDER_COLOR) != 0).then(|| {
            let [r, g, b, a] = self.border_linear;
            BorderColor::all(Color::linear_rgba(r, g, b, a))
        })
    }

    /// Width override, if present.
    #[must_use]
    pub const fn width(&self) -> Option<Val> {
        if (self.flags & PATCH_HAS_WIDTH) != 0 {
            Some(self.width)
        } else {
            None
        }
    }

    /// Height override, if present.
    #[must_use]
    pub const fn height(&self) -> Option<Val> {
        if (self.flags & PATCH_HAS_HEIGHT) != 0 {
            Some(self.height)
        } else {
            None
        }
    }

    /// Uniform scale override, if present.
    #[must_use]
    pub const fn scale(&self) -> Option<f32> {
        if (self.flags & PATCH_HAS_SCALE) != 0 {
            Some(self.scale)
        } else {
            None
        }
    }

    /// 2D translation override, if present.
    #[must_use]
    pub const fn translation(&self) -> Option<Vec2> {
        if (self.flags & PATCH_HAS_TRANSLATION) != 0 {
            Some(self.translation)
        } else {
            None
        }
    }

    /// Z-rotation override in radians, if present.
    #[must_use]
    pub const fn rotation(&self) -> Option<f32> {
        if (self.flags & PATCH_HAS_ROTATION) != 0 {
            Some(self.rotation)
        } else {
            None
        }
    }

    /// Returns `true` when any transform property (`scale`, `translation`, or `rotation`) is set.
    #[must_use]
    pub const fn has_transform(&self) -> bool {
        (self.flags & (PATCH_HAS_SCALE | PATCH_HAS_TRANSLATION | PATCH_HAS_ROTATION)) != 0
    }

    /// Applies all set delta properties directly onto `entity`.
    pub fn apply(&self, entity: &mut EntityCommands<'_>) {
        if let Some(bg) = self.bg_color() {
            entity.insert(bg);
        }
        if let Some(bc) = self.border_color() {
            entity.insert(bc);
        }
        if (self.flags & PATCH_HAS_Z_INDEX) != 0 {
            entity.insert(ZIndex(self.z_index));
        }
        if (self.flags & PATCH_HAS_VISIBILITY) != 0 {
            entity.insert(self.visibility);
        }
        let width_opt = self.width();
        let height_opt = self.height();
        let radius_opt = ((self.flags & PATCH_HAS_BORDER_RADIUS) != 0)
            .then_some(BorderRadius::all(Val::Px(self.border_radius_px)));
        if width_opt.is_some() || height_opt.is_some() || radius_opt.is_some() {
            entity.entry::<Node>().and_modify(move |mut node| {
                if let Some(w) = width_opt {
                    node.width = w;
                }
                if let Some(h) = height_opt {
                    node.height = h;
                }
                if let Some(r) = radius_opt {
                    node.border_radius = r;
                }
            });
        }
        if self.has_transform() {
            let scale = self.scale();
            let translation = self.translation();
            let rotation = self.rotation();
            entity
                .entry::<UiTransform>()
                .and_modify(move |mut tf| {
                    if let Some(s) = scale {
                        tf.scale = Vec2::splat(s);
                    }
                    if let Some(t) = translation {
                        tf.translation = Val2::px(t.x, t.y);
                    }
                    if let Some(r) = rotation {
                        tf.rotation = Rot2::radians(r);
                    }
                })
                .or_insert_with(move || UiTransform {
                    translation: translation.map_or(Val2::ZERO, |t| Val2::px(t.x, t.y)),
                    scale: scale.map_or(Vec2::ONE, Vec2::splat),
                    rotation: rotation.map_or(Rot2::IDENTITY, Rot2::radians),
                });
        }
    }
}

/// Compact (`<= 96 B`) interaction state-override component driven by [`VutStatesPlugin`](crate::states::VutStatesPlugin).
#[derive(Component, Clone, Debug, Default)]
pub struct StatefulStyles {
    /// Compact hover state delta.
    pub hover: Option<Box<CompactInteractionPatch>>,
    /// Compact pressed state delta.
    pub pressed: Option<Box<CompactInteractionPatch>>,
    /// Compact focused state delta.
    pub focused: Option<Box<CompactInteractionPatch>>,
    /// Base style snapshot restored on `Interaction::None`.
    pub base: Option<Box<CompactInteractionPatch>>,
    /// Optional smooth transition duration & easing curve.
    pub transition: Option<TransitionConfig>,
    /// Last active interaction state observed.
    pub active_interaction: Option<Interaction>,
}

/// Cold, lazily heap-allocated fields for [`Modifier`] (only allocated when non-default rare
/// properties like margins, asymmetric padding, borders, A11y labels, shadows, or skins are set).
#[derive(Default, Clone, Debug)]
pub(super) struct ModifierRare {
    pub(super) padding_rect: Option<UiRect>,
    pub(super) margin: Option<UiRect>,
    pub(super) border: Option<UiRect>,
    pub(super) inset: Option<UiRect>,
    pub(super) min_width: Val,
    pub(super) max_width: Val,
    pub(super) min_height: Val,
    pub(super) max_height: Val,
    pub(super) flex_basis: Val,
    pub(super) flex_shrink: Option<f32>,
    pub(super) aspect_ratio: Option<f32>,
    pub(super) border_color: Option<BorderColor>,
    pub(super) border_radius: Option<BorderRadius>,
    pub(super) z_index: Option<ZIndex>,
    pub(super) visibility: Option<Visibility>,
    pub(super) box_shadow: Vec<ShadowStyle>,
    pub(super) a11y_role: Option<crate::accessibility::A11yRole>,
    pub(super) a11y_label: Option<Cow<'static, str>>,
    pub(super) a11y_value: Option<Cow<'static, str>>,
    pub(super) tab_index: Option<usize>,
    pub(super) focus_scope: Option<u32>,
    pub(super) hover: Option<Box<CompactInteractionPatch>>,
    pub(super) pressed: Option<Box<CompactInteractionPatch>>,
    pub(super) focused: Option<Box<CompactInteractionPatch>>,
    pub(super) transition: Option<TransitionConfig>,
    pub(super) scale: Option<f32>,
    pub(super) translation: Option<Vec2>,
    pub(super) rotation: Option<f32>,
    pub(super) skin: Option<StylizedSurfaceSpec>,
    pub(super) auto_fade: Option<crate::widgets::hud::HudAutoFade>,
    pub(super) size_group: Option<crate::size_group::SizeGroupMember>,
    pub(super) enter_motion: Option<vut_core::MotionPreset>,
    pub(super) presence: Option<crate::animations::Presence>,
    pub(super) interaction_spring: Option<crate::animations::InteractionSpring>,
    pub(super) flip_layout: Option<crate::animations::FlipLayout>,
    pub(super) hero_tag: Option<crate::navigator::HeroTag>,
    pub(super) shimmer: Option<crate::surfaces::ShimmerSurface>,
    pub(super) responsive_vis: Option<crate::responsive::ResponsiveVisibility>,
    pub(super) responsive_stack: Option<crate::responsive::ResponsiveStack>,
    #[cfg(feature = "glass")]
    pub(super) glass_bg: Option<GlassBg>,
    #[cfg(feature = "glass")]
    pub(super) see_through: bool,
}

/// Stack-lean (`<= 96 B`) unified layout, contour, and visual modifier attached to declarative UI widgets.
///
/// Hot properties (`width`, `height`, `gap`, uniform `padding`, `flex_grow`, `bg`, `contour`, and
/// flex/alignment/display/position/overflow bitflags) live 100% inline with zero heap allocation.
/// Cold properties (margins, borders, shadows, A11y text, transitions, skins, stateful overrides)
/// spill lazily into an `Option<Box<ModifierRare>>` only when used.
#[derive(Clone, Debug)]
pub struct Modifier {
    rare: Option<Box<ModifierRare>>,
    width: Val,
    height: Val,
    row_gap: Val,
    column_gap: Val,
    padding_all: Val,
    bg_linear: [f32; 4],
    contour: Option<ShapeContour>,
    flex_grow: f32,
    layout_bits: u32,
    explicit_flags: ModifierExplicitFlags,
}

impl Default for Modifier {
    fn default() -> Self {
        Self::new()
    }
}

impl Modifier {
    /// Creates an empty, zero-allocation [`Modifier`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            rare: None,
            width: Val::Auto,
            height: Val::Auto,
            row_gap: Val::Auto,
            column_gap: Val::Auto,
            padding_all: Val::Auto,
            bg_linear: [0.0; 4],
            contour: None,
            flex_grow: 0.0,
            layout_bits: 0,
            explicit_flags: ModifierExplicitFlags::NONE,
        }
    }

    #[inline]
    pub(super) fn rare_mut(&mut self) -> &mut ModifierRare {
        self.rare
            .get_or_insert_with(|| Box::new(ModifierRare::default()))
    }

    #[inline]
    const fn set_bits(&mut self, shift: u32, mask: u32, val: u32) {
        self.layout_bits = (self.layout_bits & !(mask << shift)) | ((val & mask) << shift);
    }

    #[inline]
    const fn get_bits(&self, shift: u32, mask: u32) -> u32 {
        (self.layout_bits >> shift) & mask
    }

    /// Returns the configured width [`Val`] (`Val::Auto` when unset).
    #[inline]
    #[must_use]
    pub const fn width_val(&self) -> Val {
        self.width
    }

    /// Returns the configured height [`Val`] (`Val::Auto` when unset).
    #[inline]
    #[must_use]
    pub const fn height_val(&self) -> Val {
        self.height
    }

    /// Returns the explicit background color override, if configured.
    #[inline]
    #[must_use]
    pub fn bg_color(&self) -> Option<BackgroundColor> {
        ((self.layout_bits & BIT_HAS_BG) != 0).then(|| {
            let [r, g, b, a] = self.bg_linear;
            BackgroundColor(Color::linear_rgba(r, g, b, a))
        })
    }

    /// Sets the explicit background color override inline (zero heap allocation).
    #[inline]
    pub fn set_bg_color(&mut self, color: Color) {
        let lin = color.to_linear();
        self.bg_linear = [lin.red, lin.green, lin.blue, lin.alpha];
        self.layout_bits |= BIT_HAS_BG;
    }

    /// Returns the analytical [`ShapeContour`] silhouette, if configured.
    #[inline]
    #[must_use]
    pub const fn contour_value(&self) -> Option<ShapeContour> {
        self.contour
    }

    /// Returns the optional [`StylizedSurfaceSpec`] skin, if configured.
    #[inline]
    #[must_use]
    pub fn skin_spec(&self) -> Option<&StylizedSurfaceSpec> {
        self.rare.as_deref().and_then(|r| r.skin.as_ref())
    }

    /// Returns `true` when [`Bg::glass`] or [`Bg::liquid`] was configured on this modifier.
    #[cfg(feature = "glass")]
    #[inline]
    #[must_use]
    pub fn has_glass_bg(&self) -> bool {
        self.rare.as_deref().is_some_and(|r| r.glass_bg.is_some())
    }

    /// Returns the effective [`ShapeContour`] declared via `.contour(...)` or `.skin(...)`.
    #[inline]
    #[must_use]
    pub fn effective_contour(&self) -> Option<ShapeContour> {
        self.contour.or_else(|| self.skin_spec().map(|s| s.contour))
    }

    /// Returns `true` when this modifier configures a non-rectangular [`ShapeContour`] or
    /// stylized [`StylizedSurfaceSpec`] (including directional `EdgeFadeSpec`).
    #[inline]
    #[must_use]
    pub fn has_non_rect_contour(&self) -> bool {
        self.skin_spec().is_some()
            || self
                .contour
                .is_some_and(|c| !matches!(c, ShapeContour::Rect))
    }

    /// Builds a [`CompactInteractionPatch`] capturing all interaction-animatable properties.
    #[must_use]
    pub fn to_interaction_patch(&self) -> CompactInteractionPatch {
        CompactInteractionPatch::from_modifier(self)
    }

    /// Resolves a fresh Bevy [`Node`] from all properties configured on this modifier.
    #[must_use]
    pub fn build_node(&self) -> Node {
        let mut node = Node::default();
        self.merge_node_into(&mut node);
        node
    }

    /// Extracts configured padding and row/column gaps (resetting them on `self`) so scroll
    /// containers can apply inner padding cleanly onto their `ScrollContent` child node.
    pub(crate) fn take_content_padding_and_gaps(&mut self) -> (UiRect, Val, Val) {
        let mut pad = if (self.layout_bits & BIT_HAS_UNIFORM_PAD) == 0 {
            UiRect::ZERO
        } else {
            self.layout_bits &= !BIT_HAS_UNIFORM_PAD;
            let v = core::mem::replace(&mut self.padding_all, Val::Auto);
            UiRect::all(v)
        };
        if let Some(rare) = self.rare.as_deref_mut()
            && let Some(explicit_pad) = rare.padding_rect.take()
        {
            Self::merge_ui_rect(&mut pad, &explicit_pad);
        }
        let rg = core::mem::replace(&mut self.row_gap, Val::Auto);
        let cg = core::mem::replace(&mut self.column_gap, Val::Auto);
        (
            pad,
            if rg == Val::Auto { Val::Px(0.0) } else { rg },
            if cg == Val::Auto { Val::Px(0.0) } else { cg },
        )
    }

    fn merge_ui_rect(target: &mut UiRect, src: &UiRect) {
        let def = UiRect::DEFAULT;
        if src.left != def.left {
            target.left = src.left;
        }
        if src.right != def.right {
            target.right = src.right;
        }
        if src.top != def.top {
            target.top = src.top;
        }
        if src.bottom != def.bottom {
            target.bottom = src.bottom;
        }
    }

    const fn merge_inline_bits(&self, target: &mut Node) {
        match self.get_bits(FLEX_DIR_SHIFT, FLEX_DIR_MASK) {
            1 => target.flex_direction = FlexDirection::Row,
            2 => target.flex_direction = FlexDirection::Column,
            3 => target.flex_direction = FlexDirection::RowReverse,
            4 => target.flex_direction = FlexDirection::ColumnReverse,
            _ => {}
        }
        match self.get_bits(JUSTIFY_SHIFT, JUSTIFY_MASK) {
            1 => target.justify_content = JustifyContent::FlexStart,
            2 => target.justify_content = JustifyContent::FlexEnd,
            3 => target.justify_content = JustifyContent::Center,
            4 => target.justify_content = JustifyContent::SpaceBetween,
            5 => target.justify_content = JustifyContent::SpaceAround,
            6 => target.justify_content = JustifyContent::SpaceEvenly,
            7 => target.justify_content = JustifyContent::Stretch,
            _ => {}
        }
        match self.get_bits(ALIGN_ITEMS_SHIFT, ALIGN_ITEMS_MASK) {
            1 => target.align_items = AlignItems::FlexStart,
            2 => target.align_items = AlignItems::FlexEnd,
            3 => target.align_items = AlignItems::Center,
            4 => target.align_items = AlignItems::Stretch,
            5 => target.align_items = AlignItems::Baseline,
            _ => {}
        }
        match self.get_bits(ALIGN_SELF_SHIFT, ALIGN_SELF_MASK) {
            1 => target.align_self = AlignSelf::Auto,
            2 => target.align_self = AlignSelf::FlexStart,
            3 => target.align_self = AlignSelf::FlexEnd,
            4 => target.align_self = AlignSelf::Center,
            5 => target.align_self = AlignSelf::Stretch,
            6 => target.align_self = AlignSelf::Baseline,
            _ => {}
        }
        match self.get_bits(DISPLAY_SHIFT, DISPLAY_MASK) {
            1 => target.display = Display::Flex,
            2 => target.display = Display::Grid,
            3 => target.display = Display::None,
            _ => {}
        }
        match self.get_bits(POS_TYPE_SHIFT, POS_TYPE_MASK) {
            1 => target.position_type = PositionType::Relative,
            2 => target.position_type = PositionType::Absolute,
            _ => {}
        }
        match self.get_bits(OVERFLOW_SHIFT, OVERFLOW_MASK) {
            1 => target.overflow = Overflow::visible(),
            2 => target.overflow = Overflow::clip(),
            _ => {}
        }
        match self.get_bits(FLEX_WRAP_SHIFT, FLEX_WRAP_MASK) {
            1 => target.flex_wrap = FlexWrap::NoWrap,
            2 => target.flex_wrap = FlexWrap::Wrap,
            3 => target.flex_wrap = FlexWrap::WrapReverse,
            _ => {}
        }
    }

    fn merge_rare_into(&self, target: &mut Node, rare: &ModifierRare) {
        if let Some(pad) = &rare.padding_rect {
            Self::merge_ui_rect(&mut target.padding, pad);
        }
        if let Some(marg) = &rare.margin {
            Self::merge_ui_rect(&mut target.margin, marg);
        }
        if let Some(inset) = &rare.inset {
            if inset.left != Val::Auto {
                target.left = inset.left;
            }
            if inset.right != Val::Auto {
                target.right = inset.right;
            }
            if inset.top != Val::Auto {
                target.top = inset.top;
            }
            if inset.bottom != Val::Auto {
                target.bottom = inset.bottom;
            }
        }
        if !self
            .explicit_flags
            .contains(ModifierExplicitFlags::ZERO_BORDER)
            && let Some(border) = &rare.border
        {
            Self::merge_ui_rect(&mut target.border, border);
        }
        if rare.min_width != Val::Auto {
            target.min_width = rare.min_width;
        }
        if rare.max_width != Val::Auto {
            target.max_width = rare.max_width;
        }
        if rare.min_height != Val::Auto {
            target.min_height = rare.min_height;
        }
        if rare.max_height != Val::Auto {
            target.max_height = rare.max_height;
        }
        if rare.flex_basis != Val::Auto {
            target.flex_basis = rare.flex_basis;
        }
        if let Some(shrink) = rare.flex_shrink {
            target.flex_shrink = shrink;
        }
        if let Some(ar) = rare.aspect_ratio {
            target.aspect_ratio = Some(ar);
        }
        if let Some(radius) = rare.border_radius {
            target.border_radius = radius;
        }
        if let Some(skin) = &rare.skin {
            let [il, ir, it, ib] = skin.ink_shadow.raw_inset_lrtb(skin.rim.outer_halo_px);
            if il > 0.0 || ir > 0.0 || it > 0.0 || ib > 0.0 {
                Self::add_px_inset(&mut target.padding.left, il);
                Self::add_px_inset(&mut target.padding.right, ir);
                Self::add_px_inset(&mut target.padding.top, it);
                Self::add_px_inset(&mut target.padding.bottom, ib);
            }
        }
    }

    #[inline]
    fn add_px_inset(slot: &mut Val, extra_px: f32) {
        if extra_px <= 0.0 {
            return;
        }
        *slot = match *slot {
            Val::Px(v) => Val::Px(v + extra_px),
            Val::Rem(r) => Val::Px(r * 16.0 + extra_px),
            Val::Auto => Val::Px(extra_px),
            other => other,
        };
    }

    /// Merges any configured properties from this [`Modifier`] onto `target` without wiping
    /// widget-level defaults.
    pub fn merge_node_into(&self, target: &mut Node) {
        self.merge_inline_bits(target);
        if self.width != Val::Auto {
            target.width = self.width;
        }
        if self.height != Val::Auto {
            target.height = self.height;
        }
        if self.row_gap != Val::Auto {
            target.row_gap = self.row_gap;
        }
        if self.column_gap != Val::Auto {
            target.column_gap = self.column_gap;
        }
        if (self.layout_bits & BIT_HAS_UNIFORM_PAD) != 0 {
            target.padding = UiRect::all(self.padding_all);
        }
        if (self.layout_bits & BIT_HAS_FLEX_GROW) != 0 {
            target.flex_grow = self.flex_grow;
        }
        if self
            .explicit_flags
            .contains(ModifierExplicitFlags::ZERO_BORDER)
        {
            target.border = UiRect::ZERO;
        }
        if let Some(rare) = self.rare.as_deref() {
            self.merge_rare_into(target, rare);
        }
    }

    /// Applies all configured layout, visual, contour, accessibility, and stateful interaction
    /// properties onto `entity`.
    pub fn apply(&self, entity: &mut EntityCommands<'_>) {
        let fallback_node = self.build_node();
        let modifier_for_node = self.clone();
        entity
            .entry::<Node>()
            .and_modify(move |mut existing| {
                modifier_for_node.merge_node_into(&mut existing);
            })
            .or_insert(fallback_node);

        let explicit_skin = self.rare.as_deref().and_then(|r| r.skin.clone());
        #[cfg(feature = "glass")]
        let explicit_glass = self.rare.as_deref().and_then(|r| r.glass_bg.clone());
        #[cfg(not(feature = "glass"))]
        let explicit_glass: Option<()> = None;
        let inserts_surface = explicit_skin.is_some()
            || explicit_glass.is_some()
            || self
                .contour
                .is_some_and(|c| !matches!(c, ShapeContour::Rect));
        if !inserts_surface && let Some(bg) = self.bg_color() {
            entity.insert(bg);
        }

        if let Some(rare) = self.rare.as_deref() {
            self.apply_rare(entity, rare);
        }

        #[cfg(feature = "glass")]
        if let Some(mut g) = explicit_glass {
            if g.surface.contour.is_none() {
                g.surface.contour = self.contour.filter(|c| !matches!(c, ShapeContour::Rect));
            }
            entity.insert((BackgroundColor(Color::NONE), g.surface));
            if let Some(vibe) = g.vibe {
                entity.insert(vibe);
            }
            return;
        }

        // Attach analytical SDF contour surface / skin directly when declared on the Modifier.
        if let Some(mut skin) = explicit_skin {
            if let Some(c) = self.contour {
                skin.contour = c;
            } else if matches!(skin.contour, ShapeContour::Rect)
                && let Some(rare) = self.rare.as_deref()
                && let Some(rad) = rare.border_radius
                && let Val::Px(r) = rad.top_left.x
                && r > 0.25
            {
                skin.contour = ShapeContour::RoundedRect { radius_px: r };
            }
            if skin.fill.is_none()
                && !skin.gradient.enabled
                && let Some(bg) = self.bg_color()
            {
                let s = bg.0.to_srgba();
                skin.fill = Some(vut_core::RgbaColor::new(s.red, s.green, s.blue, s.alpha));
            }
            entity.insert((
                BackgroundColor(Color::NONE),
                crate::surfaces::ContourSurface::new(skin),
            ));
        } else if let Some(contour) = self.contour
            && !matches!(contour, ShapeContour::Rect)
        {
            let mut spec = StylizedSurfaceSpec::from_contour(contour);
            if let Some(bg) = self.bg_color() {
                let s = bg.0.to_srgba();
                spec.fill = Some(vut_core::RgbaColor::new(s.red, s.green, s.blue, s.alpha));
            }
            entity.insert((
                BackgroundColor(Color::NONE),
                crate::surfaces::ContourSurface::new(spec),
            ));
        }
    }

    fn apply_rare(&self, entity: &mut EntityCommands<'_>, rare: &ModifierRare) {
        let has_tf = rare.scale.is_some() || rare.translation.is_some() || rare.rotation.is_some();
        let needs_ui_tf = has_tf
            || rare
                .hover
                .as_deref()
                .is_some_and(CompactInteractionPatch::has_transform)
            || rare
                .pressed
                .as_deref()
                .is_some_and(CompactInteractionPatch::has_transform)
            || rare
                .focused
                .as_deref()
                .is_some_and(CompactInteractionPatch::has_transform);
        if needs_ui_tf {
            let ui_tf = UiTransform {
                translation: rare.translation.map_or(Val2::ZERO, |t| Val2::px(t.x, t.y)),
                scale: rare.scale.map_or(Vec2::ONE, Vec2::splat),
                rotation: rare.rotation.map_or(Rot2::IDENTITY, Rot2::radians),
            };
            entity.insert(ui_tf);
        }
        if let Some(border) = rare.border_color {
            entity.insert(border);
        }
        if let Some(z) = rare.z_index {
            entity.insert(z);
        }
        if let Some(vis) = rare.visibility {
            entity.insert(vis);
        }
        if !rare.box_shadow.is_empty() {
            entity.insert(BoxShadow(rare.box_shadow.clone()));
        }
        if rare.a11y_role.is_some() || rare.a11y_label.is_some() || rare.a11y_value.is_some() {
            let mut node = crate::accessibility::A11yNode::new(
                rare.a11y_role
                    .unwrap_or(crate::accessibility::A11yRole::None),
            );
            node.label = rare.a11y_label.as_deref().map(String::from);
            node.value = rare.a11y_value.as_deref().map(String::from);
            entity.insert(node);
        }
        if let Some(index) = rare.tab_index {
            entity.insert(TabIndex(index));
        }
        if let Some(scope) = rare.focus_scope {
            entity.insert(crate::focus::FocusScope(scope));
        }
        if let Some(fade) = rare.auto_fade {
            entity.insert(fade);
        }
        if let Some(member) = rare.size_group {
            entity.insert(member);
        }
        if let Some(enter) = rare.enter_motion {
            entity.insert(crate::animations::EnterMotion(enter));
        }
        if let Some(pres) = rare.presence {
            entity.insert(pres);
        }
        if let Some(ref spring) = rare.interaction_spring {
            entity.insert((
                Interaction::default(),
                UiTransform::IDENTITY,
                spring.clone(),
            ));
        }
        if let Some(flip) = rare.flip_layout {
            entity.insert(flip);
        }
        if let Some(hero) = rare.hero_tag {
            entity.insert(hero);
        }
        if let Some(shimmer) = rare.shimmer {
            entity.insert(shimmer);
        }
        if let Some(rv) = rare.responsive_vis {
            entity.insert(rv);
        }
        if let Some(rs) = rare.responsive_stack {
            entity.insert(rs);
        }
        #[cfg(feature = "glass")]
        if rare.see_through {
            entity.insert(crate::surfaces::SeeThroughSurface);
        }
        if rare.hover.is_some() || rare.pressed.is_some() || rare.focused.is_some() {
            entity.insert(Interaction::default());
            entity.insert(StatefulStyles {
                hover: rare.hover.clone(),
                pressed: rare.pressed.clone(),
                focused: rare.focused.clone(),
                base: Some(Box::new(self.to_interaction_patch())),
                transition: rare.transition,
                active_interaction: None,
            });
        }
    }
}

impl HasModifier for Modifier {
    fn modifier_mut(&mut self) -> &mut Modifier {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_stateful_styles_and_patch_stay_at_or_below_96_bytes() {
        let mod_size = core::mem::size_of::<Modifier>();
        let stateful_size = core::mem::size_of::<StatefulStyles>();
        let patch_size = core::mem::size_of::<CompactInteractionPatch>();
        assert!(
            mod_size <= 96,
            "Modifier must stay <= 96 bytes on stack, got {mod_size}"
        );
        assert!(
            stateful_size <= 96,
            "StatefulStyles must stay <= 96 bytes in ECS archetype, got {stateful_size}"
        );
        assert!(
            patch_size <= 96,
            "CompactInteractionPatch must stay <= 96 bytes, got {patch_size}"
        );
    }

    #[test]
    fn hot_modifier_properties_allocate_zero_rare_box() {
        let m = Modifier::new()
            .width(120.0)
            .height(40.0)
            .row()
            .center()
            .pad(12.0)
            .gap(8.0)
            .flex_grow(1.0)
            .bg(Color::srgb(0.2, 0.3, 0.4))
            .contour(ShapeContour::SlantedParallelogram {
                skew_tan: 0.25,
                radius_px: 6.0,
            });
        assert!(
            m.rare.is_none(),
            "hot layout/bg/contour modifier must not heap-allocate ModifierRare"
        );
        let node = m.build_node();
        assert_eq!(node.width, Val::Px(120.0));
        assert_eq!(node.height, Val::Px(40.0));
        assert_eq!(node.flex_direction, FlexDirection::Row);
        assert_eq!(node.justify_content, JustifyContent::Center);
        assert_eq!(node.align_items, AlignItems::Center);
        assert_eq!(node.padding, UiRect::all(Val::Px(12.0)));
        assert_eq!(node.row_gap, Val::Px(8.0));
        assert_eq!(node.column_gap, Val::Px(8.0));
    }

    #[test]
    fn absolute_inset_leaves_unset_edges_as_auto() {
        let top_left = Modifier::new().absolute().left(16.0).top(16.0).build_node();
        assert_eq!(top_left.position_type, PositionType::Absolute);
        assert_eq!(top_left.left, Val::Px(16.0));
        assert_eq!(top_left.top, Val::Px(16.0));
        assert_eq!(top_left.right, Val::Auto);
        assert_eq!(top_left.bottom, Val::Auto);

        let bottom_left = Modifier::new()
            .absolute()
            .left(16.0)
            .bottom(16.0)
            .build_node();
        assert_eq!(bottom_left.left, Val::Px(16.0));
        assert_eq!(bottom_left.bottom, Val::Px(16.0));
        assert_eq!(bottom_left.top, Val::Auto);
        assert_eq!(bottom_left.right, Val::Auto);

        let explicit_zero = Modifier::new().absolute().right(0.0).top(0.0).build_node();
        assert_eq!(explicit_zero.right, Val::Px(0.0));
        assert_eq!(explicit_zero.top, Val::Px(0.0));
        assert_eq!(explicit_zero.left, Val::Auto);
        assert_eq!(explicit_zero.bottom, Val::Auto);

        let mut existing = Node {
            right: Val::Px(24.0),
            ..default()
        };
        Modifier::new()
            .left(16.0)
            .top(16.0)
            .merge_node_into(&mut existing);
        assert_eq!(existing.left, Val::Px(16.0));
        assert_eq!(existing.top, Val::Px(16.0));
        assert_eq!(existing.right, Val::Px(24.0));
        assert_eq!(existing.bottom, Val::Auto);
    }
}
