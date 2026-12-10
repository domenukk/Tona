//! Universal themed surfaces (`Surface`), semantic typography (`Heading`, `BodyText`,
//! `NumericReadout`), and modern multi-variant buttons (`UiButton`, `IconButton`).

use alloc::{borrow::Cow, sync::Arc};

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{ButtonVariant, TextRole};

use crate::{
    Button, Interaction,
    accessibility::{A11yNode, A11yRole},
    animations::{AnimatedNumber, InteractionSpring},
    environment::VutEnvironment,
    focus::{FocusActivate, FocusManager, next_auto_tab_index},
    style::{HasModifier, Modifier},
    surfaces::SubtreeOpacity,
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemeScope, ThemedStyle, UiDisabled},
    touch::TouchTargetMinimum,
    widget::{Widget, WidgetTuple},
};

/// Universal themed container supporting flat tonal cards, layered shadows, frosted/liquid glass,
/// sunken SDF inset wells, and hierarchical [`ThemeScope`] overrides.
#[derive(Debug)]
pub struct Surface<C: WidgetTuple = ()> {
    /// Style modifier.
    pub modifier: Modifier,
    /// Multi-slot semantic style.
    pub style: ThemedStyle,
    /// Optional real-time frosted/liquid glass overlay.
    #[cfg(feature = "glass")]
    pub glass: Option<crate::surfaces::GlassSurface>,
    /// Optional SDF inset inner shadow.
    #[cfg(feature = "glass")]
    pub inset_well: bool,
    /// Optional subtree theme scope override.
    pub scope: Option<ThemeScope>,
    /// Optional group opacity (`0.0..=1.0`).
    pub group_opacity: Option<f32>,
    /// Child widgets.
    pub children: C,
}

impl Default for Surface<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl Surface<()> {
    /// Neutral flat tonal surface container.
    #[must_use]
    pub fn new() -> Self {
        Self::card(1)
    }

    /// Elevated tonal card (`elevation: 0..=5`) with dual contact+ambient `BoxShadow`.
    #[must_use]
    pub fn card(elevation: u8) -> Self {
        let modifier = Modifier::new()
            .column()
            .pad(Val::Rem(1.0))
            .row_gap(Val::Rem(0.6));
        Self {
            modifier,
            style: ThemedStyle::card(elevation),
            #[cfg(feature = "glass")]
            glass: None,
            #[cfg(feature = "glass")]
            inset_well: false,
            scope: None,
            group_opacity: None,
            children: (),
        }
    }

    /// Real-time frosted acrylic glass container over 2D or 3D content.
    #[must_use]
    pub fn glass(elevation: u8) -> Self {
        let mut s = Self::card(elevation);
        s.style = ThemedStyle::glass(elevation);
        #[cfg(feature = "glass")]
        {
            s.glass = Some(crate::surfaces::GlassSurface::frosted(elevation));
        }
        s
    }

    /// Real-time frosted glass container with an independent per-panel blur radius (`blur_px`),
    /// resolved via hardware trilinear mip interpolation so fine pills and deep modals coexist.
    #[must_use]
    pub fn glass_blur(elevation: u8, blur_px: f32) -> Self {
        let mut s = Self::card(elevation);
        s.style = ThemedStyle::glass(elevation);
        #[cfg(feature = "glass")]
        {
            s.glass = Some(crate::surfaces::GlassSurface::frosted_with_blur(
                elevation, blur_px,
            ));
        }
        #[cfg(not(feature = "glass"))]
        tracing::trace!("glass feature disabled; ignoring glass_blur radius {blur_px}");
        s
    }

    /// Real-time liquid-glass container with bevel lens refraction and specular rim.
    #[must_use]
    pub fn liquid(blur_px: f32, refraction: f32) -> Self {
        let mut s = Self::card(3);
        s.style = ThemedStyle::glass(3);
        #[cfg(feature = "glass")]
        {
            s.glass = Some(crate::surfaces::GlassSurface::liquid(blur_px, refraction));
        }
        #[cfg(not(feature = "glass"))]
        tracing::trace!(
            "glass feature disabled; ignoring liquid glass parameters blur_px={blur_px}, refraction={refraction}"
        );
        s
    }

