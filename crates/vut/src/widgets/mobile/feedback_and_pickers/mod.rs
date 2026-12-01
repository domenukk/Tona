//! Feedback primitives: [`Spinner`], [`Avatar`], and [`EmptyState`].

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut_core::{A11yRole, IconGlyph, TextRole};

use crate::{
    accessibility::{A11yNode, A11yPreferencesRes},
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    surfaces::VutIconSurface,
    theme::{InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    widget::{Widget, WidgetTuple},
};

/// Visual style for [`Spinner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpinnerKind {
    /// Indeterminate circular arc spinner.
    #[default]
    Circular,
    /// Indeterminate sliding linear progress track.
    Linear,
}

/// Live animation state for [`Spinner`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SpinnerState {
    /// Spinner geometry kind.
    pub kind: SpinnerKind,
    /// Animation phase in `0.0..1.0`.
    pub phase: f32,
    /// `true` while spinner is actively animating.
    pub active: bool,
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SpinnerIndicatorPart;

/// Indeterminate loading spinner (`Circular` or `Linear`, respects `prefers-reduced-motion`).
#[derive(Debug)]
pub struct Spinner {
    /// Spinner style.
    pub kind: SpinnerKind,
    /// Accessible loading description.
    pub label: String,
    /// Diameter (for `Circular`) or width (for `Linear`) in logical px.
    pub size_px: f32,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Default for Spinner {
    fn default() -> Self {
        Self::circular()
    }
}

impl Spinner {
    /// Creates a circular indeterminate spinner.
    #[must_use]
    pub fn circular() -> Self {
        Self {
            kind: SpinnerKind::Circular,
            label: "Loading".to_owned(),
            size_px: 28.0,
            modifier: Modifier::new(),
        }
    }

    /// Creates a linear indeterminate progress bar.
    #[must_use]
    pub fn linear() -> Self {
        Self {
            kind: SpinnerKind::Linear,
            label: "Loading".to_owned(),
            size_px: 180.0,
            modifier: Modifier::new(),
        }
    }

    /// Sets accessible loading label.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Sets diameter (circular) or width (linear) in logical px.
    #[must_use]
    pub const fn size(mut self, size_px: f32) -> Self {
        self.size_px = size_px.max(12.0);
        self
    }
}

impl HasModifier for Spinner {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for Spinner {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let state = SpinnerState {
            kind: self.kind,
            phase: 0.0,
            active: true,
        };
        let mut cmd = match self.kind {
            SpinnerKind::Circular => parent.spawn((
                Node {
                    width: Val::Px(self.size_px),
                    height: Val::Px(self.size_px),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                state,
                A11yNode::new(A11yRole::ProgressBar).label(self.label),
            )),
            SpinnerKind::Linear => parent.spawn((
                Node {
                    width: Val::Px(self.size_px),
                    height: Val::Px(4.0),
                    overflow: Overflow::clip(),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Sunken),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
                state,
                A11yNode::new(A11yRole::ProgressBar).label(self.label),
            )),
        };
        self.modifier.apply(&mut cmd);
        let spinner = cmd.id();

        let mut indicator_ent = Entity::PLACEHOLDER;
        cmd.with_children(|root| match self.kind {
            SpinnerKind::Circular => {
                let thickness = (0.17_f32).clamp(0.12, 0.24);
                let mut track_spec = vut_core::StylizedSurfaceSpec::from_contour(
                    vut_core::ShapeContour::RoundedArc {
                        inner_r_ratio: 1.0 - thickness,
                        start_rad: 0.0,
                        sweep_rad: core::f32::consts::TAU,
                    },
                );
                track_spec.fill = Some(vut_core::RgbaColor::new(0.45, 0.50, 0.58, 0.20));
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::NONE),
                    crate::surfaces::ContourSurface::new(track_spec),
                    Pickable::IGNORE,
                ));

                // Analytical 1-Lipschitz GPU SDF rounded-cap arc rotated purely via `UiTransform`
                // (infinite HiDPI sharpness, zero texture uploads, zero Taffy relayout).
                let arc_spec = vut_core::StylizedSurfaceSpec::from_contour(
                    vut_core::ShapeContour::RoundedArc {
                        inner_r_ratio: 1.0 - thickness,
                        start_rad: -core::f32::consts::FRAC_PI_2,
                        sweep_rad: core::f32::consts::TAU * 0.68,
                    },
                );
                let mut arc_surf = crate::surfaces::ContourSurface::new(arc_spec);
                arc_surf.surface_role = SurfaceRole::Primary;
                indicator_ent = root
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::NONE),
                        arc_surf,
                        UiTransform::IDENTITY,
                        SpinnerIndicatorPart,
                        Pickable::IGNORE,
                    ))
                    .id();
            }
            SpinnerKind::Linear => {
                // Driven via pure-GPU `UiTransform::translation.x` (`Val::Percent`) — zero Taffy relayout!
                indicator_ent = root
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            width: Val::Percent(36.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        UiTransform::IDENTITY,
                        ThemedStyle {
                            surface: Some(SurfaceRole::Primary),
                            radius: Some(RadiusRole::Full),
                            force_borderless: true,
                            ..default()
                        },
                        SpinnerIndicatorPart,
                        Pickable::IGNORE,
                    ))
                    .id();
            }
        });
        cmd.insert(SpinnerParts {
            indicator: indicator_ent,
        });

        spinner
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SpinnerParts {
    pub indicator: Entity,
}

