//! Showcase scenes for the 11 Mobile & Hybrid UI widgets (`11_mobile_hybrid_suite.png`)
//! and the 10 Game UI & HUD widgets over live 3D (`12_game_hud_suite.png`).

use core::f32::consts::{FRAC_PI_2, TAU};

use bevy::prelude::*;
use vut::{
    AlertDialog, AlertDialogTone, AppBar, ArcGauge, Avatar, AvatarSize, AvatarStatus, BodyText,
    ButtonShape, Carousel, Column, CompassBar, CompassPoi, ContourSurface, CooldownIcon,
    DatePicker, EmptyState, GlassSurface, HasModifier, Heading, InputPromptBadge,
    InputPromptBinding, InventoryGrid, InventoryItem, ItemRarity, ListTile, ListTileTrailing,
    MinimapBlip, MinimapFrame, MinimapOrientation, PullToRefreshBar, PullToRefreshPhase,
    PullToRefreshState, ResourceBar, ResourceBarTone, Row, ScrollView, SearchBar, SegmentDisplay,
    Select, SelectOption, ShapeContour, Spinner, Stepper, StylizedSurfaceSpec, SubtitleBox,
    SubtitleEntry, SubtitleQueue, Surface, TextArea, ThemedStyle, TimePicker, ToastHost,
    ToastQueue, ToastRequest, ToastSeverity, UiButton, VutEnvironment, Widget, WorldSpaceMarker,
    builder::Label as VutLabel,
};
use vut_core::{CivilDate, CivilTime, ClockFormat, EdgeFadeSpec, IconGlyph, RgbaColor, TextRole};

/// Spawns a 3-column showcase displaying all 11 Mobile & Hybrid VUT widgets cleanly.
pub fn spawn_mobile_hybrid_suite_scene(
    commands: &mut Commands,
    camera: Entity,
    toast_queue: &mut ToastQueue,
) {
    let env = VutEnvironment::default();
    toast_queue.push(
        ToastRequest::info("sync_ok", "Workspace synced to cloud")
            .severity(ToastSeverity::Success)
            .with_action("Undo"),
    );

    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(16.0)),
                row_gap: Val::Px(12.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    let mut scroll_ent = Entity::PLACEHOLDER;

    commands.entity(root).with_children(|col| {
        AppBar::new("Mobile & Hybrid")
            .with_back_button()
            .frosted(true)
            .trailing((
                Spinner::circular().size(22.0),
                Avatar::new("Ada Lovelace")
                    .size(AvatarSize::Sm)
                    .status(AvatarStatus::Online),
            ))
            .spawn(col, &env);

        col.spawn(Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            column_gap: Val::Px(14.0),
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_children(|grid| {
            // Column 1: SearchBar, Select (expanded), ListTiles, Stepper, Linear Spinner
            grid.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    row_gap: Val::Px(10.0),
                    ..default()
                },
                ThemedStyle::glass(2),
                GlassSurface::frosted(2),
            ))
            .with_children(|c1| {
                Heading::new("Search, Select & Settings Rows").spawn(c1, &env);
                SearchBar::new()
                    .placeholder("Search settings...")
                    .initial_query("Display Optics")
                    .spawn(c1, &env);
                Select::new(
                    "Render Quality",
                    vec![
                        SelectOption::new("ultra", "Ultra Frosted Glass (60 Hz)"),
                        SelectOption::new("balanced", "Balanced Hybrid (Adaptive)"),
                        SelectOption::new("flat", "Native Mobile Flat (Low Power)"),
                    ],
                )
                .selected(Some(0))
                .start_open(true)
                .searchable(true)
                .spawn(c1, &env);
                ListTile::new("wifi", "Wireless Sync")
                    .subtitle("Low-latency local mesh")
                    .icon(IconGlyph::Sliders)
                    .trailing(ListTileTrailing::ValueWithChevron("5 GHz".into()))
                    .spawn(c1, &env);
                ListTile::new("updates", "Notifications")
                    .subtitle("Interactive snackbars & haptics")
                    .icon(IconGlyph::Layers)
                    .trailing(ListTileTrailing::Badge("3 New".into()))
                    .spawn(c1, &env);
                Row::center()
                    .col_gap(Val::Px(12.0))
                    .children((
                        Stepper::new("Voices", 1.0, 32.0, 12.0).step(2.0),
                        Spinner::linear().size(150.0),
                    ))
                    .spawn(c1, &env);
            });

            // Column 2: DatePicker, TimePicker, TextArea
            grid.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    row_gap: Val::Px(10.0),
                    align_items: AlignItems::Center,
                    ..default()
                },
                ThemedStyle::glass(2),
                GlassSurface::frosted(2),
            ))
            .with_children(|c2| {
                Heading::new("Calendar, Clock & Multi-Line Editor").spawn(c2, &env);
                DatePicker::new("Release Date", CivilDate::new(2026, 11, 26))
                    .width(Val::Percent(100.0))
                    .spawn(c2, &env);
                TimePicker::new("Reminder", CivilTime::new(9, 30))
                    .format(ClockFormat::Hour12)
                    .spawn(c2, &env);
                TextArea::new("Session Notes")
                    .initial_value(
                        "Multi-line TextArea:\n• IME preedit & portable clipboard\n• Shift+Enter submits cleanly",
                    )
                    .spawn(c2, &env);
            });

            // Column 3: PullToRefresh, Carousel, EmptyState, Avatars
            grid.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    row_gap: Val::Px(10.0),
                    ..default()
                },
                ThemedStyle::glass(2),
                GlassSurface::frosted(2),
            ))
            .with_children(|c3| {
                Heading::new("Pager, Pull-to-Refresh & Feedback").spawn(c3, &env);
                scroll_ent = ScrollView::new().height(Val::Px(4.0)).spawn(c3, &env);
                PullToRefreshBar::new(scroll_ent).spawn(c3, &env);
                Carousel::new("Onboarding", 3)
                    .pages((
                        Surface::card(1)
                            .padding(UiRect::all(Val::Px(14.0)))
                            .children((
                                Column::new().row_gap(Val::Px(4.0)).children((
                                    Heading::new("Page 1 · Touch & Swipe Pager"),
                                    BodyText::muted(
                                        "Swipe horizontally with TouchGestureArena or tap 48 dp dots.",
                                    ),
                                )),
                            )),
                        VutLabel::new("Page 2"),
                        VutLabel::new("Page 3"),
                    ))
                    .spawn(c3, &env);
                EmptyState::new(
                    IconGlyph::Search,
                    "No Offline Caches",
                    "Pull down to refresh assets or import a theme manifest.",
                )
                .action((UiButton::solid("Import Theme").shape(ButtonShape::Pill),))
                .spawn(c3, &env);
                Row::center()
                    .col_gap(Val::Px(10.0))
                    .children((
                        Avatar::new("Grace Hopper")
                            .size(AvatarSize::Md)
                            .status(AvatarStatus::Online),
                        Avatar::new("Alan Turing")
                            .size(AvatarSize::Md)
                            .status(AvatarStatus::Away),
                        Avatar::new("Katherine Johnson")
                            .size(AvatarSize::Md)
                            .status(AvatarStatus::Busy),
                    ))
                    .spawn(c3, &env);
                // Inline AlertDialog preview (closed modal scaffold + live ToastHost)
                AlertDialog::new("Reset Workspace", "Restore default layout?")
                    .tone(AlertDialogTone::Destructive)
                    .open(false)
                    .spawn(c3, &env);
            });
        });

        ToastHost::new().spawn(col, &env);
    });

    commands.entity(scroll_ent).insert(PullToRefreshState {
        phase: PullToRefreshPhase::Refreshing,
        progress: 1.0,
        ..default()
    });
}

