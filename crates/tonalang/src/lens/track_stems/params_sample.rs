//! Sampler Chop, Slice Step, and Spawned Instrument Mutators (`Track S.2` / `M9.7` / `M13.4`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    ScopedStatement, StatementMergeKey, extract_document_lens,
    params::{insert_top_level_declaration_before_blocks, unwrap_surgical_or_source},
    parse_scoped_statements_and_sections,
};
use crate::{
    lexer::Lexer,
    types::{Token, TokenType},
};

/// Hertz per kilohertz: canonical sources write frequencies of 1000 Hz and up in `khz` (SPEC §18.5).
const HZ_PER_KHZ: f64 = 1000.0;

/// Reads a frequency literal token (`3400hz`, `3.4khz`, bare `3400`) as Hertz.
fn number_token_hz(tok: &Token) -> Option<f64> {
    let value = match tok.value.parse::<f64>() {
        Ok(v) if v.is_finite() => v,
        Ok(_) => return None,
        Err(err) => {
            tracing::trace!(token = %tok.value, error = %err, "Frequency token failed f64 parse");
            return None;
        }
    };
    let is_khz = tok
        .unit
        .as_ref()
        .is_some_and(|unit| unit.as_str().eq_ignore_ascii_case("khz"));
    Some(if is_khz { value * HZ_PER_KHZ } else { value })
}

/// Formats a `.slice(N, ...)` method invocation for a `Sample("...")` instrument.
#[must_use]
pub fn format_sample_slice_invocation(
    slice_count: usize,
    start_ratio: f64,
    end_ratio: f64,
    pitch_semitones: f64,
) -> String {
    let mut args = alloc::vec![format!("{slice_count}")];
    if start_ratio > 0.001 || end_ratio < 0.999 {
        args.push(format!("start: {start_ratio:.2}"));
        args.push(format!("end: {end_ratio:.2}"));
    }
    if pitch_semitones.abs() >= 0.05 {
        args.push(format!("pitch: {pitch_semitones:.1}"));
    }
    format!(".slice({})", args.join(", "))
}

/// Normalizes a filter mode string into its canonical `Tona` method chain name (`"lpf"`, `"hpf"`, `"bpf"`).
#[must_use]
pub fn normalize_sample_filter_method(filter_mode: &str) -> &'static str {
    let norm = filter_mode
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase();
    match norm.as_str() {
        "hpf" | "high_pass" | "highpass" => "hpf",
        "bpf" | "band_pass" | "bandpass" => "bpf",
        _ if norm.contains("high") => "hpf",
        _ if norm.contains("band") => "bpf",
        _ => "lpf",
    }
}

/// Structured parameter payload for [`spawn_sample_chop_in_source`].
#[derive(Debug, Clone, Copy)]
pub struct SampleChopSpawnParams<'a> {
    pub instrument_id: &'a str,
    pub file_name: &'a str,
    pub slice_count: usize,
    pub start_ratio: f64,
    pub end_ratio: f64,
    pub pitch_semitones: f64,
    pub cutoff_hz: f64,
    pub resonance_q: f64,
    pub filter_mode: &'a str,
}

/// Inserts a new `Sample("...").slice(N)` declaration, resonant filter chain, and
/// slice sequence into `source` using canonical `Tona` syntax.
#[must_use]
pub fn spawn_sample_chop_in_source(source: &str, params: &SampleChopSpawnParams<'_>) -> String {
    let clean_id = if params.instrument_id.trim().is_empty() {
        "amen_chop"
    } else {
        params.instrument_id.trim()
    };
    let clean_file = if params.file_name.trim().is_empty() {
        "drum_break_120bpm.wav"
    } else {
        params.file_name.trim()
    };
    let slices = params.slice_count.clamp(1, 64);
    let slice_call = format_sample_slice_invocation(
        slices,
        params.start_ratio,
        params.end_ratio,
        params.pitch_semitones,
    );
    let filter_method = normalize_sample_filter_method(params.filter_mode);
    let filter_chain = format!(
        ".{filter_method}({:.0}hz, res: {:.2})",
        params.cutoff_hz, params.resonance_q
    );
    let decl = format!("{clean_id} = Sample(\"{clean_file}\"){slice_call}{filter_chain}");
    let s = |i: usize| i % slices;
    let pattern_line = format!(
        "{clean_id} [{} {} {} {} {}*2 {} {} {} {} {} {} {} {}*2 {} {} {}.rev]",
        s(0),
        s(1),
        s(2),
        s(3),
        s(4),
        s(5),
        s(6),
        s(7),
        s(8),
        s(9),
        s(10),
        s(11),
        s(12),
        s(13),
        s(14),
        s(15)
    );

    let (_, initial_sections) = parse_scoped_statements_and_sections(source);
    if !initial_sections.is_empty() {
        let with_decl = insert_top_level_declaration_before_blocks(source, &decl);
        let (_, sections) = parse_scoped_statements_and_sections(&with_decl);
        if let Some(first_sec) = sections.first() {
            let after_brace_byte =
                if with_decl.as_bytes().get(first_sec.body_open_brace_byte) == Some(&b'{') {
                    first_sec.body_open_brace_byte + 1
                } else {
                    first_sec.body_open_brace_byte
                };
            return unwrap_surgical_or_source(
                super::super::apply_surgical_replacement(
                    &with_decl,
                    after_brace_byte,
                    after_brace_byte,
                    format!("\n    {pattern_line}"),
                ),
                &with_decl,
            );
        }
    }
    format!(
        "{}\n\n{decl}\n{clean_id} [0 1 2 3 4*2 5 6 7]\n",
        source.trim_end()
    )
}

