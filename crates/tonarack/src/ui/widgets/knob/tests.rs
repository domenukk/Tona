use audio_engine::graph::DataValue;
use uuid::Uuid;

use super::*;
use crate::core::{
    module::TonaRackModule,
    state::{NodeData, NodeMetadata, TonaRackState},
};

const TEST_PARAM_DECAY: &str = "decay";
const TEST_LABEL_DECAY: &str = "Decay";
const TEST_MIN_DECAY: f32 = 0.05;
const TEST_MAX_DECAY: f32 = 10.0;
const TEST_DEFAULT_DECAY: f32 = 2.0;
const TEST_RESTORED_DECAY: f32 = 6.5;

#[test]
fn test_restore_knob_values_preserves_factory_default_value() {
    let mut app = App::new();
    let mut tonarack_state = TonaRackState::default();
    let node_uuid = Uuid::new_v4();

    let module = crate::modules::chord_resonator::ChordResonatorModule;
    let mut state = module.default_state();
    state.set_parameter(TEST_PARAM_DECAY, DataValue::Control(TEST_RESTORED_DECAY));
    assert_eq!(
        state.get_parameter(TEST_PARAM_DECAY),
        Some(DataValue::Control(TEST_RESTORED_DECAY))
    );

    tonarack_state.nodes.insert(
        node_uuid,
        NodeData {
            state,
            name: None,
            position: Vec2::ZERO,
            metadata: NodeMetadata::new(),
            group_id: None,
        },
    );
    app.insert_resource(tonarack_state);
    app.add_systems(Update, restore_knob_values);

    let node_entity = app.world_mut().spawn(NodeId(node_uuid)).id();
    let knob_entity = app
        .world_mut()
        .spawn((
            Knob {
                param_name: TEST_PARAM_DECAY.to_string(),
                label: TEST_LABEL_DECAY.to_string(),
                min: TEST_MIN_DECAY,
                max: TEST_MAX_DECAY,
                value: TEST_DEFAULT_DECAY,
                effective_value: TEST_DEFAULT_DECAY,
                default_value: TEST_DEFAULT_DECAY,
            },
            vut::widgets::encoder::EncoderState {
                min: TEST_MIN_DECAY,
                max: TEST_MAX_DECAY,
                current: TEST_DEFAULT_DECAY,
                state_key: None,
            },
            ChildOf(node_entity),
        ))
        .id();

    app.update();

    let knob = app.world().get::<Knob>(knob_entity).unwrap();
    assert!((knob.value - TEST_RESTORED_DECAY).abs() < 1e-5);
    assert!((knob.effective_value - TEST_RESTORED_DECAY).abs() < 1e-5);
    assert!(
        (knob.default_value - TEST_DEFAULT_DECAY).abs() < 1e-5,
        "restore_knob_values must preserve factory default_value (2.0), got {}",
        knob.default_value
    );
}

#[test]
fn test_format_knob_label_never_emits_ellipsis() {
    let samples = [
        "pitch_offset",
        "low_mid_freq",
        "high_mid_freq",
        "low_mid_gain",
        "high_mid_gain",
        "spectral_tilt",
        "spectral_morph",
        "output_count",
        "input_count",
        "custom_table_size",
        "hysteresis",
        "fm_depth",
        "sidechain",
        "feedback",
        "resonance",
        "threshold",
        "Filter Env Amount",
        "Pressure -> Cutoff",
        "release_vel_to_release",
    ];
    for raw in samples {
        let formatted = format_knob_label(raw);
        assert!(
            !formatted.contains("..") && formatted.chars().count() <= KNOB_LABEL_MAX_CHARS,
            "Label '{raw}' formatted to '{formatted}' (must fit <= 10 chars without '..')"
        );
    }
}

