//! M22.6 layout and spacing integration tests for Bevy modular node ports and knob grids.

use bevy::{ecs::system::SystemState, prelude::*, text::LineBreak, ui::UiGlobalTransform};
use tonarack::{
    audio::graph::{AudioGraph, DataType, NodeDefinition, NodeId, PortDefinition, PortType, Wire},
    core::{
        events::AppEvent,
        module::ModuleRegistry,
        state::{NodeData, NodeMetadata, TonaRackState},
    },
    ui::{
        interaction::InteractionState,
        theme::Theme,
        ui_actions::{SpawnNodeParams, spawn_node_core},
        widgets::{
            Selected,
            blocks_lens::BlocksLensPlugin,
            expansion::{NodeExpansionPlugin, ParameterItem},
            knob::{Knob, KnobLabelText, KnobPlugin, KnobValueText},
            node::{
                NodeContent, NodeInputContainer, NodeOutputContainer, NodeViewport,
                spawn_node_shell,
            },
            ports::{
                PORT_CHAR_WIDTH_ESTIMATE_PX, PORT_ROW_CHROME_WIDTH_PX, Port, PortPlugin,
                spawn_input_ports, spawn_output_ports,
            },
        },
    },
};

const MIN_CLEARANCE_PX: f32 = 4.0;
const FLOAT_EPSILON_PX: f32 = 0.25;
const IN_SIGNAL_CHARS: f32 = 9.0;
const IN_SIDECHAIN_CHARS: f32 = 12.0;
const FONT_LOAD_MAX_TICKS: usize = 200;
const LAYOUT_SETTLE_TICKS: usize = 6;

fn build_headless_ui_app() -> App {
    let mut app = App::new();
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let raw_assets = if manifest_dir.join("assets/fonts").is_dir() {
        manifest_dir.join("assets")
    } else {
        manifest_dir.join("../../assets")
    };
    let asset_dir = std::fs::canonicalize(&raw_assets)
        .unwrap_or_else(|err| {
            eprintln!(
                "Warning: failed to canonicalize {}: {err}",
                raw_assets.display()
            );
            raw_assets
        })
        .to_string_lossy()
        .into_owned();
    app.init_resource::<InteractionState>()
        .add_plugins((
            MinimalPlugins,
            bevy::transform::TransformPlugin,
            bevy::input::InputPlugin,
            AssetPlugin {
                file_path: asset_dir,
                ..default()
            },
            WindowPlugin::default(),
        ))
        .init_asset::<Shader>()
        .init_asset::<Image>()
        .init_asset::<Font>()
        .init_asset_loader::<bevy::text::FontLoader>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .init_resource::<Assets<TextureAtlasLayout>>()
        .init_resource::<TonaRackState>()
        .init_resource::<AudioGraph>()
        .init_resource::<ModuleRegistry>()
        .add_message::<AppEvent>();

    tonarack::register_default_modules(&mut app.world_mut().resource_mut::<ModuleRegistry>());
    app.add_plugins((
        bevy::text::TextPlugin,
        bevy::picking::DefaultPickingPlugins,
        bevy::ui::UiPlugin,
        PortPlugin,
        KnobPlugin,
        NodeExpansionPlugin,
        BlocksLensPlugin,
    ));
    let w = app.world_mut();
    w.spawn((Window::default(), bevy::window::PrimaryWindow));
    w.spawn((Camera2d, bevy::ui::IsDefaultUiCamera));
    let font_h: Handle<Font> = w.resource::<AssetServer>().load(Theme::font_main());
    let loaded = (0..FONT_LOAD_MAX_TICKS).any(|_| {
        app.update();
        let ready = app.world().resource::<Assets<Font>>().contains(&font_h);
        if !ready {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        ready
    });
    assert!(loaded, "Main UI font asset must load for headless layout");
    app
}

type TestSpawnState<'w, 's> = SystemState<(
    Commands<'w, 's>,
    Res<'w, AssetServer>,
    ResMut<'w, TonaRackState>,
    Res<'w, ModuleRegistry>,
)>;

fn spawn_module_node(app: &mut App, module_name: &str, pos: Vec2) -> (NodeId, Entity) {
    let node_id = NodeId::new();
    {
        let mut sys: TestSpawnState = SystemState::new(app.world_mut());
        let (mut commands, asset_server, mut state, registry) =
            sys.get_mut(app.world_mut()).expect("system state");
        let default_state = registry.get(module_name).expect("module").default_state();
        let data = NodeData {
            state: default_state,
            position: pos,
            metadata: NodeMetadata::new(),
            group_id: None,
            name: None,
        };
        state.nodes.insert(node_id.0, data);
        spawn_node_core(
            &mut commands,
            &asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry: &registry,
                name: module_name,
                display_name: None,
                pos,
                node_id,
                parent: None,
                initial_settings: None,
                node_data: None,
            },
        );
        sys.apply(app.world_mut());
    }
    settle_layout(app);
    let mut q = app
        .world_mut()
        .query_filtered::<(Entity, &NodeId), With<NodeViewport>>();
    let root = q
        .iter(app.world())
        .find_map(|(ent, id)| (*id == node_id).then_some(ent))
        .expect("NodeViewport root");
    (node_id, root)
}