type SpinnerIndicatorPartsQuery<'w, 's> =
    Query<'w, 's, &'static mut UiTransform, With<SpinnerIndicatorPart>>;

type SpinnerRootQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SpinnerState,
        Option<&'static SpinnerParts>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
        Option<&'static crate::surfaces::SubtreeOpacity>,
    ),
>;

/// Returns `true` when `st` is visibly animating (hidden/zero-opacity spinners sleep at `0 Hz`).
#[inline]
#[must_use]
pub(crate) fn is_spinner_visibly_active(
    st: SpinnerState,
    node: Option<&Node>,
    vis: Option<&InheritedVisibility>,
    sub_op: Option<&crate::surfaces::SubtreeOpacity>,
) -> bool {
    st.active
        && node.is_none_or(|n| n.display != Display::None)
        && vis.is_none_or(|iv| iv.get())
        && sub_op.is_none_or(|o| o.0 > 0.002)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(crate) fn animate_spinners(
    clock_override: Option<Res<'_, crate::animations::MotionClockOverride>>,
    time: Res<'_, Time>,
    motion: Option<Res<'_, crate::animations::MotionSettings>>,
    prefs: Option<Res<'_, A11yPreferencesRes>>,
    mut spinners: SpinnerRootQuery<'_, '_>,
    mut parts: SpinnerIndicatorPartsQuery<'_, '_>,
) {
    let policy = motion
        .as_deref()
        .map_or(vut_core::MotionPolicy::Full, |m| m.policy);
    if matches!(policy, vut_core::MotionPolicy::None) {
        return;
    }
    let reduced = matches!(policy, vut_core::MotionPolicy::Reduced)
        || prefs.as_ref().is_some_and(|p| p.0.reduced_motion);
    if reduced {
        // Under reduced motion, keep spinners calm and legible at rest (zero continuous rotation).
        return;
    }
    let dt = clock_override
        .as_deref()
        .and_then(|c| c.fixed_dt_secs)
        .unwrap_or_else(|| time.delta_secs())
        .max(0.0);
    if dt <= 0.0 {
        return;
    }
    let delta_phase = dt * 0.92;
    for (mut st, parts_opt, node_opt, vis_opt, op_opt) in &mut spinners {
        if !is_spinner_visibly_active(*st.as_ref(), node_opt, vis_opt, op_opt) {
            continue;
        }
        st.phase = (st.phase + delta_phase).rem_euclid(1.0);
        let phase = st.as_ref().phase;
        let kind = st.as_ref().kind;
        let Some(sp_parts) = parts_opt else {
            continue;
        };
        if let Ok(mut tf) = parts.get_mut(sp_parts.indicator) {
            match kind {
                SpinnerKind::Circular => {
                    let next_rot = Rot2::radians(phase * core::f32::consts::TAU);
                    if tf.as_ref().rotation != next_rot {
                        tf.rotation = next_rot;
                    }
                }
                SpinnerKind::Linear => {
                    // Smooth cubic ease-in-out sweep across the parent track (width = 36% => 378% of own width).
                    let eased = vut_core::EaseCurve::CubicInOut.eval(phase);
                    let next_tx = Val2::percent(-100.0 + eased * 378.0, 0.0);
                    if tf.as_ref().translation != next_tx {
                        tf.translation = next_tx;
                    }
                }
            }
        }
    }
}

/// Diameter preset for [`Avatar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AvatarSize {
    /// Small `28 px` avatar.
    Sm,
    /// Medium `40 px` avatar.
    #[default]
    Md,
    /// Large `56 px` avatar.
    Lg,
}

impl AvatarSize {
    const fn px(self) -> f32 {
        match self {
            Self::Sm => 28.0,
            Self::Md => 40.0,
            Self::Lg => 56.0,
        }
    }
}

/// Presence dot status for [`Avatar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AvatarStatus {
    /// No presence dot.
    #[default]
    None,
    /// Active / online (success green).
    Online,
    /// Busy / do-not-disturb (danger red).
    Busy,
    /// Idle / away (warning amber).
    Away,
}