#[test]
fn test_small_range_knob_highlights_modified_and_skips_idle_text_mutation() {
    let mut app = App::new();
    app.add_systems(Update, update_knob_value_text);

    // Range 0.0..0.1, default 0.0, value 0.004 is 4% of full travel (> 0.5%).
    let knob_entity = app
        .world_mut()
        .spawn(Knob {
            label: "Detune".to_string(),
            param_name: "detune".to_string(),
            min: 0.0,
            max: 0.1,
            value: 0.004,
            effective_value: 0.004,
            default_value: 0.0,
        })
        .id();
    let text_entity = app
        .world_mut()
        .spawn((
            Text::new("0.00"),
            TextColor(KNOB_VALUE_DEFAULT),
            KnobValueText {
                knob_entity,
                unit: KnobValueUnit::from_param_name("detune"),
                cached_viewport: None,
            },
        ))
        .id();

    app.update();

    let text_color = app.world().get::<TextColor>(text_entity).unwrap();
    assert_eq!(
        text_color.0, KNOB_VALUE_ACTIVE,
        "Small-range (0.0..0.1) knob at 0.004 must receive warm signal-orange active highlight"
    );

    // Idle frame must not mutate Text or TextColor.
    app.world_mut().clear_trackers();
    app.world_mut().run_schedule(Update);
    assert!(
        !app.world()
            .entity(text_entity)
            .get_ref::<Text>()
            .unwrap()
            .is_changed(),
        "Idle knob must not mark KnobValueText's Text as Changed"
    );
    assert!(
        !app.world()
            .entity(text_entity)
            .get_ref::<TextColor>()
            .unwrap()
            .is_changed(),
        "Idle knob must not mark KnobValueText's TextColor as Changed"
    );
}

#[test]
fn test_handle_knob_parameter_updates_emits_non_drag_reset_and_final_momentum_settle() {
    let mut app = App::new();
    app.init_resource::<Time>();
    app.init_resource::<TonaRackState>();
    app.add_message::<crate::core::events::AppEvent>();
    app.add_plugins(KnobPlugin);

    let node_uuid = Uuid::new_v4();
    let node_entity = app.world_mut().spawn(NodeId(node_uuid)).id();
    let knob_entity = app
        .world_mut()
        .spawn((
            Knob {
                label: "Gain".to_string(),
                param_name: "gain".to_string(),
                min: 0.0,
                max: 1.0,
                value: 0.8,
                effective_value: 0.8,
                default_value: 0.5,
            },
            vut::widgets::encoder::EncoderState {
                min: 0.0,
                max: 1.0,
                current: 0.8,
                state_key: None,
            },
            vut::widgets::encoder::EncoderMomentum { velocity: 0.0 },
            vut::Interaction::None,
            Transform::default(),
            ChildOf(node_entity),
        ))
        .id();

    // Prime initial spawn frame (Added<Knob> must not emit).
    app.update();

    // 1. Non-drag reset via EncoderState without UserManipulating must emit ParameterChange.
    app.world_mut()
        .get_mut::<vut::widgets::encoder::EncoderState>(knob_entity)
        .unwrap()
        .current = 0.5;
    app.update();

    let emitted_reset = {
        let events = app
            .world()
            .resource::<Messages<crate::core::events::AppEvent>>();
        let mut cursor = events.get_cursor();
        cursor.read(events).any(|ev| {
            matches!(
                ev,
                crate::core::events::AppEvent::ParameterChange {
                    node_id,
                    param_name,
                    value,
                } if *node_id == node_uuid && param_name == "gain" && (*value - 0.5).abs() < 1e-5
            )
        })
    };
    assert!(
        emitted_reset,
        "Non-drag reset via EncoderState must emit AppEvent::ParameterChange"
    );

    // 2. Final momentum settle where velocity hits 0.0 on the same frame must still emit.
    {
        let mut enc = app
            .world_mut()
            .get_mut::<vut::widgets::encoder::EncoderState>(knob_entity)
            .unwrap();
        enc.current = 0.95;
        let mut mom = app
            .world_mut()
            .get_mut::<vut::widgets::encoder::EncoderMomentum>(knob_entity)
            .unwrap();
        mom.velocity = 0.0;
    }
    app.update();

    let emitted_settle = {
        let events = app
            .world()
            .resource::<Messages<crate::core::events::AppEvent>>();
        let mut cursor = events.get_cursor();
        cursor.read(events).any(|ev| {
            matches!(
                ev,
                crate::core::events::AppEvent::ParameterChange {
                    node_id,
                    param_name,
                    value,
                } if *node_id == node_uuid && param_name == "gain" && (*value - 0.95).abs() < 1e-5
            )
        })
    };
    assert!(
        emitted_settle,
        "Final momentum settle to 0.95 must emit AppEvent::ParameterChange"
    );
}

