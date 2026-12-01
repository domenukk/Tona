use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    core::module::{ModuleRegistry, TonaRackModule},
    ui::{
        interaction::{InteractionMode, InteractionState},
        ui_actions::{SpawnNodeParams, spawn_node_core},
        widgets::{Selected, expansion::NodeExpansion, ports::Port},
    },
};

type SpawnParams<'w, 's> = (
    Commands<'w, 's>,
    Res<'w, AssetServer>,
    ResMut<'w, tonarack::core::state::TonaRackState>,
    Res<'w, ModuleRegistry>,
);

// Helper mock module to test UI layout
#[derive(Default, Debug)]
struct MockLargeModule;

impl tonarack::core::module::TonaRackModule for MockLargeModule {
    fn icon_svg_path(&self) -> &'static str {
        "M4 12 L12 4 L20 12 L12 20 Z"
    }

    fn documentation(&self) -> &'static str {
        "Mock Large"
    }
    fn name(&self) -> &'static str {
        "MockLarge"
    }
    fn category(&self) -> &'static str {
        "Test"
    }
    fn default_state(&self) -> Box<dyn tonarack::core::state::NodeState> {
        Box::new(audio_engine::modules::mixer::MixerState::default())
    }
    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(audio_engine::modules::mixer::MixerNode::default())
    }
    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        // Spawn 4 parameters to make it "large" (> 3 parameters)
        for i in 0..4 {
            tonarack::ui::widgets::knob::spawn_knob(
                commands,
                parent,
                &format!("Param {i}"),
                &format!("param_{i}"),
                (0.0, 10.0),
                (0.0, 0.0), // (initial, default)
            );
        }
    }
}

#[test]
fn test_node_expansion_initialization() {
    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    let mut app = tonarack::create_app(false);
    app.add_plugins(tonarack::ui::widgets::expansion::NodeExpansionPlugin);
    app.init_resource::<InteractionState>();
    app.world_mut()
        .resource_mut::<ModuleRegistry>()
        .register::<MockLargeModule>();

    let node_id = NodeId::new();

    // Spawn MockLarge node
    {
        use bevy::ecs::system::SystemState;
        let mut system_state: SystemState<SpawnParams> = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) =
            system_state.get_mut(app.world_mut()).unwrap();

        // 1. Seed state
        state.nodes.insert(
            node_id.0,
            tonarack::core::state::NodeData {
                state: MockLargeModule.default_state(),
                position: Vec2::ZERO,
                metadata: tonarack::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );

        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: "MockLarge",
                display_name: None,
                pos: Vec2::ZERO,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        system_state.apply(app.world_mut());
    }

    app.update(); // Trigger Spawning Shell
    app.update(); // Trigger Spawning Ports and Controls
    app.update(); // Trigger NodeExpansion initialization

    // 1. Verify NodeExpansion is attached and marked as large & collapsed
    let mut q_expansion = app.world_mut().query::<(&NodeId, &NodeExpansion)>();
    let node_expansion = q_expansion.iter(app.world()).next();
    assert!(
        node_expansion.is_some(),
        "NodeExpansion component should be present"
    );
    let (_, expansion) = node_expansion.unwrap();
    assert!(!expansion.target_expanded, "Node should start collapsed");

    // 2. Simulate selecting the node -> Should expand
    let node_entity = app
        .world_mut()
        .query_filtered::<Entity, With<NodeExpansion>>()
        .single(app.world())
        .unwrap();
    app.world_mut().entity_mut(node_entity).insert(Selected);
    app.update(); // update_node_expansion_state updates target_expanded

    let expansion = app.world().get::<NodeExpansion>(node_entity).unwrap();
    assert!(
        expansion.target_expanded,
        "Node should target expand when selected"
    );

    // 3. Deselect node -> Should collapse again
    app.world_mut().entity_mut(node_entity).remove::<Selected>();
    app.update();
    let expansion = app.world().get::<NodeExpansion>(node_entity).unwrap();
    assert!(
        !expansion.target_expanded,
        "Node should target collapse when deselected"
    );
}