const fn find_matching_bracket_in_tokens(
    tokens: &[crate::types::Token],
    open_idx: usize,
) -> Option<usize> {
    let mut depth = 1usize;
    let mut idx = open_idx + 1;
    while idx < tokens.len() {
        match tokens[idx].token_type {
            TokenType::LBracket => depth += 1,
            TokenType::RBracket => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            TokenType::Eof => break,
            _ => {}
        }
        idx += 1;
    }
    None
}

fn locate_sample_chop_pattern_stmt(
    stmts: &[ScopedStatement],
    clean_id: &str,
) -> Option<ScopedStatement> {
    stmts
        .iter()
        .find(|s| match &s.key {
            StatementMergeKey::BracketPattern { target, .. } => {
                target == clean_id
                    || target
                        .strip_prefix(clean_id)
                        .is_some_and(|rest| rest.starts_with('.'))
            }
            StatementMergeKey::MethodCall { target, method, .. } => {
                target == clean_id && matches!(method.as_str(), "play" | "slice" | "chop")
            }
            _ => false,
        })
        .cloned()
}

/// Surgically replaces the step sequence inside `<instrument_id> [...]` in `source`
/// (stripping any legacy `.play` suffix so canonical `Tona` never contains `.play`).
#[must_use]
pub fn replace_sample_chop_steps_in_source(
    source: &str,
    instrument_id: &str,
    step_tokens: &[String],
) -> String {
    replace_sample_chop_steps_in_section_in_source(source, instrument_id, None, step_tokens)
}

/// Surgically replaces `<instrument_id> [...]` (or legacy `.play([...])`) inside `section_name`
/// when provided, leaving all other sections in multi-section songs intact.
#[must_use]
pub fn replace_sample_chop_steps_in_section_in_source(
    source: &str,
    instrument_id: &str,
    section_name: Option<&str>,
    step_tokens: &[String],
) -> String {
    let clean_id = if instrument_id.trim().is_empty() {
        "amen_chop"
    } else {
        instrument_id.trim()
    };
    let pattern_body = step_tokens
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    let (stmts, _) = parse_scoped_statements_and_sections(source);
    if let Some(stmt) = super::params_sample_surgical::locate_sample_chop_stmt_for_section(
        &stmts,
        clean_id,
        section_name,
    ) && let Some(slice) = source.get(stmt.span.start_byte..stmt.span.end_byte)
        && let Some(tokens) = lex_tokens_opt(slice)
        && let Some(lbracket_idx) = tokens
            .iter()
            .position(|t| t.token_type == TokenType::LBracket)
        && let Some(rbracket_idx) = find_matching_bracket_in_tokens(&tokens, lbracket_idx)
    {
        if lbracket_idx >= 3
            && tokens[lbracket_idx - 3].token_type == TokenType::Dot
            && tokens[lbracket_idx - 2].token_type == TokenType::Ident
            && tokens[lbracket_idx - 2].value == "play"
            && tokens[lbracket_idx - 1].token_type == TokenType::LParen
            && tokens
                .get(rbracket_idx + 1)
                .is_some_and(|t| t.token_type == TokenType::RParen)
        {
            let rep_start = stmt.span.start_byte + tokens[lbracket_idx - 3].start.offset;
            let rep_end = stmt.span.start_byte + tokens[rbracket_idx + 1].end.offset;
            return unwrap_surgical_or_source(
                super::super::apply_surgical_replacement(
                    source,
                    rep_start,
                    rep_end,
                    format!(" [{pattern_body}]"),
                ),
                source,
            );
        }
        if lbracket_idx >= 2
            && tokens[lbracket_idx - 2].token_type == TokenType::Dot
            && tokens[lbracket_idx - 1].token_type == TokenType::Ident
            && tokens[lbracket_idx - 1].value == "play"
        {
            let rep_start = stmt.span.start_byte + tokens[lbracket_idx - 2].start.offset;
            let rep_end = stmt.span.start_byte + tokens[rbracket_idx].end.offset;
            return unwrap_surgical_or_source(
                super::super::apply_surgical_replacement(
                    source,
                    rep_start,
                    rep_end,
                    format!(" [{pattern_body}]"),
                ),
                source,
            );
        }
        let rep_start = stmt.span.start_byte + tokens[lbracket_idx].start.offset;
        let rep_end = stmt.span.start_byte + tokens[rbracket_idx].end.offset;
        return unwrap_surgical_or_source(
            super::super::apply_surgical_replacement(
                source,
                rep_start,
                rep_end,
                format!("[{pattern_body}]"),
            ),
            source,
        );
    }

    if let Some(target_sec) = section_name
        && let Some(inserted) = super::params_sample_surgical::insert_pattern_into_named_section(
            source,
            target_sec,
            clean_id,
            &pattern_body,
        )
    {
        return inserted;
    }

    format!("{}\n{clean_id} [{pattern_body}]\n", source.trim_end())
}

