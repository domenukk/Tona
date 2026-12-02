//! Sanitization, internal-symbol hiding, and canonical `PascalCase` constructor naming
//! for user-facing autocomplete items and "did you mean" diagnostics.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use super::to_pascal_case;
use crate::types::CompletionItem;

/// Prefix marking compiler-internal symbols hidden from user-facing autocomplete.
const INTERNAL_SYMBOL_PREFIX: &str = "__";

/// Internal frozen-stem playback module names excluded from user-facing completions and hints.
const HIDDEN_INTERNAL_MODULE_NAMES: &[&str] = &["FrozenTrack", "frozen_track", "frozentrack"];

/// Compound single-token lowercase registry aliases mapped to their canonical `PascalCase` spellings.
const COMPOUND_CONSTRUCTOR_SPELLINGS: &[(&str, &str)] = &[
    ("analogmono", "AnalogMono"),
    ("basssynth", "BassSynth"),
    ("subbass", "SubBass"),
    ("wavetablesynth", "WavetableSynth"),
    ("spacereverb", "SpaceReverb"),
    ("hallreverb", "HallReverb"),
    ("roomreverb", "RoomReverb"),
    ("platereverb", "PlateReverb"),
    ("convolutionreverb", "ConvolutionReverb"),
    ("stereodelay", "StereoDelay"),
    ("echodelay", "EchoDelay"),
    ("pingpongdelay", "PingPongDelay"),
    ("pingpong", "PingPong"),
    ("masterlimiter", "MasterLimiter"),
    ("brickwalllimiter", "BrickwallLimiter"),
    ("eqeight", "Eq"),
    ("parametriceq", "ParametricEq"),
    ("noisegate", "NoiseGate"),
    ("drivedistortion", "DriveDistortion"),
    ("tapesaturation", "TapeSaturation"),
    ("tapewarmth", "TapeWarmth"),
    ("stereochorus", "StereoChorus"),
    ("sidechaincomp", "SidechainComp"),
    ("sidechaincompressor", "SidechainCompressor"),
    ("deesser", "DeEsser"),
    ("livelooper", "LiveLooper"),
    ("tinepiano", "TinePiano"),
    ("reedpiano", "ReedPiano"),
    ("grandpiano", "GrandPiano"),
    ("tonewheelorgan", "TonewheelOrgan"),
    ("acidbass", "AcidBass"),
    ("supersaw", "Supersaw"),
    ("multiband", "Multiband"),
    ("multitap", "MultiTap"),
    ("demud", "DeMud"),
    ("demask", "DeMask"),
    ("softclip", "SoftClip"),
    ("bitcrusher", "Bitcrusher"),
    ("wavefolder", "Wavefolder"),
];

const fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Extracts the bare identifier stem from a completion label or symbol name.
#[must_use]
pub fn bare_symbol_stem(raw: &str) -> &str {
    let trimmed = raw.trim().trim_start_matches(['#', '.', '@', ':', '?']);
    match trimmed.find(['(', '{', '[', ':', ' ']) {
        Some(idx) => &trimmed[..idx],
        None => trimmed,
    }
}

/// Returns `true` when `name` denotes an internal engine/compiler symbol (`FrozenTrack`, `__*`)
/// that must never appear in user-facing autocomplete lists or diagnostic suggestions.
#[must_use]
pub fn is_hidden_internal_symbol(name: &str) -> bool {
    let stem = bare_symbol_stem(name);
    if stem.is_empty() {
        return false;
    }
    if stem.starts_with(INTERNAL_SYMBOL_PREFIX) {
        return true;
    }
    HIDDEN_INTERNAL_MODULE_NAMES
        .iter()
        .any(|hidden| stem.eq_ignore_ascii_case(hidden))
}

/// Returns `true` when `name` is an Appendix B removed method spelling (e.g. `play`, `notes`,
/// `send`, `pan`, `lfo`, `ladder`, `zdf`, `svf`, `chop`) that must not be suggested on `.`.
#[must_use]
pub fn is_removed_method_spelling(name: &str) -> bool {
    let stem = bare_symbol_stem(name);
    if stem.is_empty() {
        return false;
    }
    crate::evaluator::constants::REMOVED_METHODS
        .iter()
        .any(|&(removed, _)| stem.eq_ignore_ascii_case(removed))
}

