//! Value-position completion: the right-hand side of `name = ` offers module constructors.
//!
//! Typing `lead = ` (or `let lead = `) starts a node declaration, so the useful suggestions are the
//! constructors a node can be built from: every `ModuleRegistry` module (spelled the way SPEC
//! Appendix B allows), the standard-library instrument presets, and the other in-scope bindings.

use alloc::{string::ToString, vec::Vec};

use super::{collect_in_scope_bindings, filter_completions, stdlib_instrument_completions};
use crate::types::CompletionItem;

/// Completion kind assigned to `ModuleRegistry` constructors.
const MODULE_COMPLETION_KIND: &str = "module";
/// Keyword that may precede the binding name (`let lead = ...`).
const LET_KEYWORD: &str = "let";
/// Assignment operator separating the binding name from its value.
const ASSIGNMENT_OPERATOR: char = '=';

/// Header directives assigned with `=` whose values are scalars, never module constructors.
pub(super) const SCALAR_DIRECTIVE_NAMES: [&str; 8] = [
    "bpm", "tempo", "root", "scale", "kit", "swing", "groove", "meter",
];

/// Cursor sits on the right-hand side of `binding = value_prefix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AssignmentRhs<'a> {
    /// Name being declared (excluded from the suggestions).
    pub binding: &'a str,
    /// Partially typed constructor name after the `=` (may be empty).
    pub value_prefix: &'a str,
}

/// Rank of a completion inside the assignment-RHS list: lower ranks are listed first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RhsGroup {
    GeneratorModule,
    OtherModule,
    Other,
}

const fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn strip_let_keyword(text: &str) -> &str {
    text.strip_prefix(LET_KEYWORD)
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(text, str::trim_start)
}

/// Parses `line_prefix` (text before the cursor) as `[let] ident = [ident_prefix]`.
///
/// Returns `None` for `==` comparisons, scalar header directives (`bpm = `), and once the value
/// is more than a bare identifier prefix (`PolySynth(` is a call context instead).
pub(super) fn parse_assignment_rhs(line_prefix: &str) -> Option<AssignmentRhs<'_>> {
    let declaration = strip_let_keyword(line_prefix.trim_start());
    let binding_len = declaration
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(declaration.len());
    let binding = &declaration[..binding_len];
    if !binding.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || SCALAR_DIRECTIVE_NAMES.contains(&binding)
    {
        return None;
    }
    let after_operator = declaration[binding_len..]
        .trim_start()
        .strip_prefix(ASSIGNMENT_OPERATOR)?;
    if after_operator.starts_with(ASSIGNMENT_OPERATOR) {
        return None;
    }
    let value_prefix = after_operator.trim_start();
    value_prefix
        .chars()
        .all(is_ident_char)
        .then_some(AssignmentRhs {
            binding,
            value_prefix,
        })
}

/// Returns the user-facing constructor spelling for a registry module, if it has one.
///
/// Internal modules (`FrozenTrack`, `__*`) are omitted, and registry names removed by SPEC
/// Appendix B (`DrumMachine`, `Sampler`, ...) map to their canonical `PascalCase` constructor
/// (`Drum`, `Sample`, ...); replacements that are not constructors (`.pitch_lock(#scale)`) yield `None`.
fn constructor_spelling(registry_name: &str) -> Option<&str> {
    if super::sanitize::is_hidden_internal_symbol(registry_name) {
        return None;
    }
    let Some(&(_, replacement)) = crate::evaluator::constants::REMOVED_CTOR_SPELLINGS
        .iter()
        .find(|&&(removed, _)| removed == registry_name)
    else {
        return Some(registry_name);
    };
    let ctor_len = replacement
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(replacement.len());
    let ctor = &replacement[..ctor_len];
    ctor.starts_with(|c: char| c.is_ascii_uppercase())
        .then_some(ctor)
}

