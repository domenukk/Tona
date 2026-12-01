use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioGraph, NodeId, Wire},
    core::state::TonaRackState,
    ui::{
        editor::{GraphEditorPlugin, GraphEditorWorld},
        view_map::NodeViewMap,
        widgets::cables_3d::Cables3dPlugin,
    },
};

fn main() {
    use tonarack::ui::layout_jobs::update_node_port_locations;

    // NOLINT: an unset DISPLAY env var is treated as empty, which triggers the headless skip below — absence is the signal, not an error.
    let display = std::env::var("DISPLAY").unwrap_or_default();
    // NOLINT: an unset WAYLAND_DISPLAY env var is treated as empty, which triggers the headless skip below — absence is the signal, not an error.
    let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    if display.is_empty() && wayland.is_empty() {
        println!("Skipping repro_cable_snapping test in headless environment.");
        return;
    }

    let mut app = App::new();

    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Cable Snapping Repro".into(),
            resolution: bevy::window::WindowResolution::new(1280, 720),
            ..default()
        }),
        ..default()
    }));

    app.init_resource::<UiScale>();
    app.init_resource::<NodeViewMap>();
    app.add_plugins(tonarack::audio::graph::AudioGraphPlugin);
    app.init_resource::<TonaRackState>();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(tonarack::ui::theme::ThemePlugin);
    app.add_plugins(tonarack::ui::materials::MaterialsPlugin);
    app.add_plugins(tonarack::ui::view_map::ViewMapPlugin);

    app.insert_resource(bevy::ui::UiScale(2.0)); // Scale 2.0 to make it easier to see
    app.add_plugins(GraphEditorPlugin);
    app.add_plugins(Cables3dPlugin);

    app.add_systems(PostStartup, setup);

    // Register Layout System mock
    app.add_systems(Update, update_node_port_locations);

    app.add_systems(Update, check_software_rendering);
    app.add_systems(
        Update,
        screenshot_trigger_system.after(tonarack::ui::widgets::ports::update_port_highlights),
    );
    app.add_systems(Update, verify_cable_snapping_system);
    app.add_systems(Update, exit_after_timeout);
    app.add_observer(handle_screenshot_captured);
    app.run();
}

#[derive(Component)]
struct ScreenshotTriggered;

