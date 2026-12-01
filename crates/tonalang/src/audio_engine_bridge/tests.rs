use super::*;
use crate::types::constants::MODULE_LADDER_FILTER;

#[test]
fn test_all_canonical_modules_instantiate() {
    for canonical in module_registry().get_registered_names() {
        let node = create_audio_module(canonical);
        let def = node.definition();
        assert!(
            !def.name.is_empty(),
            "Module '{canonical}' returned empty definition name"
        );
        assert!(
            !def.inputs.is_empty() || !def.outputs.is_empty(),
            "Module '{canonical}' has neither inputs nor outputs"
        );
    }
}

#[test]
fn test_all_module_aliases_resolve_to_known_canonical() {
    let registry = audio_engine::modules::ModuleRegistry::default();
    // Collect aliases that appear in more than one module descriptor
    let mut alias_count: HashMap<&str, usize> = HashMap::new();
    for desc in registry.get_registered_modules() {
        for &alias in desc.aliases {
            *alias_count.entry(alias).or_insert(0) += 1;
        }
    }
    for desc in registry.get_registered_modules() {
        for &alias in desc.aliases {
            assert!(!alias.trim().is_empty(), "Module alias cannot be empty");
            assert!(
                is_known_audio_module(alias),
                "Alias '{alias}' is not recognized as a known audio module"
            );
            let resolved = resolve_canonical_module(alias);
            // If the alias is unique to this module, expect exact match.
            // If shared across modules, just verify it resolves to a known module.
            if alias_count.get(alias).is_none_or(|&count| count <= 1) {
                assert_eq!(
                    resolved, desc.name,
                    "Alias '{alias}' resolved to '{resolved}', expected '{}'",
                    desc.name
                );
            } else {
                assert!(
                    registry.is_registered(&resolved),
                    "Shared alias '{alias}' resolved to unknown module '{resolved}'"
                );
            }
        }
    }
}

#[test]
fn test_all_param_aliases_resolve_valid_canonical_targets() {
    let registry = audio_engine::modules::ModuleRegistry::default();
    for desc in registry.get_registered_modules() {
        for &(alias, canonical_target) in desc.parameter_aliases {
            assert!(!alias.trim().is_empty(), "Parameter alias cannot be empty");
            assert!(
                !canonical_target.trim().is_empty(),
                "Canonical target for alias '{alias}' cannot be empty"
            );

            let resolved = resolve_target_port(desc.name, Some(alias));
            assert!(
                !resolved.is_empty(),
                "resolve_target_port returned empty string for alias '{alias}' on {}",
                desc.name
            );
        }
    }
}

#[test]
fn test_all_modules_have_non_empty_valid_parameters() {
    for canonical in module_registry().get_registered_names() {
        let params = get_valid_module_parameters(canonical);
        assert!(
            !params.is_empty(),
            "Module '{canonical}' must have at least one valid parameter or control port"
        );
        // Verify no duplicate parameter names in returned list
        let mut unique = params.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            params.len(),
            unique.len(),
            "Module '{canonical}' parameters contain duplicates: {params:?}"
        );
    }
}

#[test]
fn test_valid_parameters_produce_zero_diagnostics() {
    for canonical in module_registry().get_registered_names() {
        let valid = get_valid_module_parameters(canonical);
        let mut test_map = HashMap::new();
        for param in valid {
            test_map.insert(param, serde_json::json!(0.5));
        }
        let diags = validate_node_parameters(canonical, &test_map, 1, 1);
        assert!(
            diags.is_empty(),
            "Valid parameters for module '{canonical}' unexpectedly triggered diagnostics: {diags:?}"
        );
    }
}

#[test]
fn test_invalid_parameter_triggers_diagnostic_warning() {
    let mut test_map = HashMap::new();
    test_map.insert(
        "completely_invalid_param_xyz_123".to_string(),
        serde_json::json!(42),
    );
    let diags = validate_node_parameters(MODULE_LADDER_FILTER, &test_map, 1, 1);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].severity, "warning");
    assert!(
        diags[0]
            .message
            .contains("completely_invalid_param_xyz_123")
    );
    assert!(diags[0].message.contains("cutoff"));
}

