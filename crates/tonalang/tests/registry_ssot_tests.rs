//! Integration tests verifying the `ModuleRegistry` is the single source of truth
//! for module resolution, instantiation, and categorization.

use tonalang::audio_engine_bridge::{
    create_audio_module, is_control_or_utility_module, is_known_audio_module, module_registry,
    resolve_canonical_module,
};

/// Every module in the registry must resolve its canonical name.
#[test]
fn registry_canonical_names_all_resolve() {
    let reg = module_registry();
    for name in reg.get_registered_names() {
        let resolved = resolve_canonical_module(name);
        assert_eq!(
            resolved, name,
            "Canonical name '{name}' should resolve to itself, got '{resolved}'"
        );
    }
}

/// Every module in the registry must be creatable via `create_audio_module`.
#[test]
fn registry_modules_all_instantiate() {
    let reg = module_registry();
    for name in reg.get_registered_names() {
        let node = create_audio_module(name);
        let def = node.definition();
        assert!(
            !def.name.is_empty(),
            "Module '{name}' should produce a node with a non-empty name"
        );
    }
}

/// Every module alias in the registry should resolve to its canonical name.
#[test]
fn registry_aliases_all_resolve() {
    let reg = module_registry();
    for desc in reg.get_registered_modules() {
        for &alias in desc.aliases {
            let resolved = resolve_canonical_module(alias);
            assert_eq!(
                resolved, desc.name,
                "Alias '{}' should resolve to '{}', got '{}'",
                alias, desc.name, resolved
            );
        }
    }
}

/// Every registered module must be recognized by `is_known_audio_module`.
#[test]
fn registry_modules_all_known() {
    let reg = module_registry();
    for name in reg.get_registered_names() {
        assert!(
            is_known_audio_module(name),
            "Module '{name}' is registered but not known"
        );
    }
}

/// Every synth-category module should be recognized as a generator.
#[test]
fn registry_synth_category_is_generator() {
    let reg = module_registry();
    for desc in reg.get_registered_modules() {
        if desc.category == "synth" {
            assert!(
                reg.is_generator(desc.name),
                "Module '{}' has category 'synth' but is_generator returns false",
                desc.name
            );
        }
    }
}

/// Modulator/utility/sequencer modules should be `control_or_utility`.
#[test]
fn registry_control_categories_are_control() {
    let reg = module_registry();
    for desc in reg.get_registered_modules() {
        if matches!(desc.category, "modulator" | "sequencer")
            || (desc.category == "utility"
                && !matches!(
                    desc.name,
                    "Amplifier" | "StereoImager" | "MonoMaker" | "TrackBus" | "Mult" | "MidSide"
                ))
        {
            assert!(
                is_control_or_utility_module(desc.name),
                "Module '{}' has category '{}' but is_control_or_utility_module returns false",
                desc.name,
                desc.category
            );
        }
    }
}

/// Effect/filter/dynamics/distortion modules should NOT be generators.
#[test]
fn registry_effects_are_not_generators() {
    let reg = module_registry();
    for desc in reg.get_registered_modules() {
        if matches!(
            desc.category,
            "effect" | "filter" | "dynamics" | "distortion"
        ) {
            assert!(
                !reg.is_generator(desc.name),
                "Module '{}' has category '{}' but is incorrectly flagged as generator",
                desc.name,
                desc.category
            );
        }
    }
}

/// Common user-facing aliases should resolve correctly.
#[test]
fn common_aliases_resolve() {
    let cases = [
        ("saw", "PolySynth"),
        ("supersaw", "PolySynth"),
        ("sine", "PolySynth"),
        ("pad", "PolySynth"),
        ("lead", "PolySynth"),
        ("kick", "DrumMachine"),
        ("snare", "DrumMachine"),
        ("hat", "DrumMachine"),
        ("clap", "DrumMachine"),
        ("verb", "Reverb"),
        ("delay", "Delay"),
        ("comp", "Compressor"),
        ("dist", "Distortion"),
        ("ladder", "LadderFilter"),
        ("ladder24", "LadderFilter"),
        ("lfo", "Lfo"),
        ("crush", "Bitcrusher"),
        ("ott", "MultibandCompressor"),
    ];
    for (alias, expected) in &cases {
        let resolved = resolve_canonical_module(alias);
        assert_eq!(
            &resolved, expected,
            "Alias '{alias}' should resolve to '{expected}', got '{resolved}'"
        );
    }
}

/// "out", "master", "main", "dac", "output" should all be recognized as terminal nodes.
#[test]
fn terminal_node_aliases() {
    use tonalang::types::constants::is_terminal_node;
    for name in &[
        "out", "master", "main", "dac", "output", "OUT", "Master", "MASTER",
    ] {
        assert!(
            is_terminal_node(name),
            "'{name}' should be recognized as a terminal node"
        );
    }
}

/// `get_category` should return the correct category for each registered module.
#[test]
fn registry_get_category_matches_descriptor() {
    let reg = module_registry();
    for desc in reg.get_registered_modules() {
        let cat = reg.get_category(desc.name);
        assert_eq!(
            cat,
            Some(desc.category),
            "get_category('{}') should return '{}', got '{:?}'",
            desc.name,
            desc.category,
            cat
        );
    }
}

/// Aliases should also work with `get_category`.
#[test]
fn registry_get_category_via_alias() {
    let reg = module_registry();
    for desc in reg.get_registered_modules() {
        for &alias in desc.aliases {
            let cat = reg.get_category(alias);
            assert_eq!(
                cat,
                Some(desc.category),
                "get_category('{}') (alias of '{}') should return '{}', got '{:?}'",
                alias,
                desc.name,
                desc.category,
                cat
            );
        }
    }
}

/// Unregistered names should return None from `get_category`.
#[test]
fn registry_get_category_unknown_returns_none() {
    let reg = module_registry();
    assert_eq!(reg.get_category("TotallyFakeModule"), None);
    assert_eq!(reg.get_category(""), None);
}

/// Every registered module must automatically resolve from `snake_case` and `flatcase`
/// without manual self-alias entries, and expose its control input ports as positional parameters.
#[test]
fn registry_auto_resolves_snake_case_and_positional_params() {
    let reg = module_registry();
    for desc in reg.get_registered_modules() {
        let snake = desc.snake_case_name();
        if desc.name != "Clap" {
            assert_eq!(
                resolve_canonical_module(&snake),
                desc.name,
                "Auto-generated snake_case '{snake}' must resolve to '{}'",
                desc.name
            );
            let flat = desc.name.to_ascii_lowercase();
            assert_eq!(
                resolve_canonical_module(&flat),
                desc.name,
                "Flatcase '{flat}' must resolve to '{}'",
                desc.name
            );
        }
        assert!(
            is_known_audio_module(&snake),
            "Auto-generated snake_case '{snake}' must be recognized as a known audio module"
        );
    }
    assert_eq!(
        reg.get_positional_parameters("MonoMaker"),
        vec![
            "crossover".to_string(),
            "stereo_width".to_string(),
            "mono_amount".to_string(),
        ]
    );
    assert_eq!(
        reg.get_positional_parameters("mono_maker"),
        vec![
            "crossover".to_string(),
            "stereo_width".to_string(),
            "mono_amount".to_string(),
        ]
    );
}