/// Maps a removed Appendix B constructor spelling to its canonical `PascalCase` replacement,
/// returning `Some(None)` when the spelling was replaced by a non-constructor form (e.g. method).
#[must_use]
pub fn map_removed_constructor(name: &str) -> Option<Option<&'static str>> {
    let &(_, replacement) = crate::evaluator::constants::REMOVED_CTOR_SPELLINGS
        .iter()
        .find(|&&(removed, _)| removed.eq_ignore_ascii_case(name))?;
    let ctor_len = replacement
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(replacement.len());
    let ctor = &replacement[..ctor_len];
    if ctor.starts_with(|c: char| c.is_ascii_uppercase()) && ctor.len() == replacement.len() {
        Some(Some(ctor))
    } else if matches!(name, "DrumMachine" | "Sampler" | "Oscillator" | "CvGate")
        || name.eq_ignore_ascii_case("DrumMachine")
        || name.eq_ignore_ascii_case("Sampler")
        || name.eq_ignore_ascii_case("Oscillator")
        || name.eq_ignore_ascii_case("CvGate")
    {
        Some(
            ctor.starts_with(|c: char| c.is_ascii_uppercase())
                .then_some(ctor),
        )
    } else {
        Some(None)
    }
}

/// Converts a raw module name or registry alias into its canonical user-facing `PascalCase`
/// constructor spelling, returning `None` for hidden internal modules or removed non-constructors.
#[must_use]
pub fn canonicalize_constructor_spelling(
    raw: &str,
    canonical_module: Option<&str>,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_hidden_internal_symbol(trimmed) {
        return None;
    }
    if canonical_module.is_some_and(is_hidden_internal_symbol) {
        return None;
    }
    if let Some(mapped) = map_removed_constructor(trimmed) {
        return mapped.map(ToString::to_string);
    }
    if let Some(canon) = canonical_module {
        let canon_compact: String = canon
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let raw_compact: String = trimmed
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if !canon_compact.is_empty() && raw_compact.eq_ignore_ascii_case(&canon_compact) {
            if let Some(mapped) = map_removed_constructor(canon) {
                return mapped.map(ToString::to_string);
            }
            return Some(canon.to_string());
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(&(_, pascal)) = COMPOUND_CONSTRUCTOR_SPELLINGS
        .iter()
        .find(|&&(alias, _)| alias == lower)
    {
        return Some(pascal.to_string());
    }
    let candidate = if trimmed.contains('_') {
        to_pascal_case(trimmed)
    } else if trimmed.starts_with(|c: char| c.is_ascii_uppercase()) {
        trimmed.to_string()
    } else {
        let mut chars = trimmed.chars();
        let first = chars.next()?;
        let mut s = first.to_uppercase().collect::<String>();
        s.push_str(chars.as_str());
        s
    };
    if is_hidden_internal_symbol(&candidate) {
        return None;
    }
    if let Some(mapped) = map_removed_constructor(&candidate) {
        return mapped.map(ToString::to_string);
    }
    Some(candidate)
}

fn is_horizontal_rule(line: &str) -> bool {
    let non_ws: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    non_ws.len() >= 3 && non_ws.iter().all(|&c| c == '-' || c == '*' || c == '_')
}

fn strip_heading_prefix(line: &str) -> &str {
    let trimmed = line.trim();
    let without_hashes = trimmed.trim_start_matches('#');
    if without_hashes.len() < trimmed.len()
        && (without_hashes.is_empty() || without_hashes.starts_with(char::is_whitespace))
    {
        without_hashes.trim_start()
    } else {
        trimmed
    }
}

fn strip_list_or_quote_prefix(line: &str) -> &str {
    let trimmed = line.trim_start();
    for prefix in ["> ", "- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.trim_start();
        }
    }
    trimmed
}

fn strip_inline_markdown_tokens(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut prev_was_space = true;

    let push_clean_char = |buf: &mut String, prev_space: &mut bool, ch: char| {
        if ch.is_whitespace() {
            if !*prev_space {
                buf.push(' ');
                *prev_space = true;
            }
        } else {
            buf.push(ch);
            *prev_space = false;
        }
    };

    while i < len {
        let ch = chars[i];
        // Strip backticks (`code` or ```fence```)
        if ch == '`' {
            i += 1;
            continue;
        }
        // Strip bold markers (**text** or __text__)
        if (ch == '*' || ch == '_') && i + 1 < len && chars[i + 1] == ch {
            i += 2;
            continue;
        }
        // Strip inline markdown heading markers (`# Heading`, `## Section`) after whitespace or `:`/`]`
        if ch == '#' && prev_was_space {
            let mut j = i;
            while j < len && chars[j] == '#' {
                j += 1;
            }
            if j < len && chars[j].is_whitespace() {
                i = j + 1;
                continue;
            }
        }
        // Unwrap inline markdown links `[label](url)` -> `label`
        if ch == '['
            && let Some(close_rel) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let close_idx = i + 1 + close_rel;
            if close_idx + 1 < len
                && chars[close_idx + 1] == '('
                && let Some(paren_rel) = chars[close_idx + 2..].iter().position(|&c| c == ')')
            {
                for &label_ch in &chars[i + 1..close_idx] {
                    if label_ch != '`' && label_ch != '*' {
                        push_clean_char(&mut out, &mut prev_was_space, label_ch);
                    }
                }
                i = close_idx + 2 + paren_rel + 1;
                continue;
            }
        }
        push_clean_char(&mut out, &mut prev_was_space, ch);
        i += 1;
    }

    out.trim().to_string()
}