struct SampleChainExtractedParams {
    sample_path: String,
    start_ratio: f64,
    end_ratio: f64,
    pitch_semitones: f64,
    cutoff_hz: f64,
    resonance_q: f64,
    filter_method: &'static str,
    fade_in_ratio: f64,
    fade_out_ratio: f64,
    has_bounds_comment: bool,
    custom_slice_count: Option<usize>,
}

fn parse_dot_dot_pair(raw: &str) -> Option<(f64, f64)> {
    let (a, b) = raw.trim().split_once("..")?;
    Some((parse_f64_opt(a.trim())?, parse_f64_opt(b.trim())?))
}

fn extract_sampler_bounds_comment_for_track(
    source: &str,
    clean_id: &str,
) -> Option<(f64, f64, f64, f64)> {
    let prefix = format!("// sampler_bounds: {clean_id}");
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            let mut loop_pair = None;
            let mut fade_pair = None;
            for tok in rest.split_whitespace() {
                if let Some(lp) = tok.strip_prefix("loop=") {
                    loop_pair = parse_dot_dot_pair(lp);
                } else if let Some(fp) = tok.strip_prefix("fade=") {
                    fade_pair = parse_dot_dot_pair(fp);
                }
            }
            if let (Some((ls, le)), Some((fi, fo))) = (loop_pair, fade_pair) {
                return Some((ls, le, fi, fo));
            }
        }
    }
    None
}

fn count_custom_slice_array_in_args(args_text: &str) -> Option<usize> {
    let first = super::params_sample_surgical::split_top_level_call_args(args_text)
        .into_iter()
        .next()?;
    let inner = first.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
    if inner.is_empty() {
        return None;
    }
    let count = inner
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|tok| parse_f64_opt(tok.trim()).is_some())
        .count();
    (count > 0).then_some(count)
}

fn extract_sample_chain_params(source: &str, clean_id: &str) -> Option<SampleChainExtractedParams> {
    let lens = extract_document_lens(source);
    let Ok(chain) = super::super::devices::extract_track_device_chain(source, clean_id) else {
        return None;
    };
    let Ok(base_tokens) = Lexer::new(&chain.base_constructor).tokenize() else {
        return None;
    };
    let is_sample_ctor = base_tokens.first().is_some_and(|t| {
        t.token_type == TokenType::Sample || matches!(t.value.as_str(), "Sample" | "Sampler")
    });
    if !is_sample_ctor {
        return None;
    }
    let sample_path = base_tokens
        .into_iter()
        .find(|t| t.token_type == TokenType::String)
        .map(|t| t.value.trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| String::from("drum_break_120bpm.wav"));

    let bounds_comment = extract_sampler_bounds_comment_for_track(source, clean_id);
    let mut start_ratio = bounds_comment.map_or(0.0_f64, |(ls, _, _, _)| ls);
    let mut end_ratio = bounds_comment.map_or(1.0_f64, |(_, le, _, _)| le);
    let mut fade_in_ratio = bounds_comment.map_or(0.0_f64, |(_, _, fi, _)| fi);
    let mut fade_out_ratio = bounds_comment.map_or(0.0_f64, |(_, _, _, fo)| fo);
    let has_bounds_comment = bounds_comment.is_some();
    let mut pitch_semitones = 0.0_f64;
    let mut custom_slice_count = None;

    for val in lens
        .in_code_values
        .iter()
        .filter(|v| v.owner_id == clean_id)
    {
        if let Some(num) = val.numeric_value {
            match val.param_name.as_str() {
                "start" | "from" | "start_ratio" => start_ratio = num,
                "end" | "to" | "end_ratio" => end_ratio = num,
                "pitch" | "transpose" | "pitch_shift" => pitch_semitones = num,
                "fade_in" | "fade_in_ratio" if val.unit.is_none() => fade_in_ratio = num,
                "fade_out" | "fade_out_ratio" if val.unit.is_none() => fade_out_ratio = num,
                _ => {}
            }
        }
    }

    let mut filter_method = "lpf";
    let mut cutoff_hz = 5200.0_f64;
    let mut resonance_q = 0.35_f64;

    if let Some(flt) = lens
        .filter_lenses
        .iter()
        .find(|f| f.track_id == clean_id && f.exists)
    {
        filter_method = normalize_sample_filter_method(&flt.filter_type);
        cutoff_hz = flt.cutoff_hz;
        resonance_q = flt.resonance;
    }

    for dev in &chain.devices {
        if matches!(
            dev.method_name.as_str(),
            "slice" | "chop" | "trim" | "window"
        ) {
            if matches!(dev.method_name.as_str(), "slice" | "chop")
                && let Some(arr_len) = count_custom_slice_array_in_args(&dev.args_text)
            {
                custom_slice_count = Some(arr_len);
            }
            if let Some(tokens) = lex_tokens_opt(&dev.args_text) {
                let mut i = 0usize;
                while i < tokens.len() {
                    if tokens[i].token_type == TokenType::Ident
                        && tokens
                            .get(i + 1)
                            .is_some_and(|t| t.token_type == TokenType::Colon)
                    {
                        let (sign, num_idx) = if tokens
                            .get(i + 2)
                            .is_some_and(|t| t.token_type == TokenType::Minus)
                        {
                            (-1.0_f64, i + 3)
                        } else {
                            (1.0_f64, i + 2)
                        };
                        if let Some(num_tok) = tokens.get(num_idx)
                            && num_tok.token_type == TokenType::Number
                            && let Some(parsed) = parse_f64_opt(&num_tok.value)
                        {
                            let v = sign * parsed;
                            match tokens[i].value.as_str() {
                                "start" | "from" | "start_ratio" => start_ratio = v,
                                "end" | "to" | "end_ratio" => end_ratio = v,
                                "pitch" | "transpose" | "pitch_shift" => pitch_semitones = v,
                                "fade_in" | "fade_in_ratio" if num_tok.unit.is_none() => {
                                    fade_in_ratio = v;
                                }
                                "fade_out" | "fade_out_ratio" if num_tok.unit.is_none() => {
                                    fade_out_ratio = v;
                                }
                                _ => {}
                            }
                        }
                    }
                    i += 1;
                }
            }
        } else if matches!(dev.method_name.as_str(), "lpf" | "hpf" | "bpf" | "filter")
            && let Some(tokens) = lex_tokens_opt(&dev.args_text)
        {
            filter_method = normalize_sample_filter_method(&dev.method_name);
            if let Some(first_num) = tokens.first().filter(|t| t.token_type == TokenType::Number)
                && let Some(parsed) = number_token_hz(first_num)
            {
                cutoff_hz = parsed;
            }
            let mut i = 0usize;
            while i < tokens.len() {
                if tokens[i].token_type == TokenType::Ident
                    && tokens
                        .get(i + 1)
                        .is_some_and(|t| t.token_type == TokenType::Colon)
                    && let Some(num_tok) = tokens.get(i + 2)
                    && num_tok.token_type == TokenType::Number
                    && let Some(parsed) = number_token_hz(num_tok)
                {
                    match tokens[i].value.as_str() {
                        "cutoff" | "freq" => cutoff_hz = parsed,
                        "q" | "resonance" | "res" => resonance_q = parsed,
                        _ => {}
                    }
                }
                i += 1;
            }
        }
    }

    Some(SampleChainExtractedParams {
        sample_path,
        start_ratio,
        end_ratio,
        pitch_semitones,
        cutoff_hz,
        resonance_q,
        filter_method,
        fade_in_ratio,
        fade_out_ratio,
        has_bounds_comment,
        custom_slice_count,
    })
}

