//! Global completion catalog, in-scope binding extraction, and prefix filtering.

mod dynamic_modules;

pub use dynamic_modules::*;

use super::{CompletionItem, ToString, Vec, extract_ident_after_prefix, format};

fn push_unique_binding(items: &mut Vec<CompletionItem>, label: String, kind: &str, detail: String) {
    if !super::sanitize::is_hidden_internal_symbol(&label)
        && !items.iter().any(|i| i.label == label)
    {
        items.push(CompletionItem {
            label,
            kind: kind.to_string(),
            detail: Some(super::sanitize::sanitize_completion_doc(&detail)),
        });
    }
}

pub fn collect_in_scope_bindings(source: &str, items: &mut Vec<CompletionItem>) {
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if let Some(name) = extract_ident_after_prefix(trimmed, "let ") {
            push_unique_binding(
                items,
                name.to_string(),
                "variable",
                format!("In-scope variable `{name}`"),
            );
        } else if let Some(name) = extract_ident_after_prefix(trimmed, "preset ") {
            push_unique_binding(
                items,
                name.to_string(),
                "preset",
                format!("User preset `{name}`"),
            );
        } else if let Some(name) = extract_ident_after_prefix(trimmed, "macro ") {
            push_unique_binding(
                items,
                name.to_string(),
                "macro",
                format!("User macro `{name}`"),
            );
        } else if let Some(name) = extract_ident_after_prefix(trimmed, "synth ") {
            push_unique_binding(
                items,
                name.to_string(),
                "instrument",
                format!("Synth instrument `{name}`"),
            );
        } else if let Some(name) = extract_ident_after_prefix(trimmed, "drum ") {
            push_unique_binding(
                items,
                name.to_string(),
                "instrument",
                format!("Drum instrument `{name}`"),
            );
        } else if let Some(name) = extract_ident_after_prefix(trimmed, "effect ") {
            push_unique_binding(
                items,
                name.to_string(),
                "effect",
                format!("Effect node `{name}`"),
            );
        } else if let Some((lhs, rhs)) = trimmed.split_once('=') {
            // Canonical zero-keyword declaration: `kick = Drum(#kick)`, `drums = Bus(kick, snare)`, `reese = Layer(Saw(), Sine())`
            let name = lhs.trim();
            if !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !super::value_position::SCALAR_DIRECTIVE_NAMES.contains(&name)
            {
                let rhs_trim = rhs.trim();
                let (kind, detail) = if rhs_trim.starts_with("Bus(") || rhs_trim.starts_with("Bus ")
                {
                    ("bus", format!("Submix bus `{name}`"))
                } else if rhs_trim.starts_with("Layer(") || rhs_trim.starts_with("Layer ") {
                    (
                        "instrument",
                        format!("Layered composite instrument `{name}`"),
                    )
                } else if rhs_trim.starts_with("Drum(") || rhs_trim.starts_with("DrumMachine") {
                    ("instrument", format!("Drum instrument `{name}`"))
                } else if rhs_trim.starts_with("Sample(") || rhs_trim.starts_with("Sampler") {
                    ("instrument", format!("Sampler instrument `{name}`"))
                } else if rhs_trim.starts_with('[') {
                    ("pattern", format!("Pattern binding `{name}`"))
                } else {
                    ("instrument", format!("In-scope track `{name}`"))
                };
                push_unique_binding(items, name.to_string(), kind, detail);
            }
        }
    }
}

fn bounded_edit_distance(a: &str, b: &str, max_dist: usize) -> Option<usize> {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    if a_bytes.len().abs_diff(b_bytes.len()) > max_dist {
        return None;
    }
    let mut prev: Vec<usize> = (0..=b_bytes.len()).collect();
    let mut curr: Vec<usize> = alloc::vec![0; b_bytes.len() + 1];
    for (i, &ac) in a_bytes.iter().enumerate() {
        curr[0] = i + 1;
        let mut row_min = curr[0];
        for (j, &bc) in b_bytes.iter().enumerate() {
            let cost = usize::from(ac != bc);
            let del = prev[j + 1] + 1;
            let ins = curr[j] + 1;
            let sub = prev[j] + cost;
            let val = del.min(ins).min(sub);
            curr[j + 1] = val;
            if val < row_min {
                row_min = val;
            }
        }
        if row_min > max_dist {
            return None;
        }
        core::mem::swap(&mut prev, &mut curr);
    }
    let final_dist = prev[b_bytes.len()];
    if final_dist <= max_dist {
        Some(final_dist)
    } else {
        None
    }
}

