//! Opt-in 3D spatial floating windows + optional optical `GlassVibe` reflections, caustics,
//! and fractal aurora showcase (`video-spatial-3d` -> `video_06_spatial_glass_3d_windows.mp4`).
//!
//! Demonstrates BOTH:
//! 1. Native `bevy_ui` `SubWindow` panels with opt-in `WindowSpatial3d` (gentle levitation,
//!    drag/ambient tilt, dynamic `BoxShadow` lift) paired with all three opt-in `GlassVibe` modes
//!    (`PrismaticReflections`, `CausticShimmer`, `FractalAurora`).
//! 2. A true perspective-projected 3D floating VUT window rendered via an offscreen `Camera2d`
//!    (`RenderTarget::Image`) onto a real pitching/yawing 3D `Mesh3d(Rectangle)` in `Camera3d`.

use bevy::{
    camera::{ClearColorConfig, RenderTarget},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
};
use vut::{
    AnimatedNumber, BodyText, ButtonShape, Checkbox, Column, GlassSurface, GlassVibe, HasModifier,
    Heading, InkRole, RadiusRole, Row, Slider, SurfaceRole, ThemedStyle, UiButton, VutEnvironment,
    Widget, WindowSpatial3d,
    docking::window::SubWindow,
    vut,
    widgets::progress::{ProgressBar, ProgressBarState},
};
use vut_core::TextRole;

use crate::perf_videos::{PERF_VIDEO_FPS, PERF_VIDEO_FRAMES, PerfTelemetryText};

const DIEGETIC_TEX_WIDTH: u32 = 560;
const DIEGETIC_TEX_HEIGHT: u32 = 340;
const DIEGETIC_PLANE_WIDTH: f32 = 4.1;
const DIEGETIC_PLANE_HEIGHT: f32 = 2.48;
const DIEGETIC_BASE_Y: f32 = 1.92;
const DIEGETIC_BASE_Z: f32 = 1.65;

/// Marker for the true 3D perspective-projected floating VUT UI mesh in `Camera3d`.
#[derive(Component, Debug, Clone, Copy)]
pub struct SpatialDiegeticPlane;

/// Marker for the live progress bar rendered inside the offscreen 3D diegetic VUT window.
#[derive(Component, Debug, Clone, Copy)]
pub struct SpatialDiegeticMeter;

/// Marker for the live numeric counter inside the offscreen 3D diegetic VUT window.
#[derive(Component, Debug, Clone, Copy)]
pub struct SpatialDiegeticCounter;

/// Spawns the 60 FPS spatial 3D windows & optional glass vibes showcase.
pub fn spawn_spatial_3d_glass_scene(
    commands: &mut Commands,
    camera_3d: Entity,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let env = VutEnvironment::default();

    // 1. True 3D perspective diegetic VUT window rendered offscreen -> Mesh3d(Rectangle).
    spawn_diegetic_3d_window(commands, images, meshes, materials, &env);

    // 2. Native 2.5D floating `SubWindow`s with opt-in `WindowSpatial3d` + `GlassVibe` optics.
    let drag_boundary = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            UiTargetCamera(camera_3d),
        ))
        .id();

    commands.entity(drag_boundary).with_children(|root| {
        spawn_spatial_top_bar(root);
        spawn_prismatic_left_window(root, drag_boundary, &env);
        spawn_fractal_right_window(root, drag_boundary, &env);
        spawn_caustic_bottom_dock(root, &env);
    });
}

