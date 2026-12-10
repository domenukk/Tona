//! Bi-Directional Piano Roll, Velocity & Probability Surgical Mutator (`VS.1.2`).
//!
//! Extracts melodic sequences (`.play([...])`, `.melody([...])`, `.notes([...])`, `.degrees([...])`,
//! `.riff([...])`, `.arp([...])`, `.chords([...])`, `.stab([...])`, and bare `track [...]`) into
//! structured [`MelodicSequenceLens`] models and performs surgical byte-span edits for pitch,
//! chord clusters, ties (`-`), velocity (`@vel`), gate/duration (`:dur`), probability (`?prob`),
//! and semitone transposition.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::{
    ByteSpan, SurgicalEditResult, apply_surgical_replacement, values::format_clean_number,
};
use crate::{
    lexer::Lexer,
    theory::{is_chord_symbol, midi_to_freq, midi_to_note_name, parse_note, resolve_chord_notes},
    types::{Token, TokenType},
};

pub mod expressive;
pub mod grid_and_recording;
pub mod mutations;
pub mod polyphony;
pub use expressive::{
    ExpressionCurvePoint, ExpressionLaneKind, HumanizeOptions, LegatoOptions, PolyphonicNoteDelete,
    PolyphonicNoteInsert, PolyphonicNoteMove, PolyphonicNoteResize, StrumDirection, StrumOptions,
    apply_expression_curve_to_sequence, delete_polyphonic_notes, humanize_melodic_sequence,
    legato_melodic_sequence, move_polyphonic_notes, paste_polyphonic_notes,
    read_expression_curve_from_sequence, resize_polyphonic_notes, strum_melodic_sequence,
};
pub use grid_and_recording::{
    fix_progression_loops_in_source, record_polyphonic_midi_notes, set_melodic_grid_division,
    set_melodic_sequence_bar_count, set_step_melodic_ratchet, set_step_micro_timing_nudge,
    set_step_param_lock,
};
pub(super) use mutations::parse_melodic_steps;
pub use mutations::{append_piano_roll_step, transpose_melodic_sequence, update_piano_roll_step};
pub use polyphony::{
    MidiRecordMode, PianoRollNoteEdit, PolyphonicNoteFieldUpdate, RecordedMidiNote,
    format_polyphonic_pitch_token, format_polyphonic_step_token, remove_polyphonic_note,
    resolve_grid_division_spec, sync_polyphonic_step, update_polyphonic_note_fields,
    upsert_polyphonic_note,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SequenceCallSite {
    pub is_var_backed: bool,
    pub call_suffix_start: usize,
    pub call_suffix_end: usize,
    pub post_call_byte: usize,
}

const fn default_step_ratchet() -> u8 {
    1
}

/// A single resolved pitch inside a piano-roll step (supports both monophonic notes and polyphonic chords
/// with independent per-note velocity, duration, ratchet, micro-timing nudge, and parameter locks).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PianoRollPitch {
    /// Canonical note name (e.g. `"D3"`, `"F#4"`).
    pub note_name: String,
    /// MIDI note number (`0..=127`).
    pub midi: u8,
    /// Fundamental frequency in Hz.
    pub freq_hz: f32,
    /// Independent per-note velocity (`0.01..=1.0`) when overriding the step velocity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<f32>,
    /// Independent per-note duration in steps when overriding the step duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_steps: Option<f32>,
    /// Independent per-note ratchet subdivision (`1` = normal, `2..=8` = `*2..*8`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratchet: Option<u8>,
    /// Independent per-note micro-timing nudge in beats (positive = late, negative = early).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nudge_beats: Option<f32>,
    /// Independent per-note parameter locks, e.g. `"(cutoff: 1.8khz)"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param_locks: Option<String>,
}

impl PianoRollPitch {
    /// Creates a basic pitch inheriting step-level velocity, duration, ratchet, and nudge.
    #[must_use]
    pub const fn simple(note_name: String, midi: u8, freq_hz: f32) -> Self {
        Self {
            note_name,
            midi,
            freq_hz,
            velocity: None,
            duration_steps: None,
            ratchet: None,
            nudge_beats: None,
            param_locks: None,
        }
    }

    /// Returns this pitch's effective velocity, falling back to `step_velocity`.
    #[must_use]
    pub fn effective_velocity(&self, step_velocity: f32) -> f32 {
        self.velocity.unwrap_or(step_velocity).clamp(0.01, 1.0)
    }

    /// Returns this pitch's effective duration in steps, falling back to `step_duration`.
    #[must_use]
    pub fn effective_duration(&self, step_duration: f32) -> f32 {
        self.duration_steps
            .unwrap_or(step_duration)
            .clamp(0.125, 128.0)
    }

    /// Returns this pitch's effective ratchet count (`1..=8`), falling back to `step_ratchet`.
    #[must_use]
    pub fn effective_ratchet(&self, step_ratchet: u8) -> u8 {
        self.ratchet.unwrap_or(step_ratchet).clamp(1, 8)
    }

    /// Returns this pitch's effective micro-timing nudge in beats, falling back to `step_nudge`.
    #[must_use]
    pub fn effective_nudge(&self, step_nudge: f32) -> f32 {
        self.nudge_beats.unwrap_or(step_nudge).clamp(-0.45, 0.45)
    }
}

