//! Completeness & consistency checks for the built-in module registry.
//!
//! Every module registered in [`ModuleRegistry::default`] must be fully
//! constructible and self-consistent: its canonical name and every alias must
//! resolve, its factory must build a node, and its metadata (category, node
//! definition) must be present. Aliases must additionally be globally unique
//! and must never collide with a canonical module name.
//!
//! These invariants are easy to break as the registry grows (a half-registered
//! module, a copy-pasted alias, a typo'd category) and are otherwise unchecked,
//! so this dedicated test guards them.

use std::collections::{HashMap, HashSet};

use tonband::modules::ModuleRegistry;

#[test]
fn default_registry_is_non_empty() {
    let registry = ModuleRegistry::default();
    assert!(
        !registry.get_registered_modules().is_empty(),
        "the default module registry must register at least one module"
    );
}

#[test]
fn every_module_and_alias_is_constructible_and_consistent() {
    let registry = ModuleRegistry::default();

    for descriptor in registry.get_registered_modules() {
        let name = descriptor.name;

        // The canonical name must resolve to itself.
        assert_eq!(
            registry.resolve_canonical_name(name),
            Some(name),
            "canonical name `{name}` must resolve to itself"
        );

        // The factory must build a node when looked up by canonical name.
        assert!(
            registry.create_node(name).is_some(),
            "create_node(`{name}`) must return a node"
        );

        // Metadata must be present and internally consistent.
        assert!(
            registry.get_node_definition(name).is_some(),
            "module `{name}` must expose a node definition"
        );
        assert!(
            !descriptor.category.is_empty(),
            "module `{name}` must declare a non-empty category"
        );
        assert_eq!(
            registry.get_category(name),
            Some(descriptor.category),
            "get_category(`{name}`) must match the descriptor's category"
        );
        assert!(
            registry.is_registered(name),
            "module `{name}` must report as registered"
        );

        // Automatic snake_case and flatcase derivations of the canonical name must resolve without manual aliases.
        let snake = descriptor.snake_case_name();
        let flat = name.to_ascii_lowercase();
        assert_eq!(
            registry.resolve_canonical_name(&snake),
            Some(name),
            "auto-derived snake_case `{snake}` must resolve to canonical `{name}`"
        );
        assert_eq!(
            registry.resolve_canonical_name(&flat),
            Some(name),
            "auto-derived flatcase `{flat}` must resolve to canonical `{name}`"
        );

        // Every alias must resolve back to this module and also construct.
        for &alias in descriptor.aliases {
            assert_eq!(
                registry.resolve_canonical_name(alias),
                Some(name),
                "alias `{alias}` must resolve to canonical `{name}`"
            );
            assert!(
                registry.create_node(alias).is_some(),
                "create_node(alias `{alias}`) must return a node"
            );
            assert!(
                registry.is_registered(alias),
                "alias `{alias}` must report as registered"
            );
        }
    }
}

#[test]
fn canonical_names_are_unique() {
    let registry = ModuleRegistry::default();
    let mut seen = HashSet::new();
    for descriptor in registry.get_registered_modules() {
        assert!(
            seen.insert(descriptor.name),
            "duplicate canonical module name: `{}`",
            descriptor.name
        );
    }
}

#[test]
fn aliases_are_unique_and_distinct_from_canonical_names() {
    let registry = ModuleRegistry::default();
    let canonical: HashSet<&'static str> = registry
        .get_registered_modules()
        .iter()
        .map(|m| m.name)
        .collect();

    let mut alias_owner: HashMap<&'static str, &'static str> = HashMap::new();
    for descriptor in registry.get_registered_modules() {
        for &alias in descriptor.aliases {
            assert!(
                !tonband::modules::registry::eq_ident_normalized(descriptor.name, alias),
                "redundant self-alias `{alias}` on `{}`: snake_case/flatcase names are resolved automatically",
                descriptor.name
            );
            assert!(
                !canonical
                    .iter()
                    .any(|c| *c != descriptor.name && c.eq_ignore_ascii_case(alias))
                    && !canonical.contains(alias),
                "alias `{alias}` (from `{}`) collides with a canonical module name",
                descriptor.name
            );
            assert!(
                alias_owner.insert(alias, descriptor.name).is_none(),
                "alias `{alias}` is claimed by more than one module (latest: `{}`)",
                descriptor.name
            );
        }
    }
}

#[test]
fn registered_names_match_descriptor_names() {
    let registry = ModuleRegistry::default();
    let from_names: HashSet<&'static str> = registry.get_registered_names().into_iter().collect();
    let from_descriptors: HashSet<&'static str> = registry
        .get_registered_modules()
        .iter()
        .map(|m| m.name)
        .collect();
    assert_eq!(
        from_names, from_descriptors,
        "get_registered_names() must equal the set of descriptor canonical names"
    );
}

