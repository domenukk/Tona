//! Shared canonical quantized-launch grid normalization and `live { launch: ... }`
//! source synchronization across `tona_studio_core`, `tona_studio_wasm`, and `tona_studio_native`.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use crate::state::StudioState;

fn format_clean_positive_number(value: f64) -> String {
    let fixed = format!("{value:.4}");
    let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        String::from("0")
    } else {
        trimmed.to_string()
    }
}

fn parse_unit_suffixed_grid(lower: &str, suffix: &str) -> Option<f64> {
    let stem = lower.strip_suffix(suffix)?;
    let num_str = stem.trim().trim_end_matches('.').trim();
    if num_str.is_empty() {
        return None;
    }
    let Ok(val) = num_str.parse::<f64>() else {
        return None;
    };
    (val.is_finite() && val >= 0.0).then_some(val)
}

/// Normalizes quantize grid strings to canonical dotless `SPEC.md` units (`"1bar"`, `"2bars"`, `"0beats"`).
#[must_use]
pub fn normalize_quantize_grid(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::from("1bar");
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "0" | "none" | "immediate" | "off" | "0.beats" | "0beats" | "0.beat" | "0beat"
        | "0.0.beats" | "0.0beats" | "0.bars" | "0bars" | "0.bar" | "0bar" | "0 beats"
        | "0 bars" => return String::from("0beats"),
        "1/32" | "1/16" | "1/8" | "1/4" | "1/2" => return lower,
        "1 beat" | "1.beat" | "1beat" | "1.beats" | "1beats" | "1.0.beats" | "1.0beats"
        | "1.0.beat" | "1.0beat" => return String::from("1beat"),
        "1 bar" | "1.bar" | "1bar" | "1.bars" | "1bars" | "1.0.bar" | "1.0bar" | "1.0.bars"
        | "1.0bars" | "4.beats" | "4beats" | "4.0.beats" | "4.0beats" | "4 beats" => {
            return String::from("1bar");
        }
        "2 bars" | "2.bars" | "2bars" | "2.bar" | "2bar" | "2.0.bars" | "2.0bars" | "8.beats"
        | "8beats" | "8.0.beats" | "8.0beats" | "8 beats" => return String::from("2bars"),
        "4 bars" | "4.bars" | "4bars" | "4.bar" | "4bar" | "4.0.bars" | "4.0bars" | "16.beats"
        | "16beats" | "16.0.beats" | "16.0beats" | "16 beats" => return String::from("4bars"),
        "8 bars" | "8.bars" | "8bars" | "8.bar" | "8bar" | "32.beats" | "32beats" | "32 beats" => {
            return String::from("8bars");
        }
        _ => {}
    }

    for suffix in ["bars", "bar"] {
        if let Some(val) = parse_unit_suffixed_grid(&lower, suffix) {
            if val == 0.0 {
                return String::from("0beats");
            }
            if (val - 1.0).abs() < 1e-6 {
                return String::from("1bar");
            }
            return format!("{}bars", format_clean_positive_number(val));
        }
    }

    for suffix in ["beats", "beat"] {
        if let Some(val) = parse_unit_suffixed_grid(&lower, suffix) {
            if val == 0.0 {
                return String::from("0beats");
            }
            if (val - 1.0).abs() < 1e-6 {
                return String::from("1beat");
            }
            return format!("{}beats", format_clean_positive_number(val));
        }
    }

    String::from("1bar")
}

/// Maps any quantize grid specifier onto a canonical dotless `SPEC.md` `Duration` literal.
#[must_use]
pub fn canonical_live_launch_duration(raw: &str) -> String {
    let normalized = normalize_quantize_grid(raw);
    match normalized.as_str() {
        "1/32" => String::from("0.125beats"),
        "1/16" => String::from("0.25beats"),
        "1/8" => String::from("0.5beats"),
        "1/4" => String::from("1beat"),
        "1/2" => String::from("2beats"),
        _ => normalized,
    }
}

fn is_live_block_header(trimmed: &str) -> bool {
    (trimmed.starts_with("live") || trimmed.starts_with("perform"))
        && trimmed.ends_with('{')
        && trimmed
            .strip_prefix("live")
            .or_else(|| trimmed.strip_prefix("perform"))
            .is_some_and(|rest| {
                let inner = rest.trim_end_matches('{').trim();
                inner.is_empty()
            })
}

/// Updates or inserts `launch: <dur>` inside a `live { ... }` block in `source`.
#[must_use]
pub fn upsert_live_launch_in_source(
    source: &str,
    raw_quantize: &str,
    upsert_when_absent: bool,
) -> Option<String> {
    if source.trim().is_empty() {
        return None;
    }
    let dur = canonical_live_launch_duration(raw_quantize);
    let mut in_live = false;
    let mut found_live = false;
    let mut replaced_launch = false;
    let mut lines: Vec<String> = Vec::new();

    for line in source.lines() {
        let t = line.trim();
        if !in_live && is_live_block_header(t) {
            in_live = true;
            found_live = true;
            lines.push(String::from("live {"));
            continue;
        }
        if in_live && t == "}" {
            if !replaced_launch {
                let insert_pos = lines
                    .iter()
                    .rposition(|prev| prev.trim() == "live {")
                    .map_or(lines.len(), |idx| idx + 1);
                lines.insert(insert_pos, format!("    launch: {dur}"));
                replaced_launch = true;
            }
            in_live = false;
            lines.push(String::from(line));
            continue;
        }
        if in_live && t.starts_with("launch:") {
            lines.push(format!("    launch: {dur}"));
            replaced_launch = true;
            continue;
        }
        lines.push(String::from(line));
    }

    if !found_live {
        if !upsert_when_absent {
            return None;
        }
        lines.push(String::from("live {"));
        lines.push(format!("    launch: {dur}"));
        lines.push(String::from("}"));
    }

    let mut out = lines.join("\n");
    out.push('\n');
    #[cfg(feature = "tonalang")]
    {
        out = tonalang::formatter::format_script(&out);
    }
    (out != source).then_some(out)
}

/// Applies canonical quantized-launch normalization and `live { launch: ... }` sync to `state`.
///
/// Returns `(normalized_grid, code_mutated)`.
pub fn apply_quantized_launch_to_state(
    state: &mut StudioState,
    raw_quantize: &str,
    upsert_live_block_when_absent: bool,
) -> (String, bool) {
    let normalized_grid = normalize_quantize_grid(raw_quantize);
    state
        .preferences
        .project
        .default_quantize_grid
        .clone_from(&normalized_grid);

    #[cfg(feature = "tonalang")]
    let can_edit_code = crate::intents::mixer::has_parseable_script(&state.code_text);
    #[cfg(not(feature = "tonalang"))]
    let can_edit_code = !state.code_text.trim().is_empty();

    if !can_edit_code {
        return (normalized_grid, false);
    }

    let Some(candidate) = upsert_live_launch_in_source(
        &state.code_text,
        raw_quantize,
        upsert_live_block_when_absent,
    ) else {
        return (normalized_grid, false);
    };

    #[cfg(feature = "tonalang")]
    if let Err(reject) =
        crate::intents::validate_ui_intent_candidate_source_against(&state.code_text, &candidate)
    {
        debug_assert_ne!(reject.reason, "");
        return (normalized_grid, false);
    }

    state.code_text = candidate;
    #[cfg(feature = "tonalang")]
    crate::intents::sync_state_from_code_lens(state);
    state.slice_versions.bump_workspace();
    state.slice_versions.bump_live();
    (normalized_grid, true)
}