/// A single rhythmic step in a melodic sequence projected onto the Piano Roll & Velocity Lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PianoRollStep {
    /// 0-indexed step position within the sequence array.
    pub step_index: usize,
    /// True if this step is a rest (`.` or `_`).
    pub is_rest: bool,
    /// True if this step is a sustain tie (`~`, SPEC §5.1).
    #[serde(default)]
    pub is_tie: bool,
    /// Active pitches on this step (empty when `is_rest == true` or `is_tie == true`).
    pub pitches: Vec<PianoRollPitch>,
    /// Optional chord symbol if the step was written as a named chord (e.g. `"Cm9"`).
    pub chord_symbol: Option<String>,
    /// Normalized note velocity (`0.0..=1.0`, default `0.8`).
    pub velocity: f32,
    /// Step gate/duration multiplier in steps (default `1.0`).
    pub duration_steps: f32,
    /// Step trigger probability (`0.0..=1.0`, default `1.0`).
    pub probability: f32,
    /// Melodic ratchet repeat count (`1` = normal, `2..=8` = `*2..*8`).
    #[serde(default = "default_step_ratchet")]
    pub ratchet: u8,
    /// Off-grid micro-timing nudge in beats (positive = late, negative = early).
    #[serde(default)]
    pub nudge_beats: f32,
    /// Optional per-step parameter locks, e.g. `"(cutoff: 1.8khz, pan: -0.3)"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param_locks: Option<String>,
}

impl PianoRollStep {
    /// Creates a canonical rest step (`_`) at `step_index`.
    #[must_use]
    pub const fn rest(step_index: usize, default_vel: f32) -> Self {
        Self {
            step_index,
            is_rest: true,
            is_tie: false,
            pitches: Vec::new(),
            chord_symbol: None,
            velocity: default_vel,
            duration_steps: 1.0,
            probability: 1.0,
            ratchet: 1,
            nudge_beats: 0.0,
            param_locks: None,
        }
    }
}

/// Direct-AST projection of a melodic sequence call in `.tona` source code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MelodicSequenceLens {
    /// 0-indexed sequence index across the document.
    pub sequence_index: usize,
    /// Target instrument variable name (e.g. `"lead"`, `"bass"`, `"pad"`).
    pub instrument_id: String,
    /// Method name (e.g. `"play"`, `"melody"`, `"notes"`, `"riff"`, `"arp"`, `"chords"`).
    pub method_name: String,
    /// Enclosing section name (or `"global"` if top-level).
    pub section_name: String,
    /// Step duration in beats (default `0.25` for 16th-note steps; `1/3` for `/8t`, `1/6` for `/16t`).
    pub step_duration_beats: f64,
    /// Optional canonical grid suffix (e.g. `"/8"`, `"/32"`, `"/8t"`, `"/16t"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_suffix: Option<String>,
    /// Exact byte span of the `[...]` bracket expression in `.tona` source.
    pub array_span: ByteSpan,
    /// Full expression byte span including trailing `/8t` grid suffix or parallel `([... ] | [... ])`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression_span: Option<ByteSpan>,
    /// Ordered steps inside the sequence.
    pub steps: Vec<PianoRollStep>,
    /// Pre-parsed Rust-SSOT continuous expression/CC lane curves (`lane_key -> [(step_index, normalized_value)]`).
    #[serde(
        default,
        skip_serializing_if = "alloc::collections::BTreeMap::is_empty"
    )]
    pub expression_curves: alloc::collections::BTreeMap<String, Vec<(usize, f32)>>,
}

fn collect_step_expression_curves(
    steps: &[PianoRollStep],
) -> alloc::collections::BTreeMap<String, Vec<(usize, f32)>> {
    let has_any_locks = steps
        .iter()
        .any(|s| s.param_locks.is_some() || s.pitches.iter().any(|p| p.param_locks.is_some()));
    if !has_any_locks {
        return alloc::collections::BTreeMap::new();
    }
    let mut map = alloc::collections::BTreeMap::new();
    for lane in ExpressionLaneKind::ALL_LOCK_LANES {
        let pts = expressive::read_expression_curve_from_steps(steps, lane);
        if !pts.is_empty() {
            map.insert(String::from(lane.param_lock_key()), pts);
        }
    }
    map
}

const MELODIC_METHODS: &[&str] = &[
    "play",
    "melody",
    "notes",
    "degrees",
    "riff",
    "arp",
    "chords",
    "stab",
    "line",
    "progression",
    "play_chords",
];

fn is_melodic_method(name: &str) -> bool {
    MELODIC_METHODS.iter().any(|m| m.eq_ignore_ascii_case(name))
}

fn is_bare_track_ident(tok: &Token) -> bool {
    if tok.token_type != TokenType::Ident {
        return false;
    }
    let lower = tok.value.to_ascii_lowercase();
    !crate::lexer::constants::GLOBAL_SETTING_KEYWORDS
        .iter()
        .any(|k| k.eq_ignore_ascii_case(&lower))
        && !crate::lexer::constants::SECTION_KEYWORDS
            .iter()
            .any(|k| k.eq_ignore_ascii_case(&lower))
        && !matches!(
            lower.as_str(),
            "let"
                | "const"
                | "synth"
                | "effect"
                | "filter"
                | "sample"
                | "mod"
                | "plugin"
                | "fn"
                | "arrange"
        )
}