/// Largest absolute difference tolerated between a declared default and the constructed value.
const DEFAULT_PARITY_ABS_TOLERANCE: f32 = 1e-6;
/// Largest relative difference tolerated between a declared default and the constructed value.
const DEFAULT_PARITY_REL_TOLERANCE: f32 = 1e-5;
/// Minimal valid Scala tuning payload used to verify string-parameter round-trip persistence.
const STRING_PARAM_PROBE_VALUE: &str = "! probe\nprobe\n1\n2/1\n";

fn defaults_match(declared: f32, constructed: f32) -> bool {
    let difference = (declared - constructed).abs();
    difference <= DEFAULT_PARITY_ABS_TOLERANCE
        || difference <= DEFAULT_PARITY_REL_TOLERANCE * declared.abs().max(constructed.abs())
}

/// A freshly constructed node must report exactly the default it declares for every parameter.
/// The registry, the compiler's parameter baselines, UIs and docs all trust the declared default;
/// a constructor that silently starts elsewhere makes every patch that omits the parameter sound
/// different from what its declaration promises.
#[test]
fn every_module_constructs_with_its_declared_parameter_defaults() {
    let registry = ModuleRegistry::default();
    let mut mismatches = Vec::new();
    for descriptor in registry.get_registered_modules() {
        let mut node = (descriptor.factory)();
        for parameter in node.parameters() {
            if parameter.is_string() {
                if node.get_string_parameter(&parameter.name).is_none() {
                    mismatches.push(format!(
                        "{}.{}: declared string parameter but get_string_parameter returns None",
                        descriptor.name, parameter.name
                    ));
                    continue;
                }
                node.set_string_parameter(&parameter.name, STRING_PARAM_PROBE_VALUE);
                let roundtripped = node.get_string_parameter(&parameter.name);
                if roundtripped.as_deref() != Some(STRING_PARAM_PROBE_VALUE) {
                    mismatches.push(format!(
                        "{}.{}: string parameter round-trip returned {roundtripped:?}",
                        descriptor.name, parameter.name
                    ));
                }
                continue;
            }
            let constructed = node
                .get_parameter(&parameter.name)
                .and_then(|value| value.as_control());
            match constructed {
                Some(value) if defaults_match(parameter.default, value) => {}
                Some(value) => mismatches.push(format!(
                    "{}.{}: declared default {} but constructed with {value}",
                    descriptor.name, parameter.name, parameter.default
                )),
                None => mismatches.push(format!(
                    "{}.{}: declared (default {}) but get_parameter returns no control value",
                    descriptor.name, parameter.name, parameter.default
                )),
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} parameter(s) start away from their declared default:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

/// Every declared parameter range must contain its default; UIs, the compiler's out-of-range
/// diagnostics and the end-to-end hookup tests all derive values from `min..=max`.
#[test]
fn every_parameter_default_lies_within_its_declared_range() {
    let registry = ModuleRegistry::default();
    let mut violations = Vec::new();
    for descriptor in registry.get_registered_modules() {
        for parameter in (descriptor.factory)().parameters() {
            if !(parameter.min <= parameter.max
                && (parameter.min..=parameter.max).contains(&parameter.default))
            {
                violations.push(format!(
                    "{}.{}: default {} outside {}..={}",
                    descriptor.name,
                    parameter.name,
                    parameter.default,
                    parameter.min,
                    parameter.max
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "{} parameter(s) declare a default outside their range:\n{}",
        violations.len(),
        violations.join("\n")
    );
}

/// A module's parameter alias must not name something the module already declares: an alias
/// that shadows a real parameter makes that parameter unreachable (`gain` on `Distortion` used to
/// land on `drive`), and one that maps a declared name to itself is noise. Aliases may still name
/// script-level spellings the bridge translates (`DrumMachine` `punch`, `Sampler` `sample`).
#[test]
fn parameter_aliases_never_shadow_declared_parameters() {
    let registry = ModuleRegistry::default();
    let mut violations = Vec::new();
    for descriptor in registry.get_registered_modules() {
        let node = (descriptor.factory)();
        let declared: HashSet<String> = node
            .definition()
            .inputs
            .into_iter()
            .map(|port| port.name)
            .chain(
                node.parameters()
                    .into_iter()
                    .map(|parameter| parameter.name),
            )
            .collect();
        for &(alias, target) in descriptor.parameter_aliases {
            if !declared.contains(alias) {
                continue;
            }
            let problem = if alias == target {
                "maps a declared name to itself"
            } else {
                "shadows the declared parameter of the same name"
            };
            violations.push(format!(
                "{}: alias '{alias}' -> '{target}' {problem}",
                descriptor.name
            ));
        }
    }
    assert!(
        violations.is_empty(),
        "{} parameter alias problem(s):\n{}",
        violations.len(),
        violations.join("\n")
    );
}

#[test]
fn eq_and_dj_eq_parameter_aliases_resolve_to_valid_inputs() {
    let registry = ModuleRegistry::default();

    // Verify Eq parameter resolution
    assert_eq!(registry.resolve_parameter_name("Eq", "low"), "low_gain");
    assert_eq!(
        registry.resolve_parameter_name("Eq", "low_gain"),
        "low_gain"
    );
    assert_eq!(
        registry.resolve_parameter_name("Eq", "low_shelf"),
        "low_freq"
    );
    assert_eq!(registry.resolve_parameter_name("Eq", "mid"), "peak1_gain");
    assert_eq!(
        registry.resolve_parameter_name("Eq", "mid_gain"),
        "peak1_gain"
    );
    assert_eq!(
        registry.resolve_parameter_name("Eq", "mid_freq"),
        "peak1_freq"
    );
    assert_eq!(registry.resolve_parameter_name("Eq", "mid_q"), "peak1_q");
    assert_eq!(registry.resolve_parameter_name("Eq", "high"), "high_gain");
    assert_eq!(
        registry.resolve_parameter_name("Eq", "high_gain"),
        "high_gain"
    );
    assert_eq!(
        registry.resolve_parameter_name("Eq", "high_freq"),
        "high_freq"
    );

    // Also via aliases
    assert_eq!(
        registry.resolve_parameter_name("equalizer", "low_gain"),
        "low_gain"
    );
    assert_eq!(
        registry.resolve_parameter_name("equalizer", "mid_gain"),
        "peak1_gain"
    );
    assert_eq!(
        registry.resolve_parameter_name("equalizer", "high_gain"),
        "high_gain"
    );

    // Verify all Eq parameter alias targets actually exist on the EqNode definition
    let eq_def = registry
        .get_node_definition("Eq")
        .expect("Eq definition must exist");
    let eq_inputs: HashSet<&str> = eq_def.inputs.iter().map(|i| i.name.as_str()).collect();
    for &(alias, target) in registry.get_parameter_aliases("Eq") {
        assert!(
            eq_inputs.contains(target),
            "Eq alias `{alias}` target `{target}` not in EqNode inputs: {eq_inputs:?}"
        );
    }

    // Verify DjEq parameter resolution
    assert_eq!(registry.resolve_parameter_name("DjEq", "low_gain"), "low");
    assert_eq!(registry.resolve_parameter_name("DjEq", "mid_gain"), "mid");
    assert_eq!(registry.resolve_parameter_name("DjEq", "high_gain"), "high");

    let dj_eq_def = registry
        .get_node_definition("DjEq")
        .expect("DjEq definition must exist");
    let dj_eq_inputs: HashSet<&str> = dj_eq_def.inputs.iter().map(|i| i.name.as_str()).collect();
    for &(alias, target) in registry.get_parameter_aliases("DjEq") {
        assert!(
            dj_eq_inputs.contains(target),
            "DjEq alias `{alias}` target `{target}` not in DjEqNode inputs: {dj_eq_inputs:?}"
        );
    }
}

#[test]
fn positional_order_comes_from_declared_parameters() {
    use tonband::modules::names::{MODULE_REVERB, MODULE_TAPE_EFFECT, PARAM_DRIVE, PARAM_MIX};

    let registry = ModuleRegistry::default();
    // TapeEffect has no control ports; its `#[parameter]` fields drive the order.
    let tape = registry.get_positional_parameters(MODULE_TAPE_EFFECT);
    assert_eq!(
        tape.first().map(String::as_str),
        Some(PARAM_DRIVE),
        "{tape:?}"
    );
    // Reverb's first control port is its main control.
    let reverb = registry.get_positional_parameters(MODULE_REVERB);
    assert_eq!(
        reverb.first().map(String::as_str),
        Some(PARAM_MIX),
        "{reverb:?}"
    );

    for descriptor in registry.get_registered_modules() {
        let order = registry.get_positional_parameters(descriptor.name);
        let unique: HashSet<&String> = order.iter().collect();
        assert_eq!(
            unique.len(),
            order.len(),
            "positional order of `{}` repeats a parameter: {order:?}",
            descriptor.name
        );
    }
}

#[test]
fn call_spelled_like_a_parameter_binds_it_first() {
    use tonband::modules::names::{MODULE_AMPLIFIER, PARAM_GAIN, PARAM_PAN};

    let registry = ModuleRegistry::default();
    // Audio inputs (`in_signal`) never take positional arguments.
    let amplifier = registry.get_positional_parameters(MODULE_AMPLIFIER);
    assert_eq!(
        amplifier.first().map(String::as_str),
        Some(PARAM_GAIN),
        "{amplifier:?}"
    );
    let pan_call = registry.get_call_positional_parameters(MODULE_AMPLIFIER, PARAM_PAN);
    assert_eq!(
        pan_call.first().map(String::as_str),
        Some(PARAM_PAN),
        "{pan_call:?}"
    );
    let gain_call = registry.get_call_positional_parameters(MODULE_AMPLIFIER, PARAM_GAIN);
    assert_eq!(
        gain_call.first().map(String::as_str),
        Some(PARAM_GAIN),
        "{gain_call:?}"
    );
    assert_eq!(
        pan_call.len(),
        registry.get_positional_parameters(MODULE_AMPLIFIER).len(),
        "reordering must not add or drop parameters"
    );
}

#[test]
fn enum_labels_and_drum_machine_parameters_are_populated() {
    let registry = ModuleRegistry::default();

    // 1. Every parameter across all registered modules must have valid range and metadata
    for descriptor in registry.get_registered_modules() {
        let node = (descriptor.factory)();
        for param in node.parameters() {
            assert!(
                param.min <= param.default && param.default <= param.max,
                "{}.{}: invalid range {}..={} for default {}",
                descriptor.name,
                param.name,
                param.min,
                param.max,
                param.default
            );
            assert!(
                param.min < param.max
                    || param.is_integer
                    || param.enum_labels.as_ref().is_some_and(|l| !l.is_empty()),
                "{}.{}: degenerate parameter metadata",
                descriptor.name,
                param.name
            );
            if let Some(labels) = &param.enum_labels {
                assert!(
                    !labels.is_empty(),
                    "{}.{}: enum_labels must not be empty when present",
                    descriptor.name,
                    param.name
                );
            }
        }
    }

    let get_param = |module: &str, param_name: &str| {
        let node = registry
            .create_node(module)
            .unwrap_or_else(|| panic!("module `{module}` must exist"));
        node.parameters()
            .into_iter()
            .find(|p| p.name == param_name)
            .unwrap_or_else(|| panic!("parameter `{module}.{param_name}` must be declared"))
    };

    // 2. DrumMachine must declare real ParameterDefinitions for voice & kit parameters
    for expected in [
        "type",
        "snap",
        "gain",
        "pitch",
        "tone",
        "decay",
        "punch",
        "brightness",
        "spread",
    ] {
        let param = get_param("DrumMachine", expected);
        assert_eq!(param.name, expected);
    }
    let drum_type = get_param("DrumMachine", "type");
    let drum_labels = drum_type
        .enum_labels
        .expect("DrumMachine.type must have enum_labels");
    assert!(drum_labels.iter().any(|l| l == "kick"));
    assert!(drum_labels.iter().any(|l| l == "snare"));
    assert!(drum_labels.iter().any(|l| l == "clap"));

    // 3. PolySynth, Synth, Oscillator, ZdfFilter, Distortion, Warp, LFO enum_labels & HighPass/LowPass bypass
    let poly_wave = get_param("PolySynth", "waveform");
    assert!(poly_wave.enum_labels.as_ref().is_some_and(|l| l.len() >= 6));
    let poly_filter = get_param("PolySynth", "filter_type");
    assert!(
        poly_filter
            .enum_labels
            .as_ref()
            .is_some_and(|l| l.len() >= 4)
    );

    let synth_wave = get_param("Synth", "osc1_waveform");
    assert!(
        synth_wave
            .enum_labels
            .as_ref()
            .is_some_and(|l| l.len() >= 4)
    );

    let osc_wave = get_param("Oscillator", "waveform");
    assert!(osc_wave.enum_labels.as_ref().is_some_and(|l| l.len() >= 4));

    let zdf_type = get_param("ZdfFilter", "filter_type");
    assert!(zdf_type.enum_labels.as_ref().is_some_and(|l| l.len() >= 6));

    let hp_bypass = get_param("HighPass", "bypass");
    assert!(
        hp_bypass.is_integer,
        "HighPass.bypass must be discrete/bool"
    );
    let lp_bypass = get_param("LowPass", "bypass");
    assert!(lp_bypass.is_integer, "LowPass.bypass must be discrete/bool");

    let dist_mode = get_param("Distortion", "mode");
    assert!(dist_mode.enum_labels.as_ref().is_some_and(|l| l.len() >= 4));

    let warp_mode = get_param("Warp", "warp_mode");
    assert!(warp_mode.enum_labels.as_ref().is_some_and(|l| l.len() >= 6));

    let lfo_shape = get_param("LFO", "shape");
    assert!(lfo_shape.enum_labels.as_ref().is_some_and(|l| l.len() >= 4));
}