    /// Recessed sunken container with analytical SDF inner shadow.
    #[must_use]
    pub fn sunken() -> Self {
        let mut s = Self::card(0);
        s.style = ThemedStyle {
            surface: Some(SurfaceRole::Sunken),
            border: Some(BorderRole::OutlineSubtle),
            radius: Some(RadiusRole::Md),
            ..default()
        };
        #[cfg(feature = "glass")]
        {
            s.inset_well = true;
        }
        s
    }

    /// Deep architectural matte container (no backdrop blur) tailored for stylized, neon,
    /// retro, or high-contrast foreground content where translucent glass would clash visually.
    #[must_use]
    pub fn matte(elevation: u8) -> Self {
        let mut s = Self::card(elevation);
        s.style = ThemedStyle {
            surface: Some(if elevation >= 2 {
                SurfaceRole::ContainerHigh
            } else {
                SurfaceRole::Container
            }),
            border: Some(BorderRole::OutlineSubtle),
            radius: Some(RadiusRole::Lg),
            elevation: (elevation > 0).then_some(elevation),
            ..default()
        };
        s
    }

    /// Analytical 2D `SDF` contoured & stylized container driven directly by a [`vut_core::StylizedSurfaceSpec`].
    ///
    /// Automatically strips rectangular borders/shadows and applies contour + offset-shadow
    /// safe content padding so child headings and labels stay optically centered.
    #[must_use]
    pub fn styled(spec: vut_core::StylizedSurfaceSpec) -> Self {
        let mut s = Self::card(0);
        s.style = ThemedStyle {
            force_borderless: true,
            ..default()
        };
        s.modifier = s.modifier.skin(spec);
        s
    }
}

impl<C: WidgetTuple> Surface<C> {
    /// Attaches child widgets.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Surface<C2> {
        Surface {
            modifier: self.modifier,
            style: self.style,
            #[cfg(feature = "glass")]
            glass: self.glass,
            #[cfg(feature = "glass")]
            inset_well: self.inset_well,
            scope: self.scope,
            group_opacity: self.group_opacity,
            children,
        }
    }

    /// Scopes this container and all descendants to a registered theme preset ID.
    #[must_use]
    pub fn theme_scope(mut self, preset_id: impl Into<String>) -> Self {
        self.scope = Some(ThemeScope::Preset(preset_id.into()));
        self
    }

    /// Sets radius token role.
    #[must_use]
    pub const fn radius_role(mut self, role: RadiusRole) -> Self {
        self.style.radius = Some(role);
        self
    }

    /// Sets elevation level (`0..=5`).
    #[must_use]
    pub const fn elevation(mut self, level: u8) -> Self {
        self.style.elevation = Some(level);
        self
    }

    /// Sets group opacity (`0.0..=1.0`).
    #[must_use]
    pub const fn opacity(mut self, alpha: f32) -> Self {
        self.group_opacity = Some(alpha);
        self
    }
}

impl<C: WidgetTuple> HasModifier for Surface<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for Surface<C> {
    fn spawn(mut self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let has_skin = self.modifier.skin_spec().is_some();
        #[cfg(feature = "glass")]
        let has_glass_bg = self.modifier.has_glass_bg();
        #[cfg(not(feature = "glass"))]
        let has_glass_bg = false;
        let contoured = self.modifier.has_non_rect_contour();
        let fallback_surface_role = self.style.surface.unwrap_or(SurfaceRole::Container);
        let modifier_contour = self.modifier.effective_contour();
        if contoured {
            self.style.surface = None;
            self.style.border = None;
            self.style.elevation = None;
            self.style.force_borderless = true;
        } else if self.modifier.bg_color().is_some() || has_skin || has_glass_bg {
            // Preserve explicit `.bg(...)` overrides against `sync_themed_styles_system`.
            self.style.surface = None;
        }
        let base_node = if contoured {
            Node {
                justify_content: JustifyContent::Center,
                ..default()
            }
        } else {
            Node::default()
        };
        let mut cmd = parent.spawn((base_node, self.style));
        self.modifier.apply(&mut cmd);
        if let Some(c) = modifier_contour.filter(|c| !matches!(c, vut_core::ShapeContour::Rect)) {
            let [cl, cr, ct, cb] = c.safe_content_padding(56.0);
            cmd.entry::<Node>().and_modify(move |mut n| {
                if n.row_gap == Val::Rem(0.6) {
                    n.row_gap = Val::Px(4.0);
                }
                ensure_min_px_pad(&mut n.padding.left, cl + 8.0);
                ensure_min_px_pad(&mut n.padding.right, cr + 8.0);
                ensure_min_px_pad(&mut n.padding.top, ct);
                ensure_min_px_pad(&mut n.padding.bottom, cb);
            });
        }
        if contoured && !has_skin {
            cmd.entry::<crate::surfaces::ContourSurface>()
                .and_modify(move |mut surf| {
                    surf.surface_role = fallback_surface_role;
                });
        }
        #[cfg(feature = "glass")]
        if let Some(mut glass) = self.glass
            && !has_skin
            && !has_glass_bg
        {
            if glass.contour.is_none() {
                glass.contour =
                    modifier_contour.filter(|c| !matches!(c, vut_core::ShapeContour::Rect));
            }
            if let Some(c) = glass.contour {
                cmd.remove::<crate::surfaces::ContourSurface>();
                cmd.insert(crate::surfaces::ContourHitMask::new(c));
            }
            cmd.insert(glass);
        }
        #[cfg(feature = "glass")]
        if self.inset_well && !contoured {
            cmd.insert(crate::surfaces::InsetShadowSurface::default());
        }
        if let Some(scope) = self.scope {
            cmd.insert(scope);
        }
        if let Some(op) = self.group_opacity {
            cmd.insert(SubtreeOpacity(op));
        }
        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });
        cmd.id()
    }
}