/// Structured parameter payload for [`update_sample_chop_parameters_in_source`].
#[derive(Debug, Clone)]
pub struct SampleChopParamsUpdate<'a> {
    pub instrument_id: &'a str,
    pub sample_path: &'a str,
    pub slice_count: usize,
    pub start_ratio: f64,
    pub end_ratio: f64,
    pub pitch_semitones: f64,
    pub cutoff_hz: f64,
    pub resonance_q: f64,
    pub filter_mode: &'a str,
    pub fade_in_ratio: f64,
    pub fade_out_ratio: f64,
    pub update_bounds_comment: bool,
    pub wrapped_step_tokens: &'a [String],
}

fn lex_tokens_opt(text: &str) -> Option<Vec<crate::types::Token>> {
    match Lexer::new(text).tokenize() {
        Ok(tokens) => Some(tokens),
        Err(err) => {
            tracing::trace!(error = %err, "Sample parameter scanner skipped non-tokenizable snippet");
            None
        }
    }
}

fn parse_f64_opt(text: &str) -> Option<f64> {
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

fn parse_usize_opt(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc = 0usize;
    for b in text.bytes() {
        acc = acc.checked_mul(10)?.checked_add(usize::from(b - b'0'))?;
    }
    Some(acc)
}

fn wrap_step_token_slice_index(token: &str, slice_count: usize) -> (String, bool) {
    let trimmed = token.trim();
    let d_end = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    if d_end > 0
        && let Some(idx) = parse_usize_opt(&trimmed[..d_end])
        && idx >= slice_count
    {
        return (format!("{}{}", idx % slice_count, &trimmed[d_end..]), true);
    }
    (String::from(trimmed), false)
}

fn upsert_sampler_bounds_comment(
    source: &str,
    clean_id: &str,
    start_ratio: f64,
    end_ratio: f64,
    fade_in: f64,
    fade_out: f64,
) -> String {
    let bounds_line = format!(
        "// sampler_bounds: {clean_id} loop={start_ratio:.2}..{end_ratio:.2} fade={fade_in:.2}..{fade_out:.2}"
    );
    let prefix = format!("// sampler_bounds: {clean_id}");
    if let Some(start) = source.find(&prefix) {
        let end = source[start..]
            .find('\n')
            .map_or(source.len(), |rel| start + rel);
        return unwrap_surgical_or_source(
            super::super::apply_surgical_replacement(source, start, end, bounds_line),
            source,
        );
    }
    match super::super::devices::extract_track_device_chain(source, clean_id) {
        Ok(chain) => unwrap_surgical_or_source(
            super::super::apply_surgical_replacement(
                source,
                chain.declaration_span.start_byte,
                chain.declaration_span.start_byte,
                format!("{bounds_line}\n"),
            ),
            source,
        ),
        Err(_err) => format!("{}\n{bounds_line}\n", source.trim_end()),
    }
}

/// Surgically updates `Sample("...").slice(...)` parameters and slice wrapping in `source`.
///
/// Preserves constructor kwargs, explicit `.slice([...])` marker arrays when the slice count
/// matches, optional `// sampler_bounds:` metadata, and all downstream FX.
#[must_use]
pub fn update_sample_chop_parameters_in_source(
    source: &str,
    params: &SampleChopParamsUpdate<'_>,
) -> String {
    update_sample_chop_parameters_in_section_in_source(source, params, None, None)
}

/// Section- and normalize-aware variant of [`update_sample_chop_parameters_in_source`].
#[must_use]
pub fn update_sample_chop_parameters_in_section_in_source(
    source: &str,
    params: &SampleChopParamsUpdate<'_>,
    section_name: Option<&str>,
    normalize: Option<bool>,
) -> String {
    let clean_id = if params.instrument_id.trim().is_empty() {
        "amen_chop"
    } else {
        params.instrument_id.trim()
    };
    let new_slices = params.slice_count.clamp(1, 64);
    let new_start = params.start_ratio.clamp(0.0, 0.95);
    let new_end = params.end_ratio.clamp(new_start + 0.05, 1.0);
    let new_pitch = params.pitch_semitones.clamp(-12.0, 12.0);
    let new_cutoff = params.cutoff_hz.clamp(80.0, 18000.0);
    let new_res = params.resonance_q.clamp(0.05, 0.95);
    let new_fade_in = params.fade_in_ratio.clamp(0.0, 0.5);
    let new_fade_out = params.fade_out_ratio.clamp(0.0, 0.5);

    let mut updated = if let Some(decl) = extract_sample_chain_params(source, clean_id) {
        super::params_sample_surgical::apply_surgical_sample_chain_update(
            source,
            clean_id,
            decl.filter_method,
            params,
            normalize,
        )
        .unwrap_or_else(|| String::from(source))
    } else {
        spawn_sample_chop_in_source(
            source,
            &SampleChopSpawnParams {
                instrument_id: clean_id,
                file_name: params.sample_path,
                slice_count: new_slices,
                start_ratio: new_start,
                end_ratio: new_end,
                pitch_semitones: new_pitch,
                cutoff_hz: new_cutoff,
                resonance_q: new_res,
                filter_mode: params.filter_mode,
            },
        )
    };

    if params.wrapped_step_tokens.is_empty() {
        let (stmts, _) = parse_scoped_statements_and_sections(&updated);
        if let Some(stmt) = super::params_sample_surgical::locate_sample_chop_stmt_for_section(
            &stmts,
            clean_id,
            section_name,
        ) && let Some(slice) = updated.get(stmt.span.start_byte..stmt.span.end_byte)
            && let Some(tokens) = lex_tokens_opt(slice)
            && let Some(lbracket_idx) = tokens
                .iter()
                .position(|t| t.token_type == TokenType::LBracket)
            && let Some(rbracket_idx) = find_matching_bracket_in_tokens(&tokens, lbracket_idx)
            && let Some(inner) =
                slice.get(tokens[lbracket_idx].end.offset..tokens[rbracket_idx].start.offset)
        {
            let mut any_wrapped = false;
            let wrapped_tokens: Vec<String> = inner
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .map(|tok| {
                    let (w, changed) = wrap_step_token_slice_index(tok, new_slices);
                    if changed {
                        any_wrapped = true;
                    }
                    w
                })
                .collect();
            if any_wrapped {
                let target_sec = section_name.or(stmt.section_name.as_deref());
                updated = replace_sample_chop_steps_in_section_in_source(
                    &updated,
                    clean_id,
                    target_sec,
                    &wrapped_tokens,
                );
            }
        }
    } else {
        updated = replace_sample_chop_steps_in_section_in_source(
            &updated,
            clean_id,
            section_name,
            params.wrapped_step_tokens,
        );
    }

    if params.update_bounds_comment || new_fade_in > 0.001 || new_fade_out > 0.001 {
        updated = upsert_sampler_bounds_comment(
            &updated,
            clean_id,
            new_start,
            new_end,
            new_fade_in,
            new_fade_out,
        );
    }
    // SPEC §18 / §19.1: the studio formats what it writes (`tona_fmt(out) == out`).
    crate::formatter::tona_fmt(&updated)
}

fn build_multi_bar_slice_step_tokens(slice_count: usize) -> Vec<String> {
    const STEPS_PER_BAR: usize = 16;
    let bars = slice_count.div_ceil(STEPS_PER_BAR);
    let total_slots = if bars > 1 {
        bars * STEPS_PER_BAR
    } else {
        slice_count
    };
    let mut out = Vec::with_capacity(total_slots + bars);
    for slot in 0..total_slots {
        if slot > 0 && bars > 1 && slot % STEPS_PER_BAR == 0 {
            out.push(String::from("|"));
        }
        if slot < slice_count {
            out.push(slot.to_string());
        } else {
            out.push(String::from("_"));
        }
    }
    out
}

/// Surgically updates `<sample_var>` slice count and drum pattern steps in `source`.
///
/// Preserves custom `.slice([t0, t1, ...])` arrays and `fade_in`/`fade_out` parameters
/// while emitting `0..count` steps across `(count + 15) / 16` bars without truncating at 16.
#[must_use]
pub fn slice_sample_to_drum_pattern_in_source(
    source: &str,
    sample_var: &str,
    slice_count: usize,
) -> String {
    let target_var = if sample_var.trim().is_empty() {
        "chop"
    } else {
        sample_var.trim()
    };
    let count = slice_count.clamp(1, 64);
    let (stmts, _sections) = parse_scoped_statements_and_sections(source);
    let has_decl = stmts.iter().any(
        |s| matches!(&s.key, StatementMergeKey::Declaration { ident, .. } if ident == target_var),
    );
    if has_decl && let Some(decl) = extract_sample_chain_params(source, target_var) {
        let effective_count = decl
            .custom_slice_count
            .map_or(count, |arr_len| arr_len.clamp(1, 64));
        let slice_arg_count = if decl.custom_slice_count.is_some() {
            0
        } else {
            effective_count
        };
        let step_tokens = build_multi_bar_slice_step_tokens(effective_count);
        let mut updated = update_sample_chop_parameters_in_source(
            source,
            &SampleChopParamsUpdate {
                instrument_id: target_var,
                sample_path: &decl.sample_path,
                slice_count: slice_arg_count,
                start_ratio: decl.start_ratio,
                end_ratio: decl.end_ratio,
                pitch_semitones: decl.pitch_semitones,
                cutoff_hz: decl.cutoff_hz,
                resonance_q: decl.resonance_q,
                filter_mode: decl.filter_method,
                fade_in_ratio: decl.fade_in_ratio,
                fade_out_ratio: decl.fade_out_ratio,
                update_bounds_comment: decl.has_bounds_comment,
                wrapped_step_tokens: &step_tokens,
            },
        );
        if effective_count == 1 && decl.custom_slice_count.is_none() {
            match super::super::devices::extract_track_device_chain(&updated, target_var) {
                Ok(chain) => {
                    if let Some(slice_dev) = chain
                        .devices
                        .iter()
                        .find(|d| matches!(d.method_name.as_str(), "slice" | "chop"))
                    {
                        let patched_args =
                            if let Some((_, rest)) = slice_dev.args_text.split_once(',') {
                                format!("1, {}", rest.trim())
                            } else {
                                String::from("1")
                            };
                        match super::super::apply_surgical_replacement(
                            &updated,
                            slice_dev.span.start_byte,
                            slice_dev.span.end_byte,
                            format!(".slice({patched_args})"),
                        ) {
                            Ok(patched) => {
                                updated = crate::formatter::tona_fmt(&patched.new_source);
                            }
                            Err(err) => {
                                tracing::debug!(error = %err, "Skipped 1-slice surgical replacement");
                            }
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!(error = %err, "Skipped 1-slice device chain lookup");
                }
            }
        }
        let required_bars = effective_count.div_ceil(16);
        if required_bars > 1 {
            let bpb = super::super::extract_meter_beats_per_bar(&updated);
            let min_beats = (required_bars as f64) * bpb;
            let lens = extract_document_lens(&updated);
            if let Some(sec) = lens
                .sections
                .iter()
                .find(|s| s.active_instruments.iter().any(|id| id == target_var))
                .or_else(|| lens.sections.first())
                && sec.duration_beats + 0.01 < min_beats
            {
                match super::super::resize_section_beats(&updated, sec.section_index, min_beats) {
                    Ok(resized) => {
                        updated = crate::formatter::tona_fmt(&resized.new_source);
                    }
                    Err(err) => {
                        tracing::debug!(error = %err, "Skipped multi-bar section resize on slice");
                    }
                }
            }
        }
        return updated;
    }
    let pattern = build_multi_bar_slice_step_tokens(count).join(" ");
    let target_line = format!("{target_var} [{pattern}]");
    if let Some(stmt) = stmts.iter().rfind(|s| {
        matches!(
            &s.key,
            StatementMergeKey::MethodCall { target, method, .. }
                if target == target_var && matches!(method.as_str(), "slice" | "play")
        ) || matches!(
            &s.key,
            StatementMergeKey::BracketPattern { target, .. } if target == target_var
        )
    }) {
        let patched = unwrap_surgical_or_source(
            super::super::apply_surgical_replacement(
                source,
                stmt.span.start_byte,
                stmt.span.end_byte,
                target_line,
            ),
            source,
        );
        return if count > 16 {
            crate::formatter::tona_fmt(&patched)
        } else {
            patched
        };
    }
    let trimmed = source.trim_end_matches('\n');
    let appended = if trimmed.is_empty() {
        format!("{target_line}\n")
    } else {
        format!("{trimmed}\n{target_line}\n")
    };
    if count > 16 {
        crate::formatter::tona_fmt(&appended)
    } else {
        appended
    }
}

/// Customizes a newly spawned `Sampler` declaration with optional sample path and `.slice(N)`
/// using canonical `Sample("<path>")` / `Sampler(waveform: #saw)` paren constructor syntax.
#[must_use]
pub fn customize_spawned_sample_chop_source(
    mut res: super::super::SurgicalEditResult,
    var_name: &str,
    sample_path: Option<&str>,
    slice_count: Option<usize>,
) -> super::super::SurgicalEditResult {
    let clean_var = var_name.trim();
    let brace_decl = format!("{clean_var} = Sampler {{ waveform: #saw }}");
    let paren_decl = format!("{clean_var} = Sampler(waveform: #saw)");
    let body = sample_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || String::from("Sampler(waveform: #saw)"),
            |p| format!("Sample(\"{p}\")"),
        );
    let suffix = slice_count
        .filter(|&n| n > 0)
        .map_or_else(String::new, |n| format!(".slice({n})"));
    let custom_decl = format!("{clean_var} = {body}{suffix}");
    if res.new_source.contains(&brace_decl) {
        res.new_source = res.new_source.replacen(&brace_decl, &custom_decl, 1);
    } else if custom_decl != paren_decl {
        res.new_source = res.new_source.replacen(&paren_decl, &custom_decl, 1);
    }
    res
}

/// Structured parameter payload for [`update_video_out_stage_in_source`].
#[derive(Debug, Clone, Copy)]
pub struct VideoOutStageUpdate<'a> {
    pub var_name: &'a str,
    pub scene: &'a str,
    pub spectrum_mode: &'a str,
    pub scope_mode: &'a str,
    pub color_theme: &'a str,
    pub mirror_mode: &'a str,
    pub bloom: f64,
    pub strobe: f64,
}

/// Optional-field parameter payload for [`update_video_out_stage_partial_in_source`].
#[derive(Debug, Clone, Copy, Default)]
pub struct VideoOutStagePartialUpdate<'a> {
    pub var_name: &'a str,
    pub scene: Option<&'a str>,
    pub spectrum_mode: Option<&'a str>,
    pub scope_mode: Option<&'a str>,
    pub color_theme: Option<&'a str>,
    pub mirror_mode: Option<&'a str>,
    pub bloom: Option<f64>,
    pub strobe: Option<f64>,
}

