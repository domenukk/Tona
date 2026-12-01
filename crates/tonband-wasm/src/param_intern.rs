//! Startup parameter-name interning table and zero-allocation ASCII substring matching
//! for [`crate::WasmAudioRuntime`] (`ML.79`).

use std::{collections::BTreeSet, sync::OnceLock};

use crate::constants::{
    PARAM_ATTACK, PARAM_BYPASS, PARAM_CUTOFF, PARAM_DECAY, PARAM_DRIVE, PARAM_END, PARAM_FEEDBACK,
    PARAM_FILTER_TYPE, PARAM_FREEZE, PARAM_GAIN, PARAM_GAIN_DB, PARAM_HPF_CUTOFF,
    PARAM_INVERT_PHASE, PARAM_LIMITER_CEILING, PARAM_METRONOME_ENABLED, PARAM_METRONOME_VOLUME_DB,
    PARAM_MIX, PARAM_MUTED, PARAM_PAN, PARAM_PITCH, PARAM_RELEASE, PARAM_RESONANCE, PARAM_REVERSE,
    PARAM_SAMPLE_END, PARAM_SAMPLE_START, PARAM_SEND_A_DB, PARAM_SEND_A_PRE_FADER, PARAM_SEND_B_DB,
    PARAM_SEND_B_PRE_FADER, PARAM_SOLO, PARAM_SOLOED, PARAM_START, PARAM_STEREO_WIDTH,
    PARAM_SUSTAIN, PARAM_TIME, PARAM_TIME_STRETCH, PARAM_VOLUME_DB, PARAM_WIDTH,
};

static INTERNED_PARAM_NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();

const BUILTIN_RUNTIME_PARAMS: &[&str] = &[
    PARAM_ATTACK,
    PARAM_BYPASS,
    PARAM_CUTOFF,
    PARAM_DECAY,
    PARAM_DRIVE,
    PARAM_END,
    PARAM_FEEDBACK,
    PARAM_FILTER_TYPE,
    PARAM_FREEZE,
    PARAM_GAIN,
    PARAM_GAIN_DB,
    PARAM_HPF_CUTOFF,
    PARAM_INVERT_PHASE,
    PARAM_LIMITER_CEILING,
    PARAM_METRONOME_ENABLED,
    PARAM_METRONOME_VOLUME_DB,
    PARAM_MIX,
    PARAM_MUTED,
    PARAM_PAN,
    PARAM_PITCH,
    PARAM_RELEASE,
    PARAM_RESONANCE,
    PARAM_REVERSE,
    PARAM_SAMPLE_END,
    PARAM_SAMPLE_START,
    PARAM_SEND_A_DB,
    PARAM_SEND_A_PRE_FADER,
    PARAM_SEND_B_DB,
    PARAM_SEND_B_PRE_FADER,
    PARAM_SOLO,
    PARAM_SOLOED,
    PARAM_START,
    PARAM_STEREO_WIDTH,
    PARAM_SUSTAIN,
    PARAM_TIME,
    PARAM_TIME_STRETCH,
    PARAM_VOLUME_DB,
    PARAM_WIDTH,
];

fn build_interned_param_table() -> Vec<&'static str> {
    let mut unique_lower = BTreeSet::new();
    for &builtin in BUILTIN_RUNTIME_PARAMS {
        unique_lower.insert(builtin.to_ascii_lowercase());
    }
    let registry = tonalang::module_registry();
    for desc in registry.get_registered_modules() {
        for &macro_param in desc.macro_parameters {
            unique_lower.insert(macro_param.to_ascii_lowercase());
        }
        for &(alias, target) in desc.parameter_aliases {
            unique_lower.insert(alias.to_ascii_lowercase());
            unique_lower.insert(target.to_ascii_lowercase());
        }
        for valid_param in registry.get_valid_parameters(desc.name) {
            unique_lower.insert(valid_param.to_ascii_lowercase());
        }
    }
    let mut table = Vec::with_capacity(unique_lower.len());
    for entry in unique_lower {
        let leaked: &'static str = Box::leak(entry.into_boxed_str());
        table.push(leaked);
    }
    table.sort_unstable_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    table
}

/// Populates the process-wide parameter-interning `OnceLock` table once at runtime startup.
pub fn ensure_param_intern_table() -> &'static [&'static str] {
    INTERNED_PARAM_NAMES
        .get_or_init(build_interned_param_table)
        .as_slice()
}

#[inline]
fn cmp_lower_static_to_query(lower_static: &str, query: &str) -> core::cmp::Ordering {
    let a = lower_static.as_bytes();
    let b = query.as_bytes();
    let min_len = a.len().min(b.len());
    for i in 0..min_len {
        let ord = a[i].cmp(&b[i].to_ascii_lowercase());
        if ord != core::cmp::Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Resolves `param_name` in `O(log P)` to a static `&'static str` from `ModuleRegistry`
/// with zero heap allocations.
#[inline]
#[must_use]
pub fn static_param_cow(param_name: &str) -> Option<&'static str> {
    let trimmed = param_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let table = ensure_param_intern_table();
    table
        .binary_search_by(|probe| cmp_lower_static_to_query(probe, trimmed))
        .map_or(None, |idx| Some(table[idx]))
}

/// Zero-allocation case-insensitive ASCII substring check (`needle_ascii_lower` must be lowercase ASCII).
#[inline]
#[must_use]
pub fn contains_ascii_case_insensitive(haystack: &str, needle_ascii_lower: &str) -> bool {
    if needle_ascii_lower.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(needle_ascii_lower.len())
        .any(|w| w.eq_ignore_ascii_case(needle_ascii_lower.as_bytes()))
}