/// Semantic heading text widget (`TextRole::Headline` by default, `A11yRole::Heading`).
#[derive(Debug)]
pub struct Heading {
    /// Text content (borrows static literals with zero heap allocation).
    pub text: Cow<'static, str>,
    /// Typography scale role.
    pub role: TextRole,
    /// Ink color role.
    pub ink: InkRole,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Heading {
    /// Creates a headline widget.
    #[must_use]
    pub fn new(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            text: text.into(),
            role: TextRole::Headline,
            ink: InkRole::OnSurface,
            modifier: Modifier::new(),
        }
    }

    /// Large display title variant.
    #[must_use]
    pub fn display(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            role: TextRole::DisplayMd,
            ..Self::new(text)
        }
    }

    /// Card/section title variant.
    #[must_use]
    pub fn title(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            role: TextRole::Title,
            ..Self::new(text)
        }
    }

    /// Overrides the semantic ink color role (e.g., `InkRole::OnSurface` over vivid glass).
    #[must_use]
    pub const fn ink(mut self, ink: InkRole) -> Self {
        self.ink = ink;
        self
    }
}

impl HasModifier for Heading {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for Heading {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Text::new(self.text.as_ref()),
            ThemedStyle::text(self.role, self.ink),
            A11yNode::new(A11yRole::Heading).label(self.text.into_owned()),
        ));
        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// Semantic body/muted/caption copy widget bound to [`TextRole`] and [`InkRole`].
#[derive(Debug)]
pub struct BodyText {
    /// Text content (borrows static literals with zero heap allocation).
    pub text: Cow<'static, str>,
    /// Typography role.
    pub role: TextRole,
    /// Ink color role.
    pub ink: InkRole,
    /// Style modifier.
    pub modifier: Modifier,
}

impl BodyText {
    /// Standard body copy.
    #[must_use]
    pub fn new(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            text: text.into(),
            role: TextRole::Body,
            ink: InkRole::OnSurface,
            modifier: Modifier::new(),
        }
    }

    /// Muted secondary helper/subtitle copy.
    #[must_use]
    pub fn muted(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            role: TextRole::BodySm,
            ink: InkRole::OnSurfaceMuted,
            ..Self::new(text)
        }
    }

    /// Compact caption / metadata text.
    #[must_use]
    pub fn caption(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            role: TextRole::Caption,
            ink: InkRole::OnSurfaceSubtle,
            ..Self::new(text)
        }
    }

    /// Monospace code / telemetry text.
    #[must_use]
    pub fn code(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            role: TextRole::Code,
            ink: InkRole::OnSurface,
            ..Self::new(text)
        }
    }

    /// Overrides the semantic ink color role (e.g., `InkRole::OnSurface` for captions over bright glass).
    #[must_use]
    pub const fn ink(mut self, ink: InkRole) -> Self {
        self.ink = ink;
        self
    }
}

impl HasModifier for BodyText {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for BodyText {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Text::new(self.text.into_owned()),
            ThemedStyle::text(self.role, self.ink),
        ));
        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// Locked-width tabular numeric readout (optionally spring-animated via [`AnimatedNumber`]).