fn settle_layout(app: &mut App) {
    (0..LAYOUT_SETTLE_TICKS).for_each(|_| app.update());
}

fn collect_descendants(world: &World, root: Entity) -> Vec<Entity> {
    let (mut out, mut stack) = (Vec::new(), vec![root]);
    while let Some(curr) = stack.pop() {
        out.push(curr);
        if let Some(children) = world.get::<Children>(curr) {
            stack.extend(children.iter());
        }
    }
    out
}

fn ui_rect(world: &World, entity: Entity) -> Option<Rect> {
    let (computed, gt) = (
        world.get::<ComputedNode>(entity)?,
        world.get::<UiGlobalTransform>(entity)?,
    );
    let size = computed.size() * computed.inverse_scale_factor();
    (size.x > 0.0 && size.y > 0.0).then(|| {
        Rect::from_center_size(
            gt.as_daffine2().translation.as_vec2() * computed.inverse_scale_factor(),
            size,
        )
    })
}

fn assert_all_port_labels_nowrap(world: &World, descendants: &[Entity]) {
    let mut checked = 0usize;
    for &ent in descendants
        .iter()
        .filter(|&&e| world.get::<Port>(e).is_some())
    {
        for d in collect_descendants(world, ent) {
            if world.get::<Text>(d).is_some() {
                let lb = world.get::<TextLayout>(d).expect("layout").linebreak;
                assert_eq!(lb, LineBreak::NoWrap);
                assert!(world.get::<Node>(d).expect("node").flex_shrink.abs() <= f32::EPSILON);
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "must verify at least one port Text entity");
}

fn find_marked_rect<M: Component>(world: &World, descendants: &[Entity]) -> (Entity, Rect) {
    let ent = descendants
        .iter()
        .copied()
        .find(|&e| world.get::<M>(e).is_some())
        .expect("expected marked container");
    (ent, ui_rect(world, ent).expect("visible marked rect"))
}

fn verify_node_non_overlap(world: &World, root: Entity, label: &str, expect_multi_row_knobs: bool) {
    let descendants = collect_descendants(world, root);
    assert_all_port_labels_nowrap(world, &descendants);

    let (_, in_rect) = find_marked_rect::<NodeInputContainer>(world, &descendants);
    let (_, content_rect) = find_marked_rect::<NodeContent>(world, &descendants);
    let (_, out_rect) = find_marked_rect::<NodeOutputContainer>(world, &descendants);

    assert!(in_rect.max.x + MIN_CLEARANCE_PX - FLOAT_EPSILON_PX <= content_rect.min.x);
    assert!(content_rect.max.x + MIN_CLEARANCE_PX - FLOAT_EPSILON_PX <= out_rect.min.x);

    let mut in_ports = Vec::new();
    let mut out_ports = Vec::new();
    for &e in &descendants {
        if let Some(p) = world.get::<Port>(e)
            && let Some(r) = ui_rect(world, e)
        {
            if p.is_input {
                in_ports.push((p.pin_id.clone(), r));
            } else {
                out_ports.push((p.pin_id.clone(), r));
            }
        }
    }
    assert!(!in_ports.is_empty() && !out_ports.is_empty());

    let knob_items: Vec<(Entity, String, Rect)> = descendants
        .iter()
        .copied()
        .filter_map(|e| {
            let item = world.get::<ParameterItem>(e)?;
            let is_knob = collect_descendants(world, e)
                .into_iter()
                .any(|c| world.get::<Knob>(c).is_some());
            is_knob.then(|| Some((e, item.param_name.clone(), ui_rect(world, e)?)))?
        })
        .collect();
    assert!(
        knob_items.len() >= 2,
        "{label}: expected >= 2 visible knobs"
    );

    verify_ports_vs_controls_and_knob_grid(
        world,
        label,
        &in_ports,
        &out_ports,
        &knob_items,
        expect_multi_row_knobs,
    );
}

fn verify_ports_vs_controls_and_knob_grid(
    world: &World,
    label: &str,
    in_ports: &[(String, Rect)],
    out_ports: &[(String, Rect)],
    knob_items: &[(Entity, String, Rect)],
    expect_multi_row_knobs: bool,
) {
    let min_gap = MIN_CLEARANCE_PX - FLOAT_EPSILON_PX;
    for (item_ent, param_name, item_rect) in knob_items {
        let item_desc = collect_descendants(world, *item_ent);
        let (_, val_rect) = find_marked_rect::<KnobValueText>(world, &item_desc);
        let (_, lbl_rect) = find_marked_rect::<KnobLabelText>(world, &item_desc);
        assert!(val_rect.max.y <= lbl_rect.min.y + FLOAT_EPSILON_PX);

        for (pin, p_rect) in in_ports {
            for c_rect in [*item_rect, val_rect, lbl_rect] {
                assert!(
                    p_rect.max.x + min_gap <= c_rect.min.x,
                    "{label}: '{pin}' overlaps {param_name}"
                );
            }
        }
        for (pin, p_rect) in out_ports {
            for c_rect in [*item_rect, val_rect, lbl_rect] {
                assert!(
                    c_rect.max.x + min_gap <= p_rect.min.x,
                    "{label}: {param_name} overlaps '{pin}'"
                );
            }
        }
    }

    let mut distinct_rows = 0usize;
    for (i, (_, name_a, rect_a)) in knob_items.iter().enumerate() {
        for (_, name_b, rect_b) in knob_items.iter().skip(i + 1) {
            let x_gap = (rect_b.min.x - rect_a.max.x).max(rect_a.min.x - rect_b.max.x);
            let y_gap = (rect_b.min.y - rect_a.max.y).max(rect_a.min.y - rect_b.max.y);
            distinct_rows += usize::from(y_gap > 0.0);
            assert!(
                x_gap >= min_gap || y_gap >= min_gap,
                "{label}: '{name_a}' vs '{name_b}'"
            );
        }
    }
    if expect_multi_row_knobs {
        assert!(distinct_rows > 0, "{label}: expected multi-row knob_grid");
    }
}

fn audio_port(name: &str, kind: PortType) -> PortDefinition {
    PortDefinition::new(name, vec![DataType::Audio], kind, name)
}

#[test]
fn compressor_input_ports_fit_in_signal_and_in_sidechain_without_clipping() {
    let mut app = build_headless_ui_app();
    let (_comp_id, comp_root) = spawn_module_node(&mut app, "Compressor", Vec2::new(60.0, 60.0));

    let sc_shell = {
        let mut sys: SystemState<(Commands, Res<AssetServer>)> = SystemState::new(app.world_mut());
        let (mut commands, asset_server) = sys.get_mut(app.world_mut()).expect("sys");
        let pos = Vec2::new(60.0, 420.0);
        let shell = spawn_node_shell(&mut commands, &asset_server, "SidechainComp", pos);
        let inputs = vec![
            audio_port("in_signal", PortType::Mandatory),
            audio_port("in_sidechain", PortType::Optional),
        ];
        let outputs = vec![audio_port("out", PortType::Mandatory)];
        let sc_def = NodeDefinition {
            name: "SidechainComp".to_string(),
            inputs,
            outputs,
        };
        let sc_id = NodeId::new();
        spawn_input_ports(&mut commands, &asset_server, shell.inputs, &sc_def, sc_id);
        spawn_output_ports(&mut commands, &asset_server, shell.outputs, &sc_def, sc_id);
        sys.apply(app.world_mut());
        shell
    };
    settle_layout(&mut app);

    let min_sig_w = PORT_ROW_CHROME_WIDTH_PX + IN_SIGNAL_CHARS * PORT_CHAR_WIDTH_ESTIMATE_PX;
    let min_sc_w = PORT_ROW_CHROME_WIDTH_PX + IN_SIDECHAIN_CHARS * PORT_CHAR_WIDTH_ESTIMATE_PX;

    verify_node_non_overlap(app.world(), comp_root, "Compressor(collapsed)", false);
    let comp_desc = collect_descendants(app.world(), comp_root);
    let (_, in_collapsed) = find_marked_rect::<NodeInputContainer>(app.world(), &comp_desc);
    assert!(in_collapsed.width() >= min_sig_w - FLOAT_EPSILON_PX);

    app.world_mut().entity_mut(comp_root).insert(Selected);
    settle_layout(&mut app);
    verify_node_non_overlap(app.world(), comp_root, "Compressor(expanded)", true);
    let (_, in_expanded) = find_marked_rect::<NodeInputContainer>(app.world(), &comp_desc);
    assert!(in_expanded.width() >= min_sc_w - FLOAT_EPSILON_PX);

    let sc_desc = collect_descendants(app.world(), sc_shell.root);
    assert_all_port_labels_nowrap(app.world(), &sc_desc);
    let sc_in_rect = ui_rect(app.world(), sc_shell.inputs).expect("sc input container rect");
    assert!(sc_in_rect.width() >= min_sc_w - FLOAT_EPSILON_PX);
}

fn wire_input(graph: &mut AudioGraph, src: NodeId, dst: NodeId, target_pin: &str) {
    graph.add_wire(Wire {
        source_node: src,
        source_pin: "out".to_string(),
        target_node: dst,
        target_pin: target_pin.to_string(),
    });
}

#[test]
fn mixer_and_wavetable_ports_and_knobs_have_strict_clearance_collapsed_and_expanded() {
    let mut app = build_headless_ui_app();
    let (mixer_id, mixer_root) = spawn_module_node(&mut app, "Mixer", Vec2::new(60.0, 60.0));
    let (wt_id, wt_root) = spawn_module_node(&mut app, "Wavetable", Vec2::new(620.0, 60.0));

    {
        let mut graph = app.world_mut().resource_mut::<AudioGraph>();
        for pin in ["in0", "in1", "in2"] {
            wire_input(&mut graph, wt_id, mixer_id, pin);
        }
        for pin in ["freq", "morph"] {
            wire_input(&mut graph, NodeId::new(), wt_id, pin);
        }
    }

    let world = app.world_mut();
    for mut knob in world.query::<&mut Knob>().iter_mut(world) {
        if let Some(v) = match knob.param_name.as_str() {
            "gain0" => Some(0.82),
            "gain1" | "morph" => Some(0.85),
            "freq" => Some(440.0),
            _ => None,
        } {
            knob.value = v;
        }
    }
    settle_layout(&mut app);

    verify_node_non_overlap(app.world(), mixer_root, "Mixer(collapsed)", false);
    verify_node_non_overlap(app.world(), wt_root, "Wavetable(collapsed)", false);

    app.world_mut().entity_mut(mixer_root).insert(Selected);
    settle_layout(&mut app);
    verify_node_non_overlap(app.world(), mixer_root, "Mixer(expanded)", true);

    app.world_mut().entity_mut(mixer_root).remove::<Selected>();
    app.world_mut().entity_mut(wt_root).insert(Selected);
    settle_layout(&mut app);
    verify_node_non_overlap(app.world(), wt_root, "Wavetable(expanded)", true);
}
