//! In-Code Touchable Value, Symbol-Tag & Note/Chord Span Extractor and Surgical Scrubber (`VS.1.1`).

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};
use serde::{Deserialize, Serialize};

use super::ByteSpan;
use crate::{
    audio_engine_bridge::{is_known_audio_module, module_registry, resolve_canonical_module},
    theory::parse_note,
    types::{Token, TokenType},
};

pub mod scrub_and_tags;
pub use scrub_and_tags::*;

/// Canonical musical scales supported across `Tona` (SPEC §1).
pub const SUPPORTED_SCALES: &[&str] = &[
    "minor",
    "major",
    "dorian",
    "phrygian",
    "lydian",
    "mixolydian",
    "locrian",
    "harmonic_minor",
    "melodic_minor",
    "phrygian_dominant",
    "hungarian_minor",
    "pentatonic_minor",
    "pentatonic_major",
    "blues",
    "whole_tone",
    "chromatic",
    "arabic",
    "japanese_inzen",
    "hirajoshi",
    "slendro",
    "pelog",
];

/// Returns all supported musical scale names as owned strings.
#[must_use]
pub fn get_supported_scales() -> Vec<String> {
    SUPPORTED_SCALES.iter().map(|&s| s.to_string()).collect()
}

#[must_use]
fn infer_drive_parameter_bounds(module_type: &str) -> (f64, f64, f64, String, bool) {
    const VIBE_FILTER_DRIVE_MIN: f64 = 0.0;
    const VIBE_FILTER_DRIVE_MAX: f64 = 10.0;
    const VIBE_FILTER_DRIVE_DEFAULT: f64 = 0.0;
    const MIN_REGISTRY_SPAN_EPS: f32 = 1.0e-6;

    let canonical = resolve_canonical_module(module_type);
    if !canonical.is_empty()
        && canonical != crate::types::constants::MODULE_LADDER_FILTER
        && !crate::evaluator::routing_graph::is_generator_module(&canonical)
        && let Some(def) = module_registry().get_parameter_definition(&canonical, "drive")
        && def.name.eq_ignore_ascii_case("drive")
        && (def.max - def.min).abs() > MIN_REGISTRY_SPAN_EPS
    {
        return (
            f64::from(def.min),
            f64::from(def.max),
            f64::from(def.default),
            def.unit.to_ascii_lowercase(),
            false,
        );
    }
    (
        VIBE_FILTER_DRIVE_MIN,
        VIBE_FILTER_DRIVE_MAX,
        VIBE_FILTER_DRIVE_DEFAULT,
        String::new(),
        false,
    )
}

/// Infers physical parameter bounds `(min, max, default, unit, is_logarithmic)` for any parameter.
#[must_use]
pub fn infer_parameter_bounds(
    module_type: &str,
    param_name: &str,
    explicit_unit: Option<&str>,
) -> (f64, f64, f64, String, bool) {
    let p = param_name.to_ascii_lowercase();
    let unit = explicit_unit.unwrap_or("").to_ascii_lowercase();

    if unit == "hz" && (p == "rate" || p.ends_with("_rate")) {
        return (0.05, 20.0, 1.0, unit, false);
    }
    if matches!(p.as_str(), "drive" | "drv") {
        return infer_drive_parameter_bounds(module_type);
    }
    if unit == "hz"
        || p.contains("cutoff")
        || p.contains("freq")
        || p.contains("crossover")
        || matches!(p.as_str(), "brightness" | "sc_hpf" | "sidechain_hpf")
    {
        return (20.0, 20000.0, 1000.0, "hz".to_string(), true);
    }
    if unit == "db"
        || p.ends_with("_thresh")
        || p.ends_with("_db")
        || matches!(p.as_str(), "threshold" | "ceiling" | "makeup")
    {
        return (-48.0, 12.0, -6.0, "db".to_string(), false);
    }
    if unit == "ms"
        || matches!(
            p.as_str(),
            "attack" | "decay" | "release" | "time" | "pre_delay" | "haas_ms"
        )
    {
        return (1.0, 4000.0, 180.0, "ms".to_string(), true);
    }
    if unit == "bpm" || p == "bpm" {
        return (40.0, 240.0, 128.0, "bpm".to_string(), false);
    }
    if unit == "bars" || unit == "bar" {
        return (1.0, 64.0, 4.0, "bars".to_string(), false);
    }
    if unit == "beats" || unit == "beat" || p == "dur" || p == "duration" {
        return (0.25, 64.0, 4.0, "beats".to_string(), false);
    }
    if unit == "cents" || unit == "cent" || p == "detune" {
        return (-100.0, 100.0, 0.0, unit, false);
    }
    if matches!(p.as_str(), "voices" | "hits" | "steps" | "count") {
        return (1.0, 16.0, 4.0, String::new(), false);
    }
    if p == "ratio" || p.ends_with("_ratio") {
        return (1.0, 20.0, 4.0, String::new(), false);
    }
    if p == "q" || p.ends_with("_q") {
        return (0.1, 18.0, 0.707, String::new(), true);
    }
    if p == "pan" {
        return (-1.0, 1.0, 0.0, String::new(), false);
    }
    if p == "width" {
        return (0.0, 2.0, 1.0, String::new(), false);
    }
    (0.0, 1.0, 0.5, unit, false)
}

