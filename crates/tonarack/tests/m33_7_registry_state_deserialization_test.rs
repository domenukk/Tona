//! Integration tests for M33.7 registry-driven `wasm32`-safe state deserialization.

use audio_engine::graph::{DataValue, ParamFlags, ParameterDefinition};
use bevy::{
    color::LinearRgba,
    math::{Vec2, Vec3},
};
use tonarack::{
    core::{
        module::ModuleRegistry,
        state::{
            MacroDef, NodeData, NodeMetadata, ProjectState, TonaRackState, ViewData, WireData,
            XYPadDef,
        },
    },
    ui::library::Preset,
};
use uuid::Uuid;

fn build_full_registry() -> ModuleRegistry {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    registry
}

fn pick_distinct_value(param: &ParameterDefinition, initial: f32) -> f32 {
    let is_stepped = param.is_integer
        || param.flags.contains(ParamFlags::STEPPED)
        || param.flags.contains(ParamFlags::IS_ENUM);
    if is_stepped {
        let low = param.min.ceil();
        let high = param.max.floor();
        if (initial - low).abs() >= 0.5 {
            low
        } else if (high - initial).abs() >= 0.5 {
            high
        } else {
            initial + 1.0
        }
    } else {
        let span = (param.max - param.min).max(1.0);
        let candidate = initial + 0.123 * span.min(10.0);
        if candidate <= param.max && (candidate - initial).abs() > 1e-4 {
            candidate
        } else {
            let fallback = param.min + 0.37 * (param.max - param.min);
            if (fallback - initial).abs() > 1e-4 {
                fallback
            } else {
                param.max
            }
        }
    }
}

#[test]
fn all_43_non_empty_presets_deserialize_via_registry_without_typetag() {
    let registry = build_full_registry();
    let mut non_empty_count = 0usize;

    for preset in Preset::ALL_PRESETS {
        if matches!(preset, Preset::Empty) {
            let empty_state = preset.build_state(&registry);
            assert!(
                empty_state.nodes.is_empty(),
                "Empty preset must produce an empty node graph"
            );
            continue;
        }

        non_empty_count += 1;
        let parsed = TonaRackState::from_json_with_registry(preset.get_json(), &registry)
            .unwrap_or_else(|err| {
                panic!(
                    "Preset '{}' failed registry deserialization: {err}",
                    preset.name()
                )
            });

        assert!(
            !parsed.nodes.is_empty(),
            "Preset '{}' deserialized with 0 nodes",
            preset.name()
        );
        assert!(
            !parsed.globals.is_empty(),
            "Preset '{}' deserialized with 0 globals",
            preset.name()
        );

        let built = preset.build_state(&registry);
        assert_eq!(
            built.nodes.len(),
            parsed.nodes.len(),
            "Preset::build_state node count mismatch for '{}'",
            preset.name()
        );
        assert_eq!(
            built.wires.len(),
            parsed.wires.len(),
            "Preset::build_state wire count mismatch for '{}'",
            preset.name()
        );

        if matches!(preset, Preset::EurorackVibes) {
            assert_eq!(parsed.nodes.len(), 18, "EurorackVibes expected 18 nodes");
            assert_eq!(parsed.wires.len(), 21, "EurorackVibes expected 21 wires");
            assert_eq!(parsed.globals.len(), 5, "EurorackVibes expected 5 globals");
        }
    }

    assert_eq!(
        non_empty_count, 43,
        "Expected exactly 43 non-empty factory presets"
    );
}

#[test]
fn every_registered_module_round_trips_node_data_and_preserves_mutated_parameters() {
    let registry = build_full_registry();
    assert!(
        registry.modules.len() >= 100,
        "Expected full module registry to contain >= 100 modules, got {}",
        registry.modules.len()
    );

    let mut module_names: Vec<String> = registry.modules.keys().cloned().collect();
    module_names.sort();

    let mut stateful_param_verified = 0usize;

    for module_name in &module_names {
        let module = registry
            .get(module_name)
            .unwrap_or_else(|| panic!("Registered module '{module_name}' missing from get()"));
        let mut state = module.default_state();
        let audio_node = module.spawn_audio_node();
        let params = audio_node.parameters();

        // Prefer continuous float parameters first, then stepped/integer parameters.
        let mut ordered_params: Vec<&ParameterDefinition> = params
            .iter()
            .filter(|p| !p.flags.contains(ParamFlags::READONLY))
            .collect();
        ordered_params.sort_by_key(|p| {
            usize::from(
                p.is_integer
                    || p.flags.contains(ParamFlags::STEPPED)
                    || p.flags.contains(ParamFlags::IS_ENUM),
            )
        });

        let mut mutated_param: Option<(String, f32)> = None;
        for param in ordered_params {
            if state.parameter_index(&param.name).is_none() {
                continue;
            }
            let Some(DataValue::Control(initial)) = state.get_parameter(&param.name) else {
                continue;
            };
            let target = pick_distinct_value(param, initial);
            state.set_parameter(&param.name, DataValue::Control(target));
            if let Some(DataValue::Control(after_set)) = state.get_parameter(&param.name)
                && (after_set - initial).abs() > 1e-4
            {
                mutated_param = Some((param.name.clone(), after_set));
                break;
            }
        }

        let group_uuid = Uuid::new_v4();
        let original = NodeData {
            state,
            name: Some(format!("node_{module_name}")),
            position: Vec2::new(142.5, -87.25),
            metadata: NodeMetadata::new(),
            group_id: Some(group_uuid),
        };

        let json = serde_json::to_string(&original).unwrap_or_else(|err| {
            panic!("Failed to serialize NodeData for '{module_name}': {err}")
        });

        let restored = NodeData::from_json_with_registry(&json, &registry).unwrap_or_else(|err| {
            panic!("Failed to deserialize NodeData for '{module_name}' from {json}: {err}")
        });

        assert_eq!(
            restored.name.as_deref(),
            Some(format!("node_{module_name}").as_str())
        );
        assert_eq!(restored.position, Vec2::new(142.5, -87.25));
        assert_eq!(restored.group_id, Some(group_uuid));

        if let Some((param_name, expected_val)) = mutated_param {
            let Some(DataValue::Control(actual_val)) = restored.state.get_parameter(&param_name)
            else {
                panic!(
                    "Module '{module_name}' lost parameter '{param_name}' after registry deserialization"
                );
            };
            assert!(
                (actual_val - expected_val).abs() < 1e-4,
                "Module '{module_name}' parameter '{param_name}' fell back to default or mismatched: expected {expected_val}, got {actual_val}"
            );
            stateful_param_verified += 1;
        }
    }

    assert!(
        stateful_param_verified >= 80,
        "Expected >= 80 parameter-bearing modules verified, got {stateful_param_verified}"
    );
}

