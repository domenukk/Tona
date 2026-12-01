//! Atmospheric twilight brutalist 3D canyon and kinetic orbital relay stage for game UI showcases.
//!
//! Replaces placeholder geometric primitives with cohesive architectural massing, recessed
//! emissive horizon rails, counter-rotating gimbal orbital rings, a warm luminous relay crystal,
//! dramatic warm/cool rim lighting, and atmospheric depth fog so translucent and borderless HUD
//! chrome stays crisp and legible across all four screen quadrants.

use core::f32::consts::FRAC_PI_4;

use bevy::prelude::*;

use crate::ShowcaseSpinner;

/// Twilight sky clear color matching the distant atmospheric horizon fog.
pub const GAME_WORLD_SKY_COLOR: Color = Color::srgb(0.036, 0.052, 0.088);

/// Atmospheric horizon fog color blended smoothly into distant canyon silhouettes.
pub const GAME_WORLD_FOG_COLOR: Color = Color::srgba(0.068, 0.092, 0.148, 1.0);

/// Spawns the atmospheric twilight architectural canyon & kinetic orbital relay 3D stage.
pub fn spawn_game_world_3d_scene(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    // Low warm-gold horizon key light grazing monolith bevels and the kinetic spire.
    commands.spawn((
        DirectionalLight {
            illuminance: 8_800.0,
            color: Color::srgb(1.0, 0.88, 0.74),
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(10.0, 7.5, -6.0).looking_at(Vec3::new(0.0, 1.2, -3.2), Vec3::Y),
    ));

    // Warm amber core radiance illuminating the central basalt causeway and spire rings.
    commands.spawn((
        PointLight {
            intensity: 2_400_000.0,
            color: Color::srgb(1.0, 0.62, 0.24),
            range: 32.0,
            ..default()
        },
        Transform::from_xyz(0.0, 2.2, -3.2),
    ));

    // Cool glacier-cyan atmospheric sky bounce from upper-left canyon rim.
    commands.spawn((
        PointLight {
            intensity: 1_900_000.0,
            color: Color::srgb(0.24, 0.72, 0.94),
            range: 46.0,
            ..default()
        },
        Transform::from_xyz(-8.5, 8.0, 3.0),
    ));

    // Distant warm sunset horizon glow behind the orbital gate arch.
    commands.spawn((
        PointLight {
            intensity: 3_600_000.0,
            color: Color::srgb(0.96, 0.44, 0.26),
            range: 54.0,
            ..default()
        },
        Transform::from_xyz(0.0, 4.0, -24.0),
    ));

    let basalt_floor = materials.add(StandardMaterial {
        base_color: Color::srgb(0.045, 0.060, 0.088),
        perceptual_roughness: 0.42,
        metallic: 0.24,
        ..default()
    });
    let deck_slate = materials.add(StandardMaterial {
        base_color: Color::srgb(0.075, 0.095, 0.132),
        perceptual_roughness: 0.30,
        metallic: 0.38,
        ..default()
    });
    let monolith_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.082, 0.104, 0.142),
        perceptual_roughness: 0.48,
        metallic: 0.32,
        ..default()
    });
    let titanium_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.24, 0.30, 0.38),
        metallic: 0.78,
        perceptual_roughness: 0.36,
        ..default()
    });
    let gold_alloy_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.92, 0.66, 0.30),
        emissive: LinearRgba::rgb(0.24, 0.12, 0.03),
        metallic: 0.80,
        perceptual_roughness: 0.34,
        ..default()
    });
    let core_orb_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.94, 0.64, 0.24),
        emissive: LinearRgba::rgb(0.45, 0.20, 0.05),
        metallic: 0.86,
        perceptual_roughness: 0.24,
        ..default()
    });
    let amber_strip_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.66, 0.26),
        emissive: LinearRgba::rgb(2.2, 0.96, 0.22),
        perceptual_roughness: 0.20,
        ..default()
    });
    let cyan_strip_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.22, 0.88, 0.92),
        emissive: LinearRgba::rgb(0.18, 1.45, 1.55),
        perceptual_roughness: 0.20,
        ..default()
    });

    // Vast dark basalt ground plane receding into atmospheric fog.
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(140.0, 140.0))),
        MeshMaterial3d(basalt_floor),
        Transform::from_xyz(0.0, -1.85, -14.0),
    ));

    // Raised stepped central causeway leading straight toward the kinetic spire & horizon arch.
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(5.6, 0.28, 46.0)))),
        MeshMaterial3d(deck_slate.clone()),
        Transform::from_xyz(0.0, -1.72, -10.0),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(3.2, 0.12, 46.0)))),
        MeshMaterial3d(monolith_mat.clone()),
        Transform::from_xyz(0.0, -1.54, -10.0),
    ));

    // Fine perspective runway guide rails (razor-thin 0.05 m emissive hairlines).
    for side in [-1.0_f32, 1.0_f32] {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(0.05, 0.04, 44.0)))),
            MeshMaterial3d(cyan_strip_mat.clone()),
            Transform::from_xyz(side * 1.62, -1.50, -10.0),
        ));
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(0.04, 0.03, 44.0)))),
            MeshMaterial3d(amber_strip_mat.clone()),
            Transform::from_xyz(side * 2.75, -1.58, -10.0),
        ));
    }

    // Subtle transverse terrace ribs along the causeway for spatial speed/scale cues.
    for idx in 0..8_i32 {
        let z = 4.0 - (idx as f32) * 3.6;
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(5.7, 0.03, 0.08)))),
            MeshMaterial3d(titanium_mat.clone()),
            Transform::from_xyz(0.0, -1.48, z),
        ));
    }

    // Hero Centerpiece: Kinetic Orbital Relay Spire at (0.0, 1.5, -3.2)
    let core_pos = Vec3::new(0.0, 1.65, -3.2);
    // Pedestal base plinth & twin lower obelisk pylons.
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(2.2, 0.45, 2.2)))),
        MeshMaterial3d(deck_slate),
        Transform::from_xyz(0.0, -1.35, -3.2).with_rotation(Quat::from_rotation_y(FRAC_PI_4)),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cylinder::new(0.28, 1.45))),
        MeshMaterial3d(titanium_mat.clone()),
        Transform::from_xyz(0.0, -0.55, -3.2),
    ));
    // Smooth satin-anodized counter-rotating 3-axis gimbal rings + faceted geodesic core.
    commands.spawn((
        Mesh3d(meshes.add(Torus::new(1.50, 1.68))),
        MeshMaterial3d(titanium_mat),
        Transform::from_translation(core_pos).with_rotation(Quat::from_euler(
            EulerRot::XYZ,
            0.52,
            0.25,
            0.35,
        )),
        ShowcaseSpinner(0.45),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Torus::new(1.06, 1.22))),
        MeshMaterial3d(gold_alloy_mat),
        Transform::from_translation(core_pos).with_rotation(Quat::from_euler(
            EulerRot::XYZ,
            -0.64,
            0.40,
            -0.52,
        )),
        ShowcaseSpinner(-0.78),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Torus::new(0.68, 0.77))),
        MeshMaterial3d(cyan_strip_mat.clone()),
        Transform::from_translation(core_pos).with_rotation(Quat::from_euler(
            EulerRot::XYZ,
            1.12,
            -0.30,
            0.48,
        )),
        ShowcaseSpinner(1.15),
    ));
    // Crisp flat-faceted 80-triangle geodesic crystal catching warm/cool directional highlights.
    let core_ico = Sphere::new(0.46)
        .mesh()
        .ico(1)
        .unwrap_or_else(|err| {
            tracing::warn!("Icosphere subdivision fallback triggered: {err}");
            Sphere::new(0.46).mesh().uv(24, 14)
        })
        .with_duplicated_vertices()
        .with_computed_flat_normals();
    commands.spawn((
        Mesh3d(meshes.add(core_ico)),
        MeshMaterial3d(core_orb_mat),
        Transform::from_translation(core_pos).with_rotation(Quat::from_euler(
            EulerRot::XYZ,
            0.35,
            0.60,
            0.22,
        )),
        ShowcaseSpinner(0.85),
    ));

    // Layered brutalist canyon monolith buttresses receding cleanly into depth fog.
    let buttresses: [(Vec3, Vec3, bool); 8] = [
        (Vec3::new(-7.6, 2.2, -7.2), Vec3::new(2.8, 9.2, 3.2), true),
        (Vec3::new(7.8, 2.4, -7.6), Vec3::new(2.8, 9.6, 3.2), false),
        (Vec3::new(-5.4, 0.8, -11.8), Vec3::new(2.2, 6.2, 2.6), false),
        (Vec3::new(5.6, 1.2, -12.4), Vec3::new(2.4, 7.0, 2.6), true),
        (Vec3::new(-9.6, 4.2, -16.5), Vec3::new(3.8, 13.0, 4.0), true),
        (Vec3::new(9.8, 3.8, -17.2), Vec3::new(3.8, 12.2, 4.0), false),
        (
            Vec3::new(-6.4, 3.0, -23.0),
            Vec3::new(2.6, 10.6, 3.0),
            false,
        ),
        (Vec3::new(6.4, 3.0, -23.0), Vec3::new(2.6, 10.6, 3.0), false),
    ];
    for (pos, size, is_amber) in buttresses {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(size))),
            MeshMaterial3d(monolith_mat.clone()),
            Transform::from_translation(pos),
        ));
        // Thin vertical architectural light slit facing inward toward the canyon axis.
        let inward_x = if pos.x < 0.0 {
            pos.x + size.x * 0.5 + 0.02
        } else {
            pos.x - size.x * 0.5 - 0.02
        };
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(0.06, size.y * 0.72, 0.14)))),
            MeshMaterial3d(if is_amber {
                amber_strip_mat.clone()
            } else {
                cyan_strip_mat.clone()
            }),
            Transform::from_xyz(inward_x, pos.y + 0.2, pos.z + size.z * 0.22),
        ));
    }

    // Towering distant Horizon Gate Arch framing the central sunset glow.
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(14.0, 1.35, 2.2)))),
        MeshMaterial3d(monolith_mat),
        Transform::from_xyz(0.0, 7.6, -23.0),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::from_size(Vec3::new(10.6, 0.12, 0.22)))),
        MeshMaterial3d(amber_strip_mat),
        Transform::from_xyz(0.0, 6.86, -21.85),
    ));
}
