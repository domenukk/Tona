//! Declarative VUT v2 widget gallery, 2D glass overlay, 3D PBR glass overlay,
//! mobile portrait/landscape, and interactive video scenes.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    A11yNode, A11yRole, Accordion, AnimatedNumber, BodyText, ButtonShape, Checkbox, ColorPicker,
    DataTable, DataTableColumn, Drawer, DrawerSide, Encoder, Fader, FilterBar, FilterItem,
    FocusScope, GlassSurface, HasModifier, Heading, IconButton, IconGlyph, InsetShadowSurface,
    NavItem, NavigationBar, NavigationRail, NumericReadout, Presence, RadialItem, RadialMenu,
    RadialPage, RadioGroup, RadiusRole, RangeSlider, ResponsiveStack, Row, RtlMirrorRow,
    SafeAreaNode, SegmentedControl, Signal, Skeleton, Slider, SpringTransform, SubtreeOpacity,
    Surface, TabIndex, Tabs, TelemetryHud, TextInput, ThemedStyle, ToggleSwitch, TreeItemSpec,
    TreeView, UiButton, VutEnvironment, Widget, vut,
    widgets::{badge::Badge, breadcrumb::Breadcrumb, chip::Chip, progress::ProgressBar},
};
use vut_core::{OklchColor, ShapeContour, SpringSpec, TextRole};

/// Handles to key interactive entities used by scripted keyboard/touch video choreography.
#[derive(Resource, Debug, Default)]
pub struct ShowcaseActors {
    pub modal_scrim: Option<Entity>,
    pub modal_card: Option<Entity>,
    pub modal_close_btn: Option<Entity>,
    pub trigger_btn: Option<Entity>,
    pub slider_entity: Option<Entity>,
    pub text_input_entity: Option<Entity>,
    pub seg_entity: Option<Entity>,
    pub counter_entity: Option<Entity>,
    pub banner_text: Option<Entity>,
    pub pinch_badge: Option<Entity>,
    pub radial_entity: Option<Entity>,
    pub touch_dot_a: Option<Entity>,
    pub touch_dot_b: Option<Entity>,
    pub camera_3d: Option<Entity>,
}

/// Marker for rotating 3D showcase hero geometry.
#[derive(Component, Debug)]
pub struct ShowcaseSpinner(pub f32);

/// Spawns colorful geometric 2D backdrop sprites so real-time Dual-Kawase glass blur shines clearly.
pub fn spawn_rich_2d_backdrop(commands: &mut Commands, width: f32, height: f32) {
    let palette = [
        (
            Vec3::new(-width * 0.34, height * 0.24, -10.0),
            Vec2::new(420.0, 420.0),
            Color::srgb(0.18, 0.48, 0.88),
            0.22,
        ),
        (
            Vec3::new(width * 0.28, height * 0.20, -9.0),
            Vec2::new(460.0, 360.0),
            Color::srgb(0.92, 0.36, 0.42),
            -0.18,
        ),
        (
            Vec3::new(0.0, -height * 0.22, -8.0),
            Vec2::new(560.0, 340.0),
            Color::srgb(0.16, 0.72, 0.62),
            0.14,
        ),
        (
            Vec3::new(-width * 0.22, -height * 0.28, -7.0),
            Vec2::new(340.0, 260.0),
            Color::srgb(0.95, 0.68, 0.22),
            -0.28,
        ),
        (
            Vec3::new(width * 0.36, -height * 0.24, -6.0),
            Vec2::new(360.0, 360.0),
            Color::srgb(0.56, 0.32, 0.88),
            0.35,
        ),
    ];
    for (pos, size, color, rot) in palette {
        commands.spawn((
            Sprite {
                color,
                custom_size: Some(size),
                ..default()
            },
            Transform::from_translation(pos).with_rotation(Quat::from_rotation_z(rot)),
        ));
    }
    for i in -6..=6 {
        let x = (i as f32) * 110.0;
        let hue_t = ((i + 6) as f32) / 12.0;
        commands.spawn((
            Sprite {
                color: Color::srgba(
                    0.2 + 0.7 * hue_t,
                    0.85 - 0.4 * hue_t,
                    0.9 - 0.3 * hue_t,
                    0.42,
                ),
                custom_size: Some(Vec2::new(18.0, height * 1.1)),
                ..default()
            },
            Transform::from_xyz(x, 0.0, -5.0).with_rotation(Quat::from_rotation_z(0.26)),
        ));
    }
}