fn spawn_diegetic_3d_window(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    env: &VutEnvironment,
) {
    let mut tex = Image::new_fill(
        Extent3d {
            width: DIEGETIC_TEX_WIDTH,
            height: DIEGETIC_TEX_HEIGHT,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    tex.texture_descriptor.usage =
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC;
    let tex_handle = images.add(tex);

    let card_cam = commands
        .spawn((
            Camera2d,
            Camera {
                order: -1,
                clear_color: ClearColorConfig::Custom(Color::NONE),
                ..default()
            },
            RenderTarget::Image(tex_handle.clone().into()),
        ))
        .id();

    // Crisp VUT UI card rendered directly into the 3D window's texture target.
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(14.0)),
                ..default()
            },
            UiTargetCamera(card_cam),
        ))
        .with_children(|outer| {
            outer
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        justify_content: JustifyContent::SpaceBetween,
                        padding: UiRect::all(Val::Px(22.0)),
                        row_gap: Val::Px(12.0),
                        ..default()
                    },
                    ThemedStyle {
                        surface: Some(SurfaceRole::ContainerHigh),
                        border: Some(vut::BorderRole::Primary),
                        radius: Some(RadiusRole::Xl),
                        ..default()
                    },
                ))
                .with_children(|card| {
                    card.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|hdr| {
                        hdr.spawn((
                            Text::new("True 3D Perspective VUT Window"),
                            ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
                        ));
                        hdr.spawn((
                            Node {
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                                ..default()
                            },
                            ThemedStyle {
                                surface: Some(SurfaceRole::PrimarySoft),
                                radius: Some(RadiusRole::Full),
                                force_borderless: true,
                                ..default()
                            },
                        ))
                        .with_children(|pill| {
                            pill.spawn((
                                Text::new("Mesh3d · Live UI"),
                                ThemedStyle::text(TextRole::Code, InkRole::Accent),
                            ));
                        });
                    });

                    card.spawn((
                        Text::new(
                            "Full Bevy 3D perspective pitch/yaw/roll via RenderTarget::Image",
                        ),
                        ThemedStyle::text(TextRole::BodySm, InkRole::OnSurfaceMuted),
                    ));

                    let mut angle_num = AnimatedNumber::new(14.0);
                    angle_num.suffix = String::from(" deg tilt");
                    angle_num.decimals = 1;
                    card.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|row| {
                        row.spawn((
                            Text::new("Spatial Orientation"),
                            ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                        ));
                        row.spawn((
                            Text::new("14.0 deg tilt"),
                            ThemedStyle::text(TextRole::Title, InkRole::Accent),
                            angle_num,
                            SpatialDiegeticCounter,
                        ));
                    });

                    let meter = ProgressBar::new(0.72).bar_height(10.0).spawn(card, env);
                    card.commands().entity(meter).insert(SpatialDiegeticMeter);

                    card.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(10.0),
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|btns| {
                        UiButton::solid("Anchor in 3D")
                            .shape(ButtonShape::Pill)
                            .spawn(btns, env);
                        UiButton::tactile("Recenter")
                            .shape(ButtonShape::Pill)
                            .spawn(btns, env);
                    });
                });
        });

    commands.spawn((
        Mesh3d(meshes.add(Rectangle::new(DIEGETIC_PLANE_WIDTH, DIEGETIC_PLANE_HEIGHT))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color_texture: Some(tex_handle),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            cull_mode: None,
            ..default()
        })),
        Transform::from_xyz(0.0, DIEGETIC_BASE_Y, DIEGETIC_BASE_Z),
        SpatialDiegeticPlane,
    ));
}

fn spawn_spatial_top_bar(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(12.0),
                left: Val::Px(14.0),
                right: Val::Px(14.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(16.0), Val::Px(8.0)),
                ..default()
            },
            ThemedStyle::glass(3),
            GlassSurface::frosted(3),
            GlassVibe::prismatic_reflections(),
        ))
        .with_children(|bar| {
            bar.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..default()
            })
            .with_children(|lhs| {
                lhs.spawn((
                    Text::new("Opt-In 3D Spatial Windows + Optical Glass Vibes"),
                    ThemedStyle::text(TextRole::Title, InkRole::OnSurface),
                ));
                lhs.spawn((
                    Text::new(
                        "Zero cost when off | WindowSpatial3d levitation + Fresnel reflections + Caustics + Fractal Aurora + 3D Mesh UI",
                    ),
                    ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                ));
            });

            bar.spawn((
                Node {
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                    ..default()
                },
                ThemedStyle {
                    surface: Some(SurfaceRole::ContainerHigh),
                    radius: Some(RadiusRole::Full),
                    force_borderless: true,
                    ..default()
                },
            ))
            .with_children(|pill| {
                pill.spawn((
                    Text::new("60Hz Vulkan Spatial"),
                    ThemedStyle::text(TextRole::Code, InkRole::Accent),
                    PerfTelemetryText,
                ));
            });
        });
}

fn spawn_prismatic_left_window(
    parent: &mut ChildSpawnerCommands,
    drag_boundary: Entity,
    env: &VutEnvironment,
) {
    let win = SubWindow::new("Prismatic Reflections (3D Float)", drag_boundary)
        .frosted(true)
        .absolute()
        .left(Val::Px(24.0))
        .top(Val::Px(96.0))
        .width(Val::Px(310.0))
        .height(Val::Auto)
        .flex_grow(0.0)
        .children((vut! {
            Column { pad_rem: 0.8, gap_rem: 0.55 } [
                Heading("Fresnel Studio Optics"),
                BodyText("Tilt-coupled specular sweep & prismatic bevel gleam."),
                Slider("Refraction") {
                    min: 0.0,
                    max: 1.0,
                    initial_value: 0.78,
                    with_label: true,
                    with_value_readout: true
                },
                Checkbox("Tilt-Steered Specular") { checked: true },
                Row::center() { gap_rem: 0.5 } [
                    UiButton::solid("Reflect") { shape: ButtonShape::Pill },
                    UiButton::glass("Prism") { shape: ButtonShape::Pill }
                ]
            ]
        },));
    let ent = win.spawn(parent, env);
    parent.commands().entity(ent).insert((
        ZIndex(30),
        GlassSurface::liquid(22.0, 0.34),
        GlassVibe::prismatic_reflections(),
        WindowSpatial3d::expressive_float().with_phase(0.0),
    ));
}