/// Surgically updates or appends `<var_name> = VideoOut(scene: #<scene>, ...)` in `source`.
///
/// Preserves the existing `VideoOut` track's variable name and all sibling shader kwargs
/// (`kaleidoscope`, `reactivity`, `zoom`, `aberration`, etc.).
#[must_use]
pub fn update_video_out_stage_in_source(source: &str, update: &VideoOutStageUpdate<'_>) -> String {
    update_video_out_stage_partial_in_source(
        source,
        &VideoOutStagePartialUpdate {
            var_name: update.var_name,
            scene: (!update.scene.trim().is_empty()).then_some(update.scene),
            spectrum_mode: (!update.spectrum_mode.trim().is_empty())
                .then_some(update.spectrum_mode),
            scope_mode: (!update.scope_mode.trim().is_empty()).then_some(update.scope_mode),
            color_theme: (!update.color_theme.trim().is_empty()).then_some(update.color_theme),
            mirror_mode: (!update.mirror_mode.trim().is_empty()).then_some(update.mirror_mode),
            bloom: Some(update.bloom),
            strobe: Some(update.strobe),
        },
    )
}

/// Surgically updates only the explicitly supplied `Option` fields on an existing `VideoOut(...)`.
///
/// Preserves omitted `bloom`, `strobe`, modes, and sibling shader kwargs, and inserts a canonical
/// `VideoOut(...)` declaration only when none exists yet.
#[must_use]
pub fn update_video_out_stage_partial_in_source(
    source: &str,
    update: &VideoOutStagePartialUpdate<'_>,
) -> String {
    let fmt_opt_tag = |opt: Option<&str>| -> Option<String> {
        let raw = opt?.trim().trim_start_matches('#');
        (!raw.is_empty()).then(|| format!("#{raw}"))
    };
    let mut kv_updates: Vec<(&str, String)> = Vec::new();
    if let Some(v) = fmt_opt_tag(update.scene) {
        kv_updates.push(("scene", v));
    }
    if let Some(v) = fmt_opt_tag(update.spectrum_mode) {
        kv_updates.push(("spectrum_mode", v));
    }
    if let Some(v) = fmt_opt_tag(update.scope_mode) {
        kv_updates.push(("scope_mode", v));
    }
    if let Some(v) = fmt_opt_tag(update.color_theme) {
        kv_updates.push(("color_theme", v));
    }
    if let Some(v) = fmt_opt_tag(update.mirror_mode) {
        kv_updates.push(("mirror_mode", v));
    }
    let fmt_hundredths = |v: f64| super::params::format_plain((v * 100.0).round() / 100.0);
    if let Some(b) = update.bloom.filter(|v| v.is_finite()) {
        kv_updates.push(("bloom", fmt_hundredths(b)));
    }
    if let Some(st) = update.strobe.filter(|v| v.is_finite()) {
        kv_updates.push(("strobe", fmt_hundredths(st)));
    }

    let preferred = (!update.var_name.trim().is_empty()).then_some(update.var_name.trim());
    if let Some(patched) = super::params_sample_surgical::upsert_video_out_kwargs_in_source(
        source,
        preferred,
        &kv_updates,
    ) {
        return patched;
    }

    let clean_var = preferred.unwrap_or("stage");
    let fmt_or_def =
        |opt: Option<&str>, def: &str| fmt_opt_tag(opt).unwrap_or_else(|| format!("#{def}"));
    let stmt = format!(
        "{clean_var} = VideoOut(scene: {}, spectrum_mode: {}, scope_mode: {}, color_theme: {}, mirror_mode: {}, bloom: {}, strobe: {})",
        fmt_or_def(update.scene, "neon_tunnel"),
        fmt_or_def(update.spectrum_mode, "horizon_bars"),
        fmt_or_def(update.scope_mode, "lissajous"),
        fmt_or_def(update.color_theme, "cyberpunk"),
        fmt_or_def(update.mirror_mode, "quad"),
        fmt_hundredths(update.bloom.unwrap_or(0.55)),
        fmt_hundredths(update.strobe.unwrap_or(0.0)),
    );
    insert_top_level_declaration_before_blocks(source, &stmt)
}