pub(crate) fn format_midi_for_key(midi: u8, root: &str, scale: &str) -> String {
    const FLAT_NAMES: [&str; 12] = [
        "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
    ];
    let root_pitch_class = root
        .trim()
        .trim_end_matches(|c: char| c.is_ascii_digit() || c == '-');
    let is_flat_root = root_pitch_class.ends_with('b') || matches!(root_pitch_class, "F");
    let is_minor_family = matches!(
        scale
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str(),
        "minor"
            | "dorian"
            | "phrygian"
            | "locrian"
            | "harmonic_minor"
            | "melodic_minor"
            | "pentatonic_minor"
            | "blues"
    );
    if is_flat_root || (is_minor_family && matches!(root_pitch_class, "C" | "D" | "F" | "G")) {
        format!(
            "{}{}",
            FLAT_NAMES[(midi % 12) as usize],
            (i32::from(midi) / 12) - 1
        )
    } else {
        midi_to_note_name(f64::from(midi))
    }
}

/// Computes dynamic scale-locked and chromatic 12-TET pitch rows (ordered highest to lowest MIDI).
#[must_use]
pub fn compute_piano_roll_pitch_rows(
    root: &str,
    scale: &str,
) -> (Vec<PianoRollPitch>, Vec<PianoRollPitch>) {
    let mut scale_pitches: Vec<PianoRollPitch> =
        crate::theory::get_scale_notes(root, scale, -1, 96)
            .into_iter()
            .filter_map(|m| {
                let midi = m.round() as i32;
                (12..=108).contains(&midi).then(|| {
                    let u = midi as u8;
                    PianoRollPitch::simple(
                        format_midi_for_key(u, root, scale),
                        u,
                        midi_to_freq(f64::from(u)) as f32,
                    )
                })
            })
            .collect();
    scale_pitches.sort_by_key(|a| core::cmp::Reverse(a.midi));
    scale_pitches.dedup_by_key(|p| p.midi);
    let chromatic_pitches: Vec<PianoRollPitch> = (12u8..=108u8)
        .rev()
        .map(|midi| {
            PianoRollPitch::simple(
                format_midi_for_key(midi, root, scale),
                midi,
                midi_to_freq(f64::from(midi)) as f32,
            )
        })
        .collect();
    (scale_pitches, chromatic_pitches)
}

/// Extracts the active `(root, scale)` directives from a token stream (defaulting to `("C3", "minor")`).
#[must_use]
pub fn extract_script_root_and_scale(tokens: &[Token]) -> (String, String) {
    let (mut root, mut scale, mut i) = ("C3".to_string(), "minor".to_string(), 0usize);
    while i < tokens.len() {
        let tok = &tokens[i];
        let mut val_idx = i + 1;
        if tokens
            .get(val_idx)
            .is_some_and(|t| matches!(t.token_type, TokenType::Colon | TokenType::Assign))
        {
            val_idx += 1;
        }
        if (tok.token_type == TokenType::Root || tok.value.eq_ignore_ascii_case("root"))
            && let Some(v_tok) = tokens.get(val_idx)
            && parse_note(&v_tok.value).is_some()
        {
            root = v_tok.value.to_string();
        } else if (tok.token_type == TokenType::Scale || tok.value.eq_ignore_ascii_case("scale"))
            && let Some(v_tok) = tokens.get(val_idx)
            && matches!(
                v_tok.token_type,
                TokenType::SymbolTag | TokenType::Ident | TokenType::String
            )
        {
            scale = v_tok.value.trim_start_matches('#').to_string();
        }
        i += 1;
    }
    (root, scale)
}

/// Extracts all melodic sequence calls from `.tona` source and token stream.
#[must_use]
pub fn extract_melodic_sequences(
    source: &str,
    tokens: &[Token],
    root: &str,
    scale: &str,
) -> Vec<MelodicSequenceLens> {
    extract_melodic_sequences_with_base(source, tokens, root, scale, 0)
}

/// Extracts melodic sequence calls using `base_sequence_index` for incremental tail slicing (`M40.8`).
#[must_use]
pub(crate) fn extract_melodic_sequences_with_base(
    source: &str,
    tokens: &[Token],
    root: &str,
    scale: &str,
    base_sequence_index: usize,
) -> Vec<MelodicSequenceLens> {
    let mut seqs: Vec<MelodicSequenceLens> =
        extract_melodic_sequences_with_sites(source, tokens, root, scale)
            .into_iter()
            .map(|(mut seq, _)| {
                seq.sequence_index += base_sequence_index;
                seq
            })
            .collect();
    for seq in &mut seqs {
        let has_locks = seq
            .steps
            .iter()
            .any(|s| s.param_locks.is_some() || s.pitches.iter().any(|p| p.param_locks.is_some()));
        if has_locks && seq.expression_curves.is_empty() {
            for lane in ExpressionLaneKind::ALL_LOCK_LANES {
                match read_expression_curve_from_sequence(source, seq.sequence_index, lane) {
                    Ok(pts) if !pts.is_empty() => {
                        seq.expression_curves
                            .insert(String::from(lane.param_lock_key()), pts);
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::trace!(seq_index = seq.sequence_index, error = %err, "Failed reading expression curve");
                    }
                }
            }
        }
    }
    seqs
}