fn spawn_fractal_right_window(
    parent: &mut ChildSpawnerCommands,
    drag_boundary: Entity,
    env: &VutEnvironment,
) {
    let win = SubWindow::new("Fractal Aurora Glass (3D Float)", drag_boundary)
        .frosted(true)
        .absolute()
        .left(Val::Px(944.0))
        .top(Val::Px(104.0))
        .width(Val::Px(312.0))
        .height(Val::Auto)
        .flex_grow(0.0)
        .children((vut! {
            Column { pad_rem: 0.8, gap_rem: 0.55 } [
                Heading("Crystalline FBM Shimmer"),
                BodyText("3-octave domain-warped iridescent glass, zero extra textures."),
                Slider("Iridescence") {
                    min: 0.0,
                    max: 1.0,
                    initial_value: 0.82,
                    with_label: true,
                    with_value_readout: true
                },
                Checkbox("Battery-Safe Pause") { checked: true },
                Row::center() { gap_rem: 0.5 } [
                    UiButton::solid("Aurora") { shape: ButtonShape::Pill },
                    UiButton::tactile("Flat 0Hz") { shape: ButtonShape::Pill }
                ]
            ]
        },));
    let ent = win.spawn(parent, env);
    parent.commands().entity(ent).insert((
        ZIndex(31),
        GlassSurface::liquid(20.0, 0.30),
        GlassVibe::fractal_aurora(),
        WindowSpatial3d::expressive_float().with_phase(2.1),
    ));
}

fn spawn_caustic_bottom_dock(parent: &mut ChildSpawnerCommands, env: &VutEnvironment) {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(18.0),
                left: Val::Px(330.0),
                width: Val::Px(620.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::axes(Val::Px(18.0), Val::Px(10.0)),
                column_gap: Val::Px(12.0),
                ..default()
            },
            ThemedStyle::glass(3),
            GlassSurface::liquid(18.0, 0.28),
            GlassVibe::caustic_shimmer(),
            WindowSpatial3d::gentle_float().with_phase(4.2),
            ZIndex(32),
        ))
        .with_children(|dock| {
            dock.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..default()
            })
            .with_children(|info| {
                info.spawn((
                    Text::new("GlassVibe::caustic_shimmer()"),
                    ThemedStyle::text(TextRole::Label, InkRole::OnSurface),
                ));
                info.spawn((
                    Text::new("Pure-ALU liquid crystal filaments — bypassed automatically on flat themes."),
                    ThemedStyle::text(TextRole::Caption, InkRole::OnSurfaceMuted),
                ));
            });

            UiButton::glass("Disable VFX")
                .shape(ButtonShape::Pill)
                .spawn(dock, env);
        });
}

/// Animates the true 3D perspective diegetic VUT window and gentle camera drift at 60 FPS.
pub fn step_video_spatial_3d(
    frame: u32,
    planes: &mut Query<&mut Transform, (With<SpatialDiegeticPlane>, Without<Camera3d>)>,
    cams: &mut Query<&mut Transform, (With<Camera3d>, Without<SpatialDiegeticPlane>)>,
    meters: &mut Query<&mut ProgressBarState, With<SpatialDiegeticMeter>>,
    counters: &mut Query<&mut AnimatedNumber, With<SpatialDiegeticCounter>>,
) {
    // Clamp timeline cleanly without wrap-around snaps during 360-frame video capture.
    let t = (frame.min(PERF_VIDEO_FRAMES + 30) as f32) / (PERF_VIDEO_FPS as f32);
    let tau = core::f32::consts::TAU;

    // Restrained, architectural 3D perspective float (max ~7.5 deg yaw, subtle vertical breathe).
    let yaw = (t * tau * 0.17).sin() * 0.13;
    let pitch = (t * tau * 0.25 + 0.4).sin() * 0.055;
    let roll = (t * tau * 0.15).cos() * 0.022;
    let hover_y = DIEGETIC_BASE_Y + (t * tau * 0.28).sin() * 0.07;

    for mut tf in planes.iter_mut() {
        tf.translation = Vec3::new((t * tau * 0.14).sin() * 0.09, hover_y, DIEGETIC_BASE_Z);
        tf.rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll);
    }

    if let Ok(mut cam) = cams.single_mut() {
        let cam_yaw = (t * tau * 0.11).sin() * 0.12;
        let radius = 8.4_f32;
        cam.translation = Vec3::new(
            cam_yaw.sin() * radius,
            2.45 + (t * tau * 0.22).sin() * 0.10,
            cam_yaw.cos() * radius,
        );
        cam.look_at(Vec3::new(0.0, 1.65, -0.8), Vec3::Y);
    }

    let meter_val = 0.52 + 0.40 * (t * tau * 0.5).sin();
    for mut m in meters.iter_mut() {
        m.value = meter_val.clamp(0.1, 0.95);
    }
    let tilt_deg = yaw.to_degrees().abs();
    for mut c in counters.iter_mut() {
        c.set_target(tilt_deg);
    }
}