/// Classification of an interactive in-code literal span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InCodeTokenKind {
    /// Numeric literal with optional unit (`138`, `420.hz`, `0.75`, `-6.db`, `16.bars`).
    NumberUnit,
    /// Enum symbol tag (`#saw`, `#dorian`, `#punchy_dance`, `#overdrive`).
    SymbolTag,
    /// Musical pitch or chord literal (`C3`, `D#2`, `Fm9`).
    NoteChord,
}

/// Touch-friendly in-code parameter lens anchored to an exact byte span in `.tona` source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InCodeValueLens {
    /// Exact byte and line/col span in the `.tona` source text.
    pub span: ByteSpan,
    /// Token category (`NumberUnit`, `SymbolTag`, `NoteChord`).
    pub kind: InCodeTokenKind,
    /// Verbatim substring from source (`"420.hz"`, `"#saw"`, `"0.75"`).
    pub raw_text: String,
    /// Parsed numeric value when `kind == NumberUnit`.
    pub numeric_value: Option<f64>,
    /// Optional unit suffix (`"hz"`, `"khz"`, `"ms"`, `"s"`, `"bars"`, `"beats"`, `"db"`).
    pub unit: Option<String>,
    /// Owning instrument, effect node, or `"global"` scope.
    pub owner_id: String,
    /// Associated parameter name (`"bpm"`, `"cutoff"`, `"resonance"`, `"waveform"`, etc.).
    pub param_name: String,
    /// Minimum recommended value for touch scrubbing.
    pub min_value: f64,
    /// Maximum recommended value for touch scrubbing.
    pub max_value: f64,
    /// Step increment for fine touch scrubbing.
    pub step_value: f64,
    /// Canonical default value from `ModuleRegistry` or parameter spec.
    pub default_value: f64,
    /// Allowed `#tag` or root note options when `kind == SymbolTag` or `NoteChord`.
    pub allowed_tags: Vec<String>,
}

/// Recognized unit suffixes when written with dot notation (`420.hz`, `16.bars`).
const RECOGNIZED_UNITS: &[&str] = &[
    "hz",
    "khz",
    "ms",
    "s",
    "sec",
    "secs",
    "bar",
    "bars",
    "beat",
    "beats",
    "db",
    "cent",
    "cents",
    "st",
    "semitone",
    "semitones",
    "octave",
    "octaves",
    "midi",
];

fn is_recognized_unit(word: &str) -> bool {
    RECOGNIZED_UNITS
        .iter()
        .any(|u| u.eq_ignore_ascii_case(word))
}

fn is_global_setting_name(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "bpm"
            | "tempo"
            | "root"
            | "scale"
            | "kit"
            | "genre"
            | "swing"
            | "groove"
            | "focus"
            | "tuning"
            | "meter"
    )
}

/// Extracts all interactive in-code numeric values, `#tag` tokens, and root note literals
/// with their owning node, parameter name, and `ModuleRegistry` range metadata.
#[must_use]
pub fn extract_in_code_values(source: &str, tokens: &[Token]) -> Vec<InCodeValueLens> {
    extract_in_code_values_with_context(source, tokens, &[], &[], "global", "")
}

