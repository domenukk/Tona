//! Unit and integration tests for TEMBRO Blocks lenses, bypass freeze, and `[Seed]`/`[Snap]` actions.

use super::*;

#[test]
fn test_archetype_resolution_covers_four_tembro_families() {
    assert_eq!(
        BlocksLensArchetype::from_module_name("Spring Reverb"),
        Some(BlocksLensArchetype::SpringComb)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Flanger"),
        Some(BlocksLensArchetype::SpringComb)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Phaser"),
        Some(BlocksLensArchetype::GearClock)
    );
    assert_eq!(BlocksLensArchetype::from_module_name("LFO"), None);
    assert_eq!(
        BlocksLensArchetype::from_module_name("Chorus"),
        Some(BlocksLensArchetype::GearClock)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Drum Machine"),
        Some(BlocksLensArchetype::GravityBounce)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Kick Synth"),
        Some(BlocksLensArchetype::GravityBounce)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Euclidean Sequencer"),
        Some(BlocksLensArchetype::PolygonArp)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Arpeggiator"),
        Some(BlocksLensArchetype::PolygonArp)
    );
}

#[test]
fn test_archetype_resolution_avoids_substring_misclassifications() {
    assert_eq!(
        BlocksLensArchetype::from_module_name("Voice Combiner"),
        None
    );
    assert_eq!(BlocksLensArchetype::from_module_name("VoiceCombiner"), None);
    assert_eq!(BlocksLensArchetype::from_module_name("CLAP Host"), None);
    assert_eq!(BlocksLensArchetype::from_module_name("ClapHost"), None);
    assert_eq!(BlocksLensArchetype::from_module_name("Metering"), None);
    assert_eq!(
        BlocksLensArchetype::from_module_name("Universal Sequencer"),
        None
    );
    assert_eq!(BlocksLensArchetype::from_module_name("Note to Freq"), None);
    assert_eq!(
        BlocksLensArchetype::from_module_name("Ring Modulator"),
        Some(BlocksLensArchetype::GearClock)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Comb Filter"),
        Some(BlocksLensArchetype::SpringComb)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Clap Synth"),
        Some(BlocksLensArchetype::GravityBounce)
    );
    assert_eq!(
        BlocksLensArchetype::from_module_name("Euclidean Sequencer"),
        Some(BlocksLensArchetype::PolygonArp)
    );
}