/// Surgically updates or appends `<track_id> [<tokens>]` from captured retroactive MIDI notes.
#[must_use]
pub fn capture_retroactive_midi_in_source(
    source: &str,
    track_id: &str,
    notes: &[(String, f64)],
) -> String {
    let tokens = notes
        .iter()
        .filter(|(n, _)| !n.trim().is_empty())
        .map(|(note_name, vel)| {
            if (vel - 0.85).abs() > 0.02 {
                format!("{}@{vel:.2}", note_name.trim())
            } else {
                note_name.trim().to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if tokens.is_empty() {
        return String::from(source);
    }
    let clean_track = if track_id.trim().is_empty() {
        "lead"
    } else {
        track_id.trim()
    };
    let (stmts, sections) = parse_scoped_statements_and_sections(source);
    if locate_sample_chop_pattern_stmt(&stmts, clean_track).is_none()
        && let Some(sec) = sections.last()
    {
        let insert_pos = sec.body_open_brace_byte;
        let line = format!("\n    {clean_track} [{tokens}]");
        return unwrap_surgical_or_source(
            super::super::apply_surgical_replacement(source, insert_pos, insert_pos, line),
            source,
        );
    }
    replace_sample_chop_steps_in_source(source, clean_track, &[tokens])
}

/// Surgically consolidates arrangement clips in `source` by trimming the first clip to the target range.
///
/// # Errors
///
/// Returns an error if the clip mutation cannot be applied to the `song` block.
pub fn consolidate_clips_in_source(
    source: &str,
    ident: &str,
    clip_ids: &[String],
    start_beat: Option<f64>,
    duration_beats: Option<f64>,
    lens: &super::super::TonaDocumentLens,
) -> Result<String, String> {
    let end_beat = match (start_beat, duration_beats) {
        (Some(sb), Some(db)) if sb.is_finite() && db.is_finite() && db > 0.0 => Some(sb + db),
        _ => None,
    };
    super::super::workspace::consolidate_track_clips_in_source(
        source, ident, clip_ids, start_beat, end_beat, lens,
    )
}

/// Resolves the surgical byte range `(start_byte, end_byte, insert_text, new_cursor_byte)`
/// for applying a touch/IntelliSense completion item at `cursor_byte` in `source`.
#[must_use]
pub fn resolve_completion_edit(
    source: &str,
    cursor_byte: usize,
    label: &str,
    kind: &str,
) -> (usize, usize, String, usize) {
    let mut safe_cursor = cursor_byte.min(source.len());
    while safe_cursor > 0 && !source.is_char_boundary(safe_cursor) {
        safe_cursor -= 1;
    }
    let bytes = source.as_bytes();
    let mut start = safe_cursor;
    while start > 0
        && (bytes[start - 1].is_ascii_alphanumeric()
            || matches!(bytes[start - 1], b'_' | b'#' | b'@' | b':' | b'?' | b'%'))
    {
        start -= 1;
    }
    if label.starts_with('.') && label.len() > 1 && start > 0 && bytes[start - 1] == b'.' {
        start -= 1;
    }
    let insert_text =
        if kind == "parameter" && (safe_cursor >= bytes.len() || bytes[safe_cursor] != b':') {
            format!("{label}: ")
        } else {
            String::from(label)
        };
    let new_cursor = start + insert_text.len();
    (start, safe_cursor, insert_text, new_cursor)
}
