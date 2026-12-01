//! Draggable floating windows and split-pane docking showcase (`09_windows_and_docking.png`).

use bevy::prelude::*;
use vut::{
    ButtonShape, Checkbox, ColorPicker, Column, CornerEdges, Encoder, GlassSurface, HasModifier,
    Heading, NavItem, NavigationBar, RadiusRole, Row, SafeAreaNode, SegmentedControl, Signal,
    Slider, Surface, SurfaceRole, ThemedStyle, ToggleSwitch, TreeItemSpec, TreeView, UiButton,
    VutEnvironment, Widget,
    docking::{
        manager::DockArea,
        split_pane::{SplitDivider, SplitPane},
        window::SubWindow,
    },
    vut,
};
use vut_core::{OklchColor, TextRole};

/// Spawns a live 3D workspace framed by docked `SplitPane` + `DockArea` panels,
/// draggable `SplitDivider` bars, and a frosted floating `SubWindow` over the 3D scene.
pub fn spawn_docking_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();

    let drag_boundary = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(14.0)),
                row_gap: Val::Px(10.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(drag_boundary).with_children(|root| {
        // Compact frosted top workspace bar
        root.spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(16.0), Val::Px(9.0)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
            ThemedStyle::glass(3),
            GlassSurface::frosted(3),
        ))
        .with_children(|bar| {
            bar.spawn((
                Text::new("Studio Workspace"),
                ThemedStyle::text(TextRole::Title, vut::InkRole::OnSurface),
            ));
            bar.spawn((
                Text::new("Outliner · Viewport · Inspector"),
                ThemedStyle::text(TextRole::Caption, vut::InkRole::OnSurfaceMuted),
            ));
        });

        // Main SplitPane: Left DockArea (Scene Outliner) | Transparent 3D Viewport | Right DockArea (Inspector)
        let left_dock = DockArea::new()
            .state_key("dock_left")
            .width(Val::Px(250.0))
            .height(Val::Percent(100.0))
            .children((SubWindow::new("Scene Outliner", drag_boundary)
                .frosted(true)
                .docked(true)
                .state_key("win_outliner")
                .children((vut! {
                    Column { grow: 1.0, pad_rem: 0.7, gap_rem: 0.55 } [
                        TreeView(vec![
                            TreeItemSpec::branch(
                                "3D Stage",
                                vec![
                                    TreeItemSpec::leaf("Hero Torus"),
                                    TreeItemSpec::leaf("Coastal Pillars (4)"),
                                    TreeItemSpec::leaf("Sun & Beacon Orbs"),
                                    TreeItemSpec::leaf("Camera3d + Glass"),
                                ],
                            ),
                            TreeItemSpec::branch(
                                "Dock Layout",
                                vec![
                                    TreeItemSpec::leaf("Left DockArea"),
                                    TreeItemSpec::leaf("Right DockArea"),
                                    TreeItemSpec::leaf("Floating Window"),
                                ],
                            ),
                        ]),
                        Row::center() { gap_rem: 0.4 } [
                            UiButton::tactile("Reset Dock") { shape: ButtonShape::Pill },
                            UiButton::glass("Float") { shape: ButtonShape::Pill }
                        ]
                    ]
                },)),));

        let center_viewport = Column::new().flex_grow(1.0).height(Val::Percent(100.0));

        let right_dock = DockArea::new()
            .state_key("dock_right")
            .width(Val::Px(310.0))
            .height(Val::Percent(100.0))
            .children((SubWindow::new("Inspector", drag_boundary)
                .frosted(true)
                .docked(true)
                .state_key("win_inspector")
                .children((vut! {
                    Column { grow: 1.0, pad_rem: 0.75, gap_rem: 0.65 } [
                        Heading("Material Optics"),
                        Slider("Exposure") {
                            min: 0.0,
                            max: 1.0,
                            initial_value: 0.72,
                            with_label: true,
                            with_value_readout: true
                        },
                        Slider("Roughness") {
                            min: 0.0,
                            max: 1.0,
                            initial_value: 0.28,
                            with_label: true,
                            with_value_readout: true
                        },
                        Checkbox("Specular Catchlight") { checked: true },
                        Row::center() { gap_rem: 1.4, margin: UiRect::bottom(Val::Px(18.0)) } [
                            Encoder("Blur") { initial_value: 0.65 },
                            Encoder("Sheen") { initial_value: 0.48 }
                        ],
                        ColorPicker("Tint", OklchColor::new(0.72, 0.16, 205.0))
                    ]
                },)),));

        let split = SplitPane::new(camera)
            .state_key("workspace_split")
            .row()
            .width(Val::Percent(100.0))
            .flex_grow(1.0)
            .border(UiRect::ZERO)
            .col_gap(Val::Px(6.0))
            .children((
                left_dock,
                SplitDivider::new().width(Val::Px(3.0)).corner_radius(2.0),
                center_viewport,
                SplitDivider::new().width(Val::Px(3.0)).corner_radius(2.0),
                right_dock,
            ));
        split.spawn(root, &env);

        // Draggable frosted floating SubWindow positioned over the live 3D center viewport
        let floating = SubWindow::new("Color Grading", drag_boundary)
            .frosted(true)
            .state_key("win_grading")
            .absolute()
            .left(Val::Px(455.0))
            .top(Val::Px(455.0))
            .width(Val::Px(350.0))
            .height(Val::Auto)
            .flex_grow(0.0)
            .children((vut! {
                Column { pad_rem: 0.85, gap_rem: 0.65 } [
                    Slider::bipolar("Temperature") {
                        initial_value: 0.26,
                        with_label: true,
                        with_value_readout: true
                    },
                    Row::center() { gap_rem: 0.5 } [
                        UiButton::solid("Apply") { shape: ButtonShape::Pill },
                        UiButton::glass("Compare") { shape: ButtonShape::Pill },
                        UiButton::tactile("Reset") { shape: ButtonShape::Pill }
                    ]
                ]
            },));
        let float_ent = floating.spawn(root, &env);
        root.commands().entity(float_ent).insert(ZIndex(40));
    });
}

