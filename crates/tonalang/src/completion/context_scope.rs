//! Context-scoped completion builders for `#tag` sigil slots and `callee(...)` call arguments.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    CompletionItem, append_dynamic_call_param_completions, append_dynamic_layer_completions,
    collect_in_scope_bindings, extract_already_supplied_named_args, extract_enclosing_call_name,
    get_colon_completions, get_enum_symbol_completions, resolve_receiver_module_entry,
    stdlib_instrument_completions,
};

const KHZ_THRESHOLD_HZ: f32 = 1000.0;
const INTEGER_SNAP_EPSILON: f32 = 1e-3;
const DB_VALUE_PRESETS: [f32; 4] = [0.0, -3.0, -6.0, 3.0];
const HZ_VALUE_PRESETS: [f32; 4] = [100.0, 440.0, 1000.0, 4000.0];
const MS_VALUE_PRESETS: [f32; 3] = [10.0, 50.0, 250.0];
const NORMALIZED_VALUE_PRESETS: [f32; 3] = [0.25, 0.5, 0.75];
const MAX_UNKNOWN_CALL_FALLBACK_PARAMS: usize = 16;

fn format_clean_scalar(val: f32) -> String {
    let rounded = libm::roundf(val);
    if (val - rounded).abs() < INTEGER_SNAP_EPSILON {
        let int_val = if rounded.abs() < INTEGER_SNAP_EPSILON {
            0.0
        } else {
            rounded
        };
        format!("{int_val:.0}")
    } else {
        let s = format!("{val:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn format_param_value_literal(val: f32, unit: &str) -> String {
    let unit_lower = unit.to_ascii_lowercase();
    if unit_lower == "hz" && val >= KHZ_THRESHOLD_HZ {
        return format!("{}khz", format_clean_scalar(val / KHZ_THRESHOLD_HZ));
    }
    let scalar = format_clean_scalar(val);
    match unit_lower.as_str() {
        "hz" | "khz" | "ms" | "db" | "s" => format!("{scalar}{unit_lower}"),
        _ => scalar,
    }
}

fn push_unique_value_item(
    items: &mut Vec<CompletionItem>,
    label: String,
    kind: &str,
    detail: String,
) {
    if !items.iter().any(|existing| existing.label == label) {
        items.push(CompletionItem {
            label,
            kind: kind.to_string(),
            detail: Some(detail),
        });
    }
}

fn push_numeric_param_value_completions(
    param: &crate::lens::ModuleParameterSpec,
    module_name: &str,
    items: &mut Vec<CompletionItem>,
) {
    let default_lit = format_param_value_literal(param.default_value, &param.unit);
    let min_lit = format_param_value_literal(param.min_value, &param.unit);
    let max_lit = format_param_value_literal(param.max_value, &param.unit);
    push_unique_value_item(
        items,
        default_lit,
        "unit",
        format!(
            "Default for {} on {} ({min_lit}..{max_lit})",
            param.name, module_name
        ),
    );
    let unit_lower = param.unit.to_ascii_lowercase();
    let presets: &[f32] = match unit_lower.as_str() {
        "db" => &DB_VALUE_PRESETS,
        "hz" => &HZ_VALUE_PRESETS,
        "ms" => &MS_VALUE_PRESETS,
        "" if param.min_value <= 0.0 && param.max_value >= 1.0 && param.max_value <= 2.0 => {
            &NORMALIZED_VALUE_PRESETS
        }
        _ => &[],
    };
    for &preset in presets {
        if preset >= param.min_value && preset <= param.max_value {
            let lit = format_param_value_literal(preset, &param.unit);
            push_unique_value_item(
                items,
                lit,
                "unit",
                format!("Value for {} on {}", param.name, module_name),
            );
        }
    }
}

/// Extracts the named parameter key when the cursor sits in a value slot (`key: #...` or `key: val`).
pub(super) fn extract_active_named_arg_key(line_prefix: &str) -> Option<&str> {
    let segment_start = line_prefix
        .rfind(['(', ',', '{', ';'])
        .map_or(0, |idx| idx + 1);
    let segment = line_prefix[segment_start..].trim_start();
    let (key, _rhs) = segment.split_once(':')?;
    let trimmed = key.trim();
    (!trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .then_some(trimmed)
}

/// Returns `#tag` completions strictly scoped to the active parameter or header context.
#[must_use]
pub(super) fn scoped_hash_tag_completions(line_prefix: &str) -> Vec<CompletionItem> {
    let all_tags = get_enum_symbol_completions();
    let Some(param_key) = extract_active_named_arg_key(line_prefix) else {
        return all_tags;
    };
    let lower_key = param_key.to_ascii_lowercase();
    match lower_key.as_str() {
        "scale" | "mode_scale" => all_tags.into_iter().filter(|i| i.kind == "scale").collect(),
        "waveform" | "wave" | "shape" | "osc" | "osc1_waveform" | "osc2_waveform"
        | "osc3_waveform" => all_tags
            .into_iter()
            .filter(|i| i.kind == "waveform")
            .collect(),
        "kit" => all_tags.into_iter().filter(|i| i.kind == "kit").collect(),
        "warp" | "warp_mode" => [
            ("#beats", "Transient-preserving rhythmic time-stretch"),
            ("#tones", "Pitch-coherent monophonic granular stretch"),
            ("#texture", "Polyphonic ambient granular time-stretch"),
            ("#repitch", "Varispeed coupled pitch and tempo resample"),
            ("#complex", "Phase-vocoder full-mix polyphonic time-stretch"),
            (
                "#complex_pro",
                "Formant-preserving cepstral phase-vocoder stretch",
            ),
            ("#off", "Disable time-stretching and play at native rate"),
        ]
        .into_iter()
        .map(|(label, doc)| CompletionItem {
            label: label.to_string(),
            kind: "tag".to_string(),
            detail: Some(doc.to_string()),
        })
        .collect(),
        "curve" | "fade_curve" | "crossfade_curve" => {
            all_tags.into_iter().filter(|i| i.kind == "curve").collect()
        }
        "transition" => all_tags
            .into_iter()
            .filter(|i| i.kind == "transition")
            .collect(),
        "monitor" | "monitor_mode" => [
            ("#off", "Disable live hardware input monitoring"),
            ("#auto", "Monitor hardware input when armed"),
            ("#in", "Always monitor hardware input"),
        ]
        .into_iter()
        .map(|(label, doc)| CompletionItem {
            label: label.to_string(),
            kind: "tag".to_string(),
            detail: Some(doc.to_string()),
        })
        .collect(),
        _ => {
            if let Some(call_name) = extract_enclosing_call_name(line_prefix)
                && let Some(mod_entry) = resolve_receiver_module_entry("", &call_name)
                && let Some(param) = mod_entry.parameters.iter().find(|p| {
                    p.name.eq_ignore_ascii_case(&lower_key)
                        || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(&lower_key))
                })
                && !param.enum_tags.is_empty()
            {
                return param
                    .enum_tags
                    .iter()
                    .map(|tag| {
                        let clean = tag.trim_start_matches('#');
                        CompletionItem {
                            label: format!("#{clean}"),
                            kind: "tag".to_string(),
                            detail: Some(format!(
                                "Option for {} on {}",
                                param.name, mod_entry.canonical_name
                            )),
                        }
                    })
                    .collect();
            }
            all_tags
        }
    }
}

/// Returns context-scoped completions inside an open constructor or method call `callee(...)`.
#[must_use]
pub(super) fn scoped_call_argument_completions(
    source: &str,
    line_prefix: &str,
    call_name: &str,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    if call_name.eq_ignore_ascii_case("Layer") {
        for (ctor, desc) in [
            ("Saw", "Band-limited sawtooth oscillator and supersaw layer"),
            ("Sine", "Pure fundamental sine and sub-bass layer"),
            ("Pulse", "Variable pulse-width oscillator layer"),
            ("Triangle", "Warm triangle oscillator layer"),
            ("Noise", "Transient and air noise generator layer"),
            ("Wavetable", "Morphing wavetable synthesizer layer"),
            ("Fm", "FM synthesis operator layer"),
        ] {
            items.push(CompletionItem {
                label: ctor.to_string(),
                kind: "module".to_string(),
                detail: Some(desc.to_string()),
            });
        }
        append_dynamic_layer_completions(&mut items);
        for preset in stdlib_instrument_completions() {
            if !items.iter().any(|i| i.label == preset.label) {
                items.push(preset);
            }
        }
        let mut bindings = Vec::new();
        collect_in_scope_bindings(source, &mut bindings);
        for b in bindings {
            if matches!(b.kind.as_str(), "instrument" | "variable")
                && !items.iter().any(|i| i.label == b.label)
            {
                items.push(b);
            }
        }
        return items;
    }

    if call_name.eq_ignore_ascii_case("Bus") {
        let mut bindings = Vec::new();
        collect_in_scope_bindings(source, &mut bindings);
        for b in bindings {
            if matches!(b.kind.as_str(), "instrument" | "bus" | "variable") {
                items.push(b);
            }
        }
        return items;
    }

    // Named-argument value slot (`PolySynth(cutoff: ma` or `PolySynth(waveform: `):
    // offer parameter enum `#tag`s, bool/numeric value literals, in-scope macros/variables/patterns,
    // and inline modulation expressions when no enum tags apply.
    if let Some(active_key) = extract_active_named_arg_key(line_prefix) {
        let resolved_entry = resolve_receiver_module_entry(source, call_name).or_else(|| {
            let canonical = crate::lens::canonical_fx_constructor_name(call_name);
            (!canonical.is_empty())
                .then(|| resolve_receiver_module_entry(source, &canonical))
                .flatten()
        });
        let mut is_enum_slot = false;
        if let Some(mod_entry) = resolved_entry
            && let Some(param) = mod_entry.parameters.iter().find(|p| {
                p.name.eq_ignore_ascii_case(active_key)
                    || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(active_key))
            })
        {
            if !param.enum_tags.is_empty() {
                is_enum_slot = true;
                for tag in &param.enum_tags {
                    let clean = tag.trim_start_matches('#');
                    items.push(CompletionItem {
                        label: format!("#{clean}"),
                        kind: "tag".to_string(),
                        detail: Some(format!(
                            "Option for {} on {}",
                            param.name, mod_entry.canonical_name
                        )),
                    });
                }
            } else if param.is_bool {
                for (lit, desc) in [
                    (
                        "true",
                        format!("Enable {} on {}", param.name, mod_entry.canonical_name),
                    ),
                    (
                        "false",
                        format!("Disable {} on {}", param.name, mod_entry.canonical_name),
                    ),
                ] {
                    push_unique_value_item(&mut items, lit.to_string(), "keyword", desc);
                }
            } else if !param.is_path {
                push_numeric_param_value_completions(param, &mod_entry.canonical_name, &mut items);
            }
        }
        let mut bindings = Vec::new();
        collect_in_scope_bindings(source, &mut bindings);
        for b in bindings {
            if matches!(b.kind.as_str(), "macro" | "variable" | "pattern") {
                items.push(b);
            }
        }
        if !is_enum_slot && items.is_empty() {
            for (expr, desc) in [
                ("Lfo(1hz)", "Inline LFO parameter modulation expression"),
                (
                    "Env(attack: 10ms, decay: 200ms)",
                    "Inline envelope modulation expression",
                ),
            ] {
                push_unique_value_item(&mut items, expr.to_string(), "modulator", desc.to_string());
            }
        }
        return items;
    }

    // Named-argument key position (`PolySynth(`, `PolySynth(cu`, `lead.reverb(mix: 0.3, `):
    // strictly return unused parameter names for `call_name`. For an unrecognized PascalCase
    // constructor (e.g. `UnknownSynth(`), avoid flooding the popup with all global registry
    // parameters; for unknown lowercase helpers, offer only the concise core parameter set.
    let used_params = extract_already_supplied_named_args(line_prefix);
    append_dynamic_call_param_completions(call_name, &used_params, &mut items);
    let is_unregistered_ctor = call_name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase());
    if items.is_empty() && !is_unregistered_ctor {
        for c in get_colon_completions() {
            if c.kind == "parameter"
                && !used_params.contains(c.label.trim_end_matches(':'))
                && !items.iter().any(|i| i.label == c.label)
            {
                items.push(c);
                if items.len() >= MAX_UNKNOWN_CALL_FALLBACK_PARAMS {
                    break;
                }
            }
        }
    }
    items
}