/// User identity badge supporting initials fallback, optional image handle, and presence status dot.
#[derive(Debug)]
pub struct Avatar {
    /// Full accessible user name (first two initials auto-derived).
    pub name: String,
    /// Optional avatar image handle.
    pub image: Option<Handle<Image>>,
    /// Diameter size preset.
    pub size: AvatarSize,
    /// Presence indicator status dot.
    pub status: AvatarStatus,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Avatar {
    /// Creates an avatar badge with automatic initials derived from `name`.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            image: None,
            size: AvatarSize::Md,
            status: AvatarStatus::None,
            modifier: Modifier::new(),
        }
    }

    /// Sets avatar image handle.
    #[must_use]
    pub fn image(mut self, handle: Handle<Image>) -> Self {
        self.image = Some(handle);
        self
    }

    /// Sets size token.
    #[must_use]
    pub const fn size(mut self, size: AvatarSize) -> Self {
        self.size = size;
        self
    }

    /// Sets presence indicator status dot.
    #[must_use]
    pub const fn status(mut self, status: AvatarStatus) -> Self {
        self.status = status;
        self
    }
}

impl HasModifier for Avatar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn initials_from_name(name: &str) -> String {
    let mut out = String::new();
    for word in name.split_whitespace().take(2) {
        if let Some(ch) = word.chars().next() {
            out.push(ch.to_ascii_uppercase());
        }
    }
    if out.is_empty() {
        out.push('?');
    }
    out
}

impl Widget for Avatar {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let sz = self.size.px();
        let initials = initials_from_name(&self.name);
        let mut cmd = parent.spawn((
            Node {
                width: Val::Px(sz),
                height: Val::Px(sz),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                flex_shrink: 0.0,
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::PrimarySoft),
                border: Some(crate::theme::BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Full),
                ..default()
            },
            A11yNode::new(A11yRole::Image).label(self.name),
        ));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|av| {
            if let Some(img) = self.image {
                av.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    ImageNode::new(img),
                    Pickable::IGNORE,
                ));
            } else {
                av.spawn((
                    Text::new(initials),
                    ThemedStyle::text(TextRole::Label, InkRole::OnPrimarySoft),
                    Pickable::IGNORE,
                ));
            }

            let dot_color = match self.status {
                AvatarStatus::None => None,
                AvatarStatus::Online => Some(Color::srgb(0.18, 0.82, 0.48)),
                AvatarStatus::Busy => Some(Color::srgb(0.94, 0.30, 0.34)),
                AvatarStatus::Away => Some(Color::srgb(0.96, 0.72, 0.18)),
            };
            if let Some(color) = dot_color {
                let dot_sz = (sz * 0.30).clamp(9.0, 14.0);
                av.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(-1.0),
                        bottom: Val::Px(-1.0),
                        width: Val::Px(dot_sz),
                        height: Val::Px(dot_sz),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundColor(color),
                    BorderColor::all(Color::srgba(0.05, 0.06, 0.09, 0.9)),
                    Pickable::IGNORE,
                ));
            }
        });

        cmd.id()
    }
}

/// Centered zero-data placeholder view with vector icon, heading, description, and optional action slot.
#[derive(Debug)]
pub struct EmptyState<A: WidgetTuple = ()> {
    /// Leading vector icon.
    pub icon: IconGlyph,
    /// Headline copy.
    pub title: String,
    /// Descriptive helper copy.
    pub description: String,
    /// Optional call-to-action widget(s).
    pub action: A,
    /// Style modifier.
    pub modifier: Modifier,
}

impl EmptyState<()> {
    /// Creates an empty-state placeholder.
    #[must_use]
    pub fn new(icon: IconGlyph, title: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            icon,
            title: title.into(),
            description: description.into(),
            action: (),
            modifier: Modifier::new(),
        }
    }
}

impl<A: WidgetTuple> EmptyState<A> {
    /// Attaches an action button or row beneath the description.
    #[must_use]
    pub fn action<A2: WidgetTuple>(self, action: A2) -> EmptyState<A2> {
        EmptyState {
            icon: self.icon,
            title: self.title,
            description: self.description,
            action,
            modifier: self.modifier,
        }
    }
}

impl<A: WidgetTuple> HasModifier for EmptyState<A> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<A: WidgetTuple> Widget for EmptyState<A> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(24.0)),
                row_gap: Val::Px(10.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::ContainerLow),
                radius: Some(RadiusRole::Lg),
                force_borderless: true,
                ..default()
            },
            A11yNode::new(A11yRole::Group).label(self.title.clone()),
        ));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|col| {
            col.spawn((
                Node {
                    width: Val::Px(36.0),
                    height: Val::Px(36.0),
                    ..default()
                },
                VutIconSurface {
                    glyph: Some(self.icon),
                    ink: InkRole::OnSurfaceMuted,
                    color_override: None,
                    stroke: 0.11,
                    mirror_in_rtl: false,
                    opacity: 0.85,
                },
                Pickable::IGNORE,
            ));
            col.spawn((
                Text::new(self.title),
                ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
                Pickable::IGNORE,
            ));
            col.spawn((
                Text::new(self.description),
                ThemedStyle::text(TextRole::BodySm, InkRole::OnSurfaceMuted),
                Pickable::IGNORE,
            ));
            self.action.spawn_all(col, env);
        });

        cmd.id()
    }
}