fn clean_completion_stem(label: &str, sigil: Option<char>) -> &str {
    let mut s = label;
    if let Some(sig) = sigil {
        s = s.trim_start_matches(sig);
    }
    s = s.trim_start_matches(['.', '#', '@', ':']);
    if let Some(idx) = s.find(['(', '{', '[', ':', ' ']) {
        &s[..idx]
    } else {
        s
    }
}

fn is_removed_completion_item(item: &CompletionItem) -> bool {
    if super::sanitize::is_hidden_internal_symbol(&item.label) {
        return true;
    }
    let stem = clean_completion_stem(&item.label, None);
    if super::sanitize::is_hidden_internal_symbol(stem) {
        return true;
    }
    if item.kind == "parameter" {
        return stem.eq_ignore_ascii_case("lfo")
            || crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
                .iter()
                .any(|&(removed, _)| stem.eq_ignore_ascii_case(removed));
    }
    if item.kind == "method" {
        if stem.eq_ignore_ascii_case("lfo") {
            return !item
                .detail
                .as_deref()
                .is_some_and(|d| d.starts_with("Attach inline LFO"));
        }
        return matches!(
            stem.to_ascii_lowercase().as_str(),
            "mute"
                | "solo"
                | "melody"
                | "chords"
                | "progression"
                | "step"
                | "steps"
                | "euclid"
                | "riff"
                | "stab"
                | "envelope"
        );
    }
    false
}

#[must_use]
pub fn filter_completions(
    items: Vec<CompletionItem>,
    prefix: &str,
    sigil: Option<char>,
) -> Vec<CompletionItem> {
    let items: Vec<CompletionItem> = items
        .into_iter()
        .filter(|item| !is_removed_completion_item(item))
        .map(super::sanitize::sanitize_completion_item)
        .collect();
    if prefix.is_empty() {
        return items;
    }
    let lower_prefix = prefix.to_ascii_lowercase();
    let mut prefix_matched: Vec<CompletionItem> = Vec::new();
    let mut fuzzy_candidates: Vec<(usize, CompletionItem)> = Vec::new();

    for item in items {
        let label_lower = item.label.to_ascii_lowercase();
        let stem_lower = clean_completion_stem(&label_lower, sigil);
        let is_prefix = label_lower.starts_with(&lower_prefix)
            || stem_lower.starts_with(&lower_prefix)
            || sigil.is_some_and(|s| label_lower.trim_start_matches(s).starts_with(&lower_prefix));
        if is_prefix {
            prefix_matched.push(item);
            continue;
        }
        if lower_prefix.len() >= 2 && stem_lower.contains(&lower_prefix) {
            fuzzy_candidates.push((0, item));
            continue;
        }
        if lower_prefix.len() >= 3 {
            let max_dist = if lower_prefix.len() >= 5 { 2 } else { 1 };
            let cmp_target = if stem_lower.len() > lower_prefix.len() + 2 {
                let end = crate::lens::floor_utf8_boundary(
                    stem_lower,
                    lower_prefix.len().saturating_add(1),
                );
                &stem_lower[..end]
            } else {
                stem_lower
            };
            if let Some(dist) = bounded_edit_distance(&lower_prefix, cmp_target, max_dist) {
                fuzzy_candidates.push((dist, item));
            }
        }
    }

    prefix_matched.sort_by(|a, b| {
        let a_exact = a.label.eq_ignore_ascii_case(&lower_prefix)
            || clean_completion_stem(&a.label, sigil).eq_ignore_ascii_case(&lower_prefix);
        let b_exact = b.label.eq_ignore_ascii_case(&lower_prefix)
            || clean_completion_stem(&b.label, sigil).eq_ignore_ascii_case(&lower_prefix);
        match (a_exact, b_exact) {
            (true, false) => core::cmp::Ordering::Less,
            (false, true) => core::cmp::Ordering::Greater,
            _ => a.label.len().cmp(&b.label.len()),
        }
    });

    if prefix_matched.len() < 6 && !fuzzy_candidates.is_empty() {
        fuzzy_candidates
            .sort_by(|(da, a), (db, b)| da.cmp(db).then_with(|| a.label.len().cmp(&b.label.len())));
        for (_, item) in fuzzy_candidates {
            if !prefix_matched
                .iter()
                .any(|existing| existing.label == item.label)
            {
                prefix_matched.push(item);
                if prefix_matched.len() >= 16 {
                    break;
                }
            }
        }
    }

    prefix_matched
}

