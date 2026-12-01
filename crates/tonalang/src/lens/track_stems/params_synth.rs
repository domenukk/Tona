//! Surgical Step-Lock, Oscillator Waveform, and XY Morph Mutators for Track Stems.

use alloc::{format, string::String, vec::Vec};

use super::{
    StatementMergeKey, extract_document_lens,
    params::{
        format_hz, format_ms, format_plain, unwrap_surgical_or_source, upsert_track_method_line,
    },
    parse_scoped_statements_and_sections,
};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    lens::device_args::{ArgValue, set_device_arg},
    lexer::Lexer,
    types::{Token, TokenType},
};

/// Surgically formats and applies a per-step parameter lock (`cutoff`, `pan`, `bend`, ...) to a
/// piano roll step.
///
/// Returns `source` unchanged when `seq_index` / `step_index` is out of bounds or the target step
/// is a rest (`_`), sustain tie (`~`), or has no active pitches. Preserves all chord pitches,
/// ratchets, pitch glides, and existing sibling parameter locks.
#[must_use]
pub fn set_piano_roll_step_lock_in_source(
    source: &str,
    seq_index: usize,
    step_index: usize,
    param_name: &str,
    value: f64,
) -> String {
    if !value.is_finite() {
        return String::from(source);
    }
    let lens = extract_document_lens(source);
    let Some(seq) = lens.melodic_sequences.get(seq_index) else {
        return String::from(source);
    };
    let Some(step) = seq.steps.get(step_index) else {
        return String::from(source);
    };
    if step.is_rest || step.is_tie || step.pitches.is_empty() {
        return String::from(source);
    }
    let norm = param_name.trim().to_ascii_lowercase();
    if norm.is_empty() {
        return String::from(source);
    }
    let lock_str = if norm == "cutoff" || norm == "filter" {
        let hz = if (0.0..=1.0).contains(&value) {
            20.0 * 1000.0_f64.powf(value)
        } else {
            value
        };
        format!("cutoff: {}", format_hz(hz.clamp(20.0, 20_000.0).round()))
    } else if norm == "pan" {
        format!("pan: {value:.2}")
    } else if norm.contains("bend") || norm.contains("pitch") || norm.contains("mpe") {
        format!("bend: {value:.1}")
    } else {
        format!("{norm}: {value:.2}")
    };
    unwrap_surgical_or_source(
        super::super::piano_roll::set_step_param_lock(source, seq_index, step_index, &lock_str),
        source,
    )
}

fn is_waveform_param_key(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "waveform" | "wave" | "osc" | "osc1"
    )
}

fn is_osc_positional_callee(callee: &str) -> bool {
    matches!(
        callee.trim().to_ascii_lowercase().as_str(),
        "osc" | "oscillator"
    )
}

fn is_waveform_capable_synth_callee(callee: &str) -> bool {
    let lower = callee.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "drum"
            | "drummachine"
            | "drumrack"
            | "sample"
            | "sampler"
            | "audio"
            | "granular"
            | "bus"
            | "videoout"
            | "midiout"
            | "looper"
            | "livelooper"
            | "externalinput"
            | "audioin"
            | "vst"
            | "vst3"
            | "clap"
            | "au"
    ) {
        return false;
    }
    if matches!(
        lower.as_str(),
        "polysynth"
            | "synth"
            | "saw"
            | "square"
            | "sine"
            | "triangle"
            | "pulse"
            | "supersaw"
            | "sub"
            | "subbass"
            | "bass"
            | "lead"
            | "pad"
            | "pluck"
            | "keys"
            | "arp"
            | "arpeggio"
            | "strings"
            | "atmosphere"
            | "acid"
            | "acidsynth"
            | "monosynth"
            | "wavetable"
            | "wavetablesynth"
            | "fmsynth"
            | "fm"
            | "additive"
            | "additivesynth"
            | "osc"
            | "oscillator"
    ) {
        return true;
    }
    let canonical = resolve_canonical_module(callee);
    matches!(
        canonical.as_str(),
        "PolySynth"
            | "Synth"
            | "Oscillator"
            | "Wavetable"
            | "FmSynth"
            | "Additive"
            | "AcidSynth"
            | "MonoSynth"
    )
}

fn find_matching_close(tokens: &[Token], open_idx: usize) -> Option<usize> {
    let open_ty = &tokens.get(open_idx)?.token_type;
    let close_ty = match open_ty {
        TokenType::LParen => TokenType::RParen,
        TokenType::LBrace => TokenType::RBrace,
        _ => return None,
    };
    let mut depth = 1usize;
    let mut i = open_idx + 1;
    while i < tokens.len() {
        let ty = &tokens[i].token_type;
        if ty == open_ty {
            depth += 1;
        } else if *ty == close_ty {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        } else if *ty == TokenType::Eof {
            break;
        }
        i += 1;
    }
    None
}

