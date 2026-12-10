use audio_engine::graph::DataType;
use tonarack::core::module::ModuleRegistry;

// Removed test_mixer_mandatory_ports as Mixer inputs are not mandatory.

#[test]
fn test_oscillator_definition() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let node = registry
        .modules
        .get("Oscillator")
        .unwrap()
        .spawn_audio_node();
    let def = node.definition();

    assert_eq!(def.name, "Oscillator");

    // Check inputs
    assert_eq!(def.inputs.len(), 6);
    assert_eq!(def.inputs[0].name, "freq");
    assert_eq!(
        def.inputs[0].data_types,
        vec![DataType::Audio, DataType::Control]
    );
    assert!(!def.inputs[0].required.is_mandatory());

    assert_eq!(def.inputs[1].name, "pw");
    assert_eq!(
        def.inputs[1].data_types,
        vec![DataType::Audio, DataType::Control]
    );
    assert!(!def.inputs[1].required.is_mandatory());

    assert_eq!(def.inputs[2].name, "waveform");
    assert_eq!(def.inputs[2].data_types, vec![DataType::Control]);
    assert!(!def.inputs[2].required.is_mandatory());

    assert_eq!(def.inputs[3].name, "oversample");
    assert_eq!(def.inputs[3].data_types, vec![DataType::Control]);
    assert!(!def.inputs[3].required.is_mandatory());

    assert_eq!(def.inputs[4].name, "fm");
    assert_eq!(
        def.inputs[4].data_types,
        vec![DataType::Audio, DataType::Control]
    );
    assert!(!def.inputs[4].required.is_mandatory());

    assert_eq!(def.inputs[5].name, "fm_depth");
    assert_eq!(
        def.inputs[5].data_types,
        vec![DataType::Control, DataType::Audio]
    );
    assert!(!def.inputs[5].required.is_mandatory());

    // Check outputs
    assert_eq!(def.outputs.len(), 1);
    assert_eq!(def.outputs[0].name, "out");
    assert_eq!(def.outputs[0].data_types, vec![DataType::Audio]);
    assert!(def.outputs[0].required.is_mandatory());

    // Check parameters
    let params = node.parameters();
    assert_eq!(params.len(), 6);

    assert_eq!(params[0].name, "freq");
    assert_eq!(params[0].min, 0.0);
    assert_eq!(params[0].max, 20000.0);
    assert_eq!(params[0].default, 440.0);

    assert_eq!(params[1].name, "pw");
    assert_eq!(params[1].min, 0.0);
    assert_eq!(params[1].max, 1.0);
    assert_eq!(params[1].default, 0.5);

    assert_eq!(params[2].name, "waveform");
    assert_eq!(params[2].min, 0.0);
    assert_eq!(params[2].max, 3.0);
    assert_eq!(params[2].default, 0.0);

    assert_eq!(params[3].name, "oversample");
    assert_eq!(params[3].min, 0.0);
    assert_eq!(params[3].max, 1.0);
    assert_eq!(params[3].default, 0.0);
}

#[test]
fn test_amplifier_definition() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let node = registry
        .modules
        .get("Amplifier")
        .unwrap()
        .spawn_audio_node();
    let def = node.definition();

    assert_eq!(def.name, "Amplifier");

    // Check inputs
    assert_eq!(def.inputs.len(), 3);
    assert_eq!(def.inputs[0].name, "in_signal");
    assert_eq!(
        def.inputs[0].data_types,
        vec![DataType::Audio, DataType::Midi, DataType::Control]
    );
    assert!(def.inputs[0].required.is_mandatory());

    assert_eq!(def.inputs[1].name, "gain");
    assert_eq!(
        def.inputs[1].data_types,
        vec![DataType::Control, DataType::Audio]
    );
    assert!(!def.inputs[1].required.is_mandatory());

    assert_eq!(def.inputs[2].name, "pan");
    assert_eq!(
        def.inputs[2].data_types,
        vec![DataType::Control, DataType::Audio]
    );
    assert!(!def.inputs[2].required.is_mandatory());

    // Check outputs
    assert_eq!(def.outputs.len(), 1);
    assert_eq!(def.outputs[0].name, "out");
    assert_eq!(def.outputs[0].data_types, vec![DataType::Audio]);
    assert!(def.outputs[0].required.is_mandatory());

    // Check parameters
    let params = node.parameters();
    assert_eq!(params.len(), 2);

    assert_eq!(params[0].name, "gain");
    assert_eq!(params[0].min, 0.0);
    assert_eq!(params[0].max, 4.0);
    assert_eq!(params[0].default, 1.0);

    assert_eq!(params[1].name, "pan");
    assert_eq!(params[1].min, -1.0);
    assert_eq!(params[1].max, 1.0);
    assert_eq!(params[1].default, 0.0);
}

#[test]
fn test_all_modules_mandatory_ports() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let mut violations = Vec::new();

    let skip_list = [
        "Universal Sequencer",
        "Output",
        "Note to Freq",
        "Random",
        "Sampler",
        "Mixer",
        "Mult",
        "AudioModMatrix",
        "VoiceCombiner",
        "Multiband Compressor",
        "Oversample",
        "SamplingRecorder",
        "Clip Launcher",
        "Voice Combiner",
        "Waveguide",
        "ModalSynth",
        "CLAP Host",
        "Tona",
    ];

    for (name, module) in &registry.modules {
        if skip_list.contains(&name.as_str()) {
            continue;
        }

        let node = module.spawn_audio_node();
        let def = node.definition();

        // a) all producing nodes need at least one output port marked as mandatory
        if !def.outputs.is_empty() {
            let has_mandatory_output = def.outputs.iter().any(|p| p.required.is_mandatory());
            if !has_mandatory_output {
                violations.push(format!(
                    "Module '{name}' is producing (has outputs) but has NO mandatory output ports."
                ));
            }
        }

        // b) all receiving nodes need at least one input port marked as mandatory
        let is_receiving = def.inputs.iter().any(|p| {
            let n = p.name.to_lowercase();
            n == "in"
                || n == "input"
                || n == "audio_in"
                || n == "midi_in"
                || n.starts_with("in_")
                || n.strip_prefix("in").is_some_and(|rest| {
                    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
                })
        });

        if is_receiving {
            let has_mandatory_input = def.inputs.iter().any(|p| p.required.is_mandatory());
            if !has_mandatory_input {
                violations.push(format!("Module '{name}' is receiving (has input-like ports) but has NO mandatory input ports."));
            }
        }
    }

    if !violations.is_empty() {
        println!("Mandatory Port Violations:");
        for v in &violations {
            println!("  - {v}");
        }
        panic!("Mandatory port enforcement failed!");
    }
}
