//! Disclosure, color selection, and shimmer loading primitives:
//! [`Accordion`], [`ColorPicker`], and [`Skeleton`].

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{MotionPolicy, OklchColor, TextRole};

use crate::{
    Button, Interaction,
    accessibility::{A11yNode, A11yRole},
    animations::MotionSettings,
    environment::VutEnvironment,
    focus::{FocusActivate, next_auto_tab_index},
    style::{HasModifier, Modifier},
    theme::{
        ActiveTheme, BorderRole, InkRole, RadiusRole, SurfaceRole, ThemeRegistryRes, ThemeScope,
        ThemedStyle, resolve_entity_theme, rgba_to_bevy,
    },
    touch::TouchTargetMinimum,
    widget::{Widget, WidgetTuple},
};

/// State component for collapsible [`Accordion`] disclosures.
#[derive(Component, Debug, Clone, Copy)]
pub struct AccordionState {
    /// Whether the body panel is expanded.
    pub expanded: bool,
}

/// Accessible collapsible disclosure panel (`A11yNode::expanded`) supporting pointer and keyboard activation.
#[derive(Debug)]
pub struct Accordion<C: WidgetTuple = ()> {
    /// Header title.
    pub title: String,
    /// Initial expanded state.
    pub expanded: bool,
    /// Body content children.
    pub children: C,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Accordion<()> {
    /// Creates a collapsed accordion section.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            expanded: false,
            children: (),
            modifier: Modifier::new(),
        }
    }
}

impl<C: WidgetTuple> Accordion<C> {
    /// Sets initial expanded flag.
    #[must_use]
    pub const fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Sets body content children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Accordion<C2> {
        Accordion {
            title: self.title,
            expanded: self.expanded,
            children,
            modifier: self.modifier,
        }
    }
}

impl<C: WidgetTuple> HasModifier for Accordion<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Component linking an [`Accordion`] header to its state, body, and chevron icon for `AccessKit` `Expand`/`Collapse`.
#[derive(Component, Clone, Copy, Debug)]
pub struct AccordionTargets {
    /// Root accordion entity.
    pub root: Entity,
    /// Header button entity.
    pub hdr: Entity,
    /// Collapsible body container entity.
    pub body: Entity,
    /// Chevron icon entity.
    pub chevron: Entity,
}

fn set_accordion_open(
    targets: AccordionTargets,
    next_open: bool,
    st_q: &mut Query<'_, '_, &mut AccordionState>,
    node_q: &mut Query<'_, '_, &mut Node>,
    a11y_q: &mut Query<'_, '_, &mut A11yNode>,
    chev_q: &mut Query<'_, '_, &mut crate::animations::SpringTransform>,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok(mut st) = st_q.get_mut(targets.root) {
        let changed = st.expanded != next_open;
        st.expanded = next_open;
        if let Ok(mut n) = node_q.get_mut(targets.body) {
            n.display = if st.expanded {
                Display::Flex
            } else {
                Display::None
            };
        }
        if changed && st.expanded {
            commands
                .entity(targets.body)
                .insert(crate::animations::EnterMotion(
                    vut_core::MotionPreset::fade_down()
                        .offset(0.0, -5.0)
                        .spring(vut_core::SpringSpec::SNAPPY),
                ));
        }
        if let Ok(mut a) = a11y_q.get_mut(targets.hdr) {
            a.is_expanded = Some(st.expanded);
        }
        if let Ok(mut sp) = chev_q.get_mut(targets.chevron) {
            sp.retarget_rotation(if st.expanded {
                core::f32::consts::FRAC_PI_2
            } else {
                0.0
            });
        }
    }
}

fn toggle_accordion(
    targets: AccordionTargets,
    st_q: &mut Query<'_, '_, &mut AccordionState>,
    node_q: &mut Query<'_, '_, &mut Node>,
    a11y_q: &mut Query<'_, '_, &mut A11yNode>,
    chev_q: &mut Query<'_, '_, &mut crate::animations::SpringTransform>,
    commands: &mut Commands<'_, '_>,
) {
    let next_open = st_q.get(targets.root).is_ok_and(|st| !st.expanded);
    set_accordion_open(targets, next_open, st_q, node_q, a11y_q, chev_q, commands);
}