/// Spawns a lit PBR 3D architectural sculpture scene with tall background geometry behind
/// both the top glass HUD cards and the bottom frosted sheet.
pub fn spawn_rich_3d_scene(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    commands.spawn((
        DirectionalLight {
            illuminance: 10_200.0,
            color: Color::srgb(1.0, 0.96, 0.90),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(8.0, 12.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        PointLight {
            intensity: 2_800_000.0,
            color: Color::srgb(0.38, 0.72, 0.96),
            range: 48.0,
            ..default()
        },
        Transform::from_xyz(-7.0, 5.5, 4.0),
    ));
    commands.spawn((
        PointLight {
            intensity: 2_600_000.0,
            color: Color::srgb(0.98, 0.74, 0.46),
            range: 48.0,
            ..default()
        },
        Transform::from_xyz(7.5, 4.8, 3.0),
    ));

    // Calm deep coastal-slate reflective floor with natural warm timber & teal architectural strips
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(80.0, 80.0))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.06, 0.14, 0.22),
            perceptual_roughness: 0.26,
            metallic: 0.22,
            ..default()
        })),
        Transform::from_xyz(0.0, -1.8, 0.0),
    ));
    for i in -5_i32..=5 {
        let x = (i as f32) * 2.4;
        let col = match i.rem_euclid(3) {
            0 => Color::srgb(0.76, 0.44, 0.24),
            1 => Color::srgb(0.14, 0.56, 0.54),
            _ => Color::srgb(0.24, 0.46, 0.72),
        };
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(0.42, 0.05, 26.0)))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: col,
                emissive: LinearRgba::from(col) * 0.22,
                perceptual_roughness: 0.34,
                ..default()
            })),
            Transform::from_xyz(x, -1.76, 1.5),
        ));
    }

    // Brushed warm-bronze architectural sculpture
    commands.spawn((
        Mesh3d(meshes.add(Torus::new(0.92, 2.05))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.84, 0.58, 0.32),
            metallic: 0.72,
            perceptual_roughness: 0.24,
            ..default()
        })),
        Transform::from_xyz(0.0, 1.3, -2.0),
        ShowcaseSpinner(0.55),
    ));

    // Natural architectural columns (ocean cobalt, terracotta, sage teal, warm amber, deep slate)
    let pillars = [
        (
            Vec3::new(-7.4, 2.4, -5.2),
            Vec3::new(2.4, 10.2, 2.0),
            Color::srgb(0.16, 0.42, 0.74),
            LinearRgba::rgb(0.02, 0.08, 0.22),
        ),
        (
            Vec3::new(-4.5, 1.8, -5.5),
            Vec3::new(2.1, 8.8, 1.8),
            Color::srgb(0.72, 0.34, 0.22),
            LinearRgba::rgb(0.16, 0.05, 0.02),
        ),
        (
            Vec3::new(-2.4, -0.4, -4.4),
            Vec3::new(1.8, 4.4, 1.6),
            Color::srgb(0.16, 0.52, 0.50),
            LinearRgba::rgb(0.03, 0.12, 0.12),
        ),
        (
            Vec3::new(4.4, 2.0, -5.8),
            Vec3::new(2.1, 8.8, 2.0),
            Color::srgb(0.82, 0.58, 0.26),
            LinearRgba::rgb(0.18, 0.10, 0.02),
        ),
        (
            Vec3::new(7.4, 2.6, -5.0),
            Vec3::new(2.4, 10.2, 2.0),
            Color::srgb(0.22, 0.36, 0.58),
            LinearRgba::rgb(0.04, 0.08, 0.18),
        ),
    ];
    for (pos, scale, color, emissive) in pillars {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(scale))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                emissive,
                perceptual_roughness: 0.32,
                metallic: 0.18,
                ..default()
            })),
            Transform::from_translation(pos),
        ));
    }

    // Jewel-toned beacon orbs behind top-left & top-right glass HUD corners
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(1.1))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.98, 0.58, 0.14),
            emissive: LinearRgba::rgb(1.35, 0.48, 0.06),
            ..default()
        })),
        Transform::from_xyz(-5.6, 4.4, -3.5),
        ShowcaseSpinner(-0.9),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(1.0))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.08, 0.78, 0.72),
            emissive: LinearRgba::rgb(0.05, 0.92, 0.88),
            ..default()
        })),
        Transform::from_xyz(5.8, 4.2, -3.5),
        ShowcaseSpinner(1.0),
    ));
}