/// Returns filtered and sorted auto-completion suggestions for the given prefix.
///
/// Completions are case-insensitive prefix-matched (with substring and fuzzy typo
/// autocorrect fallback), with exact matches sorted first and then by label length.
#[must_use]
pub fn get_completions(prefix: &str) -> Vec<CompletionItem> {
    let all_items = get_all_completions();
    filter_completions(all_items, prefix, None)
}

#[inline]
#[must_use]
pub fn to_pascal_case(s: &str) -> alloc::string::String {
    s.split('_')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => alloc::string::String::new(),
                Some(first) => {
                    first.to_uppercase().collect::<alloc::string::String>() + chars.as_str()
                }
            }
        })
        .collect()
}

/// Returns the full list of auto-completion items across all categories.
///
/// Completions are drawn from keywords, audio engine modules, parameters,
/// scales, presets, and the pre-loaded standard instrument toolkit.
#[must_use]
pub fn get_all_completions() -> Vec<CompletionItem> {
    let mut items = Vec::new();
    collect_keyword_completions(&mut items);
    collect_audio_engine_completions(&mut items);
    collect_preset_completions(&mut items);
    items
        .into_iter()
        .filter(|item| !super::sanitize::is_hidden_internal_symbol(&item.label))
        .map(super::sanitize::sanitize_completion_item)
        .collect()
}