/// Handles `AccessKit` `Expand` / `Collapse` requests on [`Accordion`] headers.
pub fn handle_accordion_a11y_expand(
    mut events: MessageReader<'_, '_, crate::accessibility::VutA11yToggleExpand>,
    headers: Query<'_, '_, &AccordionTargets>,
    mut st_q: Query<'_, '_, &mut AccordionState>,
    mut node_q: Query<'_, '_, &mut Node>,
    mut a11y_q: Query<'_, '_, &mut A11yNode>,
    mut chev_q: Query<'_, '_, &mut crate::animations::SpringTransform>,
    mut commands: Commands<'_, '_>,
) {
    for ev in events.read() {
        if let Ok(&targets) = headers.get(ev.target) {
            set_accordion_open(
                targets,
                ev.expand,
                &mut st_q,
                &mut node_q,
                &mut a11y_q,
                &mut chev_q,
                &mut commands,
            );
        }
    }
}

fn spawn_accordion_header(
    p: &mut ChildSpawnerCommands<'_>,
    title: String,
    expanded: bool,
) -> (Entity, Entity) {
    let mut chevron_entity = Entity::PLACEHOLDER;
    let mut hdr = p.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            width: Val::Percent(100.0),
            min_height: Val::Px(38.0),
            padding: UiRect::axes(Val::Rem(0.85), Val::Rem(0.45)),
            ..default()
        },
        Button,
        Interaction::None,
        ThemedStyle {
            surface: Some(SurfaceRole::Transparent),
            radius: Some(RadiusRole::Md),
            interactive_state_layer: true,
            force_borderless: true,
            ..default()
        },
        TouchTargetMinimum {
            pointer_min: Vec2::new(64.0, 38.0),
            touch_min: Vec2::new(64.0, 48.0),
        },
        A11yNode::new(A11yRole::Button)
            .label(title.clone())
            .expanded(expanded),
        next_auto_tab_index(),
    ));
    let hdr_id = hdr.id();
    hdr.with_children(|row| {
        row.spawn((
            Text::new(title),
            ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
            Pickable::IGNORE,
        ));
        let init_rot = if expanded {
            core::f32::consts::FRAC_PI_2
        } else {
            0.0
        };
        let mut init_chev_sp =
            crate::animations::SpringTransform::settled(vut_core::SpringSpec::SNAPPY);
        init_chev_sp.rotation = vut_core::SpringState::settled(init_rot);
        chevron_entity = row
            .spawn((
                Node {
                    width: Val::Px(14.0),
                    height: Val::Px(14.0),
                    flex_shrink: 0.0,
                    ..default()
                },
                init_chev_sp,
                UiTransform {
                    translation: Val2::ZERO,
                    scale: Vec2::ONE,
                    rotation: Rot2::radians(init_rot),
                },
                crate::surfaces::VutIconSurface {
                    glyph: Some(vut_core::IconGlyph::ChevronRight),
                    ink: InkRole::OnSurfaceMuted,
                    color_override: None,
                    stroke: 0.125,
                    mirror_in_rtl: true,
                    opacity: 1.0,
                },
                Pickable::IGNORE,
            ))
            .id();
    });
    (hdr_id, chevron_entity)
}

fn attach_accordion_observers(p: &mut ChildSpawnerCommands<'_>, targets: AccordionTargets) {
    p.commands().entity(targets.hdr).insert(targets);
    p.commands().entity(targets.hdr).observe(
        move |trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut st_q: Query<'_, '_, &mut AccordionState>,
              mut node_q: Query<'_, '_, &mut Node>,
              mut a11y_q: Query<'_, '_, &mut A11yNode>,
              mut chev_q: Query<'_, '_, &mut crate::animations::SpringTransform>,
              mut commands: Commands<'_, '_>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            toggle_accordion(
                targets,
                &mut st_q,
                &mut node_q,
                &mut a11y_q,
                &mut chev_q,
                &mut commands,
            );
        },
    );
    p.commands().entity(targets.hdr).observe(
        move |_: On<'_, '_, FocusActivate>,
              mut st_q: Query<'_, '_, &mut AccordionState>,
              mut node_q: Query<'_, '_, &mut Node>,
              mut a11y_q: Query<'_, '_, &mut A11yNode>,
              mut chev_q: Query<'_, '_, &mut crate::animations::SpringTransform>,
              mut commands: Commands<'_, '_>| {
            toggle_accordion(
                targets,
                &mut st_q,
                &mut node_q,
                &mut a11y_q,
                &mut chev_q,
                &mut commands,
            );
        },
    );
}