pub(super) fn extract_melodic_sequences_with_sites(
    source: &str,
    tokens: &[Token],
    root: &str,
    scale: &str,
) -> Vec<(MelodicSequenceLens, SequenceCallSite)> {
    let (_, instruments) = super::arrangement_and_fx::extract_sections_and_routing(source, tokens);
    let declared_melodic_tracks: alloc::collections::BTreeSet<String> = instruments
        .iter()
        .filter(|inst| {
            let m = inst
                .module_type
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .collect::<String>();
            !matches!(
                m.as_str(),
                "drum"
                    | "drummachine"
                    | "drumrack"
                    | "drumsynth"
                    | "kicksynth"
                    | "snaresynth"
                    | "hihatsynth"
                    | "clapsynth"
                    | "sampler"
                    | "sample"
                    | "audio"
                    | "bus"
                    | "videoout"
            )
        })
        .map(|inst| inst.instrument_id.to_ascii_lowercase())
        .collect();
    let pattern_vars = super::pattern_vars::collect_pattern_var_ranges(tokens);
    let mut sequences = Vec::new();
    let mut current_section = "global".to_string();
    let mut i = 0usize;

    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.token_type == TokenType::Eof {
            break;
        }

        // Track current section name (`section #drop`, `#drop 16.bars {`, `drop(16.bars) {`)
        if tok.token_type == TokenType::Section
            || crate::lexer::constants::SECTION_NAME_KEYWORDS
                .iter()
                .any(|kw| kw.eq_ignore_ascii_case(&tok.value))
        {
            if crate::lexer::constants::SECTION_NAME_KEYWORDS
                .iter()
                .any(|kw| kw.eq_ignore_ascii_case(&tok.value))
            {
                current_section = tok.value.to_string();
            } else if let Some(name_tok) = tokens.get(i + 1)
                && matches!(
                    name_tok.token_type,
                    TokenType::String | TokenType::SymbolTag | TokenType::Ident
                )
            {
                current_section = name_tok.value.trim_start_matches('#').to_string();
            }
        } else if tok.token_type == TokenType::SymbolTag
            && tokens.get(i + 1).is_some_and(|next| {
                matches!(
                    next.token_type,
                    TokenType::LParen | TokenType::LBrace | TokenType::Number
                ) && next.start.line == tok.start.line
            })
        {
            current_section = tok.value.trim_start_matches('#').to_string();
        }

        // Match `<instrument>.<method>` followed by `(` or `[`, bare `<instrument> [...]`,
        // OR parallel polyphonic voice expression `<instrument> ([...] | [...])`.
        let candidate: Option<(String, String, usize)> = if tok.token_type == TokenType::Dot
            && i >= 1
            && let Some(method_tok) = tokens.get(i + 1)
            && is_melodic_method(&method_tok.value)
        {
            Some((
                tokens[i - 1].value.to_string(),
                method_tok.value.to_string(),
                i + 2,
            ))
        } else if is_bare_track_ident(tok)
            && (i == 0
                || !matches!(
                    tokens[i - 1].token_type,
                    TokenType::Dot | TokenType::Colon | TokenType::Assign
                ))
            && tokens.get(i + 1).is_some_and(|next| {
                next.start.line == tok.start.line
                    && (matches!(next.token_type, TokenType::LBracket | TokenType::LParen)
                        || (next.token_type == TokenType::Ident
                            && pattern_vars.contains_key(next.value.as_str())))
            })
        {
            Some((tok.value.to_string(), "play".to_string(), i + 1))
        } else {
            None
        };

        if let Some((instrument_id, method_name, bracket_search_idx)) = candidate {
            // 1. Check parallel polyphonic voice expression `track ([...] | [...])`
            if let Some((layer_ranges, rparen_idx)) =
                polyphony::find_parallel_voice_layers(tokens, bracket_search_idx)
            {
                let mut layer_steps = Vec::with_capacity(layer_ranges.len());
                let mut is_melodic_any = false;
                let default_vel = extract_trailing_sequence_velocity(tokens, rparen_idx);
                for &(l_idx, r_idx) in &layer_ranges {
                    let raw_inner = &tokens[l_idx + 1..r_idx];
                    let expanded = super::pattern_vars::expand_pattern_var_tokens(
                        tokens,
                        raw_inner,
                        &pattern_vars,
                    );
                    let inner_tokens = super::pattern_vars::flatten_expanded_tokens(&expanded);
                    if should_classify_as_melodic(
                        &instrument_id,
                        &method_name,
                        &inner_tokens,
                        &declared_melodic_tracks,
                    ) {
                        is_melodic_any = true;
                        layer_steps.push(super::pattern_vars::parse_expanded_melodic_steps(
                            source,
                            &expanded,
                            root,
                            scale,
                            default_vel,
                        ));
                    }
                }
                if is_melodic_any && !layer_steps.is_empty() {
                    let steps = polyphony::merge_parallel_voice_steps(&layer_steps, default_vel);
                    if !steps.is_empty() {
                        let rparen_tok = &tokens[rparen_idx];
                        let (grid_suffix, step_duration_beats, expr_end_idx) =
                            if let Some((suf, dur, suf_end)) =
                                polyphony::parse_trailing_grid_suffix(tokens, rparen_idx + 1)
                            {
                                (Some(suf), dur, suf_end)
                            } else {
                                (None, 0.25, rparen_idx)
                            };
                        let start_tok = &tokens[bracket_search_idx];
                        let end_tok = &tokens[expr_end_idx];
                        let span = ByteSpan {
                            start_byte: start_tok.start.offset,
                            end_byte: end_tok.end.offset,
                            line: start_tok.start.line,
                            column: start_tok.start.column,
                        };
                        let site = SequenceCallSite {
                            is_var_backed: false,
                            call_suffix_start: rparen_tok.end.offset,
                            call_suffix_end: end_tok.end.offset,
                            post_call_byte: end_tok.end.offset,
                        };
                        let sequence_index = sequences.len();
                        let expression_curves = collect_step_expression_curves(&steps);
                        sequences.push((
                            MelodicSequenceLens {
                                sequence_index,
                                instrument_id,
                                method_name,
                                section_name: current_section.clone(),
                                step_duration_beats,
                                grid_suffix,
                                array_span: span.clone(),
                                expression_span: Some(span),
                                steps,
                                expression_curves,
                            },
                            site,
                        ));
                        i = expr_end_idx + 1;
                        continue;
                    }
                }
            }

            // 2. Standard single-bracket sequence `track [...]` or pattern-var `track motif` (with optional `/8`, `/8t`, `/16t`, `/32`)
            if let Some((lbracket_idx, rbracket_idx, advance_idx)) =
                find_call_bracket_range(tokens, bracket_search_idx, &pattern_vars)
            {
                let raw_inner = &tokens[lbracket_idx + 1..rbracket_idx];
                let expanded = super::pattern_vars::expand_pattern_var_tokens(
                    tokens,
                    raw_inner,
                    &pattern_vars,
                );
                let inner_tokens = super::pattern_vars::flatten_expanded_tokens(&expanded);
                if should_classify_as_melodic(
                    &instrument_id,
                    &method_name,
                    &inner_tokens,
                    &declared_melodic_tracks,
                ) {
                    let is_inline_array = advance_idx == rbracket_idx;
                    let default_vel = extract_trailing_sequence_velocity(tokens, advance_idx);
                    let steps = super::pattern_vars::parse_expanded_melodic_steps(
                        source,
                        &expanded,
                        root,
                        scale,
                        default_vel,
                    );
                    if !steps.is_empty() {
                        let advance_tok = &tokens[advance_idx];
                        // Check `/grid` after closing `)` too (e.g. `lead.play(motif)/8t`)
                        let call_anchor_idx = if tokens
                            .get(advance_idx + 1)
                            .is_some_and(|t| t.token_type == TokenType::RParen)
                            && polyphony::parse_trailing_grid_suffix(tokens, advance_idx + 2)
                                .is_some()
                        {
                            advance_idx + 1
                        } else {
                            advance_idx
                        };
                        let anchor_tok = &tokens[call_anchor_idx];
                        let (grid_suffix, step_duration_beats, expr_end_idx, call_suffix_end) =
                            if let Some((suf, dur, suf_end)) =
                                polyphony::parse_trailing_grid_suffix(tokens, call_anchor_idx + 1)
                            {
                                (Some(suf), dur, suf_end, tokens[suf_end].end.offset)
                            } else if !is_inline_array
                                && let Some((suf, dur, _)) =
                                    polyphony::parse_trailing_grid_suffix(tokens, rbracket_idx + 1)
                            {
                                (Some(suf), dur, call_anchor_idx, anchor_tok.end.offset)
                            } else {
                                (None, 0.25, call_anchor_idx, anchor_tok.end.offset)
                            };
                        let start_tok = &tokens[lbracket_idx];
                        let end_tok = &tokens[rbracket_idx];
                        let array_span = ByteSpan {
                            start_byte: start_tok.start.offset,
                            end_byte: end_tok.end.offset,
                            line: start_tok.start.line,
                            column: start_tok.start.column,
                        };
                        // NEVER span from a top-level pattern variable declaration to a section call-site suffix!
                        let expression_span = if is_inline_array
                            && call_anchor_idx == rbracket_idx
                            && expr_end_idx > rbracket_idx
                        {
                            let expr_end_tok = &tokens[expr_end_idx];
                            Some(ByteSpan {
                                start_byte: start_tok.start.offset,
                                end_byte: expr_end_tok.end.offset,
                                line: start_tok.start.line,
                                column: start_tok.start.column,
                            })
                        } else {
                            None
                        };
                        let (suffix_start, suffix_end) = if !is_inline_array
                            && call_suffix_end == anchor_tok.end.offset
                            && let Some((_, _, decl_suf_end)) =
                                polyphony::parse_trailing_grid_suffix(tokens, rbracket_idx + 1)
                        {
                            (end_tok.end.offset, tokens[decl_suf_end].end.offset)
                        } else {
                            (anchor_tok.end.offset, call_suffix_end)
                        };
                        let site = SequenceCallSite {
                            is_var_backed: !is_inline_array || call_anchor_idx != rbracket_idx,
                            call_suffix_start: suffix_start,
                            call_suffix_end: suffix_end,
                            post_call_byte: tokens[expr_end_idx]
                                .end
                                .offset
                                .max(advance_tok.end.offset),
                        };
                        let sequence_index = sequences.len();
                        let expression_curves = collect_step_expression_curves(&steps);
                        sequences.push((
                            MelodicSequenceLens {
                                sequence_index,
                                instrument_id,
                                method_name,
                                section_name: current_section.clone(),
                                step_duration_beats,
                                grid_suffix,
                                array_span,
                                expression_span,
                                steps,
                                expression_curves,
                            },
                            site,
                        ));
                        i = expr_end_idx.max(advance_idx) + 1;
                        continue;
                    }
                }
            }
        }

        i += 1;
    }

    sequences
}