/// Extracts interactive [`InCodeValueLens`] entries from a token slice seeded with prefix
/// declaration/section context (`M40.8`).
#[must_use]
pub(crate) fn extract_in_code_values_with_context(
    source: &str,
    tokens: &[Token],
    initial_vars: &[(String, String)],
    prior_sections: &[String],
    initial_owner: &str,
    initial_module: &str,
) -> Vec<InCodeValueLens> {
    let mut values = Vec::new();
    let mut var_modules: HashMap<String, String> = initial_vars.iter().cloned().collect();
    let mut current_owner = initial_owner.to_string();
    let mut current_module = initial_module.to_string();
    let mut bracket_depth = 0usize;
    let mut in_mix_block = false;
    let mut mix_brace_depth = 0usize;
    let mut declared_sections: HashSet<String> = prior_sections
        .iter()
        .map(|s| s.trim_start_matches('#').to_string())
        .collect();
    for (idx, t) in tokens.iter().enumerate() {
        if t.token_type == TokenType::SymbolTag
            && ((idx >= 1 && tokens[idx - 1].token_type == TokenType::Section)
                || tokens.get(idx + 1).is_some_and(|n| {
                    matches!(
                        n.token_type,
                        TokenType::LParen | TokenType::LBrace | TokenType::Number
                    ) && n.start.line == t.start.line
                }))
        {
            declared_sections.insert(t.value.trim_start_matches('#').to_string());
        }
    }

    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        match tok.token_type {
            TokenType::Eof => break,
            TokenType::LBracket => {
                bracket_depth += 1;
                i += 1;
                continue;
            }
            TokenType::RBracket => {
                bracket_depth = bracket_depth.saturating_sub(1);
                i += 1;
                continue;
            }
            TokenType::LBrace if in_mix_block => {
                mix_brace_depth += 1;
            }
            TokenType::RBrace if in_mix_block => {
                mix_brace_depth = mix_brace_depth.saturating_sub(1);
                if mix_brace_depth == 0 {
                    in_mix_block = false;
                    current_owner = "global".to_string();
                    current_module.clear();
                }
            }
            // Track declarations: `synth lead: PolySynth`, `let bass = Saw(...)`
            TokenType::Synth
            | TokenType::Effect
            | TokenType::Filter
            | TokenType::Sample
            | TokenType::Mod
            | TokenType::Plugin
            | TokenType::Let
            | TokenType::Const => {
                if let Some(name_tok) = tokens.get(i + 1)
                    && (name_tok.token_type == TokenType::Ident
                        || name_tok.token_type == TokenType::Note)
                {
                    current_owner = name_tok.value.to_string();
                    if let Some(sep_tok) = tokens.get(i + 2)
                        && (sep_tok.token_type == TokenType::Colon
                            || sep_tok.token_type == TokenType::Assign)
                        && let Some(mod_tok) = tokens.get(i + 3)
                    {
                        let resolved = resolve_canonical_module(&mod_tok.value);
                        var_modules.insert(current_owner.clone(), resolved.clone());
                        current_module = resolved;
                    }
                }
            }
            // Bare binding declaration: `lead = Saw(...)`, `drums = Bus(...)`, `mix { ... }`, or `macro energy = 0.65`
            TokenType::Ident | TokenType::Note => {
                if tok.token_type == TokenType::Ident
                    && tok.value == "mix"
                    && tokens
                        .get(i + 1)
                        .is_some_and(|t| t.token_type == TokenType::LBrace)
                {
                    in_mix_block = true;
                    mix_brace_depth = 0;
                    current_owner = "mix".to_string();
                    current_module.clear();
                } else if in_mix_block && mix_brace_depth == 1 {
                    let is_row_start = i == 0
                        || tokens[i - 1].start.line < tok.start.line
                        || matches!(
                            tokens[i - 1].token_type,
                            TokenType::LBrace | TokenType::Semicolon | TokenType::Comma
                        );
                    if is_row_start
                        && !matches!(
                            tok.value.to_ascii_lowercase().as_str(),
                            "mute"
                                | "solo"
                                | "pan"
                                | "width"
                                | "send"
                                | "color"
                                | "gain"
                                | "level"
                                | "volume"
                        )
                    {
                        current_owner = tok.value.to_string();
                        current_module.clear();
                    }
                } else if tok.value == "macro"
                    && let Some(name_tok) = tokens.get(i + 1)
                    && name_tok.token_type == TokenType::Ident
                {
                    current_owner = name_tok.value.to_string();
                    current_module.clear();
                } else if tokens
                    .get(i + 1)
                    .is_some_and(|t| t.token_type == TokenType::Assign)
                    && (i == 0 || tokens[i - 1].token_type != TokenType::Dot)
                    && let Some(mod_tok) = tokens.get(i + 2)
                    && (is_known_audio_module(&mod_tok.value)
                        || crate::stdlib::is_stdlib_instrument_preset(&mod_tok.value)
                        || crate::audio_engine_bridge::is_bus_constructor(&mod_tok.value)
                        || crate::audio_engine_bridge::waveform_for_callee(&mod_tok.value)
                            .is_some()
                        || matches!(
                            mod_tok.value.to_ascii_lowercase().as_str(),
                            "drum"
                                | "drummachine"
                                | "saw"
                                | "pulse"
                                | "sine"
                                | "triangle"
                                | "sample"
                                | "sampler"
                                | "audio"
                                | "audioclip"
                                | "multisample"
                                | "soundfont"
                                | "sfz"
                                | "rompler"
                                | "granular"
                                | "looper"
                                | "livelooper"
                                | "synth"
                                | "polysynth"
                                | "wavetable"
                                | "tine_piano"
                                | "tinepiano"
                                | "fm"
                                | "fmsynth"
                                | "noise"
                                | "bus"
                                | "layer"
                                | "sub"
                                | "clap"
                                | "vst3"
                                | "vst"
                                | "clapplugin"
                                | "vst3plugin"
                                | "clap_plugin"
                                | "vst3_plugin"
                                | "sandboxedvst3"
                                | "sandboxed_vst3"
                                | "plugin"
                                | "external_plugin"
                                | "externalplugin"
                                | "voice"
                                | "tts"
                                | "ferris_voice"
                                | "vocal"
                                | "videoout"
                                | "video_out"
                        ))
                {
                    current_owner = tok.value.to_string();
                    let resolved = match mod_tok.value.to_ascii_lowercase().as_str() {
                        "clap" | "clapplugin" | "clap_plugin" | "clap_host" => "Clap".to_string(),
                        "vst3" | "vst" | "vst3plugin" | "vst3_plugin" | "sandboxedvst3"
                        | "sandboxed_vst3" | "plugin" | "external_plugin" | "externalplugin" => {
                            "SandboxedVst3".to_string()
                        }
                        "audio" | "audioclip" | "multisample" | "soundfont" | "sfz" | "rompler" => {
                            "Sampler".to_string()
                        }
                        "looper" | "livelooper" => "LiveLooper".to_string(),
                        _ => resolve_canonical_module(&mod_tok.value),
                    };
                    var_modules.insert(current_owner.clone(), resolved.clone());
                    current_module = resolved;
                } else if tok.token_type == TokenType::Ident
                    && tokens
                        .get(i + 1)
                        .is_some_and(|t| t.token_type == TokenType::LParen)
                    && let Some(bound_mod) = var_modules.get(tok.value.as_str()).cloned()
                {
                    current_owner = tok.value.to_string();
                    current_module = bound_mod;
                }
            }
            _ => {}
        }

        // Skip tokens inside `[...]` melodic/step arrays (handled by Piano Roll & Drum lenses)
        if bracket_depth > 0 {
            i += 1;
            continue;
        }

        // Track receiver dot method call or property access: `lead.cutoff(...)` or `lead.ladder(cutoff: 420.hz)`
        if tok.token_type == TokenType::Dot
            && i >= 1
            && let Some(method_tok) = tokens.get(i + 1)
            && !is_recognized_unit(&method_tok.value)
        {
            let prev = &tokens[i - 1];
            if prev.token_type == TokenType::Ident {
                current_owner = prev.value.to_string();
                current_module = var_modules.get(&current_owner).cloned().unwrap_or_else(|| {
                    resolve_canonical_module(strip_stage_index_suffix(&method_tok.value))
                });
            }
        }

        // Detect `root: C3` or `root F#1` note literal
        if (tok.token_type == TokenType::Note
            || (tok.token_type == TokenType::Ident && parse_note(&tok.value).is_some()))
            && i >= 1
        {
            let (owner_id, param_name) = infer_param_context(tokens, i, &current_owner);
            if param_name == "root" {
                let midi = parse_note(&tok.value).map_or(48.0, |n| n.midi);
                values.push(InCodeValueLens {
                    span: ByteSpan {
                        start_byte: tok.start.offset,
                        end_byte: tok.end.offset,
                        line: tok.start.line,
                        column: tok.start.column,
                    },
                    kind: InCodeTokenKind::NoteChord,
                    raw_text: tok.value.to_string(),
                    numeric_value: Some(midi),
                    unit: None,
                    owner_id,
                    param_name,
                    min_value: 24.0,
                    max_value: 72.0,
                    step_value: 1.0,
                    default_value: 48.0,
                    allowed_tags: [
                        "C1", "F#1", "C2", "D2", "Eb2", "F2", "F#2", "G2", "A2", "Bb2", "C3", "D3",
                        "Eb3", "F3", "F#3", "G3", "A3", "Bb3", "C4",
                    ]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                });
                i += 1;
                continue;
            }
        }

        // Detect numeric literal (with optional leading Minus/Plus and optional `.unit` suffix)
        let is_signed_number = matches!(tok.token_type, TokenType::Minus | TokenType::Plus)
            && tokens
                .get(i + 1)
                .is_some_and(|next| next.token_type == TokenType::Number)
            && (i == 0
                || in_mix_block
                || matches!(
                    tokens[i - 1].token_type,
                    TokenType::Colon
                        | TokenType::Assign
                        | TokenType::LParen
                        | TokenType::Comma
                        | TokenType::LBrace
                        | TokenType::LBracket
                        | TokenType::Arrow
                ));

        if is_signed_number || tok.token_type == TokenType::Number {
            let sign = if tok.token_type == TokenType::Minus {
                -1.0
            } else {
                1.0
            };
            let num_idx = if is_signed_number { i + 1 } else { i };
            let num_tok = &tokens[num_idx];

            // Skip division denominators (`/4` in `1/4.beats`) and bar-range endpoints (`1..5`)
            if (num_idx >= 1
                && matches!(
                    tokens[num_idx - 1].token_type,
                    TokenType::Slash | TokenType::DotDot
                ))
                || tokens
                    .get(num_idx + 1)
                    .is_some_and(|t| matches!(t.token_type, TokenType::Slash | TokenType::DotDot))
            {
                i = num_idx + 1;
                continue;
            }

            if let Some(raw_num) = num_tok.num_value {
                let value = raw_num * sign;
                let (end_byte, unit, next_i) = if num_tok.unit.is_none()
                    && let Some(dot_tok) = tokens.get(num_idx + 1)
                    && dot_tok.token_type == TokenType::Dot
                    && let Some(unit_tok) = tokens.get(num_idx + 2)
                    && is_recognized_unit(&unit_tok.value)
                {
                    (
                        unit_tok.end.offset,
                        Some(unit_tok.value.to_ascii_lowercase()),
                        num_idx + 3,
                    )
                } else {
                    (
                        num_tok.end.offset,
                        num_tok.unit.as_ref().map(ToString::to_string),
                        num_idx + 1,
                    )
                };

                let start_byte = tok.start.offset;
                let raw_text = source
                    .get(start_byte..end_byte)
                    .unwrap_or(num_tok.value.as_str())
                    .to_string();

                let (mut owner_id, mut param_name) = infer_param_context(tokens, i, &current_owner);
                if in_mix_block {
                    if unit.as_deref() == Some("db")
                        && (param_name == "value"
                            || param_name.eq_ignore_ascii_case(&current_owner))
                    {
                        owner_id.clone_from(&current_owner);
                        param_name = "gain".to_string();
                    } else if matches!(
                        param_name.as_str(),
                        "pan" | "width" | "send" | "gain" | "level" | "volume"
                    ) {
                        owner_id.clone_from(&current_owner);
                    }
                }
                if param_name == "value" && unit.is_none() {
                    i = next_i;
                    continue;
                }
                let enclosing_mod_hint = infer_symbol_tag_module_hint(
                    tokens,
                    i,
                    &owner_id,
                    &var_modules,
                    &current_module,
                );
                let module_hint = enclosing_mod_hint.as_deref().unwrap_or_else(|| {
                    var_modules
                        .get(&owner_id)
                        .map_or(current_module.as_str(), String::as_str)
                });
                let (min_value, max_value, step_value, default_value) =
                    query_numeric_bounds(module_hint, &param_name, unit.as_deref(), value);

                values.push(InCodeValueLens {
                    span: ByteSpan {
                        start_byte,
                        end_byte,
                        line: tok.start.line,
                        column: tok.start.column,
                    },
                    kind: InCodeTokenKind::NumberUnit,
                    raw_text,
                    numeric_value: Some(value),
                    unit,
                    owner_id,
                    param_name,
                    min_value,
                    max_value,
                    step_value,
                    default_value,
                    allowed_tags: Vec::new(),
                });

                i = next_i;
                continue;
            }
        }

        // Detect `#tag` symbol tags (`#saw`, `#dorian`, `#punchy_dance`)
        if tok.token_type == TokenType::SymbolTag {
            // Skip 1-based inline FX stage selectors (`keys.eq#1.low_gain`)
            let tag_body = tok.value.trim_start_matches('#');
            let is_stage_selector = !tag_body.is_empty()
                && tag_body.chars().all(|c| c.is_ascii_digit())
                && tokens
                    .get(i + 1)
                    .is_some_and(|t| t.token_type == TokenType::Dot);
            if is_stage_selector {
                i += 1;
                continue;
            }
            // Skip section header tags (`section #intro` or `#intro 8.bars {`) and song section refs (`1..5 #drop`)
            let is_section_header = declared_sections.contains(tag_body)
                || (i >= 1 && tokens[i - 1].token_type == TokenType::Section)
                || (i >= 1
                    && tokens[i - 1].start.line == tok.start.line
                    && matches!(
                        tokens[i - 1].token_type,
                        TokenType::Number | TokenType::DotDot
                    ))
                || tokens.get(i + 1).is_some_and(|next| {
                    matches!(
                        next.token_type,
                        TokenType::LParen | TokenType::LBrace | TokenType::Number
                    ) && next.start.line == tok.start.line
                });
            if !is_section_header {
                let (mut owner_id, param_name) = infer_param_context(tokens, i, &current_owner);
                if in_mix_block && param_name == "color" {
                    owner_id.clone_from(&current_owner);
                }
                let tag_module_hint = infer_symbol_tag_module_hint(
                    tokens,
                    i,
                    &owner_id,
                    &var_modules,
                    &current_module,
                );
                let allowed_tags =
                    query_allowed_tags(tag_module_hint.as_deref(), &param_name, &tok.value);
                values.push(InCodeValueLens {
                    span: ByteSpan {
                        start_byte: tok.start.offset,
                        end_byte: tok.end.offset,
                        line: tok.start.line,
                        column: tok.start.column,
                    },
                    kind: InCodeTokenKind::SymbolTag,
                    raw_text: tok.value.to_string(),
                    numeric_value: None,
                    unit: None,
                    owner_id,
                    param_name,
                    min_value: 0.0,
                    max_value: 1.0,
                    step_value: 1.0,
                    default_value: 0.0,
                    allowed_tags,
                });
            }
        }

        i += 1;
    }

    values
}