fn conn(src: &str, tgt: &str, param: Option<&str>) -> crate::types::AudioConnection {
    crate::types::AudioConnection {
        source_id: src.to_string(),
        source_port: None,
        target_id: tgt.to_string(),
        is_modulation: false,
        target_param: param.map(str::to_string),
        mod_amount: None,
        mod_offset: None,
        mod_via: None,
    }
}

/// Runs `deduplicate_and_wire_audio` over a set of connections, registering
/// each `(name, canonical_module)` as a node. Returns the produced wires and
/// the `name -> NodeId` map so tests can locate wires by target.
fn wire(
    connections: Vec<crate::types::AudioConnection>,
    modules: &[(&str, &str)],
) -> (Vec<SerializedWire>, HashMap<String, NodeId>) {
    let compiled = CompiledGraph {
        bpm: 120.0,
        root: "C".to_string(),
        scale: "major".to_string(),
        nodes: HashMap::new(),
        connections,
        events: Vec::new(),
        loop_length_beats: 4.0,
        loop_region_beats: None,
        loop_enabled: true,
        entry_beat: 0.0,
        markers: Vec::new(),
        sections: HashMap::new(),
        section_time_scales: HashMap::new(),
        sample_buffers: HashMap::new(),
    };
    let mut nodes = HashMap::new();
    let mut name_to_node_id = HashMap::new();
    let mut name_to_canonical_module = HashMap::new();
    for &(name, module) in modules {
        name_to_node_id.insert(name.to_string(), generate_node_id());
        name_to_canonical_module.insert(name.to_string(), module.to_string());
    }
    let wires = deduplicate_and_wire_audio(
        &compiled,
        &mut nodes,
        &name_to_node_id,
        &name_to_canonical_module,
    );
    (wires, name_to_node_id)
}

#[test]
fn named_sidechain_port_routes_to_sidechain_input() {
    let (wires, ids) = wire(
        vec![conn("kick", "master", Some("sidechain"))],
        &[("kick", MODULE_OSCILLATOR), ("master", MODULE_MASTER_BUS)],
    );
    let master = ids["master"];
    let wire = wires
        .iter()
        .find(|w| w.target_node == master)
        .expect("expected a wire into master");
    assert_eq!(wire.target_port, "sidechain");
}

#[test]
fn none_target_param_routes_to_default_input_unchanged() {
    let (wires, ids) = wire(
        vec![conn("bass", "master", None)],
        &[("bass", MODULE_OSCILLATOR), ("master", MODULE_MASTER_BUS)],
    );
    let master = ids["master"];
    let wire = wires
        .iter()
        .find(|w| w.target_node == master)
        .expect("expected a wire into master");
    // MasterBus default (first) input port is the main "in".
    assert_eq!(wire.target_port, "in");
}

#[test]
fn differing_target_param_are_not_merged() {
    // Same source and target, but different named ports -> two distinct wires.
    let (wires, ids) = wire(
        vec![
            conn("kick", "master", None),
            conn("kick", "master", Some("sidechain")),
        ],
        &[("kick", MODULE_OSCILLATOR), ("master", MODULE_MASTER_BUS)],
    );
    let master = ids["master"];
    let into_master: Vec<&str> = wires
        .iter()
        .filter(|w| w.target_node == master)
        .map(|w| w.target_port.as_str())
        .collect();
    assert!(
        into_master.contains(&"in"),
        "expected main 'in' wire, got {into_master:?}"
    );
    assert!(
        into_master.contains(&"sidechain"),
        "expected 'sidechain' wire, got {into_master:?}"
    );
    assert_eq!(into_master.len(), 2, "connections must not be merged");
}