fn strip_rust_node_parentheticals(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let prefix = &rest[..open];
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find(')') {
            let inner = after_open[..close].trim();
            let is_internal_node_type = inner.ends_with("Node")
                && !inner.contains(' ')
                && inner.starts_with(|c: char| c.is_ascii_uppercase())
                && inner.chars().all(|c| c.is_ascii_alphanumeric());
            if is_internal_node_type {
                out.push_str(prefix.trim_end());
                let suffix = &after_open[close + 1..];
                if !out.is_empty() && suffix.starts_with(' ') {
                    out.push(' ');
                }
                rest = suffix.trim_start();
                continue;
            }
        }
        out.push_str(&rest[..=open]);
        rest = after_open;
    }
    out.push_str(rest);
    out
}

/// Extracts a clean, plain-text, single-line summary for autocomplete documentation previews.
///
/// Strips raw markdown headings (`#`), backticks (`` ` ``), emphasis (`**`, `__`), link
/// destinations, and internal `*Node` struct parentheticals.
#[must_use]
pub fn sanitize_completion_doc(raw: &str) -> String {
    let mut in_code_fence = false;
    let mut fallback_heading: Option<&str> = None;
    let mut chosen_line: Option<&str> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence || trimmed.is_empty() || is_horizontal_rule(trimmed) {
            continue;
        }
        // Handle inline prefixed descriptions like `[Effect] # Reverb Module\n\nSummary...`
        if let Some(hash_idx) = trimmed.find("# ") {
            let before = trimmed[..hash_idx].trim();
            if before.is_empty() {
                if fallback_heading.is_none() {
                    fallback_heading = Some(strip_heading_prefix(trimmed));
                }
                continue;
            }
            if before.starts_with('[') && before.ends_with(']') {
                // Capture subsequent body line prefixed with the category tag if present.
                let body = raw.lines().skip(1).map(str::trim).find(|l| {
                    !l.is_empty()
                        && !l.starts_with('#')
                        && !l.starts_with("```")
                        && !is_horizontal_rule(l)
                });
                let merged = match body {
                    Some(summary) => alloc::format!("{before} {summary}"),
                    None => {
                        alloc::format!("{before} {}", strip_heading_prefix(&trimmed[hash_idx..]))
                    }
                };
                return finalize_summary(&merged);
            }
        }
        if trimmed.starts_with('#') {
            if fallback_heading.is_none() {
                fallback_heading = Some(strip_heading_prefix(trimmed));
            }
            continue;
        }
        chosen_line = Some(strip_list_or_quote_prefix(trimmed));
        break;
    }

    let selected = chosen_line.or(fallback_heading).unwrap_or("");
    finalize_summary(selected)
}