#[must_use]
fn strip_stage_index_suffix(ident: &str) -> &str {
    match ident.split_once('#') {
        Some((base, idx))
            if !base.is_empty() && !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit()) =>
        {
            base
        }
        _ => ident,
    }
}

#[must_use]
fn resolve_lens_callee_module(callee: &str) -> Option<String> {
    let base = strip_stage_index_suffix(callee);
    match base.to_ascii_lowercase().as_str() {
        "clap" | "clapplugin" | "clap_plugin" | "clap_host" if base == "Clap" => {
            Some(String::from("Clap"))
        }
        "clapplugin" | "clap_plugin" | "clap_host" => Some(String::from("Clap")),
        "vst3" | "vst" | "vst3plugin" | "vst3_plugin" | "sandboxedvst3" | "sandboxed_vst3"
        | "plugin" | "external_plugin" | "externalplugin" => Some(String::from("SandboxedVst3")),
        "audio" | "audioclip" | "multisample" | "soundfont" | "sfz" | "rompler" => {
            Some(String::from("Sampler"))
        }
        "looper" | "livelooper" => Some(String::from("LiveLooper")),
        "drum" => Some(String::from("DrumMachine")),
        "arp" | "arpeggiator" => Some(String::from("Arpeggiator")),
        "pitch_lock" | "pitchlock" => Some(String::from("PitchLock")),
        _ if is_known_audio_module(base) => Some(resolve_canonical_module(base)),
        _ => None,
    }
}