/// Marker on the HUD weapon capacitor percentage readout synced with the live [`ArcGauge`].
#[derive(Component, Debug, Clone, Copy)]
pub struct HudCapacitorReadout;

/// Spawns a cohesive, uncluttered tactical action HUD over the atmospheric 3D relay canyon
/// (`12_game_hud_suite.png` & `video_05_hud_combat_60fps.mp4`).
pub fn spawn_game_hud_suite_scene(
    commands: &mut Commands,
    camera: Entity,
    subtitle_queue: &mut SubtitleQueue,
) {
    let env = VutEnvironment::default();
    subtitle_queue.push(SubtitleEntry::new(
        "NAVIGATOR",
        "Entering orbital relay perimeter.",
        1.6,
    ));

    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    let left_wing_spec = StylizedSurfaceSpec::from_contour(ShapeContour::Rect)
        .with_fill(RgbaColor::new(0.028, 0.036, 0.058, 0.72))
        .with_edge_fade(EdgeFadeSpec::fade_right(0.36));
    let right_wing_spec = StylizedSurfaceSpec::from_contour(ShapeContour::Rect)
        .with_fill(RgbaColor::new(0.028, 0.036, 0.058, 0.72))
        .with_edge_fade(EdgeFadeSpec::fade_left(0.38));

    commands.entity(root).with_children(|hud| {
        // Diegetic 3D-to-2D WorldSpaceMarkers: 1 floating above hero spire + 1 clamped to right edge.
        WorldSpaceMarker::new(Vec3::new(0.0, 3.65, -3.2), "RELAY CORE").spawn(hud, &env);
        WorldSpaceMarker::new(Vec3::new(14.0, 2.2, -2.5), "EXTRACTION").spawn(hud, &env);

        // Top-Center Open-Air Edge-Faded Tactical CompassBar
        hud.spawn(Node {
            position_type: PositionType::Absolute,
            top: Val::Px(14.0),
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            justify_content: JustifyContent::Center,
            ..default()
        })
        .with_children(|top| {
            CompassBar::new(34.0)
                .width(440.0)
                .pois(vec![
                    CompassPoi {
                        tag: "HQ".into(),
                        bearing_deg: 12.0,
                        distance_meters: 140.0,
                    },
                    CompassPoi {
                        tag: "A".into(),
                        bearing_deg: 56.0,
                        distance_meters: 82.0,
                    },
                ])
                .spawn(top, &env);
        });

        // Top-Right Precision Circular Radar + Minimal Mission Clock
        hud.spawn(Node {
            position_type: PositionType::Absolute,
            top: Val::Px(18.0),
            right: Val::Px(24.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: Val::Px(8.0),
            ..default()
        })
        .with_children(|mr| {
            MinimapFrame::new(152.0)
                .orientation(MinimapOrientation::NorthLock)
                .heading(34.0)
                .blips(vec![
                    MinimapBlip {
                        offset: Vec2::new(0.42, 0.36),
                        hostile: true,
                    },
                    MinimapBlip {
                        offset: Vec2::new(-0.34, 0.50),
                        hostile: false,
                    },
                    MinimapBlip {
                        offset: Vec2::new(0.18, -0.44),
                        hostile: false,
                    },
                ])
                .spawn(mr, &env);
            mr.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                ..default()
            })
            .with_children(|meta| {
                meta.spawn((
                    Text::new("SEC-04"),
                    TextLayout::no_wrap(),
                    ThemedStyle::text(TextRole::Caption, vut::InkRole::OnSurfaceMuted),
                    TextShadow {
                        offset: Vec2::new(0.0, 1.0),
                        color: Color::srgba(0.0, 0.0, 0.0, 0.85),
                    },
                    Pickable::IGNORE,
                ));
                SegmentDisplay::clock(1, 42)
                    .dimensions(64.0, 18.0)
                    .colors(
                        RgbaColor::new(0.96, 0.78, 0.36, 1.0),
                        RgbaColor::new(0.24, 0.20, 0.14, 0.20),
                        RgbaColor::new(1.0, 0.70, 0.22, 0.35),
                    )
                    .style(0.09, 0.28)
                    .spawn(meta, &env);
            });
        });

        // Bottom-Left Borderless Floating Vitals & Quick-Belt Cluster (no outer card box!)
        hud.spawn(Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(24.0),
            left: Val::Px(28.0),
            width: Val::Px(288.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(10.0),
            ..default()
        })
        .with_children(|bl| {
            bl.spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(10.0),
                    padding: UiRect {
                        left: Val::Px(0.0),
                        right: Val::Px(14.0),
                        top: Val::Px(8.0),
                        bottom: Val::Px(8.0),
                    },
                    ..default()
                },
                ContourSurface::new(left_wing_spec),
            ))
            .with_children(|wing| {
                // Crisp 3 px signal-vermilion left structural anchor hairline.
                wing.spawn((
                    Node {
                        width: Val::Px(3.0),
                        align_self: AlignSelf::Stretch,
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.98, 0.34, 0.28)),
                    Pickable::IGNORE,
                ));
                wing.spawn(Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|vitals| {
                    ResourceBar::new("HULL", 68.0, 100.0)
                        .tone(ResourceBarTone::Health)
                        .segments(5)
                        .shield(0.35)
                        .initial_trail(0.84)
                        .height(11.0)
                        .spawn(vitals, &env);
                    ResourceBar::new("BOOST", 84.0, 100.0)
                        .tone(ResourceBarTone::Energy)
                        .height(7.0)
                        .spawn(vitals, &env);
                });
            });

            // Single-row compact tactical quick-pouch cleanly aligned under vitals.
            let mut belt = InventoryGrid::new(
                "Quick Belt",
                4,
                1,
                vec![
                    Some(InventoryItem {
                        id: "medkit".into(),
                        label: "Repair Kit".into(),
                        icon: IconGlyph::Plus,
                        stack_count: 3,
                        rarity: ItemRarity::Uncommon,
                    }),
                    Some(InventoryItem {
                        id: "core".into(),
                        label: "Solar Core".into(),
                        icon: IconGlyph::Sun,
                        stack_count: 1,
                        rarity: ItemRarity::Legendary,
                    }),
                    Some(InventoryItem {
                        id: "shield".into(),
                        label: "Phase Cell".into(),
                        icon: IconGlyph::Layers,
                        stack_count: 5,
                        rarity: ItemRarity::Epic,
                    }),
                    Some(InventoryItem {
                        id: "scanner".into(),
                        label: "Radar".into(),
                        icon: IconGlyph::Search,
                        stack_count: 1,
                        rarity: ItemRarity::Rare,
                    }),
                ],
            );
            belt.slot_size_px = 48.0;
            belt.spawn(bl, &env);
        });

        // Bottom-Center Borderless Floating Chamfered Ability Row + Contextual Prompt
        hud.spawn(Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(24.0),
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            column_gap: Val::Px(12.0),
            ..default()
        })
        .with_children(|bar| {
            CooldownIcon::new("pulse", "Solar Pulse", IconGlyph::Sun, 6.0)
                .prompt(InputPromptBinding::new("Q", "LB", "TAP"))
                .spawn(bar, &env);
            CooldownIcon::new("phase", "Phase Dash", IconGlyph::Layers, 5.0)
                .initial_remaining(2.4)
                .prompt(InputPromptBinding::new("E", "RB", "TAP"))
                .spawn(bar, &env);
            CooldownIcon::new("repair", "Nano Patch", IconGlyph::Plus, 8.0)
                .charges(3)
                .initial_remaining(4.2)
                .prompt(InputPromptBinding::new("R", "Y", "TAP"))
                .spawn(bar, &env);
            bar.spawn((
                Node {
                    width: Val::Px(1.0),
                    height: Val::Px(28.0),
                    margin: UiRect::horizontal(Val::Px(4.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.16)),
                Pickable::IGNORE,
            ));
            bar.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                    align_items: AlignItems::Center,
                    border_radius: BorderRadius::all(Val::Px(5.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.032, 0.042, 0.068, 0.72)),
            ))
            .with_children(|prompt_bg| {
                InputPromptBadge::new(InputPromptBinding::new("F", "X", "HOLD"), "Scan Relay")
                    .spawn(prompt_bg, &env);
            });
        });

        // Bottom-Right Kinetic Weapon & Charge Telemetry Cluster
        hud.spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(24.0),
                right: Val::Px(28.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                padding: UiRect {
                    left: Val::Px(18.0),
                    right: Val::Px(0.0),
                    top: Val::Px(10.0),
                    bottom: Val::Px(10.0),
                },
                ..default()
            },
            ContourSurface::new(right_wing_spec),
        ))
        .with_children(|weapon| {
            weapon
                .spawn(Node {
                    width: Val::Px(58.0),
                    height: Val::Px(58.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                })
                .with_children(|ring_host| {
                    ArcGauge::new(82.0, 100.0)
                        .diameter(58.0)
                        .inner_radius_ratio(0.76)
                        .angles(-FRAC_PI_2, TAU * 0.78)
                        .rounded_caps(true)
                        .track_color(RgbaColor::new(0.84, 0.92, 1.0, 0.12))
                        .fill_color(RgbaColor::new(0.24, 0.88, 0.92, 1.0))
                        .label("Capacitor Charge")
                        .spawn(ring_host, &env);
                    ring_host.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            ..default()
                        },
                        Text::new("82%"),
                        TextLayout::no_wrap(),
                        ThemedStyle::text(TextRole::Numeric, vut::InkRole::OnSurface),
                        HudCapacitorReadout,
                        Pickable::IGNORE,
                    ));
                });

            weapon
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::FlexEnd,
                    row_gap: Val::Px(4.0),
                    ..default()
                })
                .with_children(|readout| {
                    readout
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::FlexEnd,
                            column_gap: Val::Px(6.0),
                            ..default()
                        })
                        .with_children(|nums| {
                            SegmentDisplay::integer(30, 2, true)
                                .dimensions(46.0, 30.0)
                                .colors(
                                    RgbaColor::new(0.96, 0.95, 0.92, 1.0),
                                    RgbaColor::new(0.24, 0.28, 0.36, 0.18),
                                    RgbaColor::new(0.40, 0.88, 0.96, 0.26),
                                )
                                .style(0.09, 0.22)
                                .spawn(nums, &env);
                            nums.spawn((
                                Text::new("/ 180"),
                                TextLayout::no_wrap(),
                                ThemedStyle::text(TextRole::Numeric, vut::InkRole::OnSurfaceMuted),
                                Pickable::IGNORE,
                            ));
                        });
                    readout.spawn((
                        Text::new("PULSE CARBINE · AUTO"),
                        TextLayout::no_wrap(),
                        ThemedStyle::text(TextRole::Caption, vut::InkRole::Accent),
                        Pickable::IGNORE,
                    ));
                });

            // Crisp 3 px glacier-cyan right structural anchor hairline.
            weapon.spawn((
                Node {
                    width: Val::Px(3.0),
                    align_self: AlignSelf::Stretch,
                    ..default()
                },
                BackgroundColor(Color::srgb(0.24, 0.88, 0.92)),
                Pickable::IGNORE,
            ));
        });

        // Borderless Edge-Faded WCAG-AAA Cinematic SubtitleBox
        SubtitleBox::new().spawn(hud, &env);
    });
}