fn spawn_gallery_col1(grid: &mut ChildSpawnerCommands, env: &VutEnvironment, sig_filter: Entity) {
    let col1 = vut! {
        Surface::glass(3) { grow: 1.0, pad_rem: 0.9, gap_rem: 0.65 } [
            Heading("Surfaces & Actions"),
            NumericReadout::hero(142.8) { suffix: " km/h", decimals: 1 },
            Row::center() { gap_rem: 0.4 } [
                UiButton::solid("Primary") { shape: ButtonShape::Pill },
                UiButton::tactile("Tactile") { shape: ButtonShape::Pill },
                UiButton::outline("Outline"),
                UiButton::glass("Glass") { shape: ButtonShape::Pill },
                UiButton::ghost("Ghost"),
                UiButton::danger("Delete") { shape: ButtonShape::Pill },
                IconButton::new("+", "Add")
            ],
            Row { gap_rem: 0.5 } [
                Badge(UiButton::soft("Inbox"), "4"),
                Chip("Frosted") { selected: true },
                Chip("Adaptive"),
                Chip("Accessible")
            ],
            FilterBar(vec![
                FilterItem::with_count("All", 24),
                FilterItem::with_count("Active", 9),
                FilterItem::with_count("Glass", 6),
            ]) { bind: sig_filter },
            Surface::card(2) { theme_scope: "editorial_light", pad_rem: 0.75, gap_rem: 0.4 } [
                Heading("Light Scope"),
                BodyText::muted("Scoped light card inside a dark layout."),
                Row { gap_rem: 0.4 } [
                    UiButton::solid("Continue"),
                    UiButton::outline("Cancel")
                ]
            ],
            Surface::glass(2) { pad_rem: 0.75, gap_rem: 0.35 } [
                Heading("Themes"),
                BodyText::muted("RON, JSON, and DTCG presets with live reload.")
            ]
        ]
    };
    col1.spawn(grid, env);
}

fn spawn_gallery_col2(
    grid: &mut ChildSpawnerCommands,
    env: &VutEnvironment,
    sig_slider: Entity,
    sig_bipolar: Entity,
    sig_toggle: Entity,
    sig_chk_a: Entity,
    sig_seg: Entity,
) {
    let col2 = vut! {
        Surface::liquid(20.0, 0.26) { grow: 1.0, pad_rem: 0.9, gap_rem: 0.65 } [
            Heading("Controls & Liquid Glass"),
            TextInput() { placeholder: "Search tokens or IME text..." },
            Slider("Exposure") {
                min: 0.0,
                max: 1.0,
                initial_value: 0.68,
                with_label: true,
                with_value_readout: true,
                bind: sig_slider
            },
            Slider::bipolar("Balance") {
                initial_value: 0.24,
                with_label: true,
                with_value_readout: true,
                bind: sig_bipolar
            },
            RangeSlider("Frequency Band", 20.0, 20000.0, 1800.0, 12400.0),
            SegmentedControl(&["Day", "Sunset", "Midnight"]) { initial: 1, bind: sig_seg },
            Row { gap_rem: 0.85 } [
                ToggleSwitch("Blur") { start_on: true, bind: sig_toggle },
                Checkbox("Haptics") { checked: true, bind: sig_chk_a },
                Checkbox("Mixed") { indeterminate: true }
            ],
            RadioGroup("Quality", &["High", "Balanced", "Compat"]),
            ProgressBar(0.74),
            Row { gap_rem: 1.2 } [
                Encoder("Drive") { initial_value: 0.66 },
                Fader("Level") { initial_value: 0.72 },
                ColorPicker("Accent", OklchColor::new(0.70, 0.16, 205.0))
            ]
        ]
    };
    col2.spawn(grid, env);
}