fn infer_symbol_tag_module_hint(
    tokens: &[Token],
    token_idx: usize,
    owner_id: &str,
    var_modules: &HashMap<String, String>,
    fallback_module: &str,
) -> Option<String> {
    let mut scan = token_idx;
    let mut paren_depth = 0usize;
    while scan > 0 {
        scan -= 1;
        match tokens[scan].token_type {
            TokenType::RParen => paren_depth += 1,
            TokenType::LParen => {
                if paren_depth == 0 {
                    if scan >= 1 {
                        let callee = &tokens[scan - 1].value;
                        if let Some(resolved) = resolve_lens_callee_module(callee) {
                            return Some(resolved);
                        }
                        if scan >= 3 && tokens[scan - 2].token_type == TokenType::Dot {
                            let recv = tokens[scan - 3].value.as_str();
                            if let Some(m) = var_modules.get(recv) {
                                return Some(m.clone());
                            }
                        }
                    }
                    break;
                }
                paren_depth -= 1;
            }
            TokenType::LBrace | TokenType::Semicolon => break,
            _ => {}
        }
    }

    if token_idx >= 4 && tokens[token_idx - 3].token_type == TokenType::Dot {
        let mut stage_idx = token_idx - 4;
        if tokens[stage_idx].token_type == TokenType::SymbolTag
            && tokens[stage_idx]
                .value
                .trim_start_matches('#')
                .bytes()
                .all(|b| b.is_ascii_digit())
            && stage_idx >= 1
        {
            stage_idx -= 1;
        }
        let stage = tokens[stage_idx].value.as_str();
        if let Some(resolved) = resolve_lens_callee_module(stage) {
            return Some(resolved);
        }
    }

    var_modules
        .get(owner_id)
        .cloned()
        .or_else(|| (!fallback_module.is_empty()).then(|| fallback_module.to_string()))
}