/// Every insertable module constructor with its rank: sound generators first, then alphabetical.
fn ranked_constructor_modules() -> Vec<(RhsGroup, CompletionItem)> {
    let registry = crate::audio_engine_bridge::module_registry();
    let mut ranked: Vec<(RhsGroup, CompletionItem)> = Vec::new();
    for descriptor in registry.get_registered_modules() {
        let Some(ctor) = constructor_spelling(descriptor.name) else {
            continue;
        };
        if ranked.iter().any(|(_, item)| item.label == ctor) {
            continue;
        }
        let group = if registry.is_generator(descriptor.name) {
            RhsGroup::GeneratorModule
        } else {
            RhsGroup::OtherModule
        };
        let raw_doc = crate::audio_engine_bridge::get_module_description(descriptor.name);
        let clean_doc = super::sanitize::sanitize_completion_doc(raw_doc);
        ranked.push((
            group,
            CompletionItem {
                label: ctor.to_string(),
                kind: MODULE_COMPLETION_KIND.to_string(),
                detail: Some(if clean_doc.is_empty() {
                    ctor.to_string()
                } else {
                    clean_doc
                }),
            },
        ));
    }
    // Include canonical `BassSynth` / `SubBass` / `Saw` / `Sine` / `Pulse` / `Triangle` / `Audio` constructors.
    for (shorthand, desc) in [
        (
            "BassSynth",
            "Monophonic and polyphonic analog bass synthesizer",
        ),
        ("SubBass", "Deep fundamental sub-bass synthesizer"),
        ("Saw", "Band-limited sawtooth and supersaw synthesizer"),
        ("Sine", "Pure sine-wave synthesizer"),
        ("Pulse", "Variable pulse-width synthesizer"),
        ("Triangle", "Warm triangle-wave synthesizer"),
        ("Audio", "Timeline audio clip and live hardware input track"),
    ] {
        if !ranked.iter().any(|(_, item)| item.label == shorthand) {
            ranked.push((
                RhsGroup::GeneratorModule,
                CompletionItem {
                    label: shorthand.to_string(),
                    kind: MODULE_COMPLETION_KIND.to_string(),
                    detail: Some(desc.to_string()),
                },
            ));
        }
    }
    ranked.sort_by(|(group_a, a), (group_b, b)| group_a.cmp(group_b).then(a.label.cmp(&b.label)));
    ranked
}

/// Completions for the right-hand side of an assignment: modules first, then library instrument
/// presets, then the other in-scope bindings, filtered by the typed prefix.
#[must_use]
pub(super) fn assignment_rhs_completions(
    source: &str,
    rhs: &AssignmentRhs<'_>,
) -> Vec<CompletionItem> {
    let ranked_modules = ranked_constructor_modules();
    let group_of = |item: &CompletionItem| {
        ranked_modules
            .iter()
            .find(|(_, module)| module.label == item.label && module.kind == item.kind)
            .map_or(RhsGroup::Other, |&(group, _)| group)
    };
    let mut items: Vec<CompletionItem> = ranked_modules
        .iter()
        .map(|(_, item)| item.clone())
        .collect();
    for preset in stdlib_instrument_completions() {
        if !items.iter().any(|item| item.label == preset.label) {
            items.push(preset);
        }
    }
    let mut bindings = Vec::new();
    collect_in_scope_bindings(source, &mut bindings);
    for binding in bindings {
        if binding.label != rhs.binding && !items.iter().any(|item| item.label == binding.label) {
            items.push(binding);
        }
    }
    let lower_prefix = rhs.value_prefix.to_ascii_lowercase();
    let mut filtered = filter_completions(items, rhs.value_prefix, None);
    filtered.sort_by_key(|item| {
        let is_prefix_match = item.label.to_ascii_lowercase().starts_with(&lower_prefix);
        (!is_prefix_match, group_of(item))
    });
    filtered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bare_and_let_assignments() {
        assert_eq!(
            parse_assignment_rhs("test = "),
            Some(AssignmentRhs {
                binding: "test",
                value_prefix: "",
            })
        );
        assert_eq!(
            parse_assignment_rhs("  let lead =Po"),
            Some(AssignmentRhs {
                binding: "lead",
                value_prefix: "Po",
            })
        );
    }

    #[test]
    fn rejects_comparisons_calls_and_scalar_directives() {
        assert_eq!(parse_assignment_rhs("test == "), None);
        assert_eq!(parse_assignment_rhs("test = PolySynth("), None);
        assert_eq!(parse_assignment_rhs("bpm = "), None);
        assert_eq!(parse_assignment_rhs("= "), None);
        assert_eq!(parse_assignment_rhs("lead [C4"), None);
    }

    #[test]
    fn removed_registry_names_use_canonical_constructor_spelling() {
        assert_eq!(constructor_spelling("DrumMachine"), Some("Drum"));
        assert_eq!(constructor_spelling("Sampler"), Some("Sample"));
        assert_eq!(constructor_spelling("PitchLock"), None);
        assert_eq!(constructor_spelling("PolySynth"), Some("PolySynth"));
    }

    #[test]
    fn chained_call_dot_completions_resolve_receiver_and_exclude_removed_methods() {
        for (src, col) in [
            ("pad2 = Osc().", 13),
            ("lead = PolySynth(waveform: #saw).", 33),
            ("lead = PolySynth(waveform: #saw).lpf(1200).", 43),
        ] {
            let items = super::super::get_completions_at(src, 1, col);
            let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
            assert!(
                labels.contains(&"lpf") && labels.contains(&"reverb") && labels.contains(&"gain"),
                "Chained dot completions on `{src}` must offer canonical chain methods, got: {labels:?}"
            );
            for removed in [
                "notes", "play", "send", "pan", "lfo", "ladder", "zdf", "svf",
            ] {
                assert!(
                    !labels.contains(&removed),
                    "Removed Appendix B method `{removed}` must never appear on `{src}`: {labels:?}"
                );
            }
        }
    }
}