impl<C: WidgetTuple> Widget for Accordion<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                ..default()
            },
            AccordionState {
                expanded: self.expanded,
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Container),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                ..default()
            },
        ));
        self.modifier.apply(&mut cmd);
        let root = cmd.id();

        cmd.with_children(|p| {
            let (hdr_id, chevron_entity) = spawn_accordion_header(p, self.title, self.expanded);
            let body_entity = p
                .spawn(Node {
                    display: if self.expanded {
                        Display::Flex
                    } else {
                        Display::None
                    },
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    padding: UiRect::new(
                        Val::Rem(0.85),
                        Val::Rem(0.85),
                        Val::Px(0.0),
                        Val::Rem(0.75),
                    ),
                    row_gap: Val::Rem(0.45),
                    ..default()
                })
                .with_children(|b| {
                    self.children.spawn_all(b, env);
                })
                .id();

            let targets = AccordionTargets {
                root,
                hdr: hdr_id,
                body: body_entity,
                chevron: chevron_entity,
            };
            attach_accordion_observers(p, targets);
        });
        root
    }
}

/// Interactive `OKLCH` color picker state.
#[derive(Component, Debug, Clone, Copy)]
pub struct ColorPickerState {
    /// Active selected `OKLCH` color.
    pub color: OklchColor,
    /// Selected swatch index when matching a built-in swatch.
    pub active_swatch: Option<usize>,
}

/// Marker linking a swatch button to its owning [`ColorPickerState`].
#[derive(Component, Debug, Clone, Copy)]
pub struct ColorSwatchMarker {
    /// Owning [`ColorPicker`] entity.
    pub owner: Entity,
    /// Swatch index.
    pub index: usize,
}

/// Interactive `OKLCH` color picker with outlined perceptual swatches, active ring, hex readout,
/// and keyboard/pointer selection.
#[derive(Debug)]
pub struct ColorPicker {
    /// Label text.
    pub label: String,
    /// Initial color.
    pub initial: OklchColor,
    /// Style modifier.
    pub modifier: Modifier,
}