fn extract_trailing_sequence_velocity(tokens: &[Token], rbracket_idx: usize) -> f32 {
    let base_line = tokens[rbracket_idx].start.line;
    let mut k = rbracket_idx + 1;
    while let Some(tok) = tokens.get(k) {
        if tok.token_type == TokenType::Eof || tok.start.line > base_line {
            break;
        }
        if tok.token_type == TokenType::At
            && let Some(num_tok) = tokens.get(k + 1)
            && let Some(val) = num_tok.num_value
        {
            let mut v = val as f32;
            if v > 1.0 && v <= 10.0 {
                v /= 10.0;
            } else if v > 10.0 {
                v /= 100.0;
            }
            return v.clamp(0.05, 1.0);
        }
        if tok.token_type == TokenType::Ident
            && matches!(tok.value.as_str(), "vel" | "vol" | "velocity")
            && tokens
                .get(k + 1)
                .is_some_and(|c| c.token_type == TokenType::Colon)
            && let Some(num_tok) = tokens.get(k + 2)
            && let Some(val) = num_tok.num_value
        {
            return (val as f32).clamp(0.05, 1.0);
        }
        k += 1;
    }
    0.8
}

fn find_call_bracket_range(
    tokens: &[Token],
    start_idx: usize,
    pattern_vars: &alloc::collections::BTreeMap<String, (usize, usize)>,
) -> Option<(usize, usize, usize)> {
    let mut idx = start_idx;
    if tokens.get(idx)?.token_type == TokenType::LParen {
        idx += 1;
    }
    let first = tokens.get(idx)?;
    if first.token_type == TokenType::Ident
        && let Some(&(var_l, var_r)) = pattern_vars.get(first.value.as_str())
    {
        return Some((var_l, var_r, idx));
    }
    if first.token_type != TokenType::LBracket {
        return None;
    }
    let lbracket = idx;
    let mut depth = 1usize;
    idx += 1;
    while idx < tokens.len() {
        match tokens[idx].token_type {
            TokenType::LBracket => depth += 1,
            TokenType::RBracket => {
                depth -= 1;
                if depth == 0 {
                    return Some((lbracket, idx, idx));
                }
            }
            TokenType::Eof => break,
            _ => {}
        }
        idx += 1;
    }
    None
}