/// Populates completion items for language keywords, directives, and performance methods.
///
/// Covers section 1 (Keywords & Directives) and section 2 (Rhythm Macros).
pub fn collect_keyword_completions(items: &mut Vec<CompletionItem>) {
    // 1. Keywords & Directives (Derived from lexer constants)
    let keywords = [
        (
            crate::lexer::constants::KW_BPM,
            "Set song tempo in BPM (e.g. bpm: 132)",
        ),
        (
            crate::lexer::constants::KW_ROOT,
            "Set global root note (e.g. root: \"Eb1\")",
        ),
        (
            crate::lexer::constants::KW_SCALE,
            "Set global scale (e.g. scale: \"minor\")",
        ),
        (
            crate::lexer::constants::KW_EVERY,
            "Schedule recurring rhythmic events every N bars or beats",
        ),
        (
            crate::lexer::constants::KW_LOOP,
            "Define a looping track block with bar length",
        ),
        (
            "jump",
            "Quantized jump to a named section on the next downbeat (e.g. jump :drop or @drop)",
        ),
        (
            "play",
            "Trigger or play sections and motifs concurrently (e.g. play :drums & :acid)",
        ),
        (
            "mute",
            "Mute one or more instruments or tracks live (e.g. mute :kick, :sub)",
        ),
        (
            "solo",
            "Solo an instrument or lead synth live (e.g. solo :lead)",
        ),
        (
            crate::lexer::constants::KW_SECTION,
            "Define arrangement section (e.g. section \"Drop\" (32.beats, dur: 32.beats))",
        ),
        (
            crate::lexer::constants::KW_SYNTH,
            "Declare an instrument synthesizer (e.g. synth lead: PolySynth {})",
        ),
        (
            crate::lexer::constants::KW_EFFECT,
            "Declare an audio effect processor (e.g. effect verb: StudioReverb {})",
        ),
        (
            crate::lexer::constants::KW_MOD,
            "Declare an LFO or modulator",
        ),
        (
            crate::lexer::constants::KW_FN,
            "Define reusable musical function",
        ),
        (
            crate::lexer::constants::KW_LET,
            "Declare a local variable or pattern array",
        ),
        (
            crate::lexer::constants::KW_CONST,
            "Declare an immutable musical constant",
        ),
        (
            crate::lexer::constants::KW_TEST,
            "Define an in-language unit/audio test block (e.g. test \"cutoff test\" { ... })",
        ),
        (
            crate::lexer::constants::KW_ASSERT,
            "Assert a boolean condition or value in a test block (e.g. assert(pattern.len() == 16))",
        ),
        (
            "chance",
            "Set probability factor for rhythmic hit execution (0.0 to 1.0) (e.g. .chance(0.85))",
        ),
        (
            "ratchet",
            "Trigger rapid subdivision bursts/rolls on step (e.g. .ratchet(0.2))",
        ),
        (
            "swing",
            "Apply groove swing offset (-1.0 to 1.0) (e.g. .swing(0.25))",
        ),
        (
            "humanize",
            "Apply micro-timing and velocity humanization jitter (e.g. .humanize(0.2))",
        ),
        (
            "vel",
            "Set note velocity, range, or dynamic crescendo ramp (e.g. .vel(0.8) or .vel(0.3..0.7))",
        ),
        (
            "velocity",
            "Set explicit note velocity or range (e.g. .velocity(0.85))",
        ),
        (
            "four_on_floor",
            "Trigger four-on-the-floor kick pattern across section",
        ),
        (
            "offbeats",
            "Trigger offbeat open hi-hat pattern across section",
        ),
        ("at", "Schedule events at a specific beat offset"),
        ("automate", "Automate parameter sweep over time"),
        (
            "double_time",
            "2x time speedup block for 32nd note rolls/hi-hats",
        ),
        (
            "half_time",
            "0.5x time slowdown block for half-time breakdown groove",
        ),
        (
            "speed",
            "Custom speed multiplier block (e.g. speed(1.5) { ... })",
        ),
        (
            "maybe",
            "Probabilistic block execution (e.g. maybe(0.7) { ... })",
        ),
        (
            "tempo_ramp",
            "Automate dynamic tempo ramp (e.g. tempo_ramp(from: 125, to: 138, dur: 16.beats))",
        ),
        (
            "punch_in",
            "Trigger live momentary performance punch-in FX (stutter, tape_stop, wash, freeze, crush)",
        ),
        (
            "fill",
            "Schedule automatic turnaround fills at bar boundaries (e.g. fill(every: 4.bars))",
        ),
        (
            "fill_roll",
            "Schedule accelerating turnaround drum rolls (e.g. fill_roll(every: 4.bars))",
        ),
        (
            "tape_stop",
            "Turntable brake & tape stop deceleration effect (e.g. tape_stop(dur: 1.beat))",
        ),
        (
            "stutter",
            "Punch-in beat repeat / micro-loop slice (e.g. stutter(1/16, dur: 1.bar))",
        ),
        (
            "dj_filter",
            "Bipolar DJ filter sweep (-1.0 LPF to +1.0 HPF) (e.g. dj_filter(-0.7))",
        ),
        (
            "transition",
            "Auto-generate transition between sections: transition(#riser, dur: 4.beats), #wash_out, #tape_stop, #glitch, #filter_drop, #break",
        ),
        (
            "choose",
            "Select random element from array with optional weights: choose([C3, Eb3, G3], [0.5, 0.3, 0.2])",
        ),
        (
            "rand",
            "Generate continuous random float in range: rand(200.hz, 4.khz)",
        ),
        (
            "resample",
            "Non-blocking offline bounce to in-memory sampler: resample(lead.notes([...]), dur: 4.bars)",
        ),
        (
            "sometimes",
            "Probabilistically apply transform or octave jump: pattern.sometimes(0.3, +12)",
        ),
        (
            "degrade_by",
            "Probabilistically replace notes with rests: pattern.degrade_by(0.25)",
        ),
        (
            "interleave",
            "Zip and alternate notes between two sequences: seq_a.interleave(seq_b)",
        ),
        (
            "mask",
            "Mask notes with binary rhythm array: seq.mask([1, 0, 1, 1])",
        ),
        ("clamp", "Constrain MIDI pitch bounds: seq.clamp(36, 72)"),
        ("drop_rests", "Filter out all rest steps from sequence"),
        (
            "voice_lead",
            "Minimize voice travel across chord progression: progression.voice_lead()",
        ),
    ];
    for (kw, doc) in keywords {
        items.push(CompletionItem {
            label: kw.to_string(),
            kind: "keyword".to_string(),
            detail: Some(doc.to_string()),
        });
    }

    // 2. Rhythm Macros & Performance Methods (Derived from evaluator::constants::METHOD_DOCUMENTATION)
    for &(m, doc) in crate::evaluator::constants::METHOD_DOCUMENTATION {
        items.push(CompletionItem {
            label: m.to_string(),
            kind: "method".to_string(),
            detail: Some(doc.to_string()),
        });
    }
}