fn spawn_gallery_col3(
    grid: &mut ChildSpawnerCommands,
    env: &VutEnvironment,
    sig_tabs: Entity,
    sig_nav: Entity,
) {
    let col3 = vut! {
        Surface::card(2) { grow: 1.0, pad_rem: 0.9, gap_rem: 0.6 } [
            Heading("Data & Navigation"),
            Tabs(&["Metrics", "Layers", "Tokens"]) { bind: sig_tabs } [
                BodyText::muted("Frame time summary"),
                BodyText::muted("Active surface layers"),
                BodyText::muted("Loaded theme presets")
            ],
            DataTable(
                vec![
                    DataTableColumn::text("Pass", 2.0),
                    DataTableColumn::numeric("Time", 1.0),
                ],
                vec![
                    vec![String::from("Blur"), String::from("0.28 ms")],
                    vec![String::from("Layout"), String::from("0.09 ms")],
                    vec![String::from("Idle"), String::from("0 ms")],
                ],
            ),
            Accordion("Scene") { expanded: true } [
                TreeView(vec![
                    TreeItemSpec::branch(
                        "Viewport",
                        vec![
                            TreeItemSpec::leaf("Main Camera"),
                            TreeItemSpec::leaf("HUD Layer"),
                        ],
                    ),
                ])
            ],
            Surface::sunken() { pad_rem: 0.6, gap_rem: 0.35 } [
                BodyText::caption("Loading"),
                Skeleton::line(Val::Percent(92.0)),
                Skeleton::line(Val::Percent(64.0))
            ],
            NavigationBar(vec![
                NavItem::new("H", "Home"),
                NavItem::new("G", "Gallery"),
                NavItem::new("S", "Settings"),
            ]) { active: 1, bind: sig_nav }
        ]
    };
    col3.spawn(grid, env);
}

/// Spawns the complete 3-column All-Widgets Gallery (1440×900) with compact stack frames.
pub fn spawn_all_widgets_gallery(
    commands: &mut Commands,
    camera: Entity,
    actors: &mut ShowcaseActors,
) {
    let sig_slider = commands.spawn(Signal::new(0.68_f32)).id();
    let sig_bipolar = commands.spawn(Signal::new(0.24_f32)).id();
    let sig_toggle = commands.spawn(Signal::new(true)).id();
    let sig_chk_a = commands.spawn(Signal::new(true)).id();
    let sig_seg = commands.spawn(Signal::new(1_usize)).id();
    let sig_filter = commands.spawn(Signal::new(0_usize)).id();
    let sig_nav = commands.spawn(Signal::new(1_usize)).id();
    let sig_tabs = commands.spawn(Signal::new(0_usize)).id();
    let env = VutEnvironment::default();

    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(22.0)),
                row_gap: Val::Px(12.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(root).with_children(|p| {
        let header = vut! {
            Surface::glass(3) { pad_rem: 0.75 } [
                Row::between() { fill_width } [
                    Heading::title("Component Gallery"),
                    Breadcrumb(&["Workspace", "Design System", "Components"])
                ]
            ]
        };
        let hdr_ent = header.spawn(p, &env);
        p.commands().entity(hdr_ent).insert(RtlMirrorRow);

        p.spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(16.0),
                align_items: AlignItems::Stretch,
                ..default()
            },
            RtlMirrorRow,
        ))
        .with_children(|grid| {
            spawn_gallery_col1(grid, &env, sig_filter);
            spawn_gallery_col2(
                grid,
                &env,
                sig_slider,
                sig_bipolar,
                sig_toggle,
                sig_chk_a,
                sig_seg,
            );
            spawn_gallery_col3(grid, &env, sig_tabs, sig_nav);
        });
    });
    actors.banner_text = None;
}