#[test]
fn test_ui_picking_delivers_mouse_touch_and_double_click_to_spawned_knob() {
    use std::time::Duration;

    use bevy::{
        camera::RenderTarget,
        input::touch::{TouchInput, TouchPhase},
        picking::pointer::{
            Location, PointerAction, PointerButton, PointerId, PointerInput, PointerLocation,
        },
        window::{PrimaryWindow, WindowEvent, WindowRef},
    };

    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::window::WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            ..default()
        },
        bevy::asset::AssetPlugin::default(),
        bevy::transform::TransformPlugin,
        bevy::camera::CameraPlugin,
        bevy::text::TextPlugin,
        bevy::input::InputPlugin,
        bevy::picking::DefaultPickingPlugins,
        bevy::ui::UiPlugin,
        KnobPlugin,
    ))
    .init_asset::<Image>()
    .init_asset::<TextureAtlasLayout>()
    .init_asset::<Mesh>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .init_resource::<crate::core::state::TonaRackState>()
    .init_resource::<crate::ui::interaction::InteractionState>()
    .init_resource::<crate::audio::graph::AudioGraph>()
    .add_message::<crate::core::events::AppEvent>()
    .add_systems(Update, crate::ui::interaction::handle_interactions);

    // Must be registered automatically by `bevy::ui::UiPlugin` via the `ui_picking` Cargo feature.
    assert!(
        app.is_plugin_added::<bevy::ui::picking_backend::UiPickingPlugin>(),
        "bevy::ui::UiPlugin must auto-register UiPickingPlugin (requires `ui_picking` feature)"
    );

    let win = app
        .world_mut()
        .spawn((
            Window {
                resolution: (800u32, 600u32).into(),
                ..default()
            },
            PrimaryWindow,
        ))
        .id();
    let target = RenderTarget::Window(WindowRef::Entity(win))
        .normalize(Some(win))
        .expect("normalized primary window target");
    let cam = app
        .world_mut()
        .spawn((
            Camera2d,
            IsDefaultUiCamera,
            Camera {
                is_active: true,
                ..default()
            },
            RenderTarget::Window(WindowRef::Entity(win)),
        ))
        .id();

    let world_root = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            UiTargetCamera(cam),
            crate::ui::editor::GraphEditorWorld,
        ))
        .id();
    let node_uuid = uuid::Uuid::new_v4();
    let node_root = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(60.0),
                top: Val::Px(60.0),
                width: Val::Px(240.0),
                height: Val::Px(120.0),
                ..default()
            },
            vut::Interaction::None,
            crate::ui::widgets::node::NodeViewport,
            crate::audio::graph::NodeId(node_uuid),
        ))
        .id();
    app.world_mut().entity_mut(world_root).add_child(node_root);

    app.world_mut().commands().queue(move |world: &mut World| {
        let mut state = bevy::ecs::system::SystemState::<Commands>::new(world);
        let mut commands = state.get_mut(world).expect("Commands");
        spawn_knob(
            &mut commands,
            node_root,
            "Sustain",
            "sustain",
            (0.0, 1.0),
            (0.20, 0.25),
        );
        state.apply(world);
    });
    app.update();
    app.update();

    let knob_ent = app
        .world_mut()
        .query_filtered::<Entity, With<Knob>>()
        .single(app.world())
        .expect("spawn_knob must create a Knob + Encoder entity");
    let knob_center = app
        .world()
        .get::<bevy::ui::UiGlobalTransform>(knob_ent)
        .expect("UiPlugin layout must populate UiGlobalTransform on Knob")
        .translation;
    let knob_size = app
        .world()
        .get::<ComputedNode>(knob_ent)
        .expect("UiPlugin layout must populate ComputedNode on Knob")
        .size();
    assert!(
        knob_size.x >= 40.0 && knob_size.y >= 40.0,
        "Knob must have full touch-friendly 48x48 layout size (got {knob_size:?})"
    );

    let loc = |p: Vec2| Location {
        target: target.clone(),
        position: p,
    };
    let drag_end = Vec2::new(knob_center.x, (knob_center.y - 90.0).max(2.0));

    // Spawn the standard mouse pointer hovering the real laid-out Knob center.
    let mouse_ptr = app
        .world_mut()
        .spawn((PointerId::Mouse, PointerLocation::new(loc(knob_center))))
        .id();
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    // 1. Real MOUSE vertical drag upward through UiPlugin + UiPickingPlugin + KnobPlugin!
    app.world_mut().write_message(PointerInput::new(
        PointerId::Mouse,
        loc(knob_center),
        PointerAction::Press(PointerButton::Primary),
    ));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    *app.world_mut()
        .get_mut::<PointerLocation>(mouse_ptr)
        .expect("mouse PointerLocation") = PointerLocation::new(loc(drag_end));
    app.world_mut().write_message(PointerInput::new(
        PointerId::Mouse,
        loc(drag_end),
        PointerAction::Move {
            delta: drag_end - knob_center,
        },
    ));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    app.world_mut().write_message(PointerInput::new(
        PointerId::Mouse,
        loc(drag_end),
        PointerAction::Release(PointerButton::Primary),
    ));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    let after_mouse = app.world().get::<Knob>(knob_ent).expect("Knob").value;
    assert!(
        after_mouse > 0.70,
        "Mouse vertical drag through UiPickingPlugin must increase Knob::value from 0.20 (got {after_mouse})"
    );
    let mouse_event_seen = {
        let events = app
            .world()
            .resource::<Messages<crate::core::events::AppEvent>>();
        let mut cursor = events.get_cursor();
        cursor.read(events).any(|ev| {
            matches!(
                ev,
                crate::core::events::AppEvent::ParameterChange {
                    node_id,
                    param_name,
                    value,
                } if *node_id == node_uuid && param_name == "sustain" && *value > 0.70
            )
        })
    };
    assert!(
        mouse_event_seen,
        "Mouse knob drag must emit AppEvent::ParameterChange with updated value"
    );

    // 2. Real DOUBLE-CLICK reset to factory default (0.25) through UiPickingPlugin!
    *app.world_mut()
        .get_mut::<PointerLocation>(mouse_ptr)
        .expect("mouse PointerLocation") = PointerLocation::new(loc(knob_center));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(20));
    app.update();
    for _ in 0..2 {
        app.world_mut().write_message(PointerInput::new(
            PointerId::Mouse,
            loc(knob_center),
            PointerAction::Press(PointerButton::Primary),
        ));
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(30));
        app.update();

        app.world_mut().write_message(PointerInput::new(
            PointerId::Mouse,
            loc(knob_center),
            PointerAction::Release(PointerButton::Primary),
        ));
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(30));
        app.update();
    }
    let after_reset = app.world().get::<Knob>(knob_ent).expect("Knob").value;
    assert!(
        (after_reset - 0.25).abs() < 1e-5,
        "Double-click on Knob must reset value to factory default 0.25 (got {after_reset})"
    );

    // 3. Real native TOUCH vertical drag via WindowEvent::TouchInput (Started -> Moved -> Ended)!
    *app.world_mut()
        .get_mut::<PointerLocation>(mouse_ptr)
        .expect("mouse PointerLocation") = PointerLocation::new(loc(Vec2::new(700.0, 500.0)));
    app.world_mut()
        .write_message(WindowEvent::TouchInput(TouchInput {
            phase: TouchPhase::Started,
            position: knob_center,
            window: win,
            force: None,
            id: 42,
        }));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    app.world_mut()
        .write_message(WindowEvent::TouchInput(TouchInput {
            phase: TouchPhase::Moved,
            position: drag_end,
            window: win,
            force: None,
            id: 42,
        }));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    app.world_mut()
        .write_message(WindowEvent::TouchInput(TouchInput {
            phase: TouchPhase::Ended,
            position: drag_end,
            window: win,
            force: None,
            id: 42,
        }));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    app.update();

    let after_touch = app.world().get::<Knob>(knob_ent).expect("Knob").value;
    assert!(
        after_touch > 0.75,
        "Native TouchInput vertical drag must increase Knob::value from 0.25 (got {after_touch})"
    );
    let world_node = app
        .world()
        .get::<Node>(world_root)
        .expect("GraphEditorWorld Node");
    assert_eq!(
        (world_node.left, world_node.top),
        (Val::Px(0.0), Val::Px(0.0)),
        "Touch knob drag must never pan GraphEditorWorld (got left={:?}, top={:?})",
        world_node.left,
        world_node.top
    );
}