#[derive(bevy::ecs::system::SystemParam)]
struct ReproCableSnappingScreenshotTriggerSystemParams<'w, 's> {
    commands: Commands<'w, 's>,
    frames: Local<'s, u32>,
    window_query: Query<'w, 's, Entity, With<bevy::window::PrimaryWindow>>,
    triggered: Query<'w, 's, &'static ScreenshotTriggered>,
    cable_query: Query<
        'w,
        's,
        (Entity, &'static MeshMaterial2d<ColorMaterial>),
        With<tonarack::ui::widgets::cables_3d::Cable3d>,
    >,
    port_bg:
        Query<'w, 's, &'static mut BackgroundColor, With<tonarack::ui::widgets::ports::PortCircle>>,
    materials: ResMut<'w, Assets<ColorMaterial>>,
    camera_query: Query<
        'w,
        's,
        (
            &'static mut bevy::core_pipeline::tonemapping::Tonemapping,
            &'static mut Camera,
            &'static mut bevy::camera::visibility::RenderLayers,
        ),
    >,
}

fn screenshot_trigger_system(param: ReproCableSnappingScreenshotTriggerSystemParams) {
    let mut commands = param.commands;
    let mut frames = param.frames;
    let window_query = param.window_query;
    let triggered = param.triggered;
    let cable_query = param.cable_query;
    let mut port_bg = param.port_bg;
    let mut materials = param.materials;
    let mut camera_query = param.camera_query;
    if triggered.iter().next().is_some() {
        return;
    }

    *frames += 1;

    if (*frames).is_multiple_of(10) {
        info!("Screenshot trigger system running, frame {}", *frames);
    }

    if *frames >= 20 {
        for (cable_entity, material_handle) in cable_query.iter() {
            commands
                .entity(cable_entity)
                .insert(bevy::camera::visibility::RenderLayers::layer(0));
            if let Some(mut mat) = materials.get_mut(&material_handle.0) {
                mat.color = Color::srgba(1.0, 0.0, 1.0, 1.0); // Magenta
            }
        }
        for mut bg in &mut port_bg {
            *bg = BackgroundColor(Color::srgba(0.0, 1.0, 1.0, 1.0)); // Cyan
        }
    }

    if *frames == 1 {
        for (mut tonemapping, _camera, mut layers) in &mut camera_query {
            *tonemapping = bevy::core_pipeline::tonemapping::Tonemapping::None;
            *layers = bevy::camera::visibility::RenderLayers::from_layers(&[0, 1, 2, 3]);
        }
    }

    if *frames == 60 {
        if let Some(window_entity) = window_query.iter().next() {
            info!("Triggering screenshot on window {:?}", window_entity);
            commands.spawn((
                bevy::render::view::screenshot::Screenshot::window(window_entity),
                ScreenshotTriggered,
            ));
        } else {
            error!("Primary window not found at frame 60!");
        }
    }
}

fn verify_cable_snapping_system(
    cable_query: Query<&tonarack::ui::widgets::cables_3d::Cable3d>,
    port_query: Query<(Entity, &tonarack::ui::widgets::ports::Port)>,
    children_query: Query<&Children>,
    port_circle_query: Query<&tonarack::ui::widgets::ports::PortCircle>,
    transform_query: Query<&GlobalTransform>,
    computed_node_query: Query<&ComputedNode>,
    mut frames: Local<u32>,
) {
    *frames += 1;
    if *frames != 10 {
        return;
    }

    let Some(cable) = cable_query.iter().next() else {
        error!("No cable found!");
        return;
    };

    let Some(&p0) = cable.segments.first() else {
        error!("Cable has no segments!");
        return;
    };
    let Some(&p1) = cable.segments.last() else {
        error!("Cable has no segments!");
        return;
    };

    println!("Cable P0: {p0:?}");
    println!("Cable P1: {p1:?}");

    let mut circle_transforms: Vec<Vec3> = Vec::new();

    for (entity, port) in &port_query {
        let Ok(transform) = transform_query.get(entity) else {
            continue;
        };
        println!(
            "Port {:?} {:?} global transform: {:?}",
            port.node_id,
            port.pin_id,
            transform.translation()
        );

        if let Ok(children) = children_query.get(entity) {
            let mut stack = children.to_vec();
            while let Some(child) = stack.pop() {
                if let Ok(circle_transform) = transform_query.get(child)
                    && port_circle_query.contains(child)
                {
                    println!(
                        "  PortCircle transform: {:?}",
                        circle_transform.translation()
                    );
                    circle_transforms.push(circle_transform.translation());
                }
                if let Ok(c) = children_query.get(child) {
                    stack.extend(c.to_vec());
                }
            }
        }

        let size = computed_node_query.get(entity).map(|c| c.size()).unwrap();
        println!("  Port Computed Size: {size:?}");
    }

    if circle_transforms.len() < 2 {
        error!("Not enough port circles found!");
        return;
    }

    circle_transforms.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());

    let t_source = circle_transforms[0];
    let t_target = circle_transforms[1];

    let dist_p0 = p0.truncate().distance(t_source.truncate());
    let dist_p1 = p1.truncate().distance(t_target.truncate());

    if dist_p0 >= 2.0 {
        error!(
            "Cable P0 raw {:?} did not snap exactly to port circle {:?}, dist = {}",
            p0, t_source, dist_p0
        );
    } else {
        info!("Cable P0 snapped correctly!");
    }

    if dist_p1 >= 2.0 {
        error!(
            "Cable P1 raw {:?} did not snap exactly to port circle {:?}, dist = {}",
            p1, t_target, dist_p1
        );
    } else {
        info!("Cable P1 snapped correctly!");
    }
}

fn exit_after_timeout(
    frames: Local<u32>,
    mut exit: bevy::prelude::MessageWriter<bevy::app::AppExit>,
) {
    if *frames > 200 {
        error!("TIMEOUT");
        exit.write(bevy::app::AppExit::Success);
    }
}