/// Spawns the 2D canvas overlay demo (1280×720) with frosted & liquid glass cards and `Drawer`.
pub fn spawn_overlay_2d_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();
    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::FlexStart,
                align_items: AlignItems::FlexStart,
                column_gap: Val::Px(28.0),
                padding: UiRect::all(Val::Px(28.0)),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(root).with_children(|p| {
        let left = vut! {
            Surface::glass(3) { w: 368.0, pad_rem: 1.0, gap_rem: 0.7 } [
                Heading::title("Glass Depth"),
                Surface::glass_blur(2, 5.0) { pad_rem: 0.65, gap_rem: 0.25 } [
                    BodyText::muted("Light Frost · 5 px")
                ],
                Surface::glass_blur(4, 28.0) { pad_rem: 0.65, gap_rem: 0.25 } [
                    BodyText::muted("Deep Frost · 28 px")
                ],
                Slider("Opacity") { initial_value: 0.72, with_label: true, with_value_readout: true },
                SegmentedControl(&["Frosted", "Liquid", "Tonal"]) { initial: 0 },
                Row { gap_rem: 0.5 } [
                    UiButton::solid("Apply"),
                    UiButton::glass("Preview")
                ]
            ]
        };
        left.spawn(p, &env);

        let modal = vut! {
            Surface::liquid(18.0, 0.26) { w: 368.0, pad_rem: 1.0, gap_rem: 0.65 } [
                Heading::title("Optics & Icons"),
                Row { gap_rem: 0.65 } [
                    vut::SvgIcon::new(vut_core::vector_icons::COMPASS, 20.0),
                    vut::SvgIcon::new(vut_core::vector_icons::SLIDERS, 20.0),
                    vut::SvgIcon::new(vut_core::vector_icons::SEARCH, 20.0),
                    vut::SvgIcon::new(vut_core::vector_icons::LAYERS, 20.0),
                    vut::SvgIcon::new(vut_core::vector_icons::SHIELD, 20.0),
                    vut::SvgIcon::new(vut_core::vector_icons::FOLDER, 20.0),
                    vut::SvgIcon::new(vut_core::vector_icons::BELL, 20.0),
                    vut::SvgIcon::new(vut_core::vector_icons::CHECK, 20.0)
                ],
                NumericReadout::hero(60.0) { suffix: " FPS", decimals: 0 },
                Checkbox("Refraction") { checked: true },
                Row { gap_rem: 0.5 } [
                    UiButton::solid("Confirm"),
                    UiButton::ghost("Dismiss")
                ]
            ]
        };
        modal.spawn(p, &env);

        let drawer = vut! {
            Drawer::new(DrawerSide::End) { width_px: 260.0, open: true } [
                Heading("Layers"),
                TreeView(vec![TreeItemSpec::branch(
                    "Canvas",
                    vec![
                        TreeItemSpec::leaf("Backdrop"),
                        TreeItemSpec::leaf("Stripes"),
                        TreeItemSpec::leaf("Overlay"),
                    ],
                )])
            ]
        };
        drawer.spawn(p, &env);
    });
}