impl ColorPicker {
    /// Creates an `OKLCH` color picker starting at `initial`.
    #[must_use]
    pub fn new(label: impl Into<String>, initial: OklchColor) -> Self {
        Self {
            label: label.into(),
            initial,
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for ColorPicker {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[derive(Clone, Copy)]
struct ColorSwatchSelection {
    owner: Entity,
    swatch_idx: usize,
    sw: OklchColor,
    preview_ent: Entity,
    hex_ent: Entity,
}

type SwatchQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static ColorSwatchMarker,
        &'static mut Node,
        &'static mut BorderColor,
        &'static mut A11yNode,
    ),
>;

fn select_color_swatch(
    sel: ColorSwatchSelection,
    hex: &str,
    st_q: &mut Query<'_, '_, &mut ColorPickerState>,
    bg_q: &mut Query<'_, '_, &mut BackgroundColor>,
    txt_q: &mut Query<'_, '_, &mut Text>,
    swatches_q: &mut SwatchQuery<'_, '_>,
) {
    let rgba = sel.sw.to_rgba();
    if let Ok(mut st) = st_q.get_mut(sel.owner) {
        st.color = sel.sw;
        st.active_swatch = Some(sel.swatch_idx);
    }
    if let Ok(mut bg) = bg_q.get_mut(sel.preview_ent) {
        bg.0 = rgba_to_bevy(rgba);
    }
    if let Ok(mut txt) = txt_q.get_mut(sel.hex_ent) {
        txt.0 = String::from(hex);
    }
    for (marker, mut node, mut bc, mut a11y) in swatches_q {
        if marker.owner != sel.owner {
            continue;
        }
        let is_active = marker.index == sel.swatch_idx;
        node.border = UiRect::all(Val::Px(if is_active { 2.5 } else { 1.25 }));
        *bc = BorderColor::all(if is_active {
            Color::WHITE
        } else {
            Color::srgba(0.45, 0.48, 0.55, 0.55)
        });
        a11y.is_selected = is_active;
    }
}

fn closest_swatch_index(swatches: &[(&str, OklchColor)], initial: OklchColor) -> usize {
    let mut init_idx = 3usize;
    let mut best_dist = f32::MAX;
    for (i, &(_, sw)) in swatches.iter().enumerate() {
        let dl = sw.l - initial.l;
        let hue_diff = (sw.h - initial.h).abs();
        let dh = hue_diff.min(360.0 - hue_diff) / 180.0;
        let dist = dl * dl + dh * dh;
        if dist < best_dist {
            best_dist = dist;
            init_idx = i;
        }
    }
    init_idx
}

fn spawn_color_picker_header(
    p: &mut ChildSpawnerCommands<'_>,
    label: String,
    initial: OklchColor,
) -> (Entity, Entity) {
    let init_rgba = initial.to_rgba();
    let mut preview_ent = Entity::PLACEHOLDER;
    let mut hex_ent = Entity::PLACEHOLDER;
    p.spawn(Node {
        flex_direction: FlexDirection::Row,
        justify_content: JustifyContent::SpaceBetween,
        align_items: AlignItems::Center,
        column_gap: Val::Px(10.0),
        ..default()
    })
    .with_children(|hdr| {
        hdr.spawn((
            Text::new(label),
            ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
        ));
        hdr.spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(8.0),
            ..default()
        })
        .with_children(|rhs| {
            preview_ent = rhs
                .spawn((
                    Node {
                        width: Val::Px(18.0),
                        height: Val::Px(18.0),
                        border: UiRect::all(Val::Px(1.25)),
                        border_radius: BorderRadius::all(Val::Px(9.0)),
                        ..default()
                    },
                    BorderColor::all(Color::srgba(0.45, 0.48, 0.55, 0.55)),
                    BackgroundColor(rgba_to_bevy(init_rgba)),
                ))
                .id();
            hex_ent = rhs
                .spawn((
                    Text::new(init_rgba.to_hex_string()),
                    ThemedStyle::text(TextRole::Numeric, InkRole::OnSurface),
                ))
                .id();
        });
    });
    (preview_ent, hex_ent)
}

fn spawn_color_swatch_row(
    p: &mut ChildSpawnerCommands<'_>,
    swatches: &[(&str, OklchColor)],
    init_idx: usize,
    owner: Entity,
    preview_ent: Entity,
    hex_ent: Entity,
) {
    p.spawn(Node {
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        column_gap: Val::Px(8.0),
        row_gap: Val::Px(8.0),
        ..default()
    })
    .with_children(|row| {
        for (idx, &(name, sw)) in swatches.iter().enumerate() {
            let rgba = sw.to_rgba();
            let hex = rgba.to_hex_string();
            let is_active = idx == init_idx;
            let a11y_label = format!("{name} ({hex})");
            let hex_click = hex.clone();
            let hex_kb = hex;
            let sel = ColorSwatchSelection {
                owner,
                swatch_idx: idx,
                sw,
                preview_ent,
                hex_ent,
            };
            row.spawn((
                Node {
                    width: Val::Px(26.0),
                    height: Val::Px(26.0),
                    border: UiRect::all(Val::Px(if is_active { 2.5 } else { 1.25 })),
                    border_radius: BorderRadius::all(Val::Px(13.0)),
                    ..default()
                },
                ColorSwatchMarker { owner, index: idx },
                Button,
                Interaction::None,
                crate::touch::TouchTargetMinimum {
                    pointer_min: Vec2::splat(26.0),
                    touch_min: Vec2::splat(vut_core::MIN_TOUCH_TARGET_PX),
                },
                BackgroundColor(rgba_to_bevy(rgba)),
                BorderColor::all(if is_active {
                    Color::WHITE
                } else {
                    Color::srgba(0.45, 0.48, 0.55, 0.65)
                }),
                A11yNode::new(A11yRole::Button)
                    .label(a11y_label)
                    .selected(is_active),
                next_auto_tab_index(),
            ))
            .observe(
                move |mut trigger: On<'_, '_, PointerClick>,
                      arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                      mut st_q: Query<'_, '_, &mut ColorPickerState>,
                      mut bg_q: Query<'_, '_, &mut BackgroundColor>,
                      mut txt_q: Query<'_, '_, &mut Text>,
                      mut sw_q: SwatchQuery<'_, '_>,
                      focus_mgr: Option<ResMut<'_, crate::focus::FocusManager>>,
                      mut commands: Commands<'_, '_>| {
                    if crate::touch::should_suppress_touch_click(
                        trigger.pointer.id,
                        trigger.entity,
                        arena.as_deref(),
                    ) {
                        return;
                    }
                    trigger.propagate(false);
                    if let Some(mut fm) = focus_mgr {
                        crate::focus::set_focus_from_pointer(
                            &mut fm,
                            &mut commands,
                            trigger.entity,
                        );
                    }
                    select_color_swatch(
                        sel, &hex_click, &mut st_q, &mut bg_q, &mut txt_q, &mut sw_q,
                    );
                },
            )
            .observe(
                move |_: On<'_, '_, FocusActivate>,
                      mut st_q: Query<'_, '_, &mut ColorPickerState>,
                      mut bg_q: Query<'_, '_, &mut BackgroundColor>,
                      mut txt_q: Query<'_, '_, &mut Text>,
                      mut sw_q: SwatchQuery<'_, '_>| {
                    select_color_swatch(sel, &hex_kb, &mut st_q, &mut bg_q, &mut txt_q, &mut sw_q);
                },
            );
        }
    });
}

impl Widget for ColorPicker {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let swatches: [(&str, OklchColor); 8] = [
            ("Coral", OklchColor::new(0.68, 0.17, 25.0)),
            ("Amber", OklchColor::new(0.72, 0.17, 65.0)),
            ("Emerald", OklchColor::new(0.70, 0.16, 145.0)),
            ("Cyan", OklchColor::new(0.70, 0.16, 205.0)),
            ("Cobalt", OklchColor::new(0.65, 0.18, 255.0)),
            ("Violet", OklchColor::new(0.66, 0.17, 305.0)),
            ("Cloud", OklchColor::new(0.92, 0.01, 230.0)),
            ("Obsidian", OklchColor::new(0.24, 0.02, 230.0)),
        ];
        // Pick closest initial swatch for the active ring indicator.
        let init_idx = closest_swatch_index(&swatches, self.initial);
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Rem(0.45),
                ..default()
            },
            ColorPickerState {
                color: self.initial,
                active_swatch: Some(init_idx),
            },
            A11yNode::new(A11yRole::Group).label(self.label.clone()),
        ));
        self.modifier.apply(&mut cmd);
        let owner = cmd.id();

        cmd.with_children(|p| {
            let (preview_ent, hex_ent) = spawn_color_picker_header(p, self.label, self.initial);
            spawn_color_swatch_row(p, &swatches, init_idx, owner, preview_ent, hex_ent);
        });

        owner
    }
}