#[test]
fn mixer_named_aux_ports_route_to_aux_inputs() {
    let (wires, ids) = wire(
        vec![
            conn("fx1", "mix", Some("aux1_in")),
            conn("fx2", "mix", Some("aux2_in")),
        ],
        &[
            ("fx1", MODULE_OSCILLATOR),
            ("fx2", MODULE_OSCILLATOR),
            ("mix", MODULE_MIXER),
        ],
    );
    let mix = ids["mix"];
    let ports: Vec<&str> = wires
        .iter()
        .filter(|w| w.target_node == mix)
        .map(|w| w.target_port.as_str())
        .collect();
    assert!(ports.contains(&"aux1_in"), "got {ports:?}");
    assert!(ports.contains(&"aux2_in"), "got {ports:?}");
}

#[test]
fn mixer_none_group_stays_positional() {
    // None-target connections to a Mixer keep positional channel wiring
    // (in0/in1/...), not the default control port.
    let (wires, ids) = wire(
        vec![conn("a", "mix", None), conn("b", "mix", None)],
        &[
            ("a", MODULE_OSCILLATOR),
            ("b", MODULE_OSCILLATOR),
            ("mix", MODULE_MIXER),
        ],
    );
    let mix = ids["mix"];
    let ports: Vec<String> = wires
        .iter()
        .filter(|w| w.target_node == mix)
        .map(|w| w.target_port.clone())
        .collect();
    assert_eq!(
        ports.len(),
        2,
        "expected two positional inputs, got {ports:?}"
    );
    for p in &ports {
        assert!(
            p.starts_with("in") && p.as_str() != "in",
            "expected positional in{{N}} port, got {p}"
        );
        assert_ne!(p, "aux1_in");
    }
}