/// Spawns the 3D PBR scene glass HUD overlay with open-hub `RadialMenu` and `BottomSheet` (1280×720).
pub fn spawn_overlay_3d_scene(
    commands: &mut Commands,
    camera: Entity,
    actors: &mut ShowcaseActors,
    show_touch_indicators: bool,
) {
    let env = VutEnvironment::default();
    let sig_radial = commands.spawn(Signal::new(1_usize)).id();

    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::all(Val::Px(24.0)),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    let mut pinch_id = None;
    let mut radial_id = None;
    let mut dot_a = None;
    let mut dot_b = None;
    let mut banner_id = None;

    commands.entity(root).with_children(|p| {
        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_children(|top| {
            TelemetryHud::new("SPEED", 118.4, "KM/H")
                .max(180.0)
                .decimals(1)
                .badge("G5")
                .meta("6 400 RPM")
                .spawn(top, &env);

            let alt_ent = TelemetryHud::new("ALTITUDE", 420.0, "M")
                .max(800.0)
                .dial(false)
                .badge("21° · CLEAR")
                .glass_ramp(vut_core::GlassOpacityRamp::linear(180.0, 0.36, 0.94))
                .contour(ShapeContour::AsymmetricCutCard {
                    cut_tl_px: 16.0,
                    cut_tr_px: 0.0,
                    cut_br_px: 10.0,
                    cut_bl_px: 0.0,
                })
                .spawn(top, &env);
            top.commands()
                .entity(alt_ent)
                .insert(SpringTransform::settled(SpringSpec::SNAPPY));
            pinch_id = Some(alt_ent);
        });

        let pages = vec![
            RadialPage::new(
                "Tools",
                vec![
                    RadialItem::new("cam", "Camera")
                        .meta("F1")
                        .detail("Orbit · F1")
                        .svg(vut_core::vector_icons::COMPASS),
                    RadialItem::new("light", "Lighting")
                        .meta("F2")
                        .detail("Exposure · F2")
                        .svg(vut_core::vector_icons::FLARE),
                    RadialItem::new("layers", "Layers")
                        .meta("F3")
                        .detail("Passes · F3")
                        .svg(vut_core::vector_icons::LAYERS),
                    RadialItem::new("search", "Inspect")
                        .meta("M")
                        .detail("Probe · M")
                        .svg(vut_core::vector_icons::SEARCH),
                    RadialItem::new("audio", "Mixer")
                        .meta("A")
                        .detail("Audio · A")
                        .svg(vut_core::vector_icons::SLIDERS),
                    RadialItem::new("files", "Assets")
                        .meta("T")
                        .detail("Library · T")
                        .svg(vut_core::vector_icons::FOLDER),
                ],
            ),
            RadialPage::new(
                "Presets",
                vec![
                    RadialItem::new("day", "Daylight").detail("Clear Noon"),
                    RadialItem::new("dusk", "Warm").detail("Golden Hour"),
                    RadialItem::new("night", "Dark").detail("Midnight"),
                    RadialItem::new("hc", "Contrast").detail("High Visibility"),
                ],
            ),
        ];
        let radial = RadialMenu::new(pages)
            .pie_wedges(true)
            .wedge_inner_ratio(0.42)
            .wedge_gap_px(5.0)
            .start_open(true)
            .open_center_hub(true)
            .highlighted(4)
            .bind(sig_radial);
        radial_id = Some(radial.spawn(p, &env));

        if show_touch_indicators {
            p.spawn((
                ThemedStyle {
                    radius: Some(RadiusRole::Full),
                    ..ThemedStyle::glass(2)
                },
                GlassSurface::frosted(2),
                Node {
                    position_type: PositionType::Absolute,
                    bottom: Val::Px(96.0),
                    align_self: AlignSelf::Center,
                    padding: UiRect::axes(Val::Px(16.0), Val::Px(8.0)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
            ))
            .with_children(|b| {
                banner_id = Some(
                    b.spawn((
                        Text::new("Multi-Touch & Radial Menu"),
                        ThemedStyle::text(TextRole::BodySm, vut::InkRole::OnSurface),
                    ))
                    .id(),
                );
            });
        }

        // Sleek floating stadium action dock with single-accent hierarchy and 48 dp touch ergonomics.
        p.spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(22.0),
                align_self: AlignSelf::Center,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                padding: UiRect::all(Val::Px(6.0)),
                column_gap: Val::Px(6.0),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            ThemedStyle {
                radius: Some(RadiusRole::Full),
                ..ThemedStyle::glass(3)
            },
            GlassSurface::frosted(3).to_opaque_linear(90.0, 0.42, 0.92),
        ))
        .with_children(|dock| {
            UiButton::solid("Recenter")
                .shape(ButtonShape::Pill)
                .spawn(dock, &env);
            UiButton::ghost("Snapshot")
                .shape(ButtonShape::Pill)
                .spawn(dock, &env);
            UiButton::ghost("Theme")
                .shape(ButtonShape::Pill)
                .spawn(dock, &env);
        });

        if show_touch_indicators {
            let spawn_dot = |p: &mut ChildSpawnerCommands, label: &str| {
                p.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(-80.0),
                        top: Val::Px(-80.0),
                        width: Val::Px(46.0),
                        height: Val::Px(46.0),
                        border: UiRect::all(Val::Px(3.0)),
                        border_radius: BorderRadius::all(Val::Px(23.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.30, 0.85, 1.0, 0.28)),
                    BorderColor::all(Color::srgba(0.60, 0.95, 1.0, 0.92)),
                    ZIndex(999),
                    Pickable::IGNORE,
                ))
                .with_children(|d| {
                    d.spawn((
                        Text::new(label),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(12.0),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                    ));
                })
                .id()
            };
            dot_a = Some(spawn_dot(p, "T1"));
            dot_b = Some(spawn_dot(p, "T2"));
        }
    });

    actors.pinch_badge = pinch_id;
    actors.radial_entity = radial_id;
    actors.touch_dot_a = dot_a;
    actors.touch_dot_b = dot_b;
    actors.banner_text = banner_id;
    actors.camera_3d = Some(camera);
}