#[derive(Debug)]
pub struct NumericReadout {
    /// Initial numeric value.
    pub value: f32,
    /// Prefix (e.g., `"$"`).
    pub prefix: String,
    /// Suffix (e.g., `" km/h"`).
    pub suffix: String,
    /// Decimal digits (`0..=4`).
    pub decimals: u8,
    /// Large HUD display vs. standard tabular counter.
    pub large: bool,
    /// Style modifier.
    pub modifier: Modifier,
}

impl NumericReadout {
    /// Creates a tabular numeric counter starting at `value`.
    #[must_use]
    pub const fn new(value: f32) -> Self {
        Self {
            value,
            prefix: String::new(),
            suffix: String::new(),
            decimals: 0,
            large: false,
            modifier: Modifier::new(),
        }
    }

    /// Large hero HUD counter (e.g., speedometer, cash, score).
    #[must_use]
    pub fn hero(value: f32) -> Self {
        Self {
            large: true,
            ..Self::new(value)
        }
    }

    /// Adds a prefix string.
    #[must_use]
    pub fn prefix(mut self, p: impl Into<String>) -> Self {
        self.prefix = p.into();
        self
    }

    /// Adds a suffix string.
    #[must_use]
    pub fn suffix(mut self, s: impl Into<String>) -> Self {
        self.suffix = s.into();
        self
    }

    /// Sets decimal precision (`0..=4`).
    #[must_use]
    pub const fn decimals(mut self, d: u8) -> Self {
        self.decimals = d;
        self
    }
}

impl HasModifier for NumericReadout {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for NumericReadout {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut anim = AnimatedNumber::new(self.value);
        anim.prefix.clone_from(&self.prefix);
        anim.suffix.clone_from(&self.suffix);
        anim.decimals = self.decimals;
        let prec = usize::from(self.decimals.min(4));
        let init_text = format!("{}{:.prec$}{}", self.prefix, self.value, self.suffix);
        anim.last_rendered.clone_from(&init_text);
        let role = if self.large {
            TextRole::NumericLg
        } else {
            TextRole::Numeric
        };
        let mut cmd = parent.spawn((
            Text::new(init_text.clone()),
            ThemedStyle::text(role, InkRole::OnSurface),
            anim,
            A11yNode::new(A11yRole::StaticText)
                .label(init_text.clone())
                .value(init_text),
        ));
        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// Runtime state attached to [`UiButton`] and [`IconButton`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct UiButtonState {
    /// Total activation count (click, Enter, Space, gamepad `South`, or AccessKit `Click`).
    pub click_count: u64,
    /// Visual style variant.
    pub variant: ButtonVariant,
}

type ClickCallback = Arc<dyn Fn(&mut Commands<'_, '_>) + Send + Sync>;

/// Modern multi-variant button with selectable silhouette, spring feedback, and AccessKit `Click`.
///
/// Supports `Solid`, `Soft`, `Ghost`, `Outline`, `Glass`, `Tactile`, and `Danger` variants,
/// [`vut_core::ButtonShape`] (`Rounded`, `Pill`, `Squircle`), non-destructive state layers,
/// and `48 dp` touch minimums.
pub struct UiButton {
    /// Visible label text (borrows static literals with zero heap allocation).
    pub label: Cow<'static, str>,
    /// Button style variant.
    pub variant: ButtonVariant,
    /// Geometric corner silhouette (`Rounded`, `Pill`, `Squircle`).
    pub shape: vut_core::ButtonShape,
    /// Disabled flag.
    pub disabled: bool,
    /// Optional click handler closure.
    pub on_click: Option<ClickCallback>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl core::fmt::Debug for UiButton {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UiButton")
            .field("label", &self.label)
            .field("variant", &self.variant)
            .field("shape", &self.shape)
            .field("disabled", &self.disabled)
            .finish_non_exhaustive()
    }
}

impl UiButton {
    /// Soft tonal button (default).
    #[must_use]
    pub fn new(label: impl Into<Cow<'static, str>>) -> Self {
        Self::with_variant(label, ButtonVariant::Soft)
    }

    /// Filled primary CTA button.
    #[must_use]
    pub fn solid(label: impl Into<Cow<'static, str>>) -> Self {
        Self::with_variant(label, ButtonVariant::Solid)
    }