/// Marker for pulsing shimmer skeleton loading placeholders (respects `MotionPolicy::Reduced`).
#[derive(Component, Debug, Clone, Copy)]
pub struct SkeletonMarker {
    phase: f32,
}

/// Animated loading skeleton placeholder (`Skeleton::line`, `Skeleton::rect`, `Skeleton::circle`).
#[derive(Debug)]
pub struct Skeleton {
    /// Width of placeholder.
    pub width: Val,
    /// Height of placeholder.
    pub height: Val,
    /// Corner radius role.
    pub radius: RadiusRole,
    /// Style modifier.
    pub modifier: Modifier,
}

impl Skeleton {
    /// Text-line placeholder.
    #[must_use]
    pub const fn line(width: Val) -> Self {
        Self {
            width,
            height: Val::Px(14.0),
            radius: RadiusRole::Sm,
            modifier: Modifier::new(),
        }
    }

    /// Rectangular card/media placeholder.
    #[must_use]
    pub const fn rect(width: Val, height: Val) -> Self {
        Self {
            width,
            height,
            radius: RadiusRole::Md,
            modifier: Modifier::new(),
        }
    }

    /// Circular avatar placeholder.
    #[must_use]
    pub const fn circle(diameter: f32) -> Self {
        Self {
            width: Val::Px(diameter),
            height: Val::Px(diameter),
            radius: RadiusRole::Full,
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for Skeleton {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for Skeleton {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                width: self.width,
                height: self.height,
                ..default()
            },
            SkeletonMarker { phase: 0.0 },
            crate::surfaces::ShimmerSurface::default(),
            ThemedStyle {
                surface: Some(SurfaceRole::ContainerHigh),
                radius: Some(self.radius),
                force_borderless: true,
                ..default()
            },
            A11yNode::new(A11yRole::None).hidden(true),
        ));
        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// Bundled theme & GPU-override context for [`animate_skeleton_shimmer`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct SkeletonShimmerEnv<'w, 's> {
    gpu_shimmer: Option<Res<'w, Assets<crate::surfaces::ShimmerUiMaterial>>>,
    active: Res<'w, ActiveTheme>,
    registry: Res<'w, ThemeRegistryRes>,
    parents: Query<'w, 's, &'static ChildOf>,
    scopes: Query<'w, 's, &'static ThemeScope>,
}

impl core::fmt::Debug for SkeletonShimmerEnv<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SkeletonShimmerEnv").finish_non_exhaustive()
    }
}