fn find_constructor_call(decl_tokens: &[Token]) -> Option<(String, usize, usize)> {
    let bind_pos = decl_tokens
        .iter()
        .position(|t| matches!(t.token_type, TokenType::Assign | TokenType::Colon))?;
    let mut idx = bind_pos + 1;
    while idx + 1 < decl_tokens.len() {
        let tok = &decl_tokens[idx];
        let next = &decl_tokens[idx + 1];
        if matches!(
            tok.token_type,
            TokenType::Ident | TokenType::Synth | TokenType::Sample
        ) && matches!(next.token_type, TokenType::LParen | TokenType::LBrace)
        {
            let close_idx = find_matching_close(decl_tokens, idx + 1)?;
            return Some((tok.value.to_string(), idx + 1, close_idx));
        }
        if tok.token_type == TokenType::Dot {
            break;
        }
        idx += 1;
    }
    None
}

fn find_waveform_tag_in_constructor(
    decl_tokens: &[Token],
    callee: &str,
    open_idx: usize,
    close_idx: usize,
) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut arg_index = 0usize;
    let mut at_arg_start = true;
    let mut i = open_idx + 1;
    while i < close_idx {
        let tok = &decl_tokens[i];
        match tok.token_type {
            TokenType::LParen | TokenType::LBracket | TokenType::LBrace => {
                depth += 1;
                at_arg_start = false;
            }
            TokenType::RParen | TokenType::RBracket | TokenType::RBrace => {
                depth = depth.saturating_sub(1);
                at_arg_start = false;
            }
            TokenType::Comma if depth == 0 => {
                arg_index += 1;
                at_arg_start = true;
            }
            TokenType::SymbolTag if depth == 0 && at_arg_start && arg_index == 0 => {
                let is_named = decl_tokens
                    .get(i + 1)
                    .is_some_and(|n| n.token_type == TokenType::Colon);
                if !is_named && is_osc_positional_callee(callee) {
                    return Some((tok.start.offset, tok.end.offset));
                }
                at_arg_start = false;
            }
            _ if depth == 0 => {
                if at_arg_start
                    && is_waveform_param_key(&tok.value)
                    && decl_tokens
                        .get(i + 1)
                        .is_some_and(|n| n.token_type == TokenType::Colon)
                    && let Some(val_tok) = decl_tokens.get(i + 2)
                    && val_tok.token_type == TokenType::SymbolTag
                {
                    return Some((val_tok.start.offset, val_tok.end.offset));
                }
                at_arg_start = false;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_chained_waveform_method_tag(tokens: &[Token], track_id: &str) -> Option<(usize, usize)> {
    let mut i = 0usize;
    while i + 4 < tokens.len() {
        if tokens[i].token_type == TokenType::Ident
            && tokens[i].value == track_id
            && tokens[i + 1].token_type == TokenType::Dot
            && tokens[i + 2].token_type == TokenType::Ident
            && tokens[i + 2].value.eq_ignore_ascii_case("waveform")
            && tokens[i + 3].token_type == TokenType::LParen
            && tokens[i + 4].token_type == TokenType::SymbolTag
        {
            return Some((tokens[i + 4].start.offset, tokens[i + 4].end.offset));
        }
        i += 1;
    }
    None
}

fn replace_preserving_canonical(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    replacement: String,
) -> Option<String> {
    let was_canonical = crate::formatter::format_script(source) == source;
    match super::super::apply_surgical_replacement(source, start_byte, end_byte, replacement) {
        Ok(edit)
            if !edit
                .diagnostics
                .iter()
                .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR) =>
        {
            Some(if was_canonical {
                crate::formatter::format_script(&edit.new_source)
            } else {
                edit.new_source
            })
        }
        Ok(edit) => {
            tracing::debug!(
                diagnostics = ?edit.diagnostics,
                "Waveform replacement produced compiler error; ignoring candidate"
            );
            None
        }
        Err(err) => {
            tracing::debug!(error = %err, "Waveform surgical replacement failed");
            None
        }
    }
}

/// Surgically sets the oscillator waveform tag for `track_id` in `source`.
///
/// Only mutates a `#tag` belonging to `waveform` / `wave` / `osc` / `osc1` (or positional arg 0
/// of `Osc(#tag)`), never clobbering `Drum(#kick)`, `warp: #complex`, or `filter_type: #lp24`.
/// When a synth constructor (`PolySynth`, `Synth`, `Saw`, etc.) omits `waveform:`, inserts
/// `waveform: #<wave>` cleanly into the constructor argument list.
#[must_use]
pub fn set_track_waveform_in_source(source: &str, track_id: &str, waveform: &str) -> String {
    let clean_track = track_id.trim();
    let raw_wave = waveform.trim().trim_start_matches('#');
    if clean_track.is_empty() || raw_wave.is_empty() {
        return String::from(source);
    }
    let wave_tag = format!("#{raw_wave}");
    let tokens = match Lexer::new(source).tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(track_id = clean_track, error = %err, "Lexer failed in set_track_waveform_in_source");
            return String::from(source);
        }
    };

    let (stmts, _) = parse_scoped_statements_and_sections(source);
    let decl_opt = stmts
        .iter()
        .find(|s| {
            matches!(
                &s.key,
                StatementMergeKey::Declaration {
                    section: None,
                    ident,
                } if ident == clean_track
            )
        })
        .or_else(|| {
            stmts.iter().find(|s| {
                matches!(
                    &s.key,
                    StatementMergeKey::Declaration { ident, .. } if ident == clean_track
                )
            })
        });

    if let Some(decl) = decl_opt {
        let decl_tokens: Vec<Token> = tokens
            .iter()
            .filter(|t| {
                t.token_type != TokenType::Eof
                    && t.start.offset >= decl.span.start_byte
                    && t.end.offset <= decl.span.end_byte
            })
            .cloned()
            .collect();

        if let Some((callee, open_idx, close_idx)) = find_constructor_call(&decl_tokens) {
            // 1. Overwrite existing waveform/wave/osc/osc1 kwarg or Osc(#tag) positional arg 0.
            if let Some((tag_start, tag_end)) =
                find_waveform_tag_in_constructor(&decl_tokens, &callee, open_idx, close_idx)
                && let Some(updated) =
                    replace_preserving_canonical(source, tag_start, tag_end, wave_tag.clone())
            {
                return updated;
            }

            // 2. Overwrite explicit `track.waveform(#tag)` call if present.
            if let Some((tag_start, tag_end)) =
                find_chained_waveform_method_tag(&tokens, clean_track)
                && let Some(updated) =
                    replace_preserving_canonical(source, tag_start, tag_end, wave_tag.clone())
            {
                return updated;
            }

            // 3. Non-synth constructors (`Drum`, `Sample`, `DrumRack`, etc.) are left untouched.
            if !is_waveform_capable_synth_callee(&callee) {
                return String::from(source);
            }

            // 4. Empty `Osc()` gets positional `#<wave>` or `waveform: #<wave>`.
            let open_tok = &decl_tokens[open_idx];
            let close_tok = &decl_tokens[close_idx];
            let has_inner_args = close_idx > open_idx + 1;
            if is_osc_positional_callee(&callee)
                && open_tok.token_type == TokenType::LParen
                && !has_inner_args
                && let Some(updated) = replace_preserving_canonical(
                    source,
                    open_tok.end.offset,
                    close_tok.start.offset,
                    wave_tag.clone(),
                )
            {
                return updated;
            }

            // 5. Insert `waveform: #<wave>` into the synth constructor.
            match set_device_arg(
                source,
                clean_track,
                0,
                "waveform",
                &ArgValue::Tag(String::from(raw_wave)),
            ) {
                Ok(edit) => return edit.new_source,
                Err(err) => {
                    tracing::trace!(track = %clean_track, error = %err, "Falling back to token waveform insert");
                }
            }

            let (ins_start, ins_end, ins_text) = match (&open_tok.token_type, has_inner_args) {
                (TokenType::LParen, false) => (
                    open_tok.end.offset,
                    close_tok.start.offset,
                    format!("waveform: {wave_tag}"),
                ),
                (TokenType::LBrace, false) => (
                    open_tok.end.offset,
                    close_tok.start.offset,
                    format!(" waveform: {wave_tag} "),
                ),
                _ => {
                    let first_arg = &decl_tokens[open_idx + 1];
                    (
                        first_arg.start.offset,
                        first_arg.start.offset,
                        format!("waveform: {wave_tag}, "),
                    )
                }
            };
            if let Some(updated) =
                replace_preserving_canonical(source, ins_start, ins_end, ins_text)
            {
                return updated;
            }
            return String::from(source);
        }
    }

    if let Some((tag_start, tag_end)) = find_chained_waveform_method_tag(&tokens, clean_track)
        && let Some(updated) = replace_preserving_canonical(source, tag_start, tag_end, wave_tag)
    {
        return updated;
    }

    String::from(source)
}

/// Surgically updates or appends `<track_id>.morph_xy(x: <x>, y: <y>, return: <return_ms>.ms)`.
#[must_use]
pub fn commit_xy_morph_pad_in_source(
    source: &str,
    track_id: &str,
    x: f64,
    y: f64,
    return_ms: u32,
) -> String {
    let x_rounded = (x * 100.0).round() / 100.0;
    let y_rounded = (y * 100.0).round() / 100.0;
    upsert_track_method_line(
        source,
        track_id,
        "morph_xy",
        &format!(
            "x: {}, y: {}, return: {}",
            format_plain(x_rounded),
            format_plain(y_rounded),
            format_ms(f64::from(return_ms))
        ),
    )
}