/// Spawns a flat native-mobile-OS app screen (`10_mobile_native_flat.png`, `mobile_native_light`)
/// with zero glass blur, clean grouped white cards, hairline borders, and a flush edge-to-edge
/// bottom tab bar (`CornerEdges::None` / `0 px` square corners).
pub fn spawn_mobile_native_flat_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();
    let sig_nav = commands.spawn(Signal::new(3_usize)).id();
    let sig_wifi = commands.spawn(Signal::new(true)).id();
    let sig_haptics = commands.spawn(Signal::new(true)).id();
    let sig_low_power = commands.spawn(Signal::new(true)).id();
    let sig_seg = commands.spawn(Signal::new(1_usize)).id();

    let outer = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
            ThemedStyle {
                surface: Some(SurfaceRole::Canvas),
                force_borderless: true,
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(outer).with_children(|screen| {
        // Flush flat top app header bar (square edges, crisp hairline divider)
        screen
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::new(Val::Px(18.0), Val::Px(18.0), Val::Px(28.0), Val::Px(14.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(2.0),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::Surface),
                    border: Some(vut::BorderRole::OutlineSubtle),
                    radius: Some(RadiusRole::None),
                    corner_edges: CornerEdges::None,
                    ..default()
                },
            ))
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new("Settings"),
                    ThemedStyle::text(TextRole::Headline, vut::InkRole::OnSurface),
                ));
                hdr.spawn((
                    Text::new("Mobile Native Light  |  Flat, Zero Blur, 0 Hz Idle Reactive"),
                    ThemedStyle::text(TextRole::Caption, vut::InkRole::OnSurfaceMuted),
                ));
            });

        // Main scrollable-style grouped flat cards inside SafeArea horizontal padding
        screen
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(14.0),
                    ..default()
                },
                SafeAreaNode {
                    base_padding: 16.0,
                    avoid_keyboard: false,
                },
            ))
            .with_children(|body| {
                let appearance = vut! {
                    Surface::card(0) { pad_rem: 0.9, gap_rem: 0.7 } [
                        Heading("Appearance & Display"),
                        SegmentedControl(&["System", "Light", "Dark"]) { initial: 1, bind: sig_seg },
                        Slider("Text Scale") {
                            min: 0.85,
                            max: 1.35,
                            initial_value: 1.0,
                            with_label: true,
                            with_value_readout: true
                        }
                    ]
                };
                appearance.spawn(body, &env);

                let power = vut! {
                    Surface::card(0) { pad_rem: 0.9, gap_rem: 0.65 } [
                        Heading("Power & Input"),
                        ToggleSwitch("Reactive 0 Hz Idle") {
                            start_on: true,
                            full_width: true,
                            bind: sig_low_power
                        },
                        vut::widgets::divider::Divider::new().horizontal(),
                        ToggleSwitch("Haptic Feedback") {
                            start_on: true,
                            full_width: true,
                            bind: sig_haptics
                        },
                        vut::widgets::divider::Divider::new().horizontal(),
                        ToggleSwitch("Wi-Fi Sync Only") {
                            start_on: true,
                            full_width: true,
                            bind: sig_wifi
                        }
                    ]
                };
                power.spawn(body, &env);

                let actions = vut! {
                    Row::center() { gap_rem: 0.6 } [
                        UiButton::solid("Save Preferences") { shape: ButtonShape::Pill },
                        UiButton::soft("Reset") { shape: ButtonShape::Pill }
                    ]
                };
                actions.spawn(body, &env);
            });

        // Flush edge-to-edge native bottom tab bar (0 px square corners, solid white, zero glass)
        let nav = vut! {
            NavigationBar(vec![
                NavItem::new("H", "Home"),
                NavItem::new("?", "Search"),
                NavItem::new("G", "Library"),
                NavItem::new("S", "Settings"),
            ]) { active: 3, bind: sig_nav, flush: true, frosted: false }
        };
        nav.spawn(screen, &env);
    });
}