#[test]
fn test_drum_params_hz_pitch_and_tone_normalization() {
    // 1a. Conga with Hz pitch (243.5 Hz -> (243.5 - 170) / 210 = 0.35; 115 Hz clamps to 0.05)
    let mut conga_cfg = HashMap::new();
    conga_cfg.insert("type".to_string(), serde_json::json!("conga"));
    conga_cfg.insert("pitch".to_string(), serde_json::json!(243.5));
    let mut conga_out = HashMap::new();
    translate_drum_params_from_config(&conga_cfg, &mut conga_out);
    assert!(
        (conga_out["pad8_pitch"] - 0.35).abs() < 1e-4,
        "Expected 243.5 Hz conga pitch to normalize to 0.35, got {}",
        conga_out["pad8_pitch"]
    );

    let mut conga_lo_cfg = HashMap::new();
    conga_lo_cfg.insert("type".to_string(), serde_json::json!("conga"));
    conga_lo_cfg.insert("pitch".to_string(), serde_json::json!(115.0));
    let mut conga_lo_out = HashMap::new();
    translate_drum_params_from_config(&conga_lo_cfg, &mut conga_lo_out);
    assert!(
        (conga_lo_out["pad8_pitch"] - 0.05).abs() < 1e-4,
        "Expected 115 Hz conga pitch below 170 Hz floor to clamp to 0.05, got {}",
        conga_lo_out["pad8_pitch"]
    );

    // 1b. Tom with Hz pitch (115 Hz -> (115 - 80) / 100 = 0.35)
    let mut tom_cfg = HashMap::new();
    tom_cfg.insert("type".to_string(), serde_json::json!("tom"));
    tom_cfg.insert("pitch".to_string(), serde_json::json!(115.0));
    let mut tom_out = HashMap::new();
    translate_drum_params_from_config(&tom_cfg, &mut tom_out);
    assert!(
        (tom_out["pad8_pitch"] - 0.35).abs() < 1e-4,
        "Expected 115 Hz tom pitch to normalize to 0.35, got {}",
        tom_out["pad8_pitch"]
    );

    // 2. Normalized pitch in [0.0, 1.0] is preserved verbatim
    let mut conga_norm_cfg = HashMap::new();
    conga_norm_cfg.insert("type".to_string(), serde_json::json!("conga"));
    conga_norm_cfg.insert("pitch".to_string(), serde_json::json!(0.30));
    let mut conga_norm_out = HashMap::new();
    translate_drum_params_from_config(&conga_norm_cfg, &mut conga_norm_out);
    assert!(
        (conga_norm_out["pad8_pitch"] - 0.30).abs() < 1e-4,
        "Expected normalized conga pitch 0.30 to be preserved, got {}",
        conga_norm_out["pad8_pitch"]
    );

    // 3. Snare with Hz tone (240 Hz -> (240 - 100) / 200 = 0.70 pitch, tone = 0.65)
    let mut snare_cfg = HashMap::new();
    snare_cfg.insert("type".to_string(), serde_json::json!("snare"));
    snare_cfg.insert("tone".to_string(), serde_json::json!(240.0));
    let mut snare_out = HashMap::new();
    translate_drum_params_from_config(&snare_cfg, &mut snare_out);
    assert!(
        (snare_out["pad1_pitch"] - 0.70).abs() < 1e-4,
        "Expected 240 Hz snare tone to set pad1_pitch=0.70, got {}",
        snare_out["pad1_pitch"]
    );
    assert!(
        (snare_out["pad1_tone"] - 0.65).abs() < 1e-4,
        "Expected 240 Hz snare tone to set balanced pad1_tone=0.65, got {}",
        snare_out["pad1_tone"]
    );

    // 4. Shaker maps to pad2/pad3 with dedicated DrumModel::Shaker (11.0) and mutual choke
    let mut shaker_cfg = HashMap::new();
    shaker_cfg.insert("type".to_string(), serde_json::json!("shaker"));
    shaker_cfg.insert("decay".to_string(), serde_json::json!(1.4));
    let mut shaker_out = HashMap::new();
    translate_drum_params_from_config(&shaker_cfg, &mut shaker_out);
    assert!(
        (shaker_out["pad2_model"] - 11.0).abs() < 1e-4,
        "Expected shaker to map to pad2_model=11.0 (DrumModel::Shaker), got {shaker_out:?}"
    );
    assert!(
        (shaker_out["pad3_model"] - 11.0).abs() < 1e-4,
        "Expected shaker to map to pad3_model=11.0 (DrumModel::Shaker), got {shaker_out:?}"
    );
    assert!(
        !shaker_out.contains_key("pad2_tone"),
        "Expected shaker default tone to remain neutral without OpenHat tone=0.0 override, got {shaker_out:?}"
    );
    assert!(
        (shaker_out["pad2_decay"] - 0.70).abs() < 1e-4,
        "Expected 1.4s shaker decay to normalize to pad2_decay=0.70, got {}",
        shaker_out["pad2_decay"]
    );

    // 5. Tambourine maps to pad14 with dedicated DrumModel::Tambourine (13.0)
    let mut tamb_cfg = HashMap::new();
    tamb_cfg.insert("type".to_string(), serde_json::json!("tambourine"));
    let mut tamb_out = HashMap::new();
    translate_drum_params_from_config(&tamb_cfg, &mut tamb_out);
    assert!(
        (tamb_out["pad14_model"] - 13.0).abs() < 1e-4,
        "Expected tambourine to map to pad14_model=13.0 (DrumModel::Tambourine), got {tamb_out:?}"
    );
}

