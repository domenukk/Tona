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

/// Legal `#tag` voice options for `Drum(#...)` matching `audio_engine_bridge::drum_params`.
fn drum_voice_tag_completions() -> Vec<CompletionItem> {
    [
        ("#kick", "Bass drum / kick pad (MIDI 36)"),
        ("#snare", "Snare drum pad (MIDI 38)"),
        ("#clap", "Handclap pad (MIDI 39)"),
        ("#hat", "Closed hi-hat pad (MIDI 42)"),
        ("#hat_closed", "Closed hi-hat pad (MIDI 42)"),
        ("#hat_open", "Open hi-hat pad (MIDI 46)"),
        ("#hats", "Closed hi-hat voice alias (MIDI 42)"),
        ("#hat_c", "Closed hi-hat shorthand (MIDI 42)"),
        ("#hat_o", "Open hi-hat shorthand (MIDI 46)"),
        ("#tom", "Low tom pad (MIDI 41)"),
        ("#tom_1", "High tom pad (MIDI 45)"),
        ("#tom_2", "Mid tom pad (MIDI 43)"),
        ("#tom_3", "Low tom pad (MIDI 41)"),
        ("#crash", "Crash cymbal pad (MIDI 49)"),
        ("#ride", "Ride cymbal pad (MIDI 51)"),
        ("#cowbell", "Cowbell percussion pad (MIDI 56)"),
        ("#rim", "Rimshot percussion pad"),
        ("#rimshot", "Rimshot side-stick pad"),
        ("#shaker", "Shaker percussion pad"),
        ("#tambourine", "Tambourine percussion pad"),
        ("#perc", "Auxiliary percussion pad"),
        ("#conga", "Conga percussion pad"),
        ("#bongo", "Bongo percussion pad"),
        ("#clave", "Clave / woodblock percussion pad"),
        ("#woodblock", "Woodblock percussion pad"),
        ("#agogo", "Agogo bell percussion pad"),
    ]
    .into_iter()
    .map(|(label, doc)| CompletionItem {
        label: label.to_string(),
        kind: "drum_type".to_string(),
        detail: Some(doc.to_string()),
    })
    .collect()
}

fn warp_mode_tag_completions() -> Vec<CompletionItem> {
    [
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
    .collect()
}

fn groove_tag_completions() -> Vec<CompletionItem> {
    [
        ("#straight", "Unshifted straight rhythmic timing"),
        ("#vintage_swing", "Classic MPC/SP-1200 swung 16th feel"),
        ("#dilla", "Loose late-snare micro-timed hip-hop feel"),
        ("#shuffle", "Triplet-weighted shuffle groove"),
        ("#mpc", "Tight hardware sampler swing"),
        ("#human", "Subtle organic timing humanization"),
    ]
    .into_iter()
    .map(|(label, doc)| CompletionItem {
        label: label.to_string(),
        kind: "tag".to_string(),
        detail: Some(doc.to_string()),
    })
    .collect()
}

fn collect_declared_section_completions(
    source: &str,
    all_tags: &[CompletionItem],
) -> Vec<CompletionItem> {
    let mut sections: Vec<CompletionItem> = Vec::new();
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let rest = code.strip_prefix("section ").unwrap_or(code).trim_start();
        if let Some(after_hash) = rest.strip_prefix('#')
            && code.contains('{')
        {
            let name_len = after_hash
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(after_hash.len());
            let name = &after_hash[..name_len];
            if !name.is_empty() {
                let label = format!("#{name}");
                push_unique_value_item(
                    &mut sections,
                    label,
                    "section",
                    format!("Declared section `#{name}`"),
                );
            }
        }
    }
    if sections.is_empty() {
        all_tags
            .iter()
            .filter(|i| i.kind == "section")
            .cloned()
            .collect()
    } else {
        sections
    }
}

