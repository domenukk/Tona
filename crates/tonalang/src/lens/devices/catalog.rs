use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use super::{ModuleCatalogEntry, ModuleParameterSpec};

/// Resolves a module constructor, display name, or alias to its canonical chained FX method name.
///
/// Examples: `Compressor -> compress`, `LowPass/LadderFilter -> lpf`, `StereoWidener -> width`.
#[must_use]
pub fn canonical_fx_chain_method(module_or_alias: &str) -> String {
    let trimmed = module_or_alias.trim().trim_start_matches('.');
    let head = trimmed.split('(').next().unwrap_or(trimmed).trim();
    if head.is_empty() {
        return String::new();
    }
    let compact: String = head
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match compact.as_str() {
        "compressor" | "compress" | "comp" | "sidechaincomp" | "sidechaincompressor" => {
            "compress".to_string()
        }
        "lowpass" | "lowpassfilter" | "ladderfilter" | "ladderlpf" | "moogladderlpf" | "lpf" => {
            "lpf".to_string()
        }
        "highpass" | "highpassfilter" | "hpf" => "hpf".to_string(),
        "bandpass" | "bandpassfilter" | "zdffilter" | "bpf" => "bpf".to_string(),
        "notch" | "notchfilter" | "bandreject" | "bandrejectfilter" => "notch".to_string(),
        "stereowidener" | "stereoimager" | "widener" | "imager" | "width" | "wid" => {
            "width".to_string()
        }
        "pingpongdelay" | "pingpong" => "ping_pong".to_string(),
        "multibandcompressor" | "multiband" | "mbcomp" => "multiband".to_string(),
        "tapeeffect" | "tapesaturation" | "tapewarmth" | "tape" | "tonband" => "tape".to_string(),
        "limiter" | "masterlimiter" | "brickwalllimiter" | "limit" => "limit".to_string(),
        "saturator" | "saturation" | "saturate" | "sat" => "saturate".to_string(),
        "bitcrusher" | "bitcrush" | "crush" => "bitcrush".to_string(),
        "flanger" | "flange" => "flanger".to_string(),
        "phaser" | "phase" => "phaser".to_string(),
        "chorus" | "stereochorus" => "chorus".to_string(),
        "reverb" | "spacereverb" | "hallreverb" | "roomreverb" | "platereverb"
        | "convolutionreverb" => "reverb".to_string(),
        "delay" | "stereodelay" | "echodelay" => "delay".to_string(),
        "distortion" | "drivedistortion" | "driveanddistortion" | "distort" | "dist" => {
            "distort".to_string()
        }
        "neuralamp" | "nam" | "ampsim" | "ampmodeler" | "guitaramp" => "nam".to_string(),
        "eq" | "parametriceq" | "eqeight" | "threebandeq" | "3bandeq" => "eq".to_string(),
        "gate" | "noisegate" => "gate".to_string(),
        "deesser" | "deess" => "deess".to_string(),
        "autofilter" => "autofilter".to_string(),
        "autopan" | "panner" => "auto_pan".to_string(),
        "tremolo" => "tremolo".to_string(),
        _ => head.to_ascii_lowercase().replace([' ', '-'], "_"),
    }
}