#[test]
fn test_translate_node_parameters_resolves_module_registry_aliases() {
    let mut reverb_params = HashMap::new();
    reverb_params.insert("size".to_string(), serde_json::json!(1.25));
    reverb_params.insert("room".to_string(), serde_json::json!(0.38));
    reverb_params.insert("predelay".to_string(), serde_json::json!(0.014));
    reverb_params.insert("damp".to_string(), serde_json::json!(0.44));
    reverb_params.insert("early_reflections".to_string(), serde_json::json!(0.35));
    reverb_params.insert("decay_time".to_string(), serde_json::json!(1.8));
    let cfg = crate::types::AudioNodeConfig {
        id: "reverb".to_string(),
        module_type: MODULE_REVERB.to_string(),
        params: reverb_params,
    };
    let out = translate_node_parameters(&cfg, MODULE_REVERB);
    assert!(
        (out["size"] - 1.25).abs() < 1e-4,
        "Reverb 'size' should map directly to 'size', got {out:?}"
    );
    assert!(
        (out["decay"] - 0.38).abs() < 1e-4,
        "Reverb 'room' alias should map to 'decay', got {out:?}"
    );
    assert!(
        (out["pre_delay"] - 14.0).abs() < 1e-4,
        "Reverb 'predelay' alias (0.014s) should map to 'pre_delay' and scale to 14.0ms, got {out:?}"
    );
    assert!(
        (out["damping"] - 0.44).abs() < 1e-4,
        "Reverb 'damp' alias should map to 'damping', got {out:?}"
    );
    assert!(
        (out["er_level"] - 0.35).abs() < 1e-4,
        "Reverb 'early_reflections' alias should map to 'er_level', got {out:?}"
    );
    assert!(
        (out["rt60"] - 1.8).abs() < 1e-4,
        "Reverb 'decay_time' alias should map to 'rt60', got {out:?}"
    );
}