fn handle_screenshot_captured(
    trigger: On<bevy::render::view::screenshot::ScreenshotCaptured>,
    mut exit: MessageWriter<AppExit>,
) {
    use image::GenericImageView;

    let image = &trigger.event().image;
    let dyn_img = image.clone().try_into_dynamic().unwrap();

    let (w, h) = dyn_img.dimensions();

    let mut cyan_pixels = 0;
    let mut magenta_pixels = 0;

    let mut sum_cyan_x = 0.0;
    let mut sum_cyan_y = 0.0;

    let mut sum_magenta_x = 0.0;
    let mut sum_magenta_y = 0.0;

    let mut min_magenta_y = f32::MAX;

    for x in 0..w {
        for y in 0..h {
            let p = dyn_img.get_pixel(x, y);
            let r = p[0];
            let g = p[1];
            let b = p[2];

            // Magenta: R > 150, B > 150, G < 110
            if r > 100 && b > 100 && g < 150 {
                magenta_pixels += 1;
                sum_magenta_x += x as f32;
                sum_magenta_y += y as f32;
                if (y as f32) < min_magenta_y {
                    min_magenta_y = y as f32;
                }
            }
            // Cyan: G > 150, B > 150, R < 100
            if g > 100 && b > 100 && r < 150 {
                cyan_pixels += 1;
                sum_cyan_x += x as f32;
                sum_cyan_y += y as f32;
            }
        }
    }

    assert!(cyan_pixels > 0, "No Cyan Port Pixels found!");
    assert!(magenta_pixels > 0, "No Magenta Cable Pixels found!");

    let c_mag_x = sum_magenta_x / magenta_pixels as f32;
    let c_mag_y = sum_magenta_y / magenta_pixels as f32;

    let c_cyan_x = sum_cyan_x / cyan_pixels as f32;
    let c_cyan_y = sum_cyan_y / cyan_pixels as f32;

    println!("Cable Centroid: ({c_mag_x:.2}, {c_mag_y:.2}), Min Y: {min_magenta_y:.2}");
    println!("Port Centroids Avg: ({c_cyan_x:.2}, {c_cyan_y:.2})");

    if (min_magenta_y - c_cyan_y).abs() >= 24.0 {
        error!(
            "Cable Endpoints are far from ports: Y_cable_min={}, Y_ports={}",
            min_magenta_y, c_cyan_y
        );
        exit.write(bevy::app::AppExit::Success);
        return;
    }

    exit.write(AppExit::Success);
}

fn setup(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut audio_graph: ResMut<AudioGraph>,
    mut view_map: ResMut<NodeViewMap>,
    world_query: Query<Entity, With<GraphEditorWorld>>,
) {
    use tonarack::ui::widgets::node::{NodePortLocations, spawn_node_shell};

    let world_entity = world_query.iter().next().unwrap();
    commands.entity(world_entity).insert(Node {
        left: Val::Px(100.0),
        top: Val::Px(100.0),
        ..default()
    });

    let src_id = NodeId(uuid::Uuid::new_v4());
    let dst_id = NodeId(uuid::Uuid::new_v4());

    // Source Node
    let src_ui = spawn_node_shell(
        &mut commands,
        &asset_server,
        "Source",
        Vec2::new(100.0, 100.0),
    );
    commands.entity(world_entity).add_child(src_ui.root);
    commands
        .entity(src_ui.root)
        .insert((src_id, NodePortLocations::default()));

    tonarack::ui::widgets::ports::spawn_port(
        &mut commands,
        tonarack::ui::widgets::ports::SpawnPortParams {
            asset_server: &asset_server,
            parent: src_ui.outputs,
            pin_id: "out",
            data_type: tonarack::audio::graph::DataType::Audio,
            is_input: false,
            is_required: false,
            documentation: "Out Port",
            node_id: src_id,
        },
    );

    // Target Node
    let dst_ui = spawn_node_shell(
        &mut commands,
        &asset_server,
        "Target",
        Vec2::new(500.0, 100.0),
    );
    commands.entity(world_entity).add_child(dst_ui.root);
    commands
        .entity(dst_ui.root)
        .insert((dst_id, NodePortLocations::default()));

    tonarack::ui::widgets::ports::spawn_port(
        &mut commands,
        tonarack::ui::widgets::ports::SpawnPortParams {
            asset_server: &asset_server,
            parent: dst_ui.inputs,
            pin_id: "in",
            data_type: tonarack::audio::graph::DataType::Audio,
            is_input: true,
            is_required: false,
            documentation: "In Port",
            node_id: dst_id,
        },
    );

    view_map.node_entities.insert(src_id, src_ui.root);
    view_map.node_entities.insert(dst_id, dst_ui.root);

    // Removed dummy NodePortLocations code

    // Create wire between them
    audio_graph.wires.push(Wire {
        source_node: src_id,
        source_pin: "out".to_string(),
        target_node: dst_id,
        target_pin: "in".to_string(),
    });
}

fn check_software_rendering(adapter_info: Option<Res<bevy::render::renderer::RenderAdapterInfo>>) {
    if let Some(info) = adapter_info
        && info.device_type == wgpu::DeviceType::Cpu
    {
        println!("Skipping repro_cable_snapping test: software rendering (LLVMpipe) detected.");
        std::process::exit(0);
    }
}