/// Resolves a chained FX method name or alias to its canonical `Tona` module constructor
/// name (`lpf -> LowPass`, `compress -> Compressor`, `width -> StereoImager`, etc.).
#[must_use]
pub fn canonical_fx_constructor_name(method_or_alias: &str) -> String {
    let trimmed = method_or_alias.trim().trim_start_matches('.');
    let head = trimmed.split('(').next().unwrap_or(trimmed).trim();
    if head.is_empty() {
        return String::new();
    }
    let compact: String = head
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match compact.as_str() {
        "lpf" | "lowpass" | "lowpassfilter" => "LowPass".to_string(),
        "ladderfilter" | "ladderlpf" | "moogladderlpf" => "LadderFilter".to_string(),
        "hpf" | "highpass" | "highpassfilter" => "HighPass".to_string(),
        "bpf" | "bandpass" | "bandpassfilter" => "BandPass".to_string(),
        "notch" | "notchfilter" | "bandreject" => "Notch".to_string(),
        "compress" | "comp" | "compressor" | "sidechaincomp" | "sidechaincompressor" => {
            "Compressor".to_string()
        }
        "width" | "wid" | "stereoimager" | "stereowidener" | "widener" | "imager" => {
            "StereoImager".to_string()
        }
        "pingpong" | "pingpongdelay" => "PingPongDelay".to_string(),
        "multiband" | "multibandcompressor" | "mbcomp" => "MultibandCompressor".to_string(),
        "tape" | "tonband" | "tapeeffect" | "tapesaturation" | "tapewarmth" => {
            "TapeEffect".to_string()
        }
        "limit" | "limiter" | "masterlimiter" | "brickwalllimiter" => "Limiter".to_string(),
        "saturate" | "sat" | "saturator" | "saturation" => "Saturator".to_string(),
        "bitcrush" | "crush" | "bitcrusher" => "Bitcrusher".to_string(),
        "flanger" | "flange" => "Flanger".to_string(),
        "phaser" | "phase" => "Phaser".to_string(),
        "chorus" | "stereochorus" => "Chorus".to_string(),
        "reverb" | "spacereverb" | "hallreverb" | "roomreverb" | "platereverb" => {
            "Reverb".to_string()
        }
        "delay" | "stereodelay" | "echodelay" => "Delay".to_string(),
        "distort" | "dist" | "distortion" | "drivedistortion" => "Distortion".to_string(),
        "nam" | "neuralamp" | "ampsim" | "ampmodeler" | "guitaramp" => "NeuralAmp".to_string(),
        "eq" | "parametriceq" | "eqeight" | "threebandeq" | "3bandeq" => "Eq".to_string(),
        "gate" | "noisegate" => "Gate".to_string(),
        "deess" | "deesser" => "DeEsser".to_string(),
        "autofilter" => "AutoFilter".to_string(),
        "autopan" => "AutoPan".to_string(),
        "tremolo" => "Tremolo".to_string(),
        _ => {
            let resolved = crate::audio_engine_bridge::resolve_canonical_module(head);
            if resolved.chars().next().is_some_and(char::is_uppercase) {
                resolved
            } else {
                let mut chars = head.chars();
                chars.next().map_or_else(String::new, |first| {
                    let mut out = first.to_uppercase().to_string();
                    out.push_str(chars.as_str());
                    out
                })
            }
        }
    }
}