/// Spawns the responsive Mobile Portrait (`390×844`) or Mobile Landscape (`844×390`) layout.
pub fn spawn_mobile_scene(commands: &mut Commands, camera: Entity, landscape: bool) {
    let env = VutEnvironment::default();
    let sig_nav = commands.spawn(Signal::new(2_usize)).id();

    let outer = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(outer).with_children(|screen| {
        screen
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: if landscape {
                        FlexDirection::Row
                    } else {
                        FlexDirection::Column
                    },
                    align_items: AlignItems::Stretch,
                    justify_content: JustifyContent::SpaceBetween,
                    row_gap: Val::Px(12.0),
                    column_gap: Val::Px(12.0),
                    ..default()
                },
                SafeAreaNode {
                    base_padding: 12.0,
                    avoid_keyboard: !landscape,
                },
            ))
            .with_children(|p| {
                if landscape {
                    let rail = vut! {
                        NavigationRail(vec![
                            NavItem::new("H", "Home"),
                            NavItem::new("M", "Map"),
                            NavItem::new("C", "Controls"),
                            NavItem::new("S", "Settings"),
                        ]) { active: 2, bind: sig_nav }
                    };
                    rail.spawn(p, &env);
                }

                p.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(12.0),
                        column_gap: Val::Px(12.0),
                        ..default()
                    },
                    ResponsiveStack::row_at(vut_core::WidthClass::Medium),
                ))
                .with_children(|body| {
                    let card1 = vut! {
                        Surface::glass(3) { grow: 1.0, pad_rem: 0.9, gap_rem: 0.55 } [
                            Heading::title(if landscape { "Landscape" } else { "Quick Note" }),
                            TextInput() { placeholder: "Write a message..." },
                            Row { gap_rem: 0.5 } [
                                UiButton::solid("Send") { shape: ButtonShape::Pill },
                                UiButton::soft("Draft") { shape: ButtonShape::Pill }
                            ]
                        ]
                    };
                    card1.spawn(body, &env);

                    let card2 = vut! {
                        Surface::card(2) { grow: 1.0, pad_rem: 0.9, gap_rem: 0.55 } [
                            Heading("Display"),
                            Slider("Brightness") { initial_value: 0.80, with_label: true, with_value_readout: true },
                            SegmentedControl(&["Auto", "Light", "Dark"]) { initial: 0 },
                            Checkbox("Haptic Feedback") { checked: true }
                        ]
                    };
                    card2.spawn(body, &env);
                });

                if !landscape {
                    let nav = vut! {
                        NavigationBar(vec![
                            NavItem::vector(IconGlyph::Home, "Home"),
                            NavItem::vector(IconGlyph::Search, "Explore"),
                            NavItem::vector(IconGlyph::Layers, "Notes"),
                            NavItem::vector(IconGlyph::Sliders, "Settings"),
                        ]) { active: 2, bind: sig_nav }
                    };
                    nav.spawn(p, &env);
                }
            });

        // Realistic mobile keycap keyboard in portrait demonstrating safe-area keyboard avoidance
        if !landscape {
            super::vector_scene::spawn_mobile_soft_keyboard(screen, &env);
        }
    });
}