fn infer_param_context(
    tokens: &[Token],
    token_idx: usize,
    fallback_owner: &str,
) -> (String, String) {
    // Case 1: Preceded by `param_name:` or `param_name =` or `owner.param_name =`
    if token_idx >= 2
        && matches!(
            tokens[token_idx - 1].token_type,
            TokenType::Colon | TokenType::Assign
        )
    {
        let key_tok = &tokens[token_idx - 2];
        let param_name = key_tok.value.to_ascii_lowercase();
        if token_idx >= 4 && tokens[token_idx - 3].token_type == TokenType::Dot {
            let mut cursor = token_idx - 4;
            while cursor >= 1 {
                if tokens[cursor].token_type == TokenType::SymbolTag
                    && tokens[cursor]
                        .value
                        .trim_start_matches('#')
                        .chars()
                        .all(|c| c.is_ascii_digit())
                    && cursor >= 1
                {
                    cursor -= 1;
                }
                if cursor >= 2 && tokens[cursor - 1].token_type == TokenType::Dot {
                    cursor -= 2;
                } else {
                    break;
                }
            }
            let recv = tokens[cursor].value.to_string();
            return (recv, param_name);
        }
        if param_name == "kit" && fallback_owner != "global" {
            return (fallback_owner.to_string(), param_name);
        }
        if is_global_setting_name(&param_name) {
            return ("global".to_string(), param_name);
        }
        return (fallback_owner.to_string(), param_name);
    }

    // Case 2: Space-separated global directive, section header, or live ramp (`bpm 142`, `#intro 4.bars`, `lead.cutoff 4.khz`)
    if token_idx >= 1 {
        let prev = &tokens[token_idx - 1];
        if prev.start.line == tokens[token_idx].start.line {
            if prev.token_type == TokenType::SymbolTag {
                return (
                    prev.value.trim_start_matches('#').to_string(),
                    "duration".to_string(),
                );
            }
            let prev_lower = prev.value.to_ascii_lowercase();
            if is_global_setting_name(&prev_lower) {
                return ("global".to_string(), prev_lower);
            }
            if matches!(prev_lower.as_str(), "pan" | "width" | "send" | "gain") {
                return (fallback_owner.to_string(), prev_lower);
            }
            if token_idx >= 3 && tokens[token_idx - 2].token_type == TokenType::Dot {
                let recv = tokens[token_idx - 3].value.to_string();
                return (recv, prev_lower);
            }
        }
    }

    // Case 3: Positional argument inside `receiver.method(val)` or `section #intro(16.bars)`
    let mut scan = token_idx;
    let mut paren_depth = 0usize;
    let mut comma_count = 0usize;
    while scan > 0 {
        scan -= 1;
        match tokens[scan].token_type {
            TokenType::RParen => paren_depth += 1,
            TokenType::Comma if paren_depth == 0 => comma_count += 1,
            TokenType::LParen => {
                if paren_depth == 0 {
                    if scan >= 1 {
                        let fn_tok = &tokens[scan - 1];
                        if fn_tok.token_type == TokenType::SymbolTag {
                            return (
                                fn_tok.value.trim_start_matches('#').to_string(),
                                "duration".to_string(),
                            );
                        }
                        let fn_name = fn_tok.value.to_ascii_lowercase();
                        let is_symbol_tag = tokens[token_idx].token_type == TokenType::SymbolTag;
                        if scan >= 3 && tokens[scan - 2].token_type == TokenType::Dot {
                            let recv = if tokens[scan - 3].token_type == TokenType::Ident {
                                tokens[scan - 3].value.to_string()
                            } else {
                                fallback_owner.to_string()
                            };
                            let resolved_param =
                                resolve_positional_call_param(&fn_name, comma_count, is_symbol_tag);
                            return (recv, resolved_param);
                        }
                        let ctor_param = if is_symbol_tag {
                            resolve_positional_call_param(&fn_name, comma_count, true)
                        } else if matches!(fn_name.as_str(), "videoout" | "video_out")
                            && comma_count == 0
                        {
                            "scene".to_string()
                        } else {
                            fn_name
                        };
                        return (fallback_owner.to_string(), ctor_param);
                    }
                    break;
                }
                paren_depth -= 1;
            }
            TokenType::LBrace | TokenType::Semicolon => break,
            _ => {}
        }
    }

    (fallback_owner.to_string(), "value".to_string())
}