#[test]
fn test_node_expansion_connected_port_stays_visible() {
    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    let mut app = tonarack::create_app(false);
    app.add_plugins(tonarack::ui::widgets::expansion::NodeExpansionPlugin);
    app.init_resource::<InteractionState>();
    app.world_mut()
        .resource_mut::<ModuleRegistry>()
        .register::<MockLargeModule>();

    let node_id = NodeId::new();

    // Spawn node
    {
        use bevy::ecs::system::SystemState;
        let mut system_state: SystemState<SpawnParams> = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) =
            system_state.get_mut(app.world_mut()).unwrap();
        state.nodes.insert(
            node_id.0,
            tonarack::core::state::NodeData {
                state: MockLargeModule.default_state(),
                position: Vec2::ZERO,
                metadata: tonarack::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: "MockLarge",
                display_name: None,
                pos: Vec2::ZERO,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        system_state.apply(app.world_mut());
    }

    app.update();
    app.update();
    app.update();

    // Mock connect "in0" to some random node
    let wire = tonarack::audio::graph::Wire {
        source_node: NodeId::new(),
        source_pin: "out0".to_string(),
        target_node: node_id,
        target_pin: "in0".to_string(),
    };
    app.world_mut()
        .resource_mut::<tonarack::audio::graph::AudioGraph>()
        .add_wire(wire);
    app.update(); // Runs sync_audio_graph in PostUpdate
    app.update(); // Runs animate_node_expansion system in the next frame

    // Retrieve the visual entity for "in0" Port
    let mut q_ports = app.world_mut().query::<(Entity, &Port)>();
    let mut in0_entity = None;
    for (ent, port) in q_ports.iter(app.world()) {
        if port.node_id == node_id && port.pin_id == "in0" {
            in0_entity = Some(ent);
            break;
        }
    }
    assert!(in0_entity.is_some(), "Visual port in0 should be found");
    let in0_ent = in0_entity.unwrap();

    // Because "in0" is connected, it should remain Display::Flex even when collapsed!
    let in0_node = app.world().get::<Node>(in0_ent).unwrap();
    assert_eq!(
        in0_node.display,
        Display::Flex,
        "Connected port should be Display::Flex (visible)"
    );

    // Retrieve "in1" which is the N+1 spare signal input after "in0" → Should be Display::Flex
    let mut in1_entity = None;
    let mut in2_entity = None;
    let mut pan0_entity = None;
    for (ent, port) in q_ports.iter(app.world()) {
        if port.node_id == node_id {
            match port.pin_id.as_str() {
                "in1" => in1_entity = Some(ent),
                "in2" => in2_entity = Some(ent),
                "pan0" => pan0_entity = Some(ent),
                _ => {}
            }
        }
    }
    let in1_ent = in1_entity.unwrap();
    let in1_node = app.world().get::<Node>(in1_ent).unwrap();
    assert_eq!(
        in1_node.display,
        Display::Flex,
        "N+1 spare signal input port (in1) should be Display::Flex when in0 is connected"
    );

    // Retrieve "in2" and "pan0" which are beyond the N+1 spare slot → Should be Display::None
    let in2_ent = in2_entity.unwrap();
    let in2_node = app.world().get::<Node>(in2_ent).unwrap();
    assert_eq!(
        in2_node.display,
        Display::None,
        "Unconnected signal input port beyond N+1 spare (in2) should be Display::None when collapsed"
    );
    let pan0_ent = pan0_entity.unwrap();
    let pan0_node = app.world().get::<Node>(pan0_ent).unwrap();
    assert_eq!(
        pan0_node.display,
        Display::None,
        "Unconnected control input port (pan0) should be Display::None when collapsed"
    );

    // Retrieve primary output port ("out") → Should remain Display::Flex so the unwired output side can be wired!
    let mut out_entity = None;
    for (ent, port) in q_ports.iter(app.world()) {
        if port.node_id == node_id && !port.is_input && port.pin_id == "out" {
            out_entity = Some(ent);
            break;
        }
    }
    let out_ent = out_entity.expect("First output port should exist");
    let out_node = app.world().get::<Node>(out_ent).unwrap();
    assert_eq!(
        out_node.display,
        Display::Flex,
        "Primary output port on an output-unwired node should remain Display::Flex when collapsed"
    );
}

#[test]
fn test_node_expansion_wire_hover() {
    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    let mut app = tonarack::create_app(false);
    app.add_plugins(tonarack::ui::widgets::expansion::NodeExpansionPlugin);
    app.init_resource::<InteractionState>();
    app.world_mut()
        .resource_mut::<ModuleRegistry>()
        .register::<MockLargeModule>();

    let node_id = NodeId::new();

    // Spawn node
    {
        use bevy::ecs::system::SystemState;
        let mut system_state: SystemState<SpawnParams> = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) =
            system_state.get_mut(app.world_mut()).unwrap();
        state.nodes.insert(
            node_id.0,
            tonarack::core::state::NodeData {
                state: MockLargeModule.default_state(),
                position: Vec2::ZERO,
                metadata: tonarack::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: "MockLarge",
                display_name: None,
                pos: Vec2::ZERO,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        system_state.apply(app.world_mut());
    }

    app.update();
    app.update();
    app.update();

    let node_entity = app
        .world_mut()
        .query_filtered::<Entity, With<NodeExpansion>>()
        .single(app.world())
        .unwrap();

    // 1. Enter DraggingWire mode and hover over this node's port
    app.world_mut().resource_mut::<InteractionState>().mode = InteractionMode::DraggingWire {
        source_node: NodeId::new(),
        source_pin: "out0".to_string(),
        source_entity: Entity::PLACEHOLDER,
    };
    app.world_mut()
        .resource_mut::<InteractionState>()
        .hovered_port = Some((node_id, "in0".to_string()));

    app.update(); // Runs update_node_expansion_state

    let expansion = app.world().get::<NodeExpansion>(node_entity).unwrap();
    assert!(
        expansion.target_expanded,
        "Node should target expand when hovered with dragging wire"
    );
}

#[test]
fn test_collapsed_node_caps_overview_parameters_when_many_modified() {
    // SAFETY: Setting env vars at test start before any parallel threads are running.
    unsafe {
        std::env::set_var("TONARACK_HEADLESS", "true");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }
    let mut app = tonarack::create_app(false);
    app.add_plugins(tonarack::ui::widgets::expansion::NodeExpansionPlugin);
    app.init_resource::<InteractionState>();
    app.world_mut()
        .resource_mut::<ModuleRegistry>()
        .register::<MockLargeModule>();

    let node_id = NodeId::new();
    {
        use bevy::ecs::system::SystemState;
        let mut system_state: SystemState<SpawnParams> = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) =
            system_state.get_mut(app.world_mut()).unwrap();
        state.nodes.insert(
            node_id.0,
            tonarack::core::state::NodeData {
                state: MockLargeModule.default_state(),
                position: Vec2::ZERO,
                metadata: tonarack::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: "MockLarge",
                display_name: None,
                pos: Vec2::ZERO,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        system_state.apply(app.world_mut());
    }

    app.update();
    app.update();
    app.update();

    // Modify all 4 knobs away from default (simulating a preset with customized parameters)
    let mut q_knobs = app
        .world_mut()
        .query::<&mut tonarack::ui::widgets::knob::Knob>();
    for mut knob in q_knobs.iter_mut(app.world_mut()) {
        knob.value = 5.0;
    }

    app.update();
    app.update();

    // While collapsed, at most 2 overview parameters should be Display::Flex
    let mut q_items = app
        .world_mut()
        .query::<(&tonarack::ui::widgets::expansion::ParameterItem, &Node)>();
    let visible_collapsed = q_items
        .iter(app.world())
        .filter(|(_, n)| n.display == Display::Flex)
        .count();
    let hidden_collapsed = q_items
        .iter(app.world())
        .filter(|(_, n)| n.display == Display::None)
        .count();
    assert_eq!(
        visible_collapsed, 2,
        "Collapsed node with 4 modified parameters must cap visible overview controls at 2"
    );
    assert_eq!(
        hidden_collapsed, 2,
        "Remaining 2 parameters must stay hidden while collapsed"
    );

    // Select node -> all 4 parameters become Display::Flex when expanded
    let node_entity = app
        .world_mut()
        .query_filtered::<Entity, With<NodeExpansion>>()
        .single(app.world())
        .unwrap();
    app.world_mut().entity_mut(node_entity).insert(Selected);
    app.update();
    app.update();

    let visible_expanded = q_items
        .iter(app.world())
        .filter(|(_, n)| n.display == Display::Flex)
        .count();
    assert_eq!(
        visible_expanded, 4,
        "Expanded node must reveal all 4 parameters"
    );
}