pub(super) fn is_altered_degree_str(val: &str) -> bool {
    let t = val.trim();
    (t.starts_with('b') || t.starts_with('#'))
        && t[1..].parse::<usize>().is_ok_and(|d| (1..=14).contains(&d))
}

fn should_classify_as_melodic(
    instrument_id: &str,
    method_name: &str,
    inner_tokens: &[Token],
    declared_melodic_tracks: &alloc::collections::BTreeSet<String>,
) -> bool {
    if !method_name.eq_ignore_ascii_case("play") {
        return true;
    }
    if inner_tokens.iter().any(|t| {
        matches!(
            t.token_type,
            TokenType::Note | TokenType::RomanNum | TokenType::PipeRev
        ) || (t.token_type == TokenType::Ident
            && (parse_note(&t.value).is_some()
                || is_chord_symbol(&t.value)
                || is_altered_degree_str(&t.value)))
    }) {
        return true;
    }
    if inner_tokens
        .iter()
        .any(|t| t.token_type == TokenType::Ident && matches!(t.value.as_str(), "x" | "X" | "o"))
    {
        return false;
    }
    if declared_melodic_tracks.contains(&instrument_id.to_ascii_lowercase())
        && !inner_tokens.is_empty()
    {
        return true;
    }
    let is_drum_or_sampler = crate::theory::drum_voice_note(instrument_id).is_some()
        || matches!(
            instrument_id.to_ascii_lowercase().as_str(),
            "drums" | "drum" | "brk" | "break" | "sample" | "sampler" | "vox" | "chop"
        );
    !is_drum_or_sampler
        && inner_tokens.iter().any(|t| {
            t.token_type == TokenType::Number
                && t.num_value
                    .is_some_and(|n| (1.0..=11.0).contains(&n) && n.fract() == 0.0)
        })
        && !inner_tokens
            .iter()
            .any(|t| t.token_type == TokenType::Number && t.num_value == Some(0.0))
}