/// Returns `true` when the cursor sits inside a named top-level `{ ... }` block (`song` or `mix`),
/// handling single-line (`song { #`), same-line (`song {`), and next-line (`song\n{`) braces.
pub(super) fn is_cursor_inside_named_block(
    source: &str,
    line: usize,
    line_prefix: &str,
    block_keyword: &str,
) -> bool {
    let target_idx = line.saturating_sub(1);
    let mut pending_header = false;
    let mut in_block = false;
    let mut depth = 0i32;

    let mut scan_chunk = |raw: &str| {
        let code = raw.split("//").next().unwrap_or("");
        let trimmed = code.trim();
        if !in_block {
            if pending_header {
                if trimmed.starts_with('{') {
                    in_block = true;
                    pending_header = false;
                } else if !trimmed.is_empty() {
                    pending_header = false;
                }
            } else if trimmed == block_keyword {
                pending_header = true;
            } else if let Some(after) = trimmed.strip_prefix(block_keyword)
                && after
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_whitespace() || c == '{')
                && after.trim_start().starts_with('{')
            {
                in_block = true;
            }
        }
        if in_block {
            for ch in code.chars() {
                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                    if depth <= 0 {
                        in_block = false;
                        depth = 0;
                        break;
                    }
                }
            }
        }
    };

    for (idx, raw) in source.lines().enumerate() {
        if idx >= target_idx {
            break;
        }
        scan_chunk(raw);
    }
    scan_chunk(line_prefix);
    in_block && depth > 0
}

/// Returns completions strictly valid inside a `mix { ... }` block (tracks/buses + dB levels).
#[must_use]
pub(super) fn mix_block_completions(source: &str, line_prefix: &str) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let trimmed = line_prefix.trim();
    let has_track_name = trimmed
        .split_whitespace()
        .next()
        .is_some_and(|tok| !tok.is_empty() && !tok.ends_with('{'))
        && trimmed.contains(char::is_whitespace);
    if has_track_name {
        for (lit, desc) in [
            ("0db", "Unity gain (0 dB)"),
            ("-3db", "Moderate attenuation (-3 dB)"),
            ("-6db", "Half-level mix balance (-6 dB)"),
            ("-12db", "Background level (-12 dB)"),
            ("+3db", "Subtle boost (+3 dB)"),
            ("mute", "Mute track in mix"),
            ("pan:", "Stereo pan position (-1.0 to 1.0)"),
        ] {
            push_unique_value_item(&mut items, lit.to_string(), "unit", desc.to_string());
        }
        return items;
    }
    let mut bindings = Vec::new();
    collect_in_scope_bindings(source, &mut bindings);
    for b in bindings {
        if matches!(b.kind.as_str(), "instrument" | "bus" | "variable") {
            items.push(b);
        }
    }
    push_unique_value_item(
        &mut items,
        "master".to_string(),
        "bus",
        "Master stereo output bus".to_string(),
    );
    items
}

fn extract_directive_keyword_before_hash(line_prefix: &str) -> Option<&str> {
    let hash_pos = line_prefix.rfind('#')?;
    let before = line_prefix[..hash_pos].trim();
    if let Some((lhs, _)) = before.split_once('=') {
        let key = lhs.trim();
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some(key);
        }
    }
    if !before.is_empty()
        && before
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Some(before);
    }
    None
}

fn is_waveform_constructor(call_name: &str) -> bool {
    matches!(
        call_name.to_ascii_lowercase().as_str(),
        "osc"
            | "polysynth"
            | "synth"
            | "saw"
            | "sine"
            | "square"
            | "pulse"
            | "triangle"
            | "basssynth"
            | "subbass"
            | "lead"
            | "pad"
            | "pluck"
            | "lfo"
    )
}

fn is_drum_constructor(call_name: &str) -> bool {
    matches!(
        call_name.to_ascii_lowercase().as_str(),
        "drum" | "drummachine" | "drumvoice"
    )
}

fn is_sample_constructor(call_name: &str) -> bool {
    matches!(
        call_name.to_ascii_lowercase().as_str(),
        "sample" | "sampler" | "samplechop" | "audio"
    )
}

fn is_curve_constructor(call_name: &str) -> bool {
    matches!(
        call_name.to_ascii_lowercase().as_str(),
        "env" | "adsr" | "ramp" | "fade" | "fade_in" | "fade_out" | "crossfade"
    )
}