/// Headless fallback pulse for [`Skeleton`] when no GPU [`ShimmerUiMaterial`](crate::surfaces::ShimmerUiMaterial)
/// asset store exists (in GPU apps, `VutShimmerPlugin` renders all skeletons on the GPU with zero
/// per-entity CPU writes).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn animate_skeleton_shimmer(
    real_time: Option<Res<'_, Time<Real>>>,
    settings: Res<'_, MotionSettings>,
    env: SkeletonShimmerEnv<'_, '_>,
    mut q: Query<'_, '_, (Entity, &Node, &mut SkeletonMarker, &mut BackgroundColor)>,
) {
    if env.gpu_shimmer.is_some() || q.is_empty() || !matches!(settings.policy, MotionPolicy::Full) {
        return;
    }
    let raw_dt = real_time.as_deref().map_or(0.0, Time::delta_secs);
    let dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, 0.1)
    } else {
        0.0
    };
    if dt <= 0.0 {
        return;
    }
    let no_scopes = env.scopes.is_empty();
    let global_spec = env.active.spec();
    let global_pair = no_scopes.then(|| {
        (
            global_spec.colors.surface_container_high.to_oklab(),
            global_spec.colors.surface_bright.to_oklab(),
        )
    });

    for (ent, node, mut sk, mut bg) in &mut q {
        if node.display == Display::None {
            continue;
        }
        sk.phase = (sk.phase + dt * 2.4) % core::f32::consts::TAU;
        let t = 0.16 + (sk.phase.sin() * 0.5 + 0.5) * 0.58;
        let mixed = if let Some((base_lab, hi_lab)) = global_pair {
            base_lab.lerp(hi_lab, t).to_rgba()
        } else {
            let theme =
                resolve_entity_theme(ent, global_spec, &env.registry.0, &env.parents, &env.scopes);
            theme
                .colors
                .surface_container_high
                .lerp_oklab(theme.colors.surface_bright, t)
        };
        let next_col = rgba_to_bevy(mixed);
        if bg.as_ref().0 != next_col {
            bg.0 = next_col;
        }
    }
}

/// Navigates [`ColorPicker`] swatches via `ArrowLeft`/`ArrowRight`/`Home`/`End` when any swatch
/// holds focus, revealing `:focus-visible` and moving logical focus to the newly activated swatch.
pub fn handle_color_picker_keyboard(
    mut key_events: MessageReader<'_, '_, bevy::input::keyboard::KeyboardInput>,
    mut focus_mgr: Option<ResMut<'_, crate::focus::FocusManager>>,
    swatches: Query<'_, '_, (Entity, &ColorSwatchMarker)>,
    mut commands: Commands<'_, '_>,
) {
    if key_events.is_empty() {
        return;
    }
    let Some(focused) = focus_mgr.as_deref().and_then(|fm| fm.focused_entity) else {
        key_events.clear();
        return;
    };
    let Ok((_, current)) = swatches.get(focused) else {
        key_events.clear();
        return;
    };
    let mut siblings: Vec<(usize, Entity)> = swatches
        .iter()
        .filter_map(|(e, m)| (m.owner == current.owner).then_some((m.index, e)))
        .collect();
    if siblings.is_empty() {
        key_events.clear();
        return;
    }
    siblings.sort_by_key(|&(idx, _)| idx);
    let len = siblings.len();
    let mut pos = 0usize;
    for (slot_idx, &(idx, _)) in siblings.iter().enumerate() {
        if idx == current.index {
            pos = slot_idx;
            break;
        }
    }
    let mut moved = false;
    for ev in key_events.read() {
        if ev.state != bevy::input::ButtonState::Pressed {
            continue;
        }
        let next = match ev.key_code {
            KeyCode::ArrowRight | KeyCode::ArrowDown => (pos + 1) % len,
            KeyCode::ArrowLeft | KeyCode::ArrowUp => (pos + len - 1) % len,
            KeyCode::Home => 0,
            KeyCode::End => len - 1,
            _ => continue,
        };
        if next != pos {
            pos = next;
            moved = true;
        }
    }
    if moved && let Some(&(_, target)) = siblings.get(pos) {
        if let Some(fm) = focus_mgr.as_deref_mut() {
            crate::focus::set_focus(fm, &mut commands, target);
        }
        commands
            .entity(target)
            .trigger(|t| FocusActivate { target: t });
    }
}