pub(super) fn merge_param_locks(existing: Option<&str>, new_locks: &str) -> String {
    let parse_pairs = |raw: &str| -> Vec<(String, String)> {
        raw.trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .split(',')
            .filter_map(|part| {
                let (k, v) = part.split_once(':')?;
                let (kt, vt) = (k.trim(), v.trim());
                (!kt.is_empty() && !vt.is_empty()).then(|| (kt.to_string(), vt.to_string()))
            })
            .collect()
    };
    let mut pairs = existing.map_or_else(Vec::new, parse_pairs);
    for (nk, nv) in parse_pairs(new_locks) {
        if let Some(pos) = pairs.iter().position(|(k, _)| k.eq_ignore_ascii_case(&nk)) {
            pairs[pos].1 = nv;
        } else {
            pairs.push((nk, nv));
        }
    }
    if pairs.is_empty() {
        return String::new();
    }
    let joined = pairs
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("({joined})")
}

pub(super) fn extract_token_modifiers(
    raw: &str,
) -> (
    String,
    Option<f32>,
    Option<f32>,
    Option<f32>,
    Option<String>,
) {
    let mut s = raw.trim().to_string();
    let mut param_locks = None;
    let mut duration = None;
    let mut velocity = None;
    let mut probability = None;

    if let Some(open) = s.find('(')
        && let Some(close) = s.rfind(')')
        && close > open
    {
        param_locks = Some(s[open..=close].to_string());
        let mut stripped = String::new();
        stripped.push_str(&s[..open]);
        stripped.push_str(&s[close + 1..]);
        s = stripped.trim().to_string();
    }

    if let Some(q_idx) = s.find('?') {
        let after = &s[q_idx + 1..];
        let cond_end = after
            .find(['@', ':', '*', '(', ' ', '\t'])
            .unwrap_or(after.len());
        let cond_tok = &after[..cond_end];
        let end_idx = q_idx + 1 + cond_end;
        let clean_num = cond_tok.trim_end_matches('%');
        let is_plain_prob =
            !clean_num.is_empty() && clean_num.chars().all(|c| c.is_ascii_digit() || c == '.');
        if is_plain_prob && let Some(mut val) = parse_finite_step_f32(clean_num) {
            if cond_tok.ends_with('%') || val > 1.0 {
                val /= 100.0;
            }
            probability = Some(val.clamp(0.0, 1.0));
        }
        let mut stripped = String::new();
        stripped.push_str(&s[..q_idx]);
        stripped.push_str(&s[end_idx..]);
        s = stripped.trim().to_string();
    }

    if let Some(at_idx) = s.find('@') {
        let after = &s[at_idx + 1..];
        let num_str: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '%')
            .collect();
        let end_idx = at_idx + 1 + num_str.len();
        let clean_num = num_str.trim_end_matches('%');
        if let Some(mut val) = parse_finite_step_f32(clean_num) {
            if num_str.ends_with('%') || val > 10.0 {
                val /= 100.0;
            } else if val > 1.0 && val <= 10.0 {
                val /= 10.0;
            }
            velocity = Some(val.clamp(0.01, 1.0));
        }
        let mut stripped = String::new();
        stripped.push_str(&s[..at_idx]);
        stripped.push_str(&s[end_idx..]);
        s = stripped.trim().to_string();
    }

    if let Some(colon_idx) = s.find(':') {
        let after = &s[colon_idx + 1..];
        let num_str: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let mut end_idx = colon_idx + 1 + num_str.len();
        let rem = s[end_idx..].trim_start_matches('.');
        let unit_str: String = rem.chars().take_while(char::is_ascii_alphabetic).collect();
        let unit_mult = match unit_str.to_ascii_lowercase().as_str() {
            "bar" | "bars" => {
                end_idx = s.len() - rem[unit_str.len()..].len();
                16.0
            }
            "beat" | "beats" => {
                end_idx = s.len() - rem[unit_str.len()..].len();
                4.0
            }
            _ => 1.0,
        };
        if let Some(val) = parse_finite_step_f32(&num_str) {
            duration = Some((val * unit_mult).clamp(0.125, 128.0));
        }
        s = format!("{}{}", &s[..colon_idx], &s[end_idx..])
            .trim()
            .to_string();
    }

    (s, duration, velocity, probability, param_locks)
}

fn parse_finite_step_f32(raw: &str) -> Option<f32> {
    match raw.parse::<f32>() {
        Ok(val) if val.is_finite() => Some(val),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(raw, error = %err, "Ignoring non-numeric piano roll step modifier");
            None
        }
    }
}

#[must_use]
pub(super) fn is_ordinal_unit(unit: &str) -> bool {
    matches!(
        unit.to_ascii_lowercase().as_str(),
        "st" | "nd" | "rd" | "th"
    )
}