/// Maximum character count for a single-line completion preview summary.
const MAX_COMPLETION_SUMMARY_CHARS: usize = 160;

fn finalize_summary(line: &str) -> String {
    let stripped = strip_inline_markdown_tokens(line);
    let cleaned = strip_rust_node_parentheticals(&stripped);
    // Truncate long multi-sentence paragraphs at the first sentence boundary for crisp previews.
    let first_sentence = match cleaned.find(". ") {
        Some(idx) if idx >= 18 => &cleaned[..=idx],
        _ => cleaned.as_str(),
    };
    if first_sentence.chars().count() <= MAX_COMPLETION_SUMMARY_CHARS {
        return first_sentence.trim().to_string();
    }
    let truncated: String = first_sentence
        .chars()
        .take(MAX_COMPLETION_SUMMARY_CHARS)
        .collect();
    truncated.trim_end().to_string()
}

/// Sanitizes `item.detail` in place so no raw markdown reaches any autocomplete client.
#[must_use]
pub fn sanitize_completion_item(mut item: CompletionItem) -> CompletionItem {
    if let Some(detail) = item.detail.take() {
        let cleaned = sanitize_completion_doc(&detail);
        item.detail = (!cleaned.is_empty()).then_some(cleaned);
    }
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_frozen_track_and_dunder_symbols() {
        assert!(is_hidden_internal_symbol("FrozenTrack"));
        assert!(is_hidden_internal_symbol("frozen_track"));
        assert!(is_hidden_internal_symbol("frozentrack"));
        assert!(is_hidden_internal_symbol("__internal_bus"));
        assert!(is_hidden_internal_symbol("#__hidden_tag"));
        assert!(!is_hidden_internal_symbol("PolySynth"));
        assert!(!is_hidden_internal_symbol("BassSynth"));
    }

    #[test]
    fn canonicalizes_module_and_alias_spellings_to_pascal_case() {
        assert_eq!(
            canonicalize_constructor_spelling("basssynth", Some("Synth")).as_deref(),
            Some("BassSynth")
        );
        assert_eq!(
            canonicalize_constructor_spelling("analogmono", Some("Synth")).as_deref(),
            Some("AnalogMono")
        );
        assert_eq!(
            canonicalize_constructor_spelling("fm_synth", Some("Fm")).as_deref(),
            Some("FmSynth")
        );
        assert_eq!(
            canonicalize_constructor_spelling("poly_synth", Some("PolySynth")).as_deref(),
            Some("PolySynth")
        );
        assert_eq!(
            canonicalize_constructor_spelling("DrumMachine", Some("DrumMachine")).as_deref(),
            Some("Drum")
        );
        assert_eq!(
            canonicalize_constructor_spelling("FrozenTrack", Some("FrozenTrack")),
            None
        );
    }

    #[test]
    fn strips_markdown_headings_backticks_and_bold_from_docs() {
        let raw = r#"# Poly Synth Module

The **Poly Synth** (`PolySynthNode`) provides **22 patches** (`Saw`, `Sine`). Second sentence."#;
        let cleaned = sanitize_completion_doc(raw);
        assert!(!cleaned.contains('#'), "unexpected #: {cleaned}");
        assert!(!cleaned.contains('`'), "unexpected backtick: {cleaned}");
        assert!(!cleaned.contains("**"), "unexpected bold: {cleaned}");
        assert!(
            !cleaned.contains("PolySynthNode"),
            "unexpected internal struct: {cleaned}"
        );
        assert!(cleaned.contains("Poly Synth"), "missing summary: {cleaned}");
    }
}