    /// Soft tonal button.
    #[must_use]
    pub fn soft(label: impl Into<Cow<'static, str>>) -> Self {
        Self::with_variant(label, ButtonVariant::Soft)
    }

    /// Borderless transparent ghost button.
    #[must_use]
    pub fn ghost(label: impl Into<Cow<'static, str>>) -> Self {
        Self::with_variant(label, ButtonVariant::Ghost)
    }

    /// Outlined secondary button.
    #[must_use]
    pub fn outline(label: impl Into<Cow<'static, str>>) -> Self {
        Self::with_variant(label, ButtonVariant::Outline)
    }

    /// Translucent frosted/liquid glass button with overhead bevel catchlight.
    #[must_use]
    pub fn glass(label: impl Into<Cow<'static, str>>) -> Self {
        Self::with_variant(label, ButtonVariant::Glass)
    }

    /// Light-skeuomorphic elevated tactile button with subtle specular top edge & contact shadow.
    #[must_use]
    pub fn tactile(label: impl Into<Cow<'static, str>>) -> Self {
        Self::with_variant(label, ButtonVariant::Tactile)
    }

    /// Destructive danger button.
    #[must_use]
    pub fn danger(label: impl Into<Cow<'static, str>>) -> Self {
        Self::with_variant(label, ButtonVariant::Danger)
    }

    fn with_variant(label: impl Into<Cow<'static, str>>, variant: ButtonVariant) -> Self {
        Self {
            label: label.into(),
            variant,
            shape: vut_core::ButtonShape::Rounded,
            disabled: false,
            on_click: None,
            modifier: Modifier::new(),
        }
    }

    /// Sets the button corner silhouette (`Rounded`, `Pill`, or `Squircle`).
    #[must_use]
    pub const fn shape(mut self, shape: vut_core::ButtonShape) -> Self {
        self.shape = shape;
        self
    }

    /// Uses a full capsule / stadium pill silhouette (`RadiusRole::Full`).
    #[must_use]
    pub const fn pill(mut self) -> Self {
        self.shape = vut_core::ButtonShape::Pill;
        self
    }

    /// Uses a soft sculptural squircle silhouette (`RadiusRole::Lg`).
    #[must_use]
    pub const fn squircle(mut self) -> Self {
        self.shape = vut_core::ButtonShape::Squircle;
        self
    }

    /// Marks the button disabled.
    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Registers an inline activation handler (invoked on pointer click, keyboard, gamepad, & a11y).
    #[must_use]
    pub fn on_click(mut self, f: impl Fn(&mut Commands<'_, '_>) + Send + Sync + 'static) -> Self {
        self.on_click = Some(Arc::new(f));
        self
    }
}

impl HasModifier for UiButton {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

const fn button_variant_roles(
    variant: ButtonVariant,
) -> (SurfaceRole, BorderRole, InkRole, Option<u8>) {
    match variant {
        ButtonVariant::Solid => (
            SurfaceRole::Primary,
            BorderRole::None,
            InkRole::OnPrimary,
            Some(1),
        ),
        ButtonVariant::Soft => (
            SurfaceRole::ContainerHigh,
            BorderRole::None,
            InkRole::OnSurface,
            None,
        ),
        ButtonVariant::Ghost => (
            SurfaceRole::Transparent,
            BorderRole::None,
            InkRole::OnSurface,
            None,
        ),
        ButtonVariant::Outline => (
            SurfaceRole::Transparent,
            BorderRole::Outline,
            InkRole::OnSurface,
            None,
        ),
        ButtonVariant::Glass => (
            SurfaceRole::Glass,
            BorderRole::SpecularRim,
            InkRole::OnSurface,
            Some(2),
        ),
        ButtonVariant::Tactile => (
            SurfaceRole::ContainerHigh,
            BorderRole::SpecularRim,
            InkRole::OnSurface,
            Some(2),
        ),
        ButtonVariant::Danger => (
            SurfaceRole::Danger,
            BorderRole::None,
            InkRole::OnDanger,
            Some(1),
        ),
    }
}

const fn button_shape_radius(shape: vut_core::ButtonShape) -> RadiusRole {
    match shape {
        vut_core::ButtonShape::Rounded => RadiusRole::Md,
        vut_core::ButtonShape::Pill => RadiusRole::Full,
        vut_core::ButtonShape::Squircle => RadiusRole::Lg,
        vut_core::ButtonShape::Contour(_) => RadiusRole::None,
    }
}

fn attach_ui_button_observers(
    cmd: &mut EntityCommands<'_>,
    entity: Entity,
    on_click: Option<ClickCallback>,
) {
    let cb_click = on_click.clone();
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut q: Query<'_, '_, (&mut UiButtonState, &UiDisabled)>,
              focus_mgr: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            trigger.propagate(false);
            if let Ok((mut st, dis)) = q.get_mut(entity)
                && !dis.0
            {
                st.click_count = st.click_count.saturating_add(1);
                if let Some(mut fm) = focus_mgr {
                    crate::focus::set_focus_from_pointer(&mut fm, &mut commands, entity);
                }
                if let Some(ref cb) = cb_click {
                    cb(&mut commands);
                }
            }
        },
    );