#[must_use]
pub(super) fn parse_hat_suffix(tokens: &[Token], idx: usize) -> Option<(String, usize)> {
    let next = tokens.get(idx + 1)?;
    if matches!(next.token_type, TokenType::Minus | TokenType::Plus)
        && let Some(num) = tokens
            .get(idx + 2)
            .filter(|t| t.token_type == TokenType::Number || t.num_value.is_some())
    {
        return Some((format!("^{}{}", next.value, num.value), 3));
    }
    if next.token_type == TokenType::Number || next.num_value.is_some() {
        return Some((format!("^{}", next.value), 2));
    }
    None
}

fn parse_ascii_u8(digits: &str) -> Option<u8> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc = 0u8;
    for b in digits.bytes() {
        acc = acc.checked_mul(10)?.checked_add(b - b'0')?;
    }
    Some(acc)
}

#[must_use]
pub(super) fn extract_ratchet_from_raw_token(raw: &str) -> (String, Option<u8>) {
    if let Some(star_idx) = raw.rfind('*') {
        let after = &raw[star_idx + 1..];
        let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
        if let Some(val) = parse_ascii_u8(&digits) {
            let rest = &after[digits.len()..];
            let stripped = format!("{}{rest}", &raw[..star_idx]);
            return (stripped.trim().to_string(), Some(val.clamp(1, 8)));
        }
    }
    (raw.to_string(), None)
}

#[cfg(test)]
mod empty_melodic_clip_tests {
    use crate::lens::extract_document_lens;

    #[test]
    fn empty_all_rest_synth_clip_stays_in_melodic_sequences_not_drum_patterns() {
        let src = "\
bpm: 124
root: A2
scale: #minor

kick = Drum(#kick)
bass = PolySynth(waveform: #saw, cutoff: 260hz)
chords = PolySynth(waveform: #tine)

#loop 4bars {
    kick [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    bass [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    chords [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
";
        let lens = extract_document_lens(src);
        let mel_ids: Vec<&str> = lens
            .melodic_sequences
            .iter()
            .map(|s| s.instrument_id.as_str())
            .collect();
        assert_eq!(mel_ids, vec!["bass", "chords"]);
        assert_eq!(lens.melodic_sequences[0].steps.len(), 16);
        assert!(lens.melodic_sequences[0].steps.iter().all(|s| s.is_rest));

        let drum_ids: Vec<&str> = lens
            .drum_patterns
            .iter()
            .map(|d| d.instrument_id.as_str())
            .collect();
        assert_eq!(drum_ids, vec!["kick"]);

        let edited = super::upsert_polyphonic_note(
            src,
            0,
            0,
            super::PianoRollNoteEdit {
                note_name: super::String::from("A2"),
                velocity: Some(0.8),
                duration_steps: Some(2.0),
                ratchet: None,
                nudge_beats: None,
                param_locks: None,
            },
        )
        .expect("upserting note into empty all-rest synth clip should succeed");
        let after = extract_document_lens(&edited.new_source);
        assert!(!after.melodic_sequences[0].steps[0].is_rest);
        assert_eq!(after.melodic_sequences[0].steps[0].pitches[0].midi, 45);

        // Multi-chord progression inside a 4-bar section must emit `* 4` so SPEC §5.3 compiles cleanly!
        let mut chord_src = edited.new_source;
        for (step_idx, notes) in [(0usize, ["A3", "C4", "E4"]), (8usize, ["G3", "B3", "D4"])] {
            for n in notes {
                chord_src = super::upsert_polyphonic_note(
                    &chord_src,
                    1,
                    step_idx,
                    super::PianoRollNoteEdit {
                        note_name: super::String::from(n),
                        velocity: Some(0.8),
                        duration_steps: Some(1.0),
                        ratchet: None,
                        nudge_beats: None,
                        param_locks: None,
                    },
                )
                .expect("upserting chord note should succeed")
                .new_source;
            }
        }
        assert!(
            chord_src.contains("* 4"),
            "Expected `* 4` section repeat multiplier on multi-chord 1-bar grid:\n{chord_src}"
        );
        let compiled = crate::compile(&chord_src);
        assert!(
            compiled.diagnostics.is_empty(),
            "Expected zero diagnostics after Piano Roll chord edits, got: {:?}",
            compiled.diagnostics
        );

        // `mutations::update_piano_roll_step` must also attach `* 4` on multi-chord 1-bar grids!
        let step_chord_1 = super::update_piano_roll_step(
            src,
            1,
            0,
            alloc::vec![super::String::from("Am9")],
            0.8,
            1.0,
            1.0,
        )
        .expect("step 0 Am9 should succeed");
        let step_chord_2 = super::update_piano_roll_step(
            &step_chord_1.new_source,
            1,
            8,
            alloc::vec![super::String::from("Gmaj7")],
            0.8,
            1.0,
            1.0,
        )
        .expect("step 8 Gmaj7 should succeed");
        assert!(
            step_chord_2.new_source.contains("* 4"),
            "Expected `* 4` from update_piano_roll_step:\n{}",
            step_chord_2.new_source
        );
        assert!(
            step_chord_2.diagnostics.is_empty(),
            "Expected zero diagnostics from update_piano_roll_step, got: {:?}",
            step_chord_2.diagnostics
        );
    }
}