/// Returns receiver dot-chain method completions for `receiver_type` (`"synth"`, `"drum"`, `"sample"`, `"bus"`, `"generic"`).
#[must_use]
pub fn receiver_method_completions(receiver_type: &str) -> Vec<CompletionItem> {
    super::get_receiver_method_completions(receiver_type)
}

/// Populates completion items for audio engine DSP modules, aliases, ports, and parameters.
///
/// Covers sections 3 (DSP Modules), 4 (Module Aliases), 5 (Ports), and 6 (Parameters).
pub fn collect_audio_engine_completions(items: &mut Vec<CompletionItem>) {
    // 3. Audio Engine DSP Modules (Derived dynamically from ModuleRegistry)
    for module in crate::audio_engine_bridge::module_registry().get_registered_names() {
        if super::sanitize::is_hidden_internal_symbol(module) {
            continue;
        }
        let clean_desc = super::sanitize::sanitize_completion_doc(
            crate::audio_engine_bridge::get_module_description(module),
        );
        let detail = if clean_desc.is_empty() {
            module.to_string()
        } else {
            clean_desc
        };
        let pascal = to_pascal_case(module);
        if pascal != module && !super::sanitize::is_hidden_internal_symbol(&pascal) {
            items.push(CompletionItem {
                label: pascal,
                kind: "module".to_string(),
                detail: Some(detail.clone()),
            });
        }
        items.push(CompletionItem {
            label: module.to_string(),
            kind: "module".to_string(),
            detail: Some(detail),
        });
    }

    // 4. Module Aliases (Canonical PascalCase constructors derived from ModuleRegistry)
    let registry = crate::audio_engine_bridge::module_registry();
    for desc in registry.get_registered_modules() {
        if super::sanitize::is_hidden_internal_symbol(desc.name) {
            continue;
        }
        let summary = super::sanitize::sanitize_completion_doc(desc.description);
        for alias in desc.effective_aliases() {
            if super::sanitize::is_hidden_internal_symbol(&alias) {
                continue;
            }
            if let Some(pascal) =
                super::sanitize::canonicalize_constructor_spelling(&alias, Some(desc.name))
                && !items.iter().any(|i| i.label == pascal)
            {
                items.push(CompletionItem {
                    label: pascal,
                    kind: "module".to_string(),
                    detail: Some(if summary.is_empty() {
                        alloc::format!("Alias for {}", desc.name)
                    } else {
                        alloc::format!("Alias for {} — {summary}", desc.name)
                    }),
                });
            }
        }
    }

    // 5. Audio & CV Ports (Derived from types::constants + ModuleRegistry port definitions)
    let ports = [
        (
            crate::types::constants::PORT_IN,
            "Standard audio input port",
        ),
        (
            crate::types::constants::PORT_OUT,
            "Standard audio output port",
        ),
        (
            crate::types::constants::PORT_IN_SIGNAL,
            "Main signal input port (Amplifier, Compressor, Eq)",
        ),
        (
            crate::types::constants::PORT_INPUT,
            "Main effect input port (Delay, Distortion, Chorus, Reverb)",
        ),
        (
            crate::types::constants::PORT_AUDIO_IN,
            "Host plugin / DJ audio input port",
        ),
        (
            crate::types::constants::PORT_AUDIO_OUT,
            "Main stereo audio output port",
        ),
        (
            crate::types::constants::PORT_SIDECHAIN,
            "Auxiliary sidechain compression input (e.g. kick > comp.sidechain)",
        ),
        (
            crate::types::constants::PORT_CARRIER,
            "Carrier input for FM / Vocoder / RingMod",
        ),
        (
            crate::types::constants::PORT_MODULATOR,
            "Modulator input for FM / Vocoder / RingMod",
        ),
        (
            crate::types::constants::PORT_LEFT,
            "Left audio channel port",
        ),
        (
            crate::types::constants::PORT_RIGHT,
            "Right audio channel port",
        ),
        (
            crate::types::constants::PORT_CV_IN,
            "Control voltage modulation input",
        ),
        (
            crate::types::constants::PORT_CV_OUT,
            "Control voltage modulation output",
        ),
    ];
    for (port, doc) in ports {
        items.push(CompletionItem {
            label: port.to_string(),
            kind: "port".to_string(),
            detail: Some(doc.to_string()),
        });
    }

    // 6. Modulatable Node Parameters & Aliases (Derived dynamically from ModuleRegistry)
    let core_param_shorthands = [
        (
            crate::types::constants::PARAM_CUTOFF,
            "Filter cutoff frequency in Hz (e.g. filter.cutoff.sweep(200, 4000))",
        ),
        (
            "freq",
            "Filter cutoff frequency shorthand in Hz (e.g. freq: 800.hz)",
        ),
        (
            crate::types::constants::PARAM_RESONANCE,
            "Filter resonance / Q factor (0.0 to 1.0)",
        ),
        ("res", "Filter resonance shorthand (0.0 to 1.0)"),
        (
            crate::types::constants::PARAM_DRIVE,
            "Non-linear filter / saturation drive amount",
        ),
        (
            crate::types::constants::PARAM_DECAY,
            "Envelope decay time in seconds / beats / ms",
        ),
        (
            crate::types::constants::PARAM_ATTACK,
            "Envelope attack time in seconds / ms",
        ),
        (
            crate::types::constants::PARAM_SUSTAIN,
            "Envelope sustain level (0.0 to 1.0)",
        ),
        (
            crate::types::constants::PARAM_RELEASE,
            "Envelope release time in seconds / beats / ms",
        ),
        (
            crate::types::constants::PARAM_MIX,
            "Dry/Wet mix ratio (0.0 = dry, 1.0 = 100% wet)",
        ),
        (
            crate::types::constants::PARAM_FEEDBACK,
            "Delay feedback regeneration amount (0.0 to 0.99)",
        ),
        (
            crate::types::constants::PARAM_PAN,
            "Stereo pan position (-1.0 left to +1.0 right)",
        ),
        (
            crate::types::constants::PARAM_GAIN,
            "Node output gain / volume multiplier",
        ),
        (
            crate::types::constants::PARAM_THRESHOLD,
            "Dynamics threshold level in dB",
        ),
    ];
    for (param, doc) in core_param_shorthands {
        items.push(CompletionItem {
            label: param.to_string(),
            kind: "parameter".to_string(),
            detail: Some(doc.to_string()),
        });
    }

    let module_catalog = crate::lens::get_module_library_catalog();
    for mod_entry in &module_catalog {
        for param in &mod_entry.parameters {
            if !items
                .iter()
                .any(|i| i.kind == "parameter" && i.label == param.name)
            {
                let detail = alloc::format!(
                    "Parameter on '{}' ({}..{} {})",
                    mod_entry.canonical_name,
                    param.min_value,
                    param.max_value,
                    param.unit
                );
                items.push(CompletionItem {
                    label: param.name.clone(),
                    kind: "parameter".to_string(),
                    detail: Some(detail),
                });
            }
            for alias in &param.aliases {
                let is_removed = crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
                    .iter()
                    .any(|&(r, _)| r.eq_ignore_ascii_case(alias));
                if !is_removed
                    && !items
                        .iter()
                        .any(|i| i.kind == "parameter" && i.label == *alias)
                {
                    items.push(CompletionItem {
                        label: alias.clone(),
                        kind: "parameter".to_string(),
                        detail: Some(alloc::format!(
                            "Parameter alias for '{}' on {}",
                            param.name,
                            mod_entry.canonical_name
                        )),
                    });
                }
            }
        }
    }

    for desc in registry.get_registered_modules() {
        for &(alias, canonical_target) in desc.parameter_aliases {
            let is_removed = crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
                .iter()
                .any(|&(r, _)| r.eq_ignore_ascii_case(alias));
            if !is_removed
                && !items
                    .iter()
                    .any(|i| i.kind == "parameter" && i.label == alias)
            {
                items.push(CompletionItem {
                    label: alias.to_string(),
                    kind: "parameter".to_string(),
                    detail: Some(alloc::format!(
                        "Parameter alias for '{canonical_target}' on {}",
                        desc.name
                    )),
                });
            }
        }
        if let Some(node) = registry.create_node(desc.name) {
            let def = node.definition();
            for port in def.inputs.iter().chain(def.outputs.iter()) {
                if !items.iter().any(|i| i.label == port.name) {
                    items.push(CompletionItem {
                        label: port.name.clone(),
                        kind: "port".to_string(),
                        detail: Some(alloc::format!(
                            "Audio/CV port on '{}' ({})",
                            desc.name,
                            desc.category
                        )),
                    });
                }
            }
        }
    }
}