pub fn classify_module_category(canonical_name: &str) -> &'static str {
    const CLAP_NAMES: &[&str] = &["clap", "clapplugin", "claphost", "tonarackclap"];
    const VST_NAMES: &[&str] = &[
        "vst",
        "vst3",
        "vst3plugin",
        "sandboxedvst3",
        "tonarackvst3",
        "plugin",
        "externalplugin",
        "tine_piano",
        "tinepiano",
    ];
    const UTILITY_NAMES: &[&str] = &[
        "ambisonicsencode",
        "arranger",
        "atmos",
        "audioclip",
        "audioin",
        "audioout",
        "bus",
        "chordifier",
        "trackbus",
        "layer",
        "cliplauncher",
        "comping",
        "cuemix",
        "cvgate",
        "cvout",
        "djdeck",
        "djeramatch",
        "djmixer",
        "djremixdeck",
        "djstems",
        "djstemsauto",
        "djtimecode",
        "dmxout",
        "expressionmap",
        "groove",
        "livelooper",
        "logicgate",
        "looper",
        "lufsmeter",
        "midicc",
        "midiin",
        "midiout",
        "midioutput",
        "mult",
        "netdsp",
        "oscin",
        "samplingrecorder",
        "shmout",
        "timeline",
        "truepeakmeter",
        "tuning",
        "turingmachine",
        "videoout",
        "visualizer",
    ];
    let lower = canonical_name.to_ascii_lowercase();
    let norm: String = lower.chars().filter(|&c| c != '_' && c != ' ').collect();
    let is_clap_plugin = CLAP_NAMES.contains(&norm.as_str());
    let is_vst_or_plugin = VST_NAMES.contains(&norm.as_str());
    if lower.contains("drum")
        || lower.contains("kick")
        || lower.contains("snare")
        || lower.contains("hat")
        || (lower.contains("clap") && !is_clap_plugin)
        || lower.contains("perc")
    {
        "Drum"
    } else if crate::stdlib::is_stdlib_instrument_preset(canonical_name) {
        "Synth"
    } else if (lower.contains("comp") && !lower.contains("comping"))
        || lower.contains("limit")
        || (lower.contains("gate") && !lower.starts_with("cv") && !lower.starts_with("logic"))
        || lower.contains("transient")
        || lower.contains("demask")
        || lower.contains("deesser")
    {
        "Dynamics"
    } else if UTILITY_NAMES.contains(&norm.as_str()) {
        "Utility"
    } else if is_clap_plugin
        || is_vst_or_plugin
        || matches!(
            lower.as_str(),
            "fm" | "saw"
                | "sine"
                | "pulse"
                | "triangle"
                | "sub"
                | "voice"
                | "tts"
                | "ferris_voice"
                | "vocal"
        )
        || (lower.contains("noise") && !lower.contains("gate"))
        || lower.contains("synth")
        || (lower.contains("osc") && !lower.contains("out"))
        || lower.contains("wavetable")
        || lower.contains("karplus")
        || lower.contains("waveguide")
        || lower.contains("organ")
        || lower.contains("additive")
        || lower.contains("formant")
        || lower.contains("sampler")
        || lower.contains("granular")
    {
        "Synth"
    } else if lower.contains("filter")
        || lower.contains("biquad")
        || lower.contains("ladder")
        || lower.contains("svf")
        || (lower.contains("eq") && !lower.contains("seq"))
        || lower.contains("comb")
    {
        "Filter"
    } else if lower.contains("master")
        || lower.contains("mono")
        || lower.contains("imager")
        || lower.contains("mid_side")
        || lower.contains("balancer")
        || lower.contains("loudness")
    {
        "Mastering"
    } else if lower.contains("lfo")
        || lower.contains("env")
        || lower.contains("seq")
        || lower.contains("euclid")
        || lower.contains("arp")
    {
        "Modulator"
    } else {
        "Effect"
    }
}

fn is_pure_signal_or_bus_port(inp: &audio_engine::graph::PortDefinition) -> bool {
    const ROUTING_BUS_NAMES: &[&str] = &[
        "in",
        "in_l",
        "in_r",
        "in_a",
        "in_b",
        "in_audio",
        "audio_in",
        "in_signal",
        "signal_in",
        "carrier",
        "modulator",
        "input",
        "midi",
        "midi_in",
        "record_in",
        "sidechain",
        "sidechain_in",
    ];
    if inp
        .data_types
        .contains(&audio_engine::graph::DataType::Asset)
    {
        return false;
    }
    let is_routing_bus_name = ROUTING_BUS_NAMES.contains(&inp.name.as_str());
    let is_pure_signal_type = !inp.data_types.is_empty()
        && inp.data_types.iter().all(|dt| {
            matches!(
                dt,
                audio_engine::graph::DataType::Audio | audio_engine::graph::DataType::Midi
            )
        });
    is_routing_bus_name || is_pure_signal_type
}

