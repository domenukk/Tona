//! Completions derived at runtime from the module library catalog and module registry:
//! receiver parameters/ports, layers, call parameters, enum symbols, and colon parameters.

use super::super::{CompletionItem, ToString, Vec, format};

/// Resolves a module entry from `get_module_library_catalog()` by module name, alias, or receiver declaration in `source`.
#[must_use]
pub fn resolve_receiver_module_entry(
    source: &str,
    receiver_or_call: &str,
) -> Option<crate::lens::ModuleCatalogEntry> {
    let catalog = crate::lens::get_module_library_catalog();
    let find_by_token = |token: &str| -> Option<crate::lens::ModuleCatalogEntry> {
        let clean = token.trim();
        if clean.is_empty() {
            return None;
        }
        catalog
            .iter()
            .find(|m| {
                m.canonical_name.eq_ignore_ascii_case(clean)
                    || m.aliases.iter().any(|a| a.eq_ignore_ascii_case(clean))
            })
            .cloned()
    };

    if let Some(direct) = find_by_token(receiver_or_call) {
        return Some(direct);
    }

    for line in source.lines() {
        let trimmed = line.trim();
        let matches_decl = trimmed.starts_with(&format!("let {receiver_or_call}"))
            || trimmed.starts_with(&format!("synth {receiver_or_call}"))
            || trimmed.starts_with(&format!("drum {receiver_or_call}"))
            || trimmed.starts_with(&format!("effect {receiver_or_call}"))
            || trimmed.starts_with(&format!("{receiver_or_call} ="))
            || trimmed.starts_with(&format!("{receiver_or_call}="))
            || trimmed.starts_with(&format!("{receiver_or_call}:"));
        if matches_decl && let Some(rhs) = trimmed.split_once('=').map(|(_, r)| r.trim()) {
            let ctor = rhs.split(['(', '{', ' ', '\t']).next().unwrap_or("").trim();
            if let Some(entry) = find_by_token(ctor) {
                return Some(entry);
            }
        }
    }
    None
}

/// Appends dynamic module parameters, aliases, and DSP chain methods from `ModuleRegistry` to receiver dot completions.
pub fn append_dynamic_module_receiver_completions(
    source: &str,
    receiver: &str,
    receiver_type: &str,
    items: &mut Vec<CompletionItem>,
) {
    if let Some(mod_entry) = resolve_receiver_module_entry(source, receiver)
        && !super::super::sanitize::is_hidden_internal_symbol(&mod_entry.canonical_name)
    {
        for param in &mod_entry.parameters {
            if super::super::sanitize::is_hidden_internal_symbol(&param.name) {
                continue;
            }
            if !items.iter().any(|i| i.label == param.name) {
                items.push(CompletionItem {
                    label: param.name.clone(),
                    kind: "parameter".to_string(),
                    detail: Some(format!(
                        "Parameter on {} ({}..{} {})",
                        mod_entry.canonical_name, param.min_value, param.max_value, param.unit
                    )),
                });
            }
            for alias in &param.aliases {
                if !super::super::sanitize::is_hidden_internal_symbol(alias)
                    && !items.iter().any(|i| i.label == *alias)
                {
                    items.push(CompletionItem {
                        label: alias.clone(),
                        kind: "parameter".to_string(),
                        detail: Some(format!(
                            "Alias for {} on {}",
                            param.name, mod_entry.canonical_name
                        )),
                    });
                }
            }
        }
    }

    if matches!(
        receiver_type,
        "synth"
            | "drum"
            | "sample"
            | "bus"
            | "generic"
            | "fx_filter"
            | "fx_eq"
            | "fx_comp"
            | "fx_time"
    ) {
        for mod_entry in crate::lens::get_module_library_catalog() {
            if super::super::sanitize::is_hidden_internal_symbol(&mod_entry.canonical_name) {
                continue;
            }
            let cat_lower = mod_entry.category.to_ascii_lowercase();
            if cat_lower.contains("filter")
                || cat_lower.contains("effect")
                || cat_lower.contains("dynamics")
                || cat_lower.contains("mastering")
                || cat_lower.contains("distortion")
                || cat_lower.contains("time")
                || cat_lower.contains("spatial")
            {
                let summary =
                    super::super::sanitize::sanitize_completion_doc(&mod_entry.description);
                for alias in &mod_entry.aliases {
                    if !super::super::sanitize::is_hidden_internal_symbol(alias)
                        && alias
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                        && !items.iter().any(|i| i.label == *alias)
                    {
                        items.push(CompletionItem {
                            label: alias.clone(),
                            kind: "method".to_string(),
                            detail: Some(format!("[{}] {summary}", mod_entry.category)),
                        });
                    }
                }
            }
        }
    }
}