#[test]
fn test_bypass_toggle_dispatches_audio_command_and_preserves_selection_border() {
    use bevy::ecs::system::SystemState;

    use crate::{
        audio::backend::{AudioBackend, AudioCommand},
        core::module::ModuleRegistry,
        ui::{
            ui_actions::{SpawnNodeParams, spawn_node_core},
            widgets::Selected,
        },
    };

    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(AssetPlugin::default())
        .init_asset::<Font>()
        .add_message::<AppEvent>()
        .init_resource::<TonaRackState>()
        .init_resource::<ModuleRegistry>()
        .init_resource::<AudioBackend>()
        .add_plugins(BlocksLensPlugin);

    {
        let mut reg = app.world_mut().resource_mut::<ModuleRegistry>();
        crate::register_default_modules(&mut reg);
    }

    let node_id = NodeId::new();
    {
        type SpawnTestState<'w, 's> = SystemState<(
            Commands<'w, 's>,
            Res<'w, AssetServer>,
            ResMut<'w, TonaRackState>,
            Res<'w, ModuleRegistry>,
        )>;
        let mut sys_state: SpawnTestState = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) = sys_state
            .get_mut(app.world_mut())
            .expect("SystemState valid");
        let flanger_mod = registry.get("Flanger").expect("Flanger registered");
        state.nodes.insert(
            node_id.0,
            crate::core::state::NodeData {
                state: flanger_mod.default_state(),
                position: Vec2::ZERO,
                metadata: crate::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: "Flanger",
                display_name: None,
                pos: Vec2::ZERO,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        sys_state.apply(app.world_mut());
    }

    app.update();

    let root_entity = app
        .world_mut()
        .query_filtered::<Entity, With<NodeViewport>>()
        .single(app.world())
        .expect("NodeViewport spawned");
    let bypass_btn = app
        .world_mut()
        .query_filtered::<Entity, With<NodeBypassButton>>()
        .single(app.world())
        .expect("NodeBypassButton spawned");

    // Mark node as Selected and verify update_node_bypass_visuals preserves the active palette's selected border.
    let expected_selected_border = BorderColor::from(
        crate::ui::theme::WorkspaceThemeMode::default()
            .palette()
            .selected_border,
    );
    app.world_mut().entity_mut(root_entity).insert(Selected);
    app.update();
    let selected_border = app
        .world()
        .get::<BorderColor>(root_entity)
        .expect("BorderColor");
    assert_eq!(
        *selected_border, expected_selected_border,
        "Selected non-bypassed node must preserve active palette selected_border"
    );

    // Toggle bypass ON -> must send AudioCommand::SetNodeBypass(node_id, true).
    *app.world_mut()
        .get_mut::<Interaction>(bypass_btn)
        .expect("Interaction") = Interaction::Pressed;
    app.update();

    let cmd_on = app
        .world()
        .resource::<AudioBackend>()
        .command_sender
        .pop()
        .expect("AudioCommand::SetNodeBypass(true) must be dispatched");
    assert!(
        matches!(
            cmd_on,
            AudioCommand::SetNodeBypass(id, true) if id == audio_engine::graph::NodeId(node_id.0)
        ),
        "Expected SetNodeBypass({node_id:?}, true), got {cmd_on:?}"
    );
    let active_palette = WorkspaceThemeMode::default().palette();
    assert_eq!(
        *app.world()
            .get::<BorderColor>(root_entity)
            .expect("BorderColor"),
        BorderColor::from(active_palette.bypassed_border),
        "Bypassed node must display active palette bypassed_border"
    );
    assert_eq!(
        app.world()
            .get::<BackgroundColor>(root_entity)
            .expect("BackgroundColor")
            .0,
        active_palette.bypassed_surface,
        "Bypassed node must display active palette bypassed_surface"
    );

    // Release and press again to toggle bypass OFF -> sends SetNodeBypass(false) and restores BORDER_SELECTED.
    *app.world_mut()
        .get_mut::<Interaction>(bypass_btn)
        .expect("Interaction") = Interaction::None;
    app.update();
    *app.world_mut()
        .get_mut::<Interaction>(bypass_btn)
        .expect("Interaction") = Interaction::Pressed;
    app.update();

    let cmd_off = app
        .world()
        .resource::<AudioBackend>()
        .command_sender
        .pop()
        .expect("AudioCommand::SetNodeBypass(false) must be dispatched");
    assert!(
        matches!(
            cmd_off,
            AudioCommand::SetNodeBypass(id, false) if id == audio_engine::graph::NodeId(node_id.0)
        ),
        "Expected SetNodeBypass({node_id:?}, false), got {cmd_off:?}"
    );
    assert_eq!(
        *app.world()
            .get::<BorderColor>(root_entity)
            .expect("BorderColor"),
        expected_selected_border,
        "Un-bypassing a selected node must restore active palette selected_border"
    );

    // Verify Dark <-> Light mode transitions keep bypassed modules darker than active chassis in Dark mode.
    app.world_mut().insert_resource(WorkspaceThemeMode::Dark);
    *app.world_mut()
        .get_mut::<Interaction>(bypass_btn)
        .expect("Interaction") = Interaction::None;
    app.update();
    assert_eq!(
        app.world()
            .get::<BackgroundColor>(bypass_btn)
            .expect("bypass button bg")
            .0,
        ThemePalette::DARK.chassis_keycap,
        "Un-bypassed power button must use dark keycap in Dark mode (never bright white)"
    );

    *app.world_mut()
        .get_mut::<Interaction>(bypass_btn)
        .expect("Interaction") = Interaction::Pressed;
    app.update();
    let dark_byp_bg = app
        .world()
        .get::<BackgroundColor>(root_entity)
        .expect("dark bypassed bg")
        .0
        .to_srgba();
    let dark_active_bg = ThemePalette::DARK.chassis_surface.to_srgba();
    assert!(
        dark_byp_bg.red < dark_active_bg.red
            && dark_byp_bg.green < dark_active_bg.green
            && dark_byp_bg.blue < dark_active_bg.blue,
        "Dark-mode bypassed card must be strictly darker than active chassis ({dark_byp_bg:?} vs {dark_active_bg:?})"
    );
    let led_entity = app
        .world_mut()
        .query_filtered::<Entity, With<NodeStatusLed>>()
        .single(app.world())
        .expect("NodeStatusLed spawned");
    assert_eq!(
        app.world()
            .get::<BackgroundColor>(led_entity)
            .expect("LED bg")
            .0,
        ThemePalette::DARK.bypassed_border,
        "Bypassed module status LED must dim to dark bypassed_border"
    );
    let title_entity = app
        .world_mut()
        .query_filtered::<Entity, With<NodeHeaderTitle>>()
        .single(app.world())
        .expect("NodeHeaderTitle spawned");
    assert_eq!(
        app.world()
            .get::<TextColor>(title_entity)
            .expect("title color")
            .0,
        ThemePalette::DARK.bypassed_ink,
        "Bypassed module header title must dim to dark bypassed_ink"
    );

    // Switch to Light mode while bypassed -> must adopt Light bypassed tokens cleanly.
    app.world_mut().insert_resource(WorkspaceThemeMode::Light);
    app.update();
    assert_eq!(
        app.world()
            .get::<BackgroundColor>(root_entity)
            .expect("light bypassed bg")
            .0,
        ThemePalette::LIGHT.bypassed_surface
    );
    assert_eq!(
        app.world()
            .get::<TextColor>(title_entity)
            .expect("light title color")
            .0,
        ThemePalette::LIGHT.bypassed_ink
    );
}

#[test]
fn test_frozen_bar_height_ignores_phase_advance() {
    for archetype in [
        BlocksLensArchetype::SpringComb,
        BlocksLensArchetype::GearClock,
        BlocksLensArchetype::GravityBounce,
        BlocksLensArchetype::PolygonArp,
    ] {
        for idx in 0..BLOCKS_LENS_BAR_COUNT {
            let h_frozen_a = archetype.compute_bar_height_norm(idx, 0.6, 0.7, 0.0, true);
            let h_frozen_b = archetype.compute_bar_height_norm(idx, 0.6, 0.7, 2.4, true);
            assert!(
                (h_frozen_a - h_frozen_b).abs() < 1e-6,
                "Frozen bar height must stay invariant across phase changes"
            );
        }
    }
}

#[test]
fn test_quantize_knob_value_harmonic_and_discrete() {
    let freq_knob = Knob {
        label: "Freq".to_string(),
        param_name: "freq".to_string(),
        value: 445.0,
        default_value: 440.0,
        effective_value: 445.0,
        min: 20.0,
        max: 20000.0,
    };
    let snapped_freq = quantize_knob_value(&freq_knob);
    assert!(
        (snapped_freq - 440.0).abs() < 0.5,
        "Expected ~440 Hz, got {snapped_freq}"
    );

    let table_size_knob = Knob {
        label: "Table Size".to_string(),
        param_name: "custom_table_size".to_string(),
        value: 6208.0,
        default_value: 2048.0,
        effective_value: 6208.0,
        min: 256.0,
        max: 8192.0,
    };
    let snapped_table_size = quantize_knob_value(&table_size_knob);
    assert!(
        (snapped_table_size - 8192.0).abs() < 1e-4,
        "Expected power-of-two 8192.0, got {snapped_table_size}"
    );

    let unison_knob = Knob {
        label: "Unison".to_string(),
        param_name: "unison".to_string(),
        value: 3.35,
        default_value: 1.0,
        effective_value: 3.35,
        min: 1.0,
        max: 8.0,
    };
    let snapped_unison = quantize_knob_value(&unison_knob);
    assert!(
        (snapped_unison - 3.0).abs() < 1e-4,
        "Expected integer 3.0, got {snapped_unison}"
    );
}

#[test]
fn test_blocks_lens_spawn_bypass_desaturation_freeze_and_seed_snap_workflow() {
    use bevy::ecs::system::SystemState;

    use crate::{
        core::module::ModuleRegistry,
        ui::ui_actions::{SpawnNodeParams, spawn_node_core},
    };

    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_plugins(AssetPlugin::default())
        .init_asset::<Font>()
        .add_message::<AppEvent>()
        .init_resource::<TonaRackState>()
        .init_resource::<ModuleRegistry>()
        .add_plugins(BlocksLensPlugin);

    {
        let mut reg = app.world_mut().resource_mut::<ModuleRegistry>();
        crate::register_default_modules(&mut reg);
    }

    let node_id = NodeId::new();
    {
        type SpawnTestState<'w, 's> = SystemState<(
            Commands<'w, 's>,
            Res<'w, AssetServer>,
            ResMut<'w, TonaRackState>,
            Res<'w, ModuleRegistry>,
        )>;
        let mut sys_state: SpawnTestState = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) =
            sys_state.get_mut(app.world_mut()).unwrap();
        let flanger_mod = registry.get("Flanger").expect("Flanger registered");
        state.nodes.insert(
            node_id.0,
            crate::core::state::NodeData {
                state: flanger_mod.default_state(),
                position: Vec2::ZERO,
                metadata: crate::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: "Flanger",
                display_name: None,
                pos: Vec2::ZERO,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        sys_state.apply(app.world_mut());
    }

    app.update();

    let root_entity = app
        .world_mut()
        .query_filtered::<Entity, With<NodeViewport>>()
        .single(app.world())
        .expect("NodeViewport spawned");
    let strip_entity = app
        .world_mut()
        .query_filtered::<Entity, With<BlocksLensStrip>>()
        .single(app.world())
        .expect("BlocksLensStrip spawned for Flanger");
    let bar_count = app
        .world_mut()
        .query_filtered::<Entity, With<BlocksLensBar>>()
        .iter(app.world())
        .count();
    assert_eq!(bar_count, BLOCKS_LENS_BAR_COUNT);

    // Press [B] Bypass button -> desaturates NodeViewport and freezes BlocksLensStrip
    let bypass_btn = app
        .world_mut()
        .query_filtered::<Entity, With<NodeBypassButton>>()
        .single(app.world())
        .expect("NodeBypassButton spawned");
    *app.world_mut().get_mut::<Interaction>(bypass_btn).unwrap() = Interaction::Pressed;
    app.update();
    app.update();

    assert!(
        app.world().get::<NodeBypassed>(root_entity).is_some(),
        "NodeBypassed must be attached after pressing [B]"
    );
    let root_bg = app.world().get::<BackgroundColor>(root_entity).unwrap();
    let expected_palette =
        WorkspaceThemeMode::resolve(app.world().get_resource::<WorkspaceThemeMode>()).palette();
    assert_eq!(root_bg.0, expected_palette.bypassed_surface);
    let strip = app.world().get::<BlocksLensStrip>(strip_entity).unwrap();
    assert!(strip.is_frozen);
    assert!(strip.current_phase_rad.abs() < 1e-6);

    let is_bypassed_meta = app
        .world()
        .resource::<TonaRackState>()
        .nodes
        .get(&node_id.0)
        .unwrap()
        .metadata
        .get::<IsBypassed>()
        .expect("IsBypassed stored in metadata");
    assert!(is_bypassed_meta.0);

    // Press [Seed] button -> mutates Knob values deterministically
    let seed_btn = app
        .world_mut()
        .query_filtered::<Entity, With<NodeSeedButton>>()
        .single(app.world())
        .expect("NodeSeedButton spawned");
    *app.world_mut().get_mut::<Interaction>(seed_btn).unwrap() = Interaction::Pressed;
    app.update();

    // Press [Snap] button -> quantizes Knob values to 1/8 steps
    let snap_btn = app
        .world_mut()
        .query_filtered::<Entity, With<NodeSnapButton>>()
        .single(app.world())
        .expect("NodeSnapButton spawned");
    *app.world_mut().get_mut::<Interaction>(snap_btn).unwrap() = Interaction::Pressed;
    app.update();

    let mut q_knobs = app.world_mut().query::<&Knob>();
    for knob in q_knobs.iter(app.world()) {
        let lower = knob.param_name.to_ascii_lowercase();
        if !(lower.contains("freq") || lower.contains("cutoff")) {
            let span = (knob.max - knob.min).max(1e-6);
            let norm = (knob.value - knob.min) / span;
            let rem = (norm * SNAP_GRID_DIVISIONS) - (norm * SNAP_GRID_DIVISIONS).round();
            assert!(
                rem.abs() < 1e-4,
                "Snapped knob '{}' norm {} must align to 1/8 grid",
                knob.param_name,
                norm
            );
        }
    }
}