fn extract_param_kind_flags(
    param: Option<&audio_engine::graph::ParameterDefinition>,
    inputs: &[audio_engine::graph::PortDefinition],
    schema: &[super::super::module_params::ModuleParamSchema],
    name: &str,
) -> (Vec<String>, bool, bool) {
    if let Some(s) = schema.iter().find(|s| {
        s.name.eq_ignore_ascii_case(name) || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
    }) {
        match &s.kind {
            super::super::module_params::ModuleParamKind::Enum { tags, .. } => {
                return (tags.clone(), false, false);
            }
            super::super::module_params::ModuleParamKind::Bool { .. } => {
                return (Vec::new(), true, false);
            }
            super::super::module_params::ModuleParamKind::Path { .. } => {
                return (Vec::new(), false, true);
            }
            super::super::module_params::ModuleParamKind::Number(_) => {}
        }
    }
    let enum_tags: Vec<String> =
        param
            .and_then(|p| p.enum_labels.as_ref())
            .map_or_else(Vec::new, |labels| {
                labels
                    .iter()
                    .map(|l| l.trim_start_matches('#').to_string())
                    .collect()
            });
    let is_bool = enum_tags.is_empty()
        && param.is_some_and(|p| {
            p.flags.contains(audio_engine::graph::ParamFlags::BYPASS)
                || (p.is_integer && p.min.abs() < 1e-6 && (p.max - 1.0).abs() < 1e-6)
        });
    let is_path = inputs.iter().any(|inp| {
        inp.name.eq_ignore_ascii_case(name)
            && inp
                .data_types
                .contains(&audio_engine::graph::DataType::Asset)
    });
    (enum_tags, is_bool, is_path)
}

pub(super) fn clean_catalog_description(raw: &str) -> String {
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            return trimmed.to_string();
        }
    }
    raw.trim().trim_start_matches('#').trim().to_string()
}

/// Returns the complete catalog of all registered `audio_engine` DSP modules (`157` modules)
/// with their categories, aliases, and authoritative parameter + control port bounds.
#[must_use]
pub fn get_module_library_catalog() -> Vec<ModuleCatalogEntry> {
    static CATALOG_CACHE: spin::Once<Vec<ModuleCatalogEntry>> = spin::Once::new();
    CATALOG_CACHE
        .call_once(build_module_library_catalog)
        .clone()
}

fn mock_plugin_parameter_specs() -> Vec<ModuleParameterSpec> {
    let mut specs: Vec<ModuleParameterSpec> =
        audio_engine::modules::plugin_host_common::default_mock_plugin_descriptors()
            .into_iter()
            .map(|d| {
                let unit = if d.max >= 1000.0 {
                    "hz".to_string()
                } else {
                    String::new()
                };
                let mut aliases = Vec::new();
                if d.name.eq_ignore_ascii_case("cutoff") {
                    aliases.push("filter_cutoff".to_string());
                } else if d.name.eq_ignore_ascii_case("resonance") {
                    aliases.push("res".to_string());
                    aliases.push("q".to_string());
                }
                ModuleParameterSpec {
                    name: d.name.clone(),
                    default_value: d.default_value as f32,
                    min_value: d.min as f32,
                    max_value: d.max as f32,
                    unit,
                    aliases,
                    enum_tags: Vec::new(),
                    is_bool: false,
                    is_path: false,
                }
            })
            .collect();
    for (name, def_val, min_val, max_val, unit, aliases) in [
        ("detune", 0.20_f32, 0.0_f32, 1.0_f32, "", vec!["spread"]),
        (
            "drive",
            0.20_f32,
            0.0_f32,
            1.0_f32,
            "",
            vec!["saturation", "distortion"],
        ),
        ("attack", 0.008_f32, 0.001_f32, 2.0_f32, "s", vec!["att"]),
        ("release", 0.35_f32, 0.01_f32, 4.0_f32, "s", vec!["rel"]),
        ("mix", 1.0_f32, 0.0_f32, 1.0_f32, "", vec![]),
    ] {
        specs.push(ModuleParameterSpec {
            name: name.to_string(),
            default_value: def_val,
            min_value: min_val,
            max_value: max_val,
            unit: unit.to_string(),
            aliases: aliases.into_iter().map(str::to_string).collect(),
            enum_tags: Vec::new(),
            is_bool: false,
            is_path: false,
        });
    }
    specs
}