#[test]
fn regression_nested_drum_voice_perc_tom_hat_distinct_pads_and_shaker_choke() {
    // 1. Tuned percussion (`type: "conga"`) must configure pad8 (high), pad9 (mid, 0.78x pitch),
    // and pad10 (low, 0.55x pitch) with model=9.0 (HandDrumSynth) so `.perc` (MIDI 60 -> pad8)
    // and `.tom` (MIDI 45 -> pad10) produce distinct high/low conga pitches on a single DrumMachine node.
    let mut conga_cfg = HashMap::new();
    conga_cfg.insert("type".to_string(), serde_json::json!("conga"));
    conga_cfg.insert("pitch".to_string(), serde_json::json!(296.0));
    conga_cfg.insert("decay".to_string(), serde_json::json!(240.0));
    let mut conga_out = HashMap::new();
    translate_drum_params_from_config(&conga_cfg, &mut conga_out);

    assert_eq!(conga_out.get("pad8_model").copied(), Some(9.0));
    assert_eq!(conga_out.get("pad9_model").copied(), Some(9.0));
    assert_eq!(conga_out.get("pad10_model").copied(), Some(9.0));
    let p8 = conga_out["pad8_pitch"];
    let p9 = conga_out["pad9_pitch"];
    let p10 = conga_out["pad10_pitch"];
    assert!(
        p8 > p9 && p9 > p10,
        "Expected descending high/mid/low conga pitches on pad8/9/10, got p8={p8}, p9={p9}, p10={p10}"
    );

    // 2. Guiro/guacharaca (`type: "guacharaca"`) must configure both pad2 (closed scrape) and
    // pad3 (open scrape) with dedicated DrumModel::Guiro (12.0), centered tone=0.5, and choke=1.0.
    let mut guach_cfg = HashMap::new();
    guach_cfg.insert("type".to_string(), serde_json::json!("guacharaca"));
    guach_cfg.insert("tone".to_string(), serde_json::json!(4200.0));
    guach_cfg.insert("decay".to_string(), serde_json::json!(90.0));
    let mut guach_out = HashMap::new();
    translate_drum_params_from_config(&guach_cfg, &mut guach_out);

    assert_eq!(guach_out.get("pad2_model").copied(), Some(12.0));
    assert_eq!(guach_out.get("pad3_model").copied(), Some(12.0));
    assert_eq!(guach_out.get("pad2_tone").copied(), Some(0.5));
    assert_eq!(guach_out.get("pad3_tone").copied(), Some(0.5));
    assert_eq!(guach_out.get("pad2_choke").copied(), Some(1.0));
    assert_eq!(guach_out.get("pad3_choke").copied(), Some(1.0));

    // 3. Evaluating nested `.perc` and `.tom` on a `DrumMachine { type: #conga }` and rendering
    // through `AudioRuntime` must produce distinct audio waveforms (high slap vs low open tone),
    // proving `dispatch_note_on` does not overwrite explicit nested voice MIDI notes with `type`.
    let script_perc = r"
        bpm: 120
        tambores = Drum(#conga, pitch: 296hz, decay: 220ms, punch: 0.75)
        tambores > out
        tambores.perc [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    ";
    let script_tom = r"
        bpm: 120
        tambores = Drum(#conga, pitch: 296hz, decay: 220ms, punch: 0.75)
        tambores > out
        tambores.tom [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    ";
    let graph_perc = crate::compile(script_perc).graph.expect("compile .perc");
    let mut rt_perc = crate::runtime::AudioRuntime::new(44100.0);
    rt_perc.load_graph(graph_perc, false);
    let (pcm_perc, _) = rt_perc.render_offline(0.5);

    let graph_tom = crate::compile(script_tom).graph.expect("compile .tom");
    let mut rt_tom = crate::runtime::AudioRuntime::new(44100.0);
    rt_tom.load_graph(graph_tom, false);
    let (pcm_tom, _) = rt_tom.render_offline(0.5);

    let diff_energy: f32 = pcm_perc
        .iter()
        .zip(pcm_tom.iter())
        .map(|(a, b)| (a - b) * (a - b))
        .sum();
    assert!(
        diff_energy > 1.0,
        "tambores.perc and tambores.tom must trigger different drum pads/pitches (diff_energy={diff_energy})"
    );
}

#[test]
fn test_zdf_filter_mode_and_polysynth_electronic_patches() {
    let mut zdf_params = HashMap::new();
    zdf_params.insert("mode".to_string(), serde_json::json!("#sallen_key"));
    zdf_params.insert("res".to_string(), serde_json::json!(0.46));
    let zdf_cfg = crate::types::AudioNodeConfig {
        id: "mod_flt".to_string(),
        module_type: "ZdfFilter".to_string(),
        params: zdf_params,
    };
    let zdf_out = translate_node_parameters(&zdf_cfg, "ZdfFilter");
    assert_eq!(zdf_out.get("mode").copied(), Some(6.0));
    assert_eq!(zdf_out.get("filter_type").copied(), Some(6.0));

    let mut acid_params = HashMap::new();
    acid_params.insert("waveform".to_string(), serde_json::json!("#acid"));
    let acid_cfg = crate::types::AudioNodeConfig {
        id: "acid_303".to_string(),
        module_type: "PolySynth".to_string(),
        params: acid_params,
    };
    let acid_out = translate_node_parameters(&acid_cfg, "PolySynth");
    assert_eq!(acid_out.get("filter_type").copied(), Some(8.0));
    assert!(acid_out.contains_key("waveform_secondary"));
    assert!(acid_out.contains_key("osc_mix"));
}

#[test]
fn test_poly_synth_electronic_archetypes_seed_dual_osc_and_filter_topology() {
    let mut stab_params = HashMap::new();
    stab_params.insert("waveform".to_string(), serde_json::json!("#stab"));
    let cfg_stab = crate::types::AudioNodeConfig {
        id: "dub_stab".to_string(),
        module_type: "PolySynth".to_string(),
        params: stab_params,
    };
    let translated_stab = translate_node_parameters(&cfg_stab, MODULE_POLY_SYNTH);
    assert_eq!(translated_stab.get("waveform"), Some(&0.0));
    assert_eq!(translated_stab.get("waveform_secondary"), Some(&1.0));
    assert_eq!(translated_stab.get("filter_type"), Some(&5.0));

    let mut lead_params = HashMap::new();
    lead_params.insert("waveform".to_string(), serde_json::json!("#lead"));
    let cfg_lead = crate::types::AudioNodeConfig {
        id: "industrial_lead".to_string(),
        module_type: "PolySynth".to_string(),
        params: lead_params,
    };
    let translated_lead = translate_node_parameters(&cfg_lead, MODULE_POLY_SYNTH);
    assert_eq!(translated_lead.get("waveform"), Some(&0.0));
    assert_eq!(translated_lead.get("waveform_secondary"), Some(&1.0));
    assert_eq!(translated_lead.get("filter_type"), Some(&6.0));
}

#[test]
fn test_all_registered_parameter_aliases_resolve_to_valid_module_parameters() {
    let registry = module_registry();
    let mut mismatches = Vec::new();
    for desc in registry.get_registered_modules() {
        let valid_params = registry.get_valid_parameters(desc.name);
        let node = (desc.factory)();
        for &(alias, target) in desc.parameter_aliases {
            let is_drum_high_level = desc.name == MODULE_DRUM_MACHINE
                && matches!(
                    target,
                    "type"
                        | "snap"
                        | "pitch"
                        | "tone"
                        | "decay"
                        | "punch"
                        | "brightness"
                        | "spread"
                );
            let is_sampler_asset_or_loop = desc.name == crate::types::constants::MODULE_SAMPLER
                && matches!(target, "sample" | "loop");
            let exists = valid_params.iter().any(|p| p.eq_ignore_ascii_case(target))
                || node.get_parameter(target).is_some()
                || is_drum_high_level
                || is_sampler_asset_or_loop;
            if !exists {
                mismatches.push(alloc::format!(
                    "{}: ('{}' -> '{}') not in {:?}",
                    desc.name,
                    alias,
                    target,
                    valid_params
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "Registered parameter_aliases targeting non-existent parameters:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn test_resolve_automatable_parameter_handles_parameter_fields_and_rejects_unknowns() {
    assert_eq!(
        resolve_automatable_parameter("Sampler", "resonance").as_deref(),
        Some("resonance")
    );
    // `res` is the Sampler's own resonance input port, so it resolves to itself.
    assert_eq!(
        resolve_automatable_parameter("Sampler", "res").as_deref(),
        Some("res")
    );
    assert_eq!(
        resolve_automatable_parameter("TapeEffect", "flutter_depth").as_deref(),
        Some("flutter_depth")
    );
    assert_eq!(
        resolve_automatable_parameter("Additive", "inharmonicity").as_deref(),
        Some("inharmonicity")
    );
    assert_eq!(resolve_automatable_parameter("PolySynth", "mix"), None);
    assert_eq!(resolve_automatable_parameter("Fm", "mix"), None);
}

/// Regression: `#rim` used to be synthesized by the low tom (`TomSynth`, 80–180 Hz), so a
/// side-stick rendered as a 274 Hz-centroid thud with 78% of its energy below 250 Hz.
#[test]
fn rim_uses_bright_wood_click_model_not_low_tom() {
    use audio_engine::modules::drum_machine::PAD_IDX_COWBELL;
    const CLAVE_COWBELL_MODEL: f32 = 7.0;
    let mut rim_cfg = HashMap::new();
    rim_cfg.insert("type".to_string(), serde_json::json!("rim"));
    let mut rim_out = HashMap::new();
    translate_drum_params_from_config(&rim_cfg, &mut rim_out);
    assert_eq!(drum_type_to_pad_index("rim"), PAD_IDX_COWBELL);
    assert_eq!(
        rim_out.get(&alloc::format!("pad{PAD_IDX_COWBELL}_model")),
        Some(&CLAVE_COWBELL_MODEL)
    );
    assert!(
        !rim_out.contains_key("pad8_model"),
        "rim must not reconfigure the tuned tom pads: {rim_out:?}"
    );
    let pitch = rim_out[&alloc::format!("pad{PAD_IDX_COWBELL}_pitch")];
    assert!(
        (pitch - 1.5).abs() < 1e-4,
        "default rim click should sit at 2.4 kHz (1.5), got {pitch}"
    );

    let mut bright_cfg = rim_cfg.clone();
    bright_cfg.insert("brightness".to_string(), serde_json::json!(3200.0));
    let mut bright_out = HashMap::new();
    translate_drum_params_from_config(&bright_cfg, &mut bright_out);
    assert!((bright_out[&alloc::format!("pad{PAD_IDX_COWBELL}_pitch")] - 2.0).abs() < 1e-4);
}

/// The pad a drum voice's MIDI note triggers (`drum_voice_note` → `pad_for_note`) must be the
/// pad the bridge configures for that type; `#rim` used to send the high-tom note while the
/// bridge configured a different pad, so no rim setting ever reached the sound.
#[test]
fn drum_voice_notes_trigger_the_pad_the_bridge_configures() {
    use audio_engine::modules::drum_machine::DrumMachineNode;
    const VOICE_TYPES: &[&str] = &[
        "kick",
        "snare",
        "clap",
        "tambourine",
        "hat_closed",
        "hat_open",
        "shaker",
        "guiro",
        "guacharaca",
        "crash",
        "ride",
        "cowbell",
        "clave",
        "rim",
        "rimshot",
        "woodblock",
        "tom",
        "tom_1",
        "tom_2",
        "perc",
        "conga",
        "bongo",
    ];
    for &voice in VOICE_TYPES {
        let note = crate::theory::drum_voice_note(voice)
            .unwrap_or_else(|| panic!("{voice} has no drum voice note"));
        assert_eq!(
            DrumMachineNode::pad_for_note(note),
            Some(drum_type_to_pad_index(voice)),
            "{voice}: note {note} triggers a different pad than the bridge configures"
        );
    }
}

#[test]
fn drum_kick_punch_and_snap_do_not_clobber_each_other() {
    use audio_engine::modules::drum_machine::PAD_IDX_KICK;

    const KICK_PUNCH: f32 = 0.85;
    const KICK_SNAP: f32 = 0.35;

    let mut cfg = HashMap::new();
    cfg.insert("type".to_string(), serde_json::json!("kick"));
    cfg.insert("punch".to_string(), serde_json::json!(KICK_PUNCH));
    cfg.insert("snap".to_string(), serde_json::json!(KICK_SNAP));

    let mut out = HashMap::new();
    translate_drum_params_from_config(&cfg, &mut out);
    assert_eq!(
        out.get(&alloc::format!("pad{PAD_IDX_KICK}_snap")),
        Some(&KICK_SNAP),
        "explicit snap must own pad0_snap: {out:?}"
    );
    assert_eq!(
        out.get(&alloc::format!("pad{PAD_IDX_KICK}_comp")),
        Some(&KICK_PUNCH),
        "explicit punch alongside snap must map to pad0_comp instead of being silently overwritten: {out:?}"
    );
}

#[test]
fn polysynth_build_time_drive_matches_runtime_timbre_scaling() {
    const RAW_DRIVE: f64 = 1.25;
    let src = format!(
        "bpm: 136\nlead = PolySynth(waveform: #saw, drive: {RAW_DRIVE})\n#a 1bar {{ lead [B4 _ _ _] }}\n"
    );
    let compiled = crate::compile(&src).graph.expect("compile");
    let (serialized, _) = compile_to_serialized_graph(&compiled);
    let synth_node = serialized
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_POLY_SYNTH)
        .expect("PolySynth node");
    let expected = wiring_and_params::scale_polysynth_drive_to_timbre(RAW_DRIVE) as f32;
    let actual = synth_node.parameters.get("timbre").copied();
    assert!(
        actual.is_some_and(|v| (v - expected).abs() < 1e-5),
        "expected scaled timbre={expected}, got {actual:?} (all params={:?})",
        synth_node.parameters
    );
    assert!(
        !synth_node.parameters.contains_key("drive"),
        "raw 'drive' must not remain alongside scaled 'timbre' to avoid HashMap overwrite race: {:?}",
        synth_node.parameters
    );
}