    let cb_act = on_click;
    cmd.observe(
        move |_: On<'_, '_, FocusActivate>,
              mut q: Query<'_, '_, (&mut UiButtonState, &UiDisabled)>,
              mut commands: Commands<'_, '_>| {
            if let Ok((mut st, dis)) = q.get_mut(entity)
                && !dis.0
            {
                st.click_count = st.click_count.saturating_add(1);
                if let Some(ref cb) = cb_act {
                    cb(&mut commands);
                }
            }
        },
    );
}

#[inline]
fn ensure_min_px_pad(slot: &mut Val, min_px: f32) {
    if min_px <= 0.5 {
        return;
    }
    let approx = match *slot {
        Val::Px(v) => v,
        Val::Rem(r) => r * 16.0,
        Val::Auto => 0.0,
        _ => return,
    };
    if approx < min_px {
        *slot = Val::Px(min_px);
    }
}

impl Widget for UiButton {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let (surface, border, ink, elev) = button_variant_roles(self.variant);
        let skin_opt = self.modifier.skin_spec().cloned();
        let non_rect_shape = matches!(self.shape, vut_core::ButtonShape::Contour(c) if !matches!(c, vut_core::ShapeContour::Rect))
            || self.modifier.has_non_rect_contour();
        let effective_border = if matches!(self.variant, ButtonVariant::Glass) && !non_rect_shape {
            BorderRole::Outline
        } else {
            border
        };