/// Returns `#tag` completions strictly scoped to the active parameter, call, directive, or block.
#[must_use]
pub(super) fn scoped_hash_tag_completions(
    source: &str,
    line: usize,
    line_prefix: &str,
    call_scan_prefix: &str,
) -> Vec<CompletionItem> {
    let all_tags = get_enum_symbol_completions();
    let enclosing_call = extract_enclosing_call_name(call_scan_prefix);
    let active_key = if enclosing_call.is_some() {
        extract_active_named_arg_key(call_scan_prefix)
    } else {
        extract_active_named_arg_key(line_prefix)
            .or_else(|| extract_directive_keyword_before_hash(line_prefix))
    };

    if let Some(param_key) = active_key {
        let lower_key = param_key.to_ascii_lowercase();
        match lower_key.as_str() {
            "scale" | "mode_scale" => {
                return all_tags.into_iter().filter(|i| i.kind == "scale").collect();
            }
            "waveform" | "wave" | "shape" | "osc" | "osc1_waveform" | "osc2_waveform"
            | "osc3_waveform" => {
                return all_tags
                    .into_iter()
                    .filter(|i| i.kind == "waveform")
                    .collect();
            }
            "kit" => return all_tags.into_iter().filter(|i| i.kind == "kit").collect(),
            "groove" | "groove_template" => return groove_tag_completions(),
            "type" | "voice" | "kind" | "pad" | "drum" | "drum_type"
                if enclosing_call.as_deref().is_some_and(is_drum_constructor)
                    || lower_key == "drum"
                    || lower_key == "drum_type" =>
            {
                return drum_voice_tag_completions();
            }
            "warp" | "warp_mode" => return warp_mode_tag_completions(),
            "curve" | "fade_curve" | "crossfade_curve" => {
                return all_tags.into_iter().filter(|i| i.kind == "curve").collect();
            }
            "transition" => {
                return all_tags
                    .into_iter()
                    .filter(|i| i.kind == "transition")
                    .collect();
            }
            "go" | "jump" | "morph" | "section" | "next" | "from" | "to" => {
                return collect_declared_section_completions(source, &all_tags);
            }
            "monitor" | "monitor_mode" => {
                return [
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
                .collect();
            }
            _ => {
                if let Some(ref call_name) = enclosing_call
                    && let Some(mod_entry) = resolve_receiver_module_entry(source, call_name)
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
            }
        }
    }

    // Positional `#tag` inside an open constructor/method call (`Drum(#`, `Osc(#`, `Sample("x", #`).
    if let Some(ref call_name) = enclosing_call {
        if is_drum_constructor(call_name) {
            return drum_voice_tag_completions();
        }
        if is_waveform_constructor(call_name) {
            return all_tags
                .into_iter()
                .filter(|i| i.kind == "waveform")
                .collect();
        }
        if is_sample_constructor(call_name) {
            return warp_mode_tag_completions();
        }
        if is_curve_constructor(call_name) {
            return all_tags.into_iter().filter(|i| i.kind == "curve").collect();
        }
    }

    // Inside `song { ... }` arrangement blocks, only declared sections are valid `#` references.
    if is_cursor_inside_named_block(source, line, line_prefix, "song") {
        return collect_declared_section_completions(source, &all_tags);
    }

    all_tags
}

/// Returns declared section `#tag` completions for bare lines inside `song { ... }`.
#[must_use]
pub(super) fn song_block_section_completions(source: &str) -> Vec<CompletionItem> {
    let all_tags = get_enum_symbol_completions();
    collect_declared_section_completions(source, &all_tags)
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
        let mut is_path_slot = false;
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
            } else if param.is_path {
                is_path_slot = true;
            } else {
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
        if !is_enum_slot && !is_path_slot && items.is_empty() {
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
    if is_drum_constructor(call_name)
        && used_params.is_empty()
        && !line_prefix
            .rsplit('(')
            .next()
            .is_some_and(|args| args.contains('#'))
    {
        items.extend(drum_voice_tag_completions());
    }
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

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use crate::completion::get_completions_at;

    #[test]
    fn drum_hash_completions_only_offer_valid_drum_voices() {
        for (src, col) in [
            ("kick = Drum(#", 13),
            ("kick = Drum(type: #", 19),
            ("kick = Drum(voice: #", 20),
        ] {
            let items = get_completions_at(src, 1, col);
            let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
            assert!(labels.contains(&"#kick") && labels.contains(&"#snare"));
            for illegal in ["#minor", "#saw", "#techno", "#lin", "#intro", "#beats"] {
                assert!(
                    !labels.contains(&illegal),
                    "Illegal tag `{illegal}` offered inside `{src}`: {labels:?}"
                );
            }
        }
    }

    #[test]
    fn song_block_and_directive_hash_completions_are_strictly_scoped() {
        let song_src = "#intro 4bars {\n}\n#drop 4bars {\n}\nsong {\n    #\n}\n";
        let song_items = get_completions_at(song_src, 6, 5);
        let song_labels: Vec<&str> = song_items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(song_labels, alloc::vec!["#intro", "#drop"]);

        let groove_items = get_completions_at("groove: #", 1, 9);
        let groove_labels: Vec<&str> = groove_items.iter().map(|i| i.label.as_str()).collect();
        assert!(groove_labels.contains(&"#straight") && groove_labels.contains(&"#dilla"));
        assert!(!groove_labels.contains(&"#kick") && !groove_labels.contains(&"#minor"));

        let kit_items = get_completions_at("kit #", 1, 5);
        assert!(kit_items.iter().all(|i| i.kind == "kit"));
    }

    #[test]
    fn bracket_completions_match_receiver_kind_without_cross_polluting() {
        let drum_items = get_completions_at("kick = Drum(#kick)\nkick [", 2, 6);
        assert!(drum_items.iter().any(|i| i.label == "x"));
        assert!(!drum_items.iter().any(|i| i.kind == "pitch"));
        assert!(!drum_items.iter().any(|i| i.label == "+1octave"));

        let sample_items = get_completions_at("brk = Sample(\"a.wav\")\nbrk [", 2, 5);
        assert!(sample_items.iter().any(|i| i.label == "0"));
        assert!(!sample_items.iter().any(|i| i.kind == "pitch"));
        assert!(!sample_items.iter().any(|i| i.label == "x"));

        let synth_items = get_completions_at("root: C3\nscale: #minor\nlead = Saw()\nlead [", 4, 6);
        assert!(synth_items.iter().any(|i| i.kind == "pitch"));
        assert!(synth_items.iter().any(|i| i.label == "Eb3"));
        assert!(!synth_items.iter().any(|i| i.label == "D#3"));
        assert!(synth_items.iter().any(|i| i.label == "_"));
        assert!(!synth_items.iter().any(|i| i.label == "x*4"));

        // Single-line `song { #` and multi-line `Drum(\n  #` and `mix { `
        let single_line_song = "#intro 4bars {}\n#drop 4bars {}\nsong { #";
        let sl_items = get_completions_at(single_line_song, 3, 8);
        let sl_labels: Vec<&str> = sl_items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(sl_labels, alloc::vec!["#intro", "#drop"]);

        let ml_drum = "kick = Drum(\n    #";
        let ml_items = get_completions_at(ml_drum, 2, 5);
        assert!(ml_items.iter().any(|i| i.label == "#kick"));
        assert!(!ml_items.iter().any(|i| i.label == "#minor"));

        let sample_drum_name = "brk = Sample(\"drum_break_120bpm.wav\")\nbrk [";
        let sd_items = get_completions_at(sample_drum_name, 2, 5);
        assert!(sd_items.iter().any(|i| i.label == "0"));
        assert!(!sd_items.iter().any(|i| i.label == "x"));

        let chained_synth = "lead = PolySynth(waveform: #saw).reverb(mix: 0.2)\nlead [";
        let cs_items = get_completions_at(chained_synth, 2, 6);
        assert!(cs_items.iter().any(|i| i.kind == "pitch"));

        let mix_src = "kick = Drum(#kick)\nsub = SubBass()\nmix {\n    ";
        let mix_items = get_completions_at(mix_src, 4, 4);
        let mix_labels: Vec<&str> = mix_items.iter().map(|i| i.label.as_str()).collect();
        assert!(
            mix_labels.contains(&"kick")
                && mix_labels.contains(&"sub")
                && mix_labels.contains(&"master")
        );
        assert!(!mix_labels.contains(&"PolySynth"));
    }
}
