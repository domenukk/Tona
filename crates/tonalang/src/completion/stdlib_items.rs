//! Completion items derived from the standard-library catalog ([`crate::stdlib::catalog`]).
//!
//! Library presets, kits and fills are never listed by hand here: adding a documented definition
//! to a `stdlib/**/*.tona` unit makes it show up in completion automatically.

use alloc::{format, string::ToString, vec::Vec};

use crate::{
    stdlib::{StdlibEntry, StdlibEntryKind, catalog},
    types::CompletionItem,
};

/// Completion kind used when an FX-chain preset is offered as a voice method (`lead.telephone`).
const METHOD_COMPLETION_KIND: &str = "method";
/// Sigil prefixed to kit names in `kit: #techno` / `kit: #lofi`.
const KIT_SIGIL: char = '#';

/// Library instrument presets (`Strings`, `GrandPiano`, …), offered where a constructor fits.
#[must_use]
pub fn stdlib_instrument_completions() -> Vec<CompletionItem> {
    entries_of_kind(StdlibEntryKind::Instrument)
        .map(|entry| entry_item(&entry.name, &entry))
        .collect()
}

/// Library FX-chain presets offered as voice methods (`lead.telephone()`).
#[must_use]
pub fn stdlib_fx_method_completions() -> Vec<CompletionItem> {
    entries_of_kind(StdlibEntryKind::FxChain)
        .filter(|entry| !super::sanitize::is_hidden_internal_symbol(&entry.name))
        .map(|entry| CompletionItem {
            label: entry.name,
            kind: METHOD_COMPLETION_KIND.to_string(),
            detail: Some(super::sanitize::sanitize_completion_doc(&entry.summary)),
        })
        .collect()
}

/// Converts a `PascalCase` module name (`TimeStretch`, `PerformanceFx`, `DeEsser`) into its canonical
/// `snake_case` dot-chain method identifier (`time_stretch`, `performance_fx`, `de_esser`).
fn pascal_to_snake_case(name: &str) -> alloc::string::String {
    let mut out = alloc::string::String::with_capacity(name.len() + 4);
    for (i, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

/// Appends dynamic `ModuleRegistry` chain-device methods (`filter`, `effect`, `dynamics`,
/// `distortion`, `spatial`, `utility`) and `stdlib` FX presets to `items` without duplicates.
pub fn append_dynamic_chain_fx_methods(items: &mut Vec<CompletionItem>) {
    for fx in stdlib_fx_method_completions() {
        if !items.iter().any(|e| e.label == fx.label) {
            items.push(fx);
        }
    }
    for desc in crate::audio_engine_bridge::module_registry().get_registered_modules() {
        if super::sanitize::is_hidden_internal_symbol(desc.name) {
            continue;
        }
        if !matches!(
            desc.category,
            "filter" | "effect" | "dynamics" | "distortion" | "spatial" | "utility"
        ) {
            continue;
        }
        let snake = pascal_to_snake_case(desc.name);
        if snake.is_empty()
            || super::sanitize::is_hidden_internal_symbol(&snake)
            || items.iter().any(|e| e.label == snake)
        {
            continue;
        }
        let cleaned = super::sanitize::sanitize_completion_doc(desc.description);
        let summary = if cleaned.is_empty() {
            desc.name.to_string()
        } else {
            cleaned
        };
        items.push(CompletionItem {
            label: snake,
            kind: METHOD_COMPLETION_KIND.to_string(),
            detail: Some(summary),
        });
    }
}

/// Every catalogued definition: instruments, FX chains, kits (bare and `#`-tagged, with
/// aliases) and pattern macros.
#[must_use]
pub fn stdlib_all_completions() -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for entry in catalog() {
        if super::sanitize::is_hidden_internal_symbol(&entry.name) {
            continue;
        }
        items.push(entry_item(&entry.name, &entry));
        if entry.kind == StdlibEntryKind::Kit {
            items.push(entry_item(&format!("{KIT_SIGIL}{}", entry.name), &entry));
            for alias in &entry.aliases {
                if !super::sanitize::is_hidden_internal_symbol(alias) {
                    items.push(entry_item(alias, &entry));
                    items.push(entry_item(&format!("{KIT_SIGIL}{alias}"), &entry));
                }
            }
        }
    }
    items
}

fn entries_of_kind(kind: StdlibEntryKind) -> impl Iterator<Item = StdlibEntry> {
    catalog().into_iter().filter(move |entry| {
        entry.kind == kind && !super::sanitize::is_hidden_internal_symbol(&entry.name)
    })
}

fn entry_item(label: &str, entry: &StdlibEntry) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        kind: entry.kind.completion_kind().to_string(),
        detail: Some(super::sanitize::sanitize_completion_doc(&entry.summary)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instrument_completions_carry_library_docs() {
        let items = stdlib_instrument_completions();
        let strings = items
            .iter()
            .find(|item| item.label == "Strings")
            .expect("the Strings preset must be offered");
        assert_eq!(strings.kind, StdlibEntryKind::Instrument.completion_kind());
        assert!(strings.detail.as_deref().is_some_and(|doc| !doc.is_empty()));
    }

    #[test]
    fn kits_are_offered_bare_tagged_and_by_alias() {
        let labels: Vec<_> = stdlib_all_completions()
            .into_iter()
            .map(|item| item.label)
            .collect();
        for expected in ["club_drum_kit", "#club_drum_kit", "lofi", "#boombap"] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing kit completion `{expected}`"
            );
        }
    }

    #[test]
    fn fx_chains_are_offered_as_methods() {
        let items = stdlib_fx_method_completions();
        assert!(
            items
                .iter()
                .any(|item| item.label == "telephone" && item.kind == METHOD_COMPLETION_KIND),
            "telephone FX chain must be offered as a voice method"
        );
    }

    #[test]
    fn dynamic_registry_chain_fx_methods_are_offered_across_receivers() {
        let mut items = Vec::new();
        append_dynamic_chain_fx_methods(&mut items);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        for expected in [
            "telephone",
            "time_stretch",
            "performance_fx",
            "bitcrusher",
            "wavefolder",
            "ring_modulator",
            "chord_resonator",
            "transient_shaper",
            "de_esser",
            "shimmer",
            "tape_loop",
        ] {
            assert!(
                labels.contains(&expected),
                "dynamic chain FX completions must include `{expected}`, got: {labels:?}"
            );
        }

        for receiver in ["synth", "drum", "sample", "bus", "generic"] {
            let comps = crate::completion::get_receiver_method_completions(receiver);
            let comp_labels: Vec<&str> = comps.iter().map(|c| c.label.as_str()).collect();
            assert!(
                comp_labels.contains(&"time_stretch")
                    && comp_labels.contains(&"wavefolder")
                    && comp_labels.contains(&"telephone"),
                "Receiver completions for `{receiver}` must offer dynamic registry and stdlib FX methods: {comp_labels:?}"
            );
        }
    }
}