        let mut cmd = parent.spawn((
            Node {
                min_height: Val::Px(36.0),
                padding: UiRect::axes(Val::Rem(1.0), Val::Rem(0.45)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Rem(0.4),
                ..default()
            },
            Button,
            Interaction::None,
            UiButtonState {
                click_count: 0,
                variant: self.variant,
            },
            UiDisabled(self.disabled),
            TouchTargetMinimum {
                pointer_min: Vec2::new(64.0, 36.0),
                touch_min: Vec2::new(64.0, 48.0),
            },
            ThemedStyle {
                surface: Some(if matches!(self.variant, ButtonVariant::Glass) {
                    SurfaceRole::ContainerHigh
                } else {
                    surface
                }),
                border: Some(effective_border),
                radius: Some(button_shape_radius(self.shape)),
                elevation: if non_rect_shape { None } else { elev },
                interactive_state_layer: true,
                force_borderless: non_rect_shape
                    || matches!(
                        self.variant,
                        ButtonVariant::Solid
                            | ButtonVariant::Soft
                            | ButtonVariant::Ghost
                            | ButtonVariant::Danger
                    ),
                ..default()
            },
            A11yNode::new(A11yRole::Button)
                .label(self.label.as_ref())
                .disabled(self.disabled),
            next_auto_tab_index(),
            InteractionSpring::default(),
            bevy::window::CursorIcon::System(bevy::window::SystemCursorIcon::Pointer),
        ));
        #[cfg(feature = "glass")]
        if matches!(self.variant, ButtonVariant::Glass) {
            let mut glass = crate::surfaces::GlassSurface {
                elevation: 2,
                spec: None,
                rim: Some(vut_core::RimGradientToken {
                    angle_deg: 135.0,
                    start: vut_core::RgbaColor::new(1.0, 1.0, 1.0, 0.80),
                    end: vut_core::RgbaColor::new(0.70, 0.88, 1.0, 0.38),
                    width_px: 1.4,
                }),
                opacity: 1.0,
                inherit_theme_tint: true,
                contour: None,
                opacity_ramp: vut_core::GlassOpacityRamp::None,
            };
            if let vut_core::ButtonShape::Contour(c) = self.shape {
                glass.contour = Some(c);
            } else if let Some(c) = self.modifier.contour_value() {
                glass.contour = Some(c);
            }
            cmd.insert(glass);
        } else if let vut_core::ButtonShape::Contour(c) = self.shape
            && skin_opt.is_none()
            && self.modifier.contour_value().is_none()
        {
            cmd.insert(crate::surfaces::ContourSurface::from_contour(c).with_surface_role(surface));
        }
        #[cfg(not(feature = "glass"))]
        if let vut_core::ButtonShape::Contour(c) = self.shape
            && skin_opt.is_none()
            && self.modifier.contour_value().is_none()
        {
            cmd.insert(crate::surfaces::ContourSurface::from_contour(c).with_surface_role(surface));
        }

        self.modifier.apply(&mut cmd);
        let entity = cmd.id();

        cmd.with_children(|p| {
            if let Some(skin) = skin_opt {
                let (resolved, needs_shadow) =
                    skin.contrasting_ink(vut_core::RgbaColor::new(0.12, 0.14, 0.20, 1.0), 4.8);
                let mut txt_cmd = p.spawn((
                    Text::new(self.label.into_owned()),
                    TextColor(Color::srgba(resolved.r, resolved.g, resolved.b, resolved.a)),
                    ThemedStyle {
                        text_role: Some(TextRole::Label),
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
                if needs_shadow || skin.gradient.enabled {
                    let is_light_ink = vut_core::color::relative_luminance(resolved) > 0.4;
                    txt_cmd.insert(TextShadow {
                        offset: Vec2::new(0.0, 1.0),
                        color: if is_light_ink {
                            Color::srgba(0.0, 0.0, 0.0, 0.52)
                        } else {
                            Color::srgba(1.0, 1.0, 1.0, 0.28)
                        },
                    });
                }
            } else {
                p.spawn((
                    Text::new(self.label.into_owned()),
                    ThemedStyle::text(TextRole::Label, ink),
                    Pickable::IGNORE,
                ));
            }
        });

        attach_ui_button_observers(&mut cmd, entity, self.on_click);

        entity
    }
}

/// Compact borderless monochrome-by-default icon button expanding to `48x48 dp` on touch devices.
pub struct IconButton {
    /// Short glyph/symbol text.
    pub glyph: String,
    /// Mandatory screen-reader accessible label (`aria-label`).
    pub aria_label: String,
    /// Optional click handler.
    pub on_click: Option<ClickCallback>,
    /// Style modifier.
    pub modifier: Modifier,
}

impl core::fmt::Debug for IconButton {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("IconButton")
            .field("glyph", &self.glyph)
            .field("aria_label", &self.aria_label)
            .finish_non_exhaustive()
    }
}

impl IconButton {
    /// Creates an accessible icon button with `glyph` and screen-reader `aria_label`.
    #[must_use]
    pub fn new(glyph: impl Into<String>, aria_label: impl Into<String>) -> Self {
        Self {
            glyph: glyph.into(),
            aria_label: aria_label.into(),
            on_click: None,
            modifier: Modifier::new(),
        }
    }

    /// Creates an accessible vector icon button from a strongly-typed [`vut_core::IconGlyph`].
    #[must_use]
    pub fn vector(icon: vut_core::IconGlyph, aria_label: impl Into<String>) -> Self {
        let code = match icon {
            vut_core::IconGlyph::Plus => "+",
            vut_core::IconGlyph::Minus => "-",
            vut_core::IconGlyph::Close => "x",
            vut_core::IconGlyph::Check => "check",
            vut_core::IconGlyph::Search => "search",
            vut_core::IconGlyph::Sliders => "sliders",
            vut_core::IconGlyph::Sun => "sun",
            vut_core::IconGlyph::Moon => "moon",
            vut_core::IconGlyph::Home => "home",
            vut_core::IconGlyph::Grid => "grid",
            vut_core::IconGlyph::Layers => "layers",
            vut_core::IconGlyph::ChevronLeft => "<",
            vut_core::IconGlyph::ChevronRight => ">",
            vut_core::IconGlyph::ChevronUp => "^",
            vut_core::IconGlyph::ChevronDown => "v",
            vut_core::IconGlyph::Dot => ".",
        };
        Self::new(code, aria_label)
    }

    /// Registers click/activate callback.
    #[must_use]
    pub fn on_click(mut self, f: impl Fn(&mut Commands<'_, '_>) + Send + Sync + 'static) -> Self {
        self.on_click = Some(Arc::new(f));
        self
    }
}

impl HasModifier for IconButton {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn map_icon_button_glyph(glyph: &str) -> Option<vut_core::IconGlyph> {
    match glyph.trim() {
        "+" => Some(vut_core::IconGlyph::Plus),
        "-" => Some(vut_core::IconGlyph::Minus),
        "x" | "X" | "×" => Some(vut_core::IconGlyph::Close),
        "check" => Some(vut_core::IconGlyph::Check),
        "?" | "search" => Some(vut_core::IconGlyph::Search),
        "sliders" => Some(vut_core::IconGlyph::Sliders),
        "sun" => Some(vut_core::IconGlyph::Sun),
        "moon" => Some(vut_core::IconGlyph::Moon),
        "home" => Some(vut_core::IconGlyph::Home),
        "grid" => Some(vut_core::IconGlyph::Grid),
        "layers" => Some(vut_core::IconGlyph::Layers),
        "<" => Some(vut_core::IconGlyph::ChevronLeft),
        ">" => Some(vut_core::IconGlyph::ChevronRight),
        "^" => Some(vut_core::IconGlyph::ChevronUp),
        "v" => Some(vut_core::IconGlyph::ChevronDown),
        "." => Some(vut_core::IconGlyph::Dot),
        _ => None,
    }
}

fn attach_icon_button_observers(
    cmd: &mut EntityCommands<'_>,
    entity: Entity,
    on_click: Option<ClickCallback>,
) {
    let cb1 = on_click.clone();
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut q: Query<'_, '_, (&mut UiButtonState, Option<&UiDisabled>)>,
              focus_mgr: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            trigger.propagate(false);
            if let Ok((mut st, dis)) = q.get_mut(entity) {
                if dis.is_some_and(|d| d.0) {
                    return;
                }
                st.click_count = st.click_count.saturating_add(1);
                if let Some(mut fm) = focus_mgr {
                    crate::focus::set_focus_from_pointer(&mut fm, &mut commands, entity);
                }
                if let Some(ref cb) = cb1 {
                    cb(&mut commands);
                }
            }
        },
    );
    let cb2 = on_click;
    cmd.observe(
        move |_: On<'_, '_, FocusActivate>,
              mut q: Query<'_, '_, (&mut UiButtonState, Option<&UiDisabled>)>,
              mut commands: Commands<'_, '_>| {
            if let Ok((mut st, dis)) = q.get_mut(entity) {
                if dis.is_some_and(|d| d.0) {
                    return;
                }
                st.click_count = st.click_count.saturating_add(1);
                if let Some(ref cb) = cb2 {
                    cb(&mut commands);
                }
            }
        },
    );
}

impl Widget for IconButton {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                min_width: Val::Px(34.0),
                min_height: Val::Px(34.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            Button,
            Interaction::None,
            UiButtonState {
                click_count: 0,
                variant: ButtonVariant::Ghost,
            },
            UiDisabled(false),
            TouchTargetMinimum {
                pointer_min: Vec2::splat(34.0),
                touch_min: Vec2::splat(48.0),
            },
            ThemedStyle {
                surface: Some(SurfaceRole::ContainerHigh),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Full),
                interactive_state_layer: true,
                ..default()
            },
            A11yNode::new(A11yRole::Button).label(self.aria_label),
            next_auto_tab_index(),
            InteractionSpring::default(),
        ));
        self.modifier.apply(&mut cmd);
        let entity = cmd.id();
        let mapped_icon = map_icon_button_glyph(&self.glyph);
        cmd.with_children(|p| {
            if let Some(icon) = mapped_icon {
                p.spawn((
                    Node {
                        width: Val::Px(15.0),
                        height: Val::Px(15.0),
                        ..default()
                    },
                    crate::surfaces::VutIconSurface {
                        glyph: Some(icon),
                        ink: InkRole::OnSurface,
                        color_override: None,
                        stroke: 0.125,
                        mirror_in_rtl: true,
                        opacity: 1.0,
                    },
                    Pickable::IGNORE,
                ));
            } else {
                p.spawn((
                    Text::new(self.glyph),
                    ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                    Pickable::IGNORE,
                ));
            }
        });
        attach_icon_button_observers(&mut cmd, entity, self.on_click);
        entity
    }
}