/// Populates completion items for waveforms, scales, genre progressions, kits, and toolkit instruments.
///
/// Covers sections 7 (Touch Pills), 8 (Scales), 9 (Progressions), 10 (Kits), and 11 (Toolkit).
pub fn collect_preset_completions(items: &mut Vec<CompletionItem>) {
    // 7. Touch Pills: Waveforms, Arp Modes & Rhythmic Divisions
    for &(w, doc) in crate::evaluator::constants::CANONICAL_WAVEFORMS {
        items.push(CompletionItem {
            label: w.to_string(),
            kind: "waveform".to_string(),
            detail: Some(doc.to_string()),
        });
    }

    for &(mode, doc) in crate::evaluator::constants::CANONICAL_ARP_MODES {
        items.push(CompletionItem {
            label: mode.to_string(),
            kind: "arp_mode".to_string(),
            detail: Some(doc.to_string()),
        });
    }

    for &(div, doc) in crate::evaluator::constants::CANONICAL_DIVISIONS {
        items.push(CompletionItem {
            label: div.to_string(),
            kind: "division".to_string(),
            detail: Some(doc.to_string()),
        });
    }

    // 8. Scales (Derived from audio_engine::theory)
    let scales = [
        (
            audio_engine::theory::SCALE_MAJOR,
            "Major / Ionian mode (1, 2, 3, 4, 5, 6, 7)",
        ),
        (
            audio_engine::theory::SCALE_MINOR,
            "Natural minor / Aeolian mode (1, 2, b3, 4, 5, b6, b7)",
        ),
        (
            audio_engine::theory::SCALE_DORIAN,
            "Dorian minor mode with raised 6th (1, 2, b3, 4, 5, 6, b7)",
        ),
        (
            audio_engine::theory::SCALE_PHRYGIAN,
            "Dark Phrygian techno mode with minor 2nd (1, b2, b3, 4, 5, b6, b7)",
        ),
        (
            audio_engine::theory::SCALE_LYDIAN,
            "Lydian bright ethereal mode with #4 (1, 2, 3, #4, 5, 6, 7)",
        ),
        (
            audio_engine::theory::SCALE_MIXOLYDIAN,
            "Mixolydian dominant blues/house scale (1, 2, 3, 4, 5, 6, b7)",
        ),
        (
            audio_engine::theory::SCALE_LOCRIAN,
            "Locrian diminished mode (1, b2, b3, 4, b5, b6, b7)",
        ),
        (
            audio_engine::theory::SCALE_HARMONIC_MINOR,
            "Harmonic minor with leading tone (1, 2, b3, 4, 5, b6, 7)",
        ),
        (
            audio_engine::theory::SCALE_MELODIC_MINOR,
            "Melodic minor jazz scale (1, 2, b3, 4, 5, 6, 7)",
        ),
        (
            audio_engine::theory::SCALE_PENTATONIC_MINOR,
            "Minor pentatonic scale (1, b3, 4, 5, b7)",
        ),
        (
            audio_engine::theory::SCALE_PENTATONIC_MAJOR,
            "Major pentatonic scale (1, 2, 3, 5, 6)",
        ),
        (
            audio_engine::theory::SCALE_BLUES,
            "Blues scale with blue note (1, b3, 4, b5, 5, b7)",
        ),
    ];
    for (s, doc) in scales {
        items.push(CompletionItem {
            label: s.to_string(),
            kind: "scale".to_string(),
            detail: Some(doc.to_string()),
        });
    }

    // 9. Genre Progressions (Derived from audio_engine::theory)
    let genres = [
        (
            audio_engine::theory::GENRE_NEO_SOUL,
            "Neo-Soul lush extended harmony progression",
        ),
        (
            audio_engine::theory::GENRE_RNB,
            "Contemporary RnB chord progression",
        ),
        (
            audio_engine::theory::GENRE_LOFI,
            "Warm nostalgic Lofi hip-hop chords",
        ),
        (
            audio_engine::theory::GENRE_JAZZ_251,
            "Classic ii-V-I jazz cadence",
        ),
        (
            audio_engine::theory::GENRE_TECHNO_DARK,
            "Dark hypnotic minor warehouse progression",
        ),
        (
            audio_engine::theory::GENRE_EPIC_EDM,
            "Anthemic festival progression",
        ),
        (
            audio_engine::theory::GENRE_POP,
            "Four-chord pop standard progression",
        ),
        (
            audio_engine::theory::GENRE_HOUSE,
            "Classic 90s piano house progression",
        ),
        (
            audio_engine::theory::GENRE_DEEP_HOUSE,
            "Deep soulful house minor 9th chords",
        ),
    ];
    for (g, doc) in genres {
        items.push(CompletionItem {
            label: g.to_string(),
            kind: "genre".to_string(),
            detail: Some(doc.to_string()),
        });
    }

    // 10. Standard-library presets, kits and fills (derived from the stdlib catalog)
    items.extend(super::stdlib_items::stdlib_all_completions());

    // 11. Pre-Loaded Standard Toolkit Instruments & Effect Busses
    let preloaded_toolkit = [
        (
            "kick",
            "Pre-loaded punchy drum machine kick (e.g. kick.four)",
        ),
        (
            "snare",
            "Pre-loaded snappy drum machine snare (e.g. snare.on(2, 4))",
        ),
        (
            "clap",
            "Pre-loaded acoustic/analog clap (e.g. clap.on(2, 4))",
        ),
        (
            "hats",
            "Pre-loaded sizzling 16th closed hi-hat (e.g. hats.every(1/16))",
        ),
        ("hats_o", "Pre-loaded open hi-hat (e.g. hats_o.off)"),
        (
            "perc",
            "Pre-loaded Euclidean percussion (e.g. perc.euclid(5, 16))",
        ),
        ("tom", "Pre-loaded acoustic/analog tom"),
        (
            "sub",
            "Pre-loaded deep sub-bass synth (e.g. sub.follow(Eb1))",
        ),
        (
            "bass",
            "Pre-loaded analog saw bass (e.g. bass.riff(bass_notes, 1/16))",
        ),
        (
            "acid",
            "Pre-loaded resonant acid bass synth with drive saturation",
        ),
        (
            "lead",
            "Pre-loaded 4-voice polyphonic saw lead synth with delay & reverb",
        ),
        (
            "pad",
            "Pre-loaded 6-voice lush ambient pad synth with reverb send",
        ),
        (
            "pluck",
            "Pre-loaded triangle pluck synth with stereo tape delay",
        ),
        ("keys", "Pre-loaded electric piano / keyboard synth"),
        (
            "space",
            "Pre-loaded stereo studio reverb effect bus (e.g. space.room = 0.9)",
        ),
        (
            "echo",
            "Pre-loaded stereo tape delay effect bus (e.g. echo.feedback = 0.5)",
        ),
        (
            "dist",
            "Pre-loaded warm analog overdrive/distortion effect bus",
        ),
    ];
    for (node, doc) in preloaded_toolkit {
        items.push(CompletionItem {
            label: node.to_string(),
            kind: "instrument".to_string(),
            detail: Some(doc.to_string()),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_completions_exact_prefix_ordering() {
        let items = get_completions("bpm");
        assert!(!items.is_empty(), "expected non-empty");
        assert_eq!(items[0].label, "bpm");
    }

    #[test]
    fn test_collect_in_scope_bindings_extracts_declarations() {
        let src = r#"let bass = Saw {}
synth lead = PolySynth {}
preset Acid = Saw()
"#;
        let mut items = Vec::new();
        collect_in_scope_bindings(src, &mut items);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"bass"));
        assert!(labels.contains(&"lead"));
        assert!(labels.contains(&"Acid"));
    }

    #[test]
    fn test_dynamic_module_parameters_and_ports_from_registry() {
        let all = get_all_completions();
        assert!(
            all.iter()
                .any(|i| i.kind == "parameter" && i.label == "cutoff")
        );
        assert!(
            all.iter()
                .any(|i| i.kind == "port" && i.label == "sidechain")
        );

        let receiver_items = crate::completion::get_completions_at(
            r#"wobble = ZdfFilter()
wobble."#,
            2,
            7,
        );
        assert!(receiver_items.iter().any(|i| i.label == "cutoff"));

        let call_items = crate::completion::get_completions_at("wobble = ZdfFilter(", 1, 19);
        assert!(call_items.iter().any(|i| i.label == "cutoff:"));
    }
}