/// Spawns the Keyboard / Accessibility / Modal Focus-Trap / IME / Live-Theme Video 1 scene.
pub fn spawn_video_keyboard_scene(
    commands: &mut Commands,
    camera: Entity,
    actors: &mut ShowcaseActors,
) {
    let env = VutEnvironment::default();
    let sig_slider = commands.spawn(Signal::new(35.0_f32)).id();
    let sig_seg = commands.spawn(Signal::new(0_usize)).id();

    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::all(Val::Px(28.0)),
                row_gap: Val::Px(16.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    let mut trigger_btn = None;
    let mut slider_ent = None;
    let mut input_ent = None;
    let mut seg_ent = None;
    let mut counter_ent = None;
    let mut banner_ent = None;
    let mut modal_scrim = None;
    let mut modal_card = None;
    let mut modal_close = None;

    commands.entity(root).with_children(|p| {
        p.spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(18.0), Val::Px(12.0)),
                ..default()
            },
            ThemedStyle::glass(3),
            GlassSurface::frosted(3),
        ))
        .with_children(|h| {
            h.spawn((
                Text::new("Keyboard, AccessKit, IME & Live Themes"),
                ThemedStyle::text(TextRole::Title, vut::InkRole::OnSurface),
            ));
            // High-contrast pill behind step status text (never cyan/coral directly over red glass)
            h.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(12.0), Val::Px(5.0)),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(vut::SurfaceRole::ContainerHigh),
                    radius: Some(vut::RadiusRole::Full),
                    ..default()
                },
            ))
            .with_children(|pill| {
                banner_ent = Some(
                    pill.spawn((
                        Text::new("Step 1: Tab Focus Traversal + Glow Focus Ring"),
                        ThemedStyle::text(TextRole::Label, vut::InkRole::OnSurface),
                    ))
                    .id(),
                );
            });
        });

        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(20.0),
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                Node {
                    flex_grow: 1.2,
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(20.0)),
                    row_gap: Val::Px(14.0),
                    ..default()
                },
                ThemedStyle::glass(3),
                GlassSurface::frosted(3),
            ))
            .with_children(|left| {
                left.spawn((
                    Text::new("Focusable Controls & IME Input"),
                    ThemedStyle::text(TextRole::Headline, vut::InkRole::OnSurface),
                ));
                let btn = UiButton::solid("Open Modal (Tab Target 1)").spawn(left, &env);
                trigger_btn = Some(btn);
                let ti = TextInput::new()
                    .placeholder("Type or compose IME text...")
                    .spawn(left, &env);
                left.commands().entity(ti).insert(InsetShadowSurface::default());
                input_ent = Some(ti);
                let sl = Slider::new("Audio Gain")
                    .min(0.0)
                    .max(100.0)
                    .initial_value(35.0)
                    .with_label(true)
                    .with_value_readout(true)
                    .bind(sig_slider)
                    .spawn(left, &env);
                slider_ent = Some(sl);
                seg_ent = Some(
                    SegmentedControl::new(&[
                        "Frosted Dark",
                        "Editorial Light",
                        "Liquid Glass",
                        "Warm Sunset",
                    ])
                    .initial(0)
                    .bind(sig_seg)
                    .spawn(left, &env),
                );
                Checkbox::new("Screen Reader Live Announcements")
                    .checked(true)
                    .spawn(left, &env);
            });

            row.spawn((
                Node {
                    flex_grow: 0.9,
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(20.0)),
                    row_gap: Val::Px(14.0),
                    ..default()
                },
                ThemedStyle::card(2),
            ))
            .with_children(|right| {
                right.spawn((
                    Text::new("Spring Counter & AccessKit"),
                    ThemedStyle::text(TextRole::Headline, vut::InkRole::OnSurface),
                ));
                let mut anim = AnimatedNumber::new(35.0);
                anim.suffix = String::from(" %");
                anim.decimals = 1;
                counter_ent = Some(
                    right
                        .spawn((
                            Text::new("35.0 %"),
                            ThemedStyle::text(TextRole::NumericLg, vut::InkRole::Accent),
                            anim,
                            A11yNode::new(A11yRole::StaticText).label("Live Gain Percentage"),
                        ))
                        .id(),
                );
                DataTable::new(
                    vec![
                        DataTableColumn::text("A11y Check", 2.0),
                        DataTableColumn::text("Status", 1.0),
                    ],
                    vec![
                        vec![String::from("Tab Traversal"), String::from("Active")],
                        vec![String::from("Focus Trap"), String::from("Scoped")],
                        vec![String::from("IME Preedit"), String::from("Supported")],
                        vec![String::from("AccessKit"), String::from("Two-Way")],
                    ],
                )
                .spawn(right, &env);
            });
        });

        // Fullscreen dimming scrim veil behind modal dialog (cleanly separates modal from background)
        modal_scrim = Some(
            p.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    display: Display::None,
                    ..default()
                },
                ZIndex(vut::portal::Z_MODAL - 1),
                BackgroundColor(Color::srgba(0.02, 0.03, 0.06, 0.62)),
                Pickable::IGNORE,
            ))
            .id(),
        );

        let m_ent = p
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(420.0),
                    top: Val::Px(210.0),
                    width: Val::Px(440.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(22.0)),
                    row_gap: Val::Px(12.0),
                    display: Display::None,
                    ..default()
                },
                ZIndex(vut::portal::Z_MODAL),
                ThemedStyle::glass(4),
                GlassSurface::frosted(4),
                Presence::modal(false),
                SubtreeOpacity(0.0),
                A11yNode::new(A11yRole::Dialog)
                    .label("Modal Focus Trap")
                    .modal(true),
            ))
            .with_children(|m| {
                m.spawn((
                    Text::new("Scoped Modal Dialog"),
                    ThemedStyle::text(TextRole::Title, vut::InkRole::OnSurface),
                ));
                m.spawn((
                    Text::new("Tab is trapped inside FocusScope(42). Press Escape to close and restore focus to opener."),
                    ThemedStyle::text(TextRole::BodySm, vut::InkRole::OnSurface),
                ));
                let close = UiButton::solid("Close (Escape)").spawn(m, &env);
                m.commands()
                    .entity(close)
                    .insert((FocusScope(42), TabIndex(100)));
                modal_close = Some(close);
            })
            .id();
        modal_card = Some(m_ent);
    });

    actors.trigger_btn = trigger_btn;
    actors.slider_entity = slider_ent;
    actors.text_input_entity = input_ent;
    actors.seg_entity = seg_ent;
    actors.counter_entity = counter_ent;
    actors.banner_text = banner_ent;
    actors.modal_scrim = modal_scrim;
    actors.modal_card = modal_card;
    actors.modal_close_btn = modal_close;
}