#[must_use]
fn resolve_positional_call_param(fn_name: &str, comma_count: usize, is_symbol_tag: bool) -> String {
    if fn_name == "euclid" {
        return if comma_count == 0 {
            "hits".to_string()
        } else {
            "steps".to_string()
        };
    }
    if matches!(fn_name, "videoout" | "video_out") && comma_count == 0 {
        return "scene".to_string();
    }
    if is_symbol_tag && matches!(fn_name, "arp" | "arpeggiator") {
        return "mode".to_string();
    }
    if is_symbol_tag && comma_count == 0 {
        match fn_name {
            "drum" | "drummachine" | "drum_machine" => return "type".to_string(),
            "noise" => return "color".to_string(),
            "distortion" | "dist" | "distort" | "pitch_lock" | "pitchlock" => {
                return "mode".to_string();
            }
            "formant" => return "vowel".to_string(),
            "lfo" => return "shape".to_string(),
            _ => {}
        }
        if is_known_audio_module(fn_name) {
            let canonical = resolve_canonical_module(fn_name);
            match canonical.as_str() {
                "PolySynth" | "Synth" | "Oscillator" => return "waveform".to_string(),
                "Noise" => return "color".to_string(),
                "Distortion" | "PitchLock" | "Arpeggiator" => return "mode".to_string(),
                "Formant" => return "vowel".to_string(),
                "Lfo" => return "shape".to_string(),
                "DrumMachine" => return "type".to_string(),
                "VideoOut" => return "scene".to_string(),
                other
                    if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(
                        other,
                    ) =>
                {
                    return "filter_type".to_string();
                }
                _ => {}
            }
        }
    }
    if is_known_audio_module(fn_name) {
        let canonical = resolve_canonical_module(fn_name);
        if let Some(pos_p) = module_registry()
            .get_call_positional_parameters(&canonical, fn_name)
            .get(comma_count)
        {
            return pos_p.clone();
        }
    }
    fn_name.to_string()
}

#[cfg(test)]
mod tests;