#[test]
fn project_state_round_trips_all_fields_and_rejects_unknown_module_types() {
    let registry = build_full_registry();

    let mut state =
        TonaRackState::from_json_with_registry(Preset::EurorackVibes.get_json(), &registry)
            .expect("EurorackVibes should deserialize");
    let first_node_id = *state
        .nodes
        .keys()
        .next()
        .expect("EurorackVibes has at least one node");
    let second_node_id = *state
        .nodes
        .keys()
        .nth(1)
        .expect("EurorackVibes has at least two nodes");

    state.view = ViewData {
        translation: Vec3::new(-320.0, 180.5, 0.0),
        scale: Vec3::splat(0.75),
    };
    state.xy_pads.push(XYPadDef {
        name: "Morph XY".to_string(),
        x_macro: "CutoffMacro".to_string(),
        y_macro: "ResMacro".to_string(),
    });
    state.macros.insert(
        "CutoffMacro".to_string(),
        MacroDef {
            target_node: first_node_id,
            target_param: "cutoff".to_string(),
            min: 80.0,
            max: 12_000.0,
        },
    );
    state.wires.push(WireData {
        source_node: first_node_id,
        source_port: "out".to_string(),
        dest_node: second_node_id,
        dest_port: "in".to_string(),
        color: LinearRgba::new(0.2, 0.8, 0.9, 1.0),
    });

    let project = ProjectState {
        name: "M33.7 Registry Roundtrip".to_string(),
        version: "0.1.0-test".to_string(),
        data: state,
    };

    let json = serde_json::to_string(&project).expect("ProjectState should serialize");
    let restored = ProjectState::from_json_with_registry(&json, &registry)
        .expect("ProjectState should deserialize via registry");

    assert_eq!(restored.name, "M33.7 Registry Roundtrip");
    assert_eq!(restored.version, "0.1.0-test");
    assert_eq!(restored.data.globals.len(), project.data.globals.len());
    assert_eq!(restored.data.nodes.len(), project.data.nodes.len());
    assert_eq!(restored.data.wires.len(), project.data.wires.len());
    assert_eq!(restored.data.xy_pads, project.data.xy_pads);
    assert_eq!(restored.data.macros, project.data.macros);
    assert_eq!(
        restored.data.view.translation,
        Vec3::new(-320.0, 180.5, 0.0)
    );
    assert_eq!(restored.data.view.scale, Vec3::splat(0.75));

    // Reject unknown module types cleanly without panicking or silently substituting defaults.
    let bogus_node_json =
        r#"{"state":{"type":"BogusUnknownModule","gain":0.5},"position":[10.0,20.0]}"#;
    let bogus_node_err = NodeData::from_json_with_registry(bogus_node_json, &registry)
        .expect_err("BogusUnknownModule must return Err from NodeData::from_json_with_registry");
    assert!(
        bogus_node_err.contains("BogusUnknownModule"),
        "Error should name the unknown module type, got: {bogus_node_err}"
    );

    let bogus_state_json = format!(
        r#"{{"globals":{{}},"nodes":{{"{}":{bogus_node_json}}},"wires":[]}}"#,
        Uuid::new_v4()
    );
    let bogus_state_err = TonaRackState::from_json_with_registry(&bogus_state_json, &registry)
        .expect_err(
            "BogusUnknownModule must return Err from TonaRackState::from_json_with_registry",
        );
    assert!(
        bogus_state_err.contains("BogusUnknownModule"),
        "Error should name the unknown module type, got: {bogus_state_err}"
    );
}