/// Appends dynamic synth/oscillator modules from `ModuleRegistry` inside `Layer(...)`.
pub fn append_dynamic_layer_completions(items: &mut Vec<CompletionItem>) {
    for mod_entry in crate::lens::get_module_library_catalog() {
        if super::super::sanitize::is_hidden_internal_symbol(&mod_entry.canonical_name) {
            continue;
        }
        let cat = mod_entry.category.to_ascii_lowercase();
        if (cat.contains("synth") || cat.contains("osc") || cat.contains("gen"))
            && let Some(ctor) = super::super::sanitize::canonicalize_constructor_spelling(
                &mod_entry.canonical_name,
                Some(&mod_entry.canonical_name),
            )
            && !items.iter().any(|i| i.label == ctor)
        {
            items.push(CompletionItem {
                label: ctor,
                kind: "module".to_string(),
                detail: Some(super::super::sanitize::sanitize_completion_doc(
                    &mod_entry.description,
                )),
            });
        }
    }
}

/// Maps chain-method or shorthand constructor names to their underlying registry module name.
fn resolve_call_target_module(call_name: &str) -> &str {
    match call_name.trim().to_ascii_lowercase().as_str() {
        "saw" | "sine" | "pulse" | "square" | "triangle" | "supersaw" | "tinepiano"
        | "reedpiano" | "grandpiano" | "clavinet" => "PolySynth",
        "basssynth" | "subbass" | "sub" | "analogmono" => "Synth",
        "drum" | "drumrack" => "DrumMachine",
        "sample" => "Sampler",
        "lpf" | "ladder" => "LadderFilter",
        "hpf" => "HighPass",
        "svf" | "bpf" | "notch" => "ZdfFilter",
        "compress" | "comp" => "Compressor",
        "limit" => "Limiter",
        "saturate" | "tape" | "tonband" => "TapeEffect",
        "ping_pong" => "PingPongDelay",
        "width" => "StereoImager",
        _ => call_name,
    }
}

