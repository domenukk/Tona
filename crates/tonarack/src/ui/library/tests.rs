use super::*;
use crate::core::module::ModuleRegistry;

#[test]
#[cfg(feature = "all_nodes")]
fn test_validate_all_presets() {
    let mut registry = ModuleRegistry::default();
    crate::register_default_modules(&mut registry);

    for &preset in Preset::ALL_PRESETS {
        if preset == Preset::Empty {
            continue;
        }
        let state = preset.build_state(&registry);
        if state.wires.is_empty() {
            // Skip validation for state-only presets (no wires).
            continue;
        }
        if let Err(e) = validate_preset_state(&state, &registry) {
            panic!("Preset '{}' failed validation: {}", preset.name(), e);
        }
    }
}

#[test]
fn test_disconnected_sequencer_fails() {
    let mut registry = ModuleRegistry::default();
    crate::register_default_modules(&mut registry);

    // Create a dummy state with Output and a Sequencer, but no wire between them!
    let mut state = crate::core::state::TonaRackState::new_default();
    let output_id = uuid::Uuid::new_v4();
    state.nodes.insert(
        output_id,
        crate::core::state::NodeData {
            state: Box::new(crate::modules::output::OutputState::default()),
            position: bevy::math::Vec2::ZERO,
            metadata: crate::core::state::NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );

    let sequencer_id = uuid::Uuid::new_v4();
    state.nodes.insert(
        sequencer_id,
        crate::core::state::NodeData {
            state: Box::new(crate::core::data_model::SequencerState::default()),
            position: bevy::math::Vec2::ZERO,
            metadata: crate::core::state::NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );

    // No wires! This should fail because Universal Sequencer MUST have at least one output connected.
    let err = validate_preset_state(&state, &registry);
    assert!(err.is_err());
    let msg = err.unwrap_err();
    assert!(
        msg.contains("orphaned") || msg.contains("missing required"),
        "Got: {msg}",
    );
}

#[test]
fn test_embedded_presets_are_minified_and_byte_exact_on_string_literals() {
    let presets_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/presets");
    let mut total_embedded_bytes = 0usize;
    let mut total_disk_bytes = 0usize;

    for &preset in Preset::ALL_PRESETS {
        let Some(filename) = preset.asset_filename() else {
            continue;
        };
        let embedded = preset.get_json();
        assert!(
            !embedded.contains('\n') && !embedded.contains('\r'),
            "Embedded preset '{}' still contains unquoted line breaks",
            preset.name()
        );
        let disk_raw = std::fs::read_to_string(presets_dir.join(filename))
            .unwrap_or_else(|e| panic!("read disk preset {filename}: {e}"));
        total_embedded_bytes += embedded.len();
        total_disk_bytes += disk_raw.len();

        let embedded_val: serde_json::Value = serde_json::from_str(embedded)
            .unwrap_or_else(|e| panic!("parse minified preset {filename}: {e}"));
        let disk_val: serde_json::Value = serde_json::from_str(&disk_raw)
            .unwrap_or_else(|e| panic!("parse disk preset {filename}: {e}"));
        assert_eq!(
            embedded_val, disk_val,
            "Minified preset '{filename}' diverged from disk JSON"
        );
    }

    assert!(
        total_embedded_bytes + 4_000_000 < total_disk_bytes,
        "Expected compile-time JSON minification to strip >4 MB of whitespace (embedded={total_embedded_bytes}, disk={total_disk_bytes})"
    );
}

#[test]
fn p1_val_01_rejects_dangling_endpoints_self_loops_unknown_ports_and_non_finite_coords() {
    let mut registry = ModuleRegistry::default();
    crate::register_default_modules(&mut registry);

    let build_valid_minimal = || {
        let mut s = crate::core::state::TonaRackState::new_default();
        let osc_id = uuid::Uuid::new_v4();
        let out_id = uuid::Uuid::new_v4();
        s.nodes.insert(
            osc_id,
            crate::core::state::NodeData {
                state: Box::new(crate::modules::oscillator::OscillatorState::default()),
                position: bevy::math::Vec2::new(100.0, 120.0),
                metadata: crate::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
        s.nodes.insert(
            out_id,
            crate::core::state::NodeData {
                state: Box::new(crate::modules::output::OutputState::default()),
                position: bevy::math::Vec2::new(420.0, 120.0),
                metadata: crate::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
        s.wires.push(crate::core::state::WireData {
            source_node: osc_id,
            source_port: String::from("out"),
            dest_node: out_id,
            dest_port: String::from("in"),
            color: bevy::color::LinearRgba::WHITE,
        });
        (s, osc_id, out_id)
    };

    let (valid_state, _, _) = build_valid_minimal();
    assert!(validate_preset_state(&valid_state, &registry).is_ok());

    // 1. Dangling source_node UUID
    let (mut dangling_src, _, _) = build_valid_minimal();
    dangling_src.wires.push(crate::core::state::WireData {
        source_node: uuid::Uuid::new_v4(),
        source_port: String::from("out"),
        dest_node: *dangling_src.nodes.keys().next().expect("node key"),
        dest_port: String::from("freq"),
        color: bevy::color::LinearRgba::WHITE,
    });
    assert!(
        validate_preset_state(&dangling_src, &registry).is_err(),
        "Dangling source_node UUID must fail validation"
    );

    // 2. Illegal direct self-loop (`pw` is not an output port on Oscillator)
    let (mut self_loop, osc_id, _) = build_valid_minimal();
    self_loop.wires.push(crate::core::state::WireData {
        source_node: osc_id,
        source_port: String::from("pw"),
        dest_node: osc_id,
        dest_port: String::from("freq"),
        color: bevy::color::LinearRgba::WHITE,
    });
    assert!(
        validate_preset_state(&self_loop, &registry).is_err(),
        "Invalid direct self-loop must fail validation"
    );

    // 2b. Legal Audio self-feedback (`Oscillator.out` -> `Oscillator.fm`) passes graph integrity.
    let mut audio_fb = crate::core::state::TonaRackState::new_default();
    let fb_osc = uuid::Uuid::new_v4();
    audio_fb.nodes.insert(
        fb_osc,
        crate::core::state::NodeData {
            state: Box::new(crate::modules::oscillator::OscillatorState::default()),
            position: bevy::math::Vec2::new(100.0, 120.0),
            metadata: crate::core::state::NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );
    audio_fb.wires.push(crate::core::state::WireData {
        source_node: fb_osc,
        source_port: String::from("out"),
        dest_node: fb_osc,
        dest_port: String::from("fm"),
        color: bevy::color::LinearRgba::WHITE,
    });
    assert!(
        crate::core::state_serde::validate_patch_graph_integrity(&audio_fb, &registry).is_ok(),
        "Audio self-feedback (Oscillator.out -> Oscillator.fm) must pass graph integrity"
    );

    // 2c. Non-Audio self-loop (`Note to Freq.out` [Control] -> `Note to Freq.in`) must fail.
    let mut ctrl_fb = crate::core::state::TonaRackState::new_default();
    let ntf_id = uuid::Uuid::new_v4();
    ctrl_fb.nodes.insert(
        ntf_id,
        crate::core::state::NodeData {
            state: Box::new(crate::modules::midi_utilities::NoteToFrequencyState),
            position: bevy::math::Vec2::new(100.0, 120.0),
            metadata: crate::core::state::NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );
    ctrl_fb.wires.push(crate::core::state::WireData {
        source_node: ntf_id,
        source_port: String::from("out"),
        dest_node: ntf_id,
        dest_port: String::from("in"),
        color: bevy::color::LinearRgba::WHITE,
    });
    assert!(
        crate::core::state_serde::validate_patch_graph_integrity(&ctrl_fb, &registry).is_err(),
        "Non-Audio self-loop (Control -> Any) must fail graph integrity"
    );

    // 3. Unknown port name against NodeDefinition
    let (mut bad_port, osc_id, _) = build_valid_minimal();
    let lfo_id = uuid::Uuid::new_v4();
    bad_port.nodes.insert(
        lfo_id,
        crate::core::state::NodeData {
            state: Box::new(crate::modules::lfo::LfoState::default()),
            position: bevy::math::Vec2::ZERO,
            metadata: crate::core::state::NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );
    bad_port.wires.push(crate::core::state::WireData {
        source_node: lfo_id,
        source_port: String::from("out"),
        dest_node: osc_id,
        dest_port: String::from("nonexistent_bogus_port"),
        color: bevy::color::LinearRgba::WHITE,
    });
    assert!(
        validate_preset_state(&bad_port, &registry).is_err(),
        "Unknown destination port name must fail validation"
    );

    // 4. Non-finite node.position and view.scale
    let (mut nan_pos, osc_id, _) = build_valid_minimal();
    nan_pos.nodes.get_mut(&osc_id).expect("osc node").position =
        bevy::math::Vec2::new(f32::NAN, 10.0);
    assert!(
        validate_preset_state(&nan_pos, &registry).is_err(),
        "NaN node.position must fail validation"
    );

    let (mut inf_view, _, _) = build_valid_minimal();
    inf_view.view.scale = bevy::math::Vec3::splat(f32::INFINITY);
    assert!(
        validate_preset_state(&inf_view, &registry).is_err(),
        "Non-finite view.scale must fail validation"
    );

    // 5. Patch reader byte ceiling and parse_state_json topology/cap enforcement
    assert_eq!(
        crate::audio::persistence::MAX_PATCH_JSON_BYTES,
        32 * 1024 * 1024
    );
    assert_eq!(crate::core::state_serde::MAX_PATCH_NODES, 4_096);
    assert_eq!(crate::core::state_serde::MAX_PATCH_WIRES, 16_384);
    assert!(
        crate::audio::persistence::read_bounded_patch_reader(
            std::io::Cursor::new(vec![b'{'; 513]),
            "oversized_patch.json",
            512
        )
        .is_err(),
        "read_bounded_patch_reader must reject payloads exceeding max_bytes"
    );

    let bad_wire_json = serde_json::json!({
        "globals": {},
        "nodes": {},
        "wires": [{
            "source_node": uuid::Uuid::new_v4(),
            "source_port": "out",
            "dest_node": uuid::Uuid::new_v4(),
            "dest_port": "in"
        }]
    })
    .to_string();
    assert!(
        crate::audio::persistence::parse_state_json(&bad_wire_json, &registry).is_err(),
        "load::parse_state_json must reject dangling wire endpoints"
    );
}

#[test]
fn test_eurorack_vibes_framing_fits_real_rendered_right_column_inside_1920x1080() {
    let mut registry = ModuleRegistry::default();
    crate::register_default_modules(&mut registry);

    assert_eq!(
        estimated_node_dimensions("Effects Processor"),
        (352.0, 188.0)
    );
    assert_eq!(estimated_node_dimensions("Mod Effect"), (352.0, 188.0));
    assert!(
        estimated_node_dimensions("Compressor").0 >= 438.0,
        "Compressor collapsed footprint must account for its wide input port column"
    );
    assert!(
        estimated_node_dimensions("Amplifier").0 >= 355.0,
        "Amplifier collapsed footprint must account for in_signal port column"
    );

    let mut state = Preset::EurorackVibes.build_state(&registry);
    sanitize_connections(&mut state);
    resolve_preset_node_overlaps(&mut state);
    let bounds = calculate_graph_bounds(&state).expect("eurorack_vibes bounds");

    let mut app = App::new();
    app.insert_resource(crate::ui::interaction::InteractionState::default());
    app.world_mut().spawn((
        bevy::window::Window {
            resolution: bevy::window::WindowResolution::new(1920, 1080),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));
    let world_ent = app
        .world_mut()
        .spawn((Node::default(), crate::ui::editor::GraphEditorWorld))
        .id();

    app.add_systems(
        Update,
        move |window_q: Query<&bevy::window::Window, With<bevy::window::PrimaryWindow>>,
              mut is: Option<ResMut<crate::ui::interaction::InteractionState>>,
              mut world_q: Query<&'static mut Node, With<crate::ui::editor::GraphEditorWorld>>| {
            let win = window_q.single().expect("window");
            frame_graph_to_viewport(bounds, win, &mut is, &mut world_q);
        },
    );
    app.update();

    let zoom = app
        .world()
        .resource::<crate::ui::interaction::InteractionState>()
        .zoom_level;
    let world_node = app.world().get::<Node>(world_ent).expect("world node");
    let Val::Px(pan_x) = world_node.left else {
        panic!("expected Val::Px pan_x");
    };

    // Even at real rendered Bevy card widths (Compressor=438.2, Amplifier=355.0 + 30px physics gap),
    // the rightmost card edge must stay comfortably inside the 1920px viewport.
    let col5_x = state
        .nodes
        .values()
        .filter(|n| n.state.module_name() == "Compressor")
        .map(|n| n.position.x)
        .fold(0.0_f32, f32::max);
    let col6_x = state
        .nodes
        .values()
        .filter(|n| n.state.module_name() == "Amplifier")
        .map(|n| n.position.x)
        .fold(0.0_f32, f32::max);
    let real_col6_x = col6_x.max(col5_x + 438.2 + 30.0);
    let real_right_screen_x = (pan_x + real_col6_x + 355.0) * zoom;
    assert!(
        real_right_screen_x <= 1895.0,
        "Rightmost column clipped at {real_right_screen_x:.1}px (zoom={zoom:.4}, pan_x={pan_x:.1}, col5_x={col5_x:.1}, col6_x={col6_x:.1})"
    );

    // Verify compute_settled_real_bounds waits for Taffy measurement and physics settle:
    assert_eq!(
        layout::compute_settled_real_bounds([(
            Vec2::ZERO,
            Vec2::ZERO,
            Vec2::ZERO,
            Vec2::ZERO, // unmeasured 0x0
        )]),
        None
    );
    assert_eq!(
        layout::compute_settled_real_bounds([(
            Vec2::new(100.0, 50.0),
            Vec2::new(140.0, 50.0), // still displacing
            Vec2::ZERO,
            Vec2::new(350.0, 180.0),
        )]),
        None
    );
    assert_eq!(
        layout::compute_settled_real_bounds([
            (
                Vec2::new(0.0, 10.0),
                Vec2::new(0.0, 10.0),
                Vec2::ZERO,
                Vec2::new(492.0, 286.0),
            ),
            (
                Vec2::new(2320.0, 10.0),
                Vec2::new(2320.0, 10.0),
                Vec2::ZERO,
                Vec2::new(356.0, 180.0),
            ),
        ]),
        Some((0.0, 2676.0, 10.0, 296.0))
    );
}