fn make_plugin_entry(pname: &str, paliases: &[&str]) -> ModuleCatalogEntry {
    let mut parameters = mock_plugin_parameter_specs();
    let macro_parameters = vec![
        "cutoff".to_string(),
        "resonance".to_string(),
        "detune".to_string(),
        "drive".to_string(),
        "attack".to_string(),
        "release".to_string(),
        "mix".to_string(),
        "gain".to_string(),
        "pan".to_string(),
    ];
    parameters.sort_by_key(|p| {
        macro_parameters
            .iter()
            .position(|m| m.eq_ignore_ascii_case(&p.name))
            .unwrap_or(macro_parameters.len())
    });
    ModuleCatalogEntry {
        canonical_name: pname.to_string(),
        category: classify_module_category(pname).to_string(),
        description: format!("Hosted {pname} audio plugin inside sandboxed worker process"),
        aliases: paliases.iter().map(|&a| a.to_string()).collect(),
        parameters,
        macro_parameters,
    }
}

fn build_module_library_catalog() -> Vec<ModuleCatalogEntry> {
    let registry = crate::audio_engine_bridge::module_registry();
    let mut catalog = Vec::new();

    for desc in registry.get_registered_modules() {
        if desc.name == "SandboxedVst3" {
            catalog.push(make_plugin_entry(
                "SandboxedVst3",
                &["vst3", "vst", "vst3_plugin"],
            ));
            continue;
        }
        if desc.name == "Clap" {
            catalog.push(make_plugin_entry(
                "Clap",
                &["clap", "clap_plugin", "clap_host"],
            ));
            continue;
        }

        let node = (desc.factory)();
        let def = node.definition();
        let node_params = node.parameters();
        let schema = match super::super::module_params::module_param_schema(desc.name) {
            Ok(s) => s,
            Err(err) => {
                tracing::debug!(module = %desc.name, error = %err, "No static module_param_schema entry; using node defaults");
                Vec::new()
            }
        };
        let mut params: Vec<ModuleParameterSpec> = Vec::new();

        for param in &node_params {
            if param
                .flags
                .contains(audio_engine::graph::ParamFlags::HIDDEN)
                || param
                    .flags
                    .contains(audio_engine::graph::ParamFlags::READONLY)
            {
                continue;
            }
            let unit_hint = if param.unit.trim().is_empty() {
                None
            } else {
                Some(param.unit.trim())
            };
            let (inf_min, inf_max, inf_def, inf_unit, _) =
                super::super::values::infer_parameter_bounds(desc.name, &param.name, unit_hint);
            let (min_value, max_value, default_value) = if param.min < param.max {
                (param.min, param.max, param.default)
            } else {
                (inf_min as f32, inf_max as f32, inf_def as f32)
            };
            let unit = if param.unit.trim().is_empty() {
                inf_unit
            } else {
                param.unit.trim().to_ascii_lowercase()
            };
            let param_aliases: Vec<String> = desc
                .parameter_aliases
                .iter()
                .filter(|&&(alias, target)| {
                    target.eq_ignore_ascii_case(&param.name)
                        && !alias.eq_ignore_ascii_case(&param.name)
                })
                .map(|&(alias, _)| alias.to_string())
                .collect();
            let (enum_tags, is_bool, is_path) =
                extract_param_kind_flags(Some(param), &def.inputs, &schema, &param.name);
            params.push(ModuleParameterSpec {
                name: param.name.clone(),
                default_value,
                min_value,
                max_value,
                unit,
                aliases: param_aliases,
                enum_tags,
                is_bool,
                is_path,
            });
        }

        for inp in &def.inputs {
            if is_pure_signal_or_bus_port(inp)
                || params
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(&inp.name))
            {
                continue;
            }
            let (min_val, max_val, def_val, unit, _) =
                super::super::values::infer_parameter_bounds(desc.name, &inp.name, None);
            let inp_aliases: Vec<String> = desc
                .parameter_aliases
                .iter()
                .filter(|&&(alias, target)| {
                    target.eq_ignore_ascii_case(&inp.name) && !alias.eq_ignore_ascii_case(&inp.name)
                })
                .map(|&(alias, _)| alias.to_string())
                .collect();
            let (enum_tags, is_bool, is_path) =
                extract_param_kind_flags(None, &def.inputs, &schema, &inp.name);
            params.push(ModuleParameterSpec {
                name: inp.name.clone(),
                default_value: def_val as f32,
                min_value: min_val as f32,
                max_value: max_val as f32,
                unit,
                aliases: inp_aliases,
                enum_tags,
                is_bool,
                is_path,
            });
        }

        // Generically promote primary macro controls declared on ModuleDescriptor
        for &macro_name in desc.macro_parameters {
            if let Some(pos) = params.iter().position(|p| {
                p.name.eq_ignore_ascii_case(macro_name)
                    || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(macro_name))
            }) {
                let p = &mut params[pos];
                if !p.name.eq_ignore_ascii_case(macro_name) {
                    if let Some(existing_idx) = p
                        .aliases
                        .iter()
                        .position(|a| a.eq_ignore_ascii_case(macro_name))
                    {
                        if existing_idx > 0 {
                            let item = p.aliases.remove(existing_idx);
                            p.aliases.insert(0, item);
                        }
                    } else {
                        p.aliases.insert(0, macro_name.to_string());
                    }
                }
            } else {
                let target = desc
                    .parameter_aliases
                    .iter()
                    .find(|&&(a, _)| a.eq_ignore_ascii_case(macro_name))
                    .map_or(macro_name, |&(_, t)| t);
                if node.get_parameter(target).is_some() || node.get_parameter(macro_name).is_some()
                {
                    let (min_val, max_val, def_val, unit, _) =
                        super::super::values::infer_parameter_bounds(desc.name, macro_name, None);
                    let mut cand_aliases: Vec<String> = desc
                        .parameter_aliases
                        .iter()
                        .filter(|&&(a, t)| {
                            (t.eq_ignore_ascii_case(macro_name) || t.eq_ignore_ascii_case(target))
                                && !a.eq_ignore_ascii_case(macro_name)
                        })
                        .map(|&(a, _)| a.to_string())
                        .collect();
                    if !target.eq_ignore_ascii_case(macro_name)
                        && !cand_aliases.iter().any(|a| a.eq_ignore_ascii_case(target))
                    {
                        cand_aliases.push(target.to_string());
                    }
                    let pdef = node_params.iter().find(|p| {
                        p.name.eq_ignore_ascii_case(target)
                            || p.name.eq_ignore_ascii_case(macro_name)
                    });
                    let (enum_tags, is_bool, is_path) =
                        extract_param_kind_flags(pdef, &def.inputs, &schema, target);
                    params.push(ModuleParameterSpec {
                        name: macro_name.to_string(),
                        default_value: def_val as f32,
                        min_value: min_val as f32,
                        max_value: max_val as f32,
                        unit,
                        aliases: cand_aliases,
                        enum_tags,
                        is_bool,
                        is_path,
                    });
                }
            }
        }
        if !desc.macro_parameters.is_empty() {
            params.sort_by_key(|p| {
                desc.macro_parameters
                    .iter()
                    .position(|&m| {
                        p.name.eq_ignore_ascii_case(m)
                            || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(m))
                    })
                    .unwrap_or(desc.macro_parameters.len())
            });
        }

        let aliases = desc.effective_aliases();

        catalog.push(ModuleCatalogEntry {
            canonical_name: desc.name.to_string(),
            category: classify_module_category(desc.name).to_string(),
            description: clean_catalog_description(desc.description),
            aliases,
            parameters: params,
            macro_parameters: desc
                .macro_parameters
                .iter()
                .map(|&m| m.to_string())
                .collect(),
        });
    }

    if !catalog.iter().any(|e| e.canonical_name == "SandboxedVst3") {
        catalog.push(make_plugin_entry(
            "SandboxedVst3",
            &["vst3", "vst", "vst3_plugin"],
        ));
    }
    if !catalog.iter().any(|e| e.canonical_name == "Clap") {
        catalog.push(make_plugin_entry(
            "Clap",
            &["clap", "clap_plugin", "clap_host"],
        ));
    }

    catalog.sort_by(|a, b| a.canonical_name.cmp(&b.canonical_name));
    catalog
}