/// Appends dynamic named parameter completions (`param:`) for a specific module or method call.
pub fn append_dynamic_call_param_completions(
    call_name: &str,
    used_params: &hashbrown::HashSet<String>,
    items: &mut Vec<CompletionItem>,
) {
    if call_name.eq_ignore_ascii_case("Audio") {
        for (name, detail) in [
            ("in", "Hardware audio input route (1, 2, \"1/2\", \"3/4\")"),
            ("monitor", "Live input monitor mode (#off, #auto, #in)"),
            ("bpm", "Source clip tempo in BPM"),
            (
                "warp",
                "Time-stretch mode (#beats, #tones, #complex_pro, #off)",
            ),
            ("gain", "Track input or clip gain level"),
            ("pan", "Stereo pan position (-1.0 to 1.0)"),
        ] {
            if !used_params.contains(name) {
                items.push(CompletionItem {
                    label: format!("{name}:"),
                    kind: "parameter".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
        }
        return;
    }
    if call_name.eq_ignore_ascii_case("Voice") {
        for (name, detail) in [
            (
                "voice",
                "Singer timbre preset (#nova, #shimmer, #echo, #fable, #onyx, #robot, #choir)",
            ),
            (
                "model",
                "Vocal engine (#formant, #flm, #pocket_tts, #flm_rvq, #edge0)",
            ),
            (
                "fallback",
                "Explicit fallback vocal engine used with a warning when `model:` is not installed (e.g. #formant)",
            ),
            (
                "vowel",
                "Sustained vowel without lyrics (#aah, #ooh, #eh, #ee, #oh)",
            ),
            ("vibrato", "Vibrato depth in semitones (0..2)"),
            ("breath", "Breathiness amount (0..1)"),
            ("formant", "Formant shift in semitones (-12..12)"),
            ("gain", "Post-voice level (0..4 or dB)"),
            (
                "phrase",
                "Spoken phrase text for speech-phrase / vocoder mode",
            ),
            ("bars", "Target length in bars for speech-phrase mode"),
            ("line_dur", "Target duration per spoken line"),
            (
                "pitch",
                "Base note or MIDI pitch for speech-phrase rendering",
            ),
            ("slice", "Speech-phrase slicing mode (#line or slice count)"),
        ] {
            if !used_params.contains(name) {
                items.push(CompletionItem {
                    label: format!("{name}:"),
                    kind: "parameter".to_string(),
                    detail: Some(detail.to_string()),
                });
            }
        }
        return;
    }
    let resolved_target = resolve_call_target_module(call_name);
    if let Some(mod_entry) = resolve_receiver_module_entry("", resolved_target)
        && !super::super::sanitize::is_hidden_internal_symbol(&mod_entry.canonical_name)
    {
        for param in &mod_entry.parameters {
            if super::super::sanitize::is_hidden_internal_symbol(&param.name) {
                continue;
            }
            if !used_params.contains(param.name.as_str()) {
                let label = format!("{}:", param.name);
                if !items.iter().any(|i| i.label == label) {
                    items.push(CompletionItem {
                        label,
                        kind: "parameter".to_string(),
                        detail: Some(format!(
                            "Parameter on {} ({}..{} {})",
                            mod_entry.canonical_name, param.min_value, param.max_value, param.unit
                        )),
                    });
                }
            }
            for alias in &param.aliases {
                if !super::super::sanitize::is_hidden_internal_symbol(alias)
                    && !used_params.contains(alias.as_str())
                {
                    let label = format!("{alias}:");
                    if !items.iter().any(|i| i.label == label) {
                        items.push(CompletionItem {
                            label,
                            kind: "parameter".to_string(),
                            detail: Some(format!(
                                "Alias for {} on {}",
                                param.name, mod_entry.canonical_name
                            )),
                        });
                    }
                }
            }
        }
    }
}

/// Appends all dynamic `#` scale and waveform options from `lens::get_supported_scales()` and `evaluator::constants::CANONICAL_WAVEFORMS`.
pub fn append_dynamic_enum_symbol_completions(items: &mut Vec<CompletionItem>) {
    for scale in crate::lens::get_supported_scales() {
        if super::super::sanitize::is_hidden_internal_symbol(&scale) {
            continue;
        }
        let label = format!("#{scale}");
        if !items.iter().any(|i| i.label == label) {
            items.push(CompletionItem {
                label,
                kind: "scale".to_string(),
                detail: Some(format!("Musical scale ({scale})")),
            });
        }
    }
    for &(w, doc) in crate::evaluator::constants::CANONICAL_WAVEFORMS {
        let label = format!("#{w}");
        if !items.iter().any(|i| i.label == label) {
            items.push(CompletionItem {
                label,
                kind: "waveform".to_string(),
                detail: Some(super::super::sanitize::sanitize_completion_doc(doc)),
            });
        }
    }
}

/// Appends all dynamic `param:` named parameter prefixes from `ModuleRegistry` to colon completions.
pub fn append_dynamic_colon_param_completions(items: &mut Vec<CompletionItem>) {
    for mod_entry in crate::lens::get_module_library_catalog() {
        if super::super::sanitize::is_hidden_internal_symbol(&mod_entry.canonical_name) {
            continue;
        }
        for param in &mod_entry.parameters {
            if super::super::sanitize::is_hidden_internal_symbol(&param.name) {
                continue;
            }
            let label = format!("{}:", param.name);
            if !items.iter().any(|i| i.label == label) {
                items.push(CompletionItem {
                    label,
                    kind: "parameter".to_string(),
                    detail: Some(format!(
                        "Parameter on {} ({}..{} {})",
                        mod_entry.canonical_name, param.min_value, param.max_value, param.unit
                    )),
                });
            }
            for alias in &param.aliases {
                if super::super::sanitize::is_hidden_internal_symbol(alias) {
                    continue;
                }
                let alias_label = format!("{alias}:");
                if !items.iter().any(|i| i.label == alias_label) {
                    items.push(CompletionItem {
                        label: alias_label,
                        kind: "parameter".to_string(),
                        detail: Some(format!(
                            "Alias for {} on {}",
                            param.name, mod_entry.canonical_name
                        )),
                    });
                }
            }
        }
    }
}
