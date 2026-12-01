//! Engine-driven source byte-span attachment for scheduled onset events (`M20.1`).
//!
//! Maps each onset [`crate::types::ScheduledEvent`] in a [`CompiledGraph`] back to:
//! 1. The active step token span inside `[...]` (supporting `:n`/`:Nbars`/`:Nbeats` step lengths,
//!    `~` ties, `[a b]` nested sub-step groups, and arbitrary polymeters),
//! 2. The named pattern binding/reference span when a track references `pat_name = [...]`, and
//! 3. The track's instrument constructor declaration span (`track = Synth(...)`).

mod bracket_scanner;

use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};

use bracket_scanner::{
    match_step_window, parse_bracket_step_windows, resolve_pattern_base_step_dur,
};
use hashbrown::HashMap;

use crate::{
    lens::ByteSpan,
    parser::patterns::DEFAULT_SIXTEENTH_STEP_BEATS,
    types::{CompiledGraph, Expression, Program, ScheduledEvent, SourceLocation, Statement},
};

type BracketWindowCacheKey = (usize, usize, u64, u64);
type BracketWindowCacheEntry = (Vec<bracket_scanner::StepWindow>, f64);

#[derive(Debug, Clone)]
struct NamedPatternBinding {
    binding_span: ByteSpan,
    open_bracket_byte: usize,
    close_bracket_byte: usize,
}

#[derive(Debug, Clone)]
pub(super) struct TrackPatternSpec {
    pub(super) target_id: String,
    pub(super) method: String,
    pub(super) open_bracket_byte: usize,
    pub(super) close_bracket_byte: usize,
    pub(super) named_pattern_span: Option<ByteSpan>,
    pub(super) explicit_step_beats: Option<f64>,
    pub(super) sub_offset_beats: f64,
}

/// Attaches source byte spans (`step token`, optional `named pattern ref`, and `instrument constructor`)
/// to every onset [`crate::types::ScheduledEvent`] in `graph.events` (`M20.1`).
pub fn attach_event_source_spans(source: &str, ast: &Program, graph: &mut CompiledGraph) {
    if source.is_empty() {
        return;
    }
    crate::runtime::mixer_ext::annotate_graph_with_source_mix_extensions(graph, source);
    if graph.events.is_empty() {
        return;
    }
    let beats_per_bar = graph.beats_per_bar();
    attach_spans_to_events_slice(
        source,
        ast,
        &mut graph.events,
        &graph.sections,
        &graph.section_time_scales,
        graph.loop_length_beats,
        beats_per_bar,
    );
    graph.cache_active_source_spans_index();
}

/// Pre-attaches `source_spans` onto base `#section` events in `PreSongCoreSnapshot` (`M40.8`) so
/// downstream `song {}` and `mix {}` edits skip re-computing spans for unchanged section events.
pub(crate) fn attach_pre_song_base_event_spans(
    source: &str,
    prefix_stmts: &[Statement],
    events: &mut [ScheduledEvent],
    sections: &HashMap<String, (f64, f64)>,
    section_time_scales: &HashMap<String, f64>,
    loop_length_beats: f64,
    beats_per_bar: f64,
) {
    if source.is_empty() || events.is_empty() {
        return;
    }
    let prefix_prog = Program {
        body: prefix_stmts.to_vec(),
    };
    attach_spans_to_events_slice(
        source,
        &prefix_prog,
        events,
        sections,
        section_time_scales,
        loop_length_beats,
        beats_per_bar,
    );
}

fn attach_spans_to_events_slice(
    source: &str,
    ast: &Program,
    events: &mut [ScheduledEvent],
    sections: &HashMap<String, (f64, f64)>,
    section_time_scales: &HashMap<String, f64>,
    loop_length_beats: f64,
    beats_per_bar: f64,
) {
    if !events
        .iter()
        .any(|ev| ev.is_onset() && ev.source_spans.is_empty())
    {
        return;
    }
    let line_starts = compute_line_starts(source);

    let mut instrument_decls: HashMap<String, ByteSpan> = HashMap::new();
    let mut named_patterns: HashMap<String, NamedPatternBinding> = HashMap::new();
    collect_declarations_from_statements(
        source,
        &line_starts,
        &ast.body,
        &mut instrument_decls,
        &mut named_patterns,
    );

    let mut section_patterns: HashMap<String, HashMap<String, Vec<TrackPatternSpec>>> =
        HashMap::new();
    let mut section_inherits: HashMap<String, String> = HashMap::new();
    collect_patterns_from_program(
        source,
        &line_starts,
        ast,
        beats_per_bar,
        &named_patterns,
        &mut section_patterns,
        &mut section_inherits,
    );

    let section_windows = build_section_timeline_windows_from_map(ast, sections, beats_per_bar);
    let mut bracket_window_cache: HashMap<BracketWindowCacheKey, BracketWindowCacheEntry> =
        HashMap::new();

    for ev in events {
        if !ev.is_onset() || !ev.source_spans.is_empty() {
            continue;
        }
        let (sec_name, sec_start, sec_dur) =
            resolve_event_section(ev.time_in_beats, &section_windows, loop_length_beats);
        let time_scale = section_time_scales
            .get(sec_name)
            .copied()
            .filter(|&s| s > 0.0)
            .unwrap_or(1.0);

        let mut spans: Vec<ByteSpan> = Vec::with_capacity(2);
        if let Some(pat_spec) = find_track_pattern_for_event(
            sec_name,
            &ev.target_id,
            ev.time_in_beats - sec_start,
            &section_patterns,
            &section_inherits,
        ) {
            let cache_key = (
                pat_spec.open_bracket_byte,
                pat_spec.close_bracket_byte,
                sec_dur.to_bits(),
                time_scale.to_bits(),
            );
            let (step_windows, cycle_beats) =
                bracket_window_cache.entry(cache_key).or_insert_with(|| {
                    let base_step_dur = resolve_pattern_base_step_dur(
                        source,
                        &line_starts,
                        pat_spec,
                        sec_dur,
                        beats_per_bar,
                        time_scale,
                    );
                    parse_bracket_step_windows(
                        source,
                        &line_starts,
                        pat_spec.open_bracket_byte,
                        pat_spec.close_bracket_byte,
                        base_step_dur,
                        beats_per_bar,
                        time_scale,
                    )
                });
            let cycle_val = *cycle_beats;
            if cycle_val > 1e-6 && !step_windows.is_empty() {
                let rel_beat = (ev.time_in_beats - sec_start - pat_spec.sub_offset_beats).max(0.0);
                let mut cycle_beat = rel_beat.rem_euclid(cycle_val);
                if (cycle_val - cycle_beat) < 1e-5 {
                    cycle_beat = 0.0;
                }
                if let Some(win) = match_step_window(step_windows, cycle_beat) {
                    push_unique_span(&mut spans, win.span.clone());
                }
            }
            if let Some(ref named_span) = pat_spec.named_pattern_span {
                push_unique_span(&mut spans, named_span.clone());
            }
        }
        if let Some(inst_span) = instrument_decls.get(&ev.target_id) {
            push_unique_span(&mut spans, inst_span.clone());
        }
        ev.source_spans = spans;
    }
}

fn push_unique_span(spans: &mut Vec<ByteSpan>, candidate: ByteSpan) {
    if candidate.end_byte > candidate.start_byte
        && !spans
            .iter()
            .any(|s| s.start_byte == candidate.start_byte && s.end_byte == candidate.end_byte)
    {
        spans.push(candidate);
    }
}

fn compute_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (idx, b) in source.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

pub(super) fn make_byte_span(
    line_starts: &[usize],
    start_byte: usize,
    end_byte: usize,
) -> ByteSpan {
    let line_idx = line_starts
        .partition_point(|&ls| ls <= start_byte)
        .saturating_sub(1);
    let line = line_idx + 1;
    let column = start_byte.saturating_sub(line_starts[line_idx]) + 1;
    ByteSpan {
        start_byte,
        end_byte,
        line,
        column,
    }
}

const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn find_ident_span_on_line(
    source: &str,
    line_starts: &[usize],
    line: usize,
    ident: &str,
) -> Option<ByteSpan> {
    if line == 0 || ident.is_empty() {
        return None;
    }
    let line_idx = line - 1;
    let line_start = *line_starts.get(line_idx)?;
    let line_end = line_starts
        .get(line_idx + 1)
        .map_or(source.len(), |&next| next.saturating_sub(1));
    if line_end <= line_start {
        return None;
    }
    let slice = &source[line_start..line_end];
    let code_slice = slice.split("//").next().unwrap_or(slice);
    let bytes = code_slice.as_bytes();
    let ident_bytes = ident.as_bytes();
    if ident_bytes.len() > bytes.len() {
        return None;
    }
    for i in 0..=(bytes.len() - ident_bytes.len()) {
        if &bytes[i..i + ident_bytes.len()] == ident_bytes {
            let prev_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            let next_ok = i + ident_bytes.len() == bytes.len()
                || !is_ident_byte(bytes[i + ident_bytes.len()]);
            if prev_ok && next_ok {
                let start_byte = line_start + i;
                return Some(make_byte_span(
                    line_starts,
                    start_byte,
                    start_byte + ident_bytes.len(),
                ));
            }
        }
    }
    None
}

pub(super) fn find_matching_close_bracket(
    source: &str,
    open_byte: usize,
    limit_byte: usize,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let end = limit_byte.min(bytes.len());
    if open_byte >= end || bytes[open_byte] != b'[' {
        return None;
    }
    let (mut depth, mut in_string, mut i) = (0usize, false, open_byte);
    while i < end {
        let b = bytes[i];
        if in_string {
            if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < end && bytes[i + 1] == b'/' {
            while i < end && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'"' {
            in_string = true;
        } else if b == b'[' {
            depth += 1;
        } else if b == b']' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_array_bracket_bounds_for_expr(
    source: &str,
    expr: &Expression,
    fallback_loc: &SourceLocation,
) -> Option<(usize, usize)> {
    let inner_arr_loc = unwrap_array_literal_loc(expr)?;
    let start_search = if inner_arr_loc.offset > 0 && inner_arr_loc.offset <= source.len() {
        inner_arr_loc.offset.saturating_sub(1)
    } else {
        fallback_loc.offset.min(source.len())
    };
    let bytes = source.as_bytes();
    let mut i = start_search;
    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'[' {
            return Some((i, find_matching_close_bracket(source, i, bytes.len())?));
        }
        i += 1;
    }
    None
}

fn unwrap_array_literal_loc(expr: &Expression) -> Option<&SourceLocation> {
    match expr {
        Expression::ArrayLiteral { loc, .. } => Some(loc),
        Expression::ParamLock { target, .. } => unwrap_array_literal_loc(target),
        Expression::BinaryExpression { operator, left, .. }
            if matches!(operator.as_str(), "*" | "+" | "-") =>
        {
            unwrap_array_literal_loc(left)
        }
        _ => None,
    }
}

fn unwrap_identifier_ref(expr: &Expression) -> Option<(&str, &SourceLocation)> {
    match expr {
        Expression::Identifier { name, loc } => Some((name.as_str(), loc)),
        Expression::ParamLock { target, .. } => unwrap_identifier_ref(target),
        Expression::BinaryExpression { operator, left, .. }
            if matches!(operator.as_str(), "*" | "+" | "-") =>
        {
            unwrap_identifier_ref(left)
        }
        _ => None,
    }
}

fn record_decl_or_pattern(
    source: &str,
    line_starts: &[usize],
    name: &str,
    init_opt: Option<&Expression>,
    loc: &SourceLocation,
    instrument_decls: &mut HashMap<String, ByteSpan>,
    named_patterns: &mut HashMap<String, NamedPatternBinding>,
) {
    let decl_span =
        find_ident_span_on_line(source, line_starts, loc.line, name).unwrap_or_else(|| {
            let end = (loc.offset + name.len()).min(source.len());
            make_byte_span(line_starts, loc.offset.min(end), end)
        });
    if let Some(init_expr) = init_opt
        && let Some((open_b, close_b)) = find_array_bracket_bounds_for_expr(source, init_expr, loc)
    {
        named_patterns.insert(
            name.to_string(),
            NamedPatternBinding {
                binding_span: decl_span,
                open_bracket_byte: open_b,
                close_bracket_byte: close_b,
            },
        );
    } else {
        instrument_decls.insert(name.to_string(), decl_span);
    }
}

fn collect_declarations_from_statements(
    source: &str,
    line_starts: &[usize],
    stmts: &[Statement],
    instrument_decls: &mut HashMap<String, ByteSpan>,
    named_patterns: &mut HashMap<String, NamedPatternBinding>,
) {
    for stmt in stmts {
        match stmt {
            Statement::Declaration {
                name, init, loc, ..
            } => {
                record_decl_or_pattern(
                    source,
                    line_starts,
                    name,
                    init.as_ref(),
                    loc,
                    instrument_decls,
                    named_patterns,
                );
            }
            Statement::Assignment {
                target: Expression::Identifier { name, loc },
                value,
                ..
            } => {
                record_decl_or_pattern(
                    source,
                    line_starts,
                    name.as_str(),
                    Some(value),
                    loc,
                    instrument_decls,
                    named_patterns,
                );
            }
            Statement::ModuleDef { body, .. } | Statement::LoopStatement { body, .. } => {
                collect_declarations_from_statements(
                    source,
                    line_starts,
                    body,
                    instrument_decls,
                    named_patterns,
                );
            }
            _ => {}
        }
    }
}

fn extract_str_or_ident(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::StringLiteral { value, .. } => Some(value.as_str()),
        Expression::SymbolTag { tag, .. } => Some(tag.as_str()),
        Expression::Identifier { name, .. } => Some(name.as_str()),
        _ => None,
    }
}

fn collect_patterns_from_program(
    source: &str,
    line_starts: &[usize],
    ast: &Program,
    beats_per_bar: f64,
    named_patterns: &HashMap<String, NamedPatternBinding>,
    section_patterns: &mut HashMap<String, HashMap<String, Vec<TrackPatternSpec>>>,
    section_inherits: &mut HashMap<String, String>,
) {
    for stmt in &ast.body {
        if let Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args,
                    ..
                },
            ..
        } = stmt
            && (callee == "section"
                || crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str()))
        {
            let sec_name_opt = args
                .first()
                .and_then(extract_str_or_ident)
                .or_else(|| (callee != "section").then_some(callee.as_str()));
            if let Some(raw_sec) = sec_name_opt {
                let clean_sec = raw_sec.trim_start_matches(['#', ':']).to_ascii_lowercase();
                if let Some(inh_expr) = named_args.as_ref().and_then(|na| na.get("inherit"))
                    && let Some(base_raw) = extract_str_or_ident(inh_expr)
                {
                    let clean_base = base_raw.trim_start_matches(['#', ':']).to_ascii_lowercase();
                    if !clean_base.is_empty() {
                        section_inherits.insert(clean_sec.clone(), clean_base);
                    }
                }
                let body_stmts = args.last().and_then(|body_expr| match body_expr {
                    Expression::Block { statements, .. } => Some(statements.as_slice()),
                    Expression::Lambda { body, .. } => match body.as_ref() {
                        Expression::Block { statements, .. } => Some(statements.as_slice()),
                        _ => None,
                    },
                    _ => None,
                });
                if let Some(stmts) = body_stmts {
                    let entry = section_patterns.entry(clean_sec).or_default();
                    collect_track_patterns_in_block(
                        source,
                        line_starts,
                        stmts,
                        0.0,
                        beats_per_bar,
                        named_patterns,
                        entry,
                    );
                }
                continue;
            }
        }

        let global_entry = section_patterns
            .entry("__global__".to_string())
            .or_default();
        collect_track_patterns_in_block(
            source,
            line_starts,
            core::slice::from_ref(stmt),
            0.0,
            beats_per_bar,
            named_patterns,
            global_entry,
        );
    }
}

fn collect_track_patterns_in_block(
    source: &str,
    line_starts: &[usize],
    stmts: &[Statement],
    sub_offset_beats: f64,
    beats_per_bar: f64,
    named_patterns: &HashMap<String, NamedPatternBinding>,
    out: &mut HashMap<String, Vec<TrackPatternSpec>>,
) {
    for stmt in stmts {
        match stmt {
            Statement::LoopStatement { body, .. } => {
                collect_track_patterns_in_block(
                    source,
                    line_starts,
                    body,
                    sub_offset_beats,
                    beats_per_bar,
                    named_patterns,
                    out,
                );
            }
            Statement::Harmony { pattern, loc } => {
                if let Some((open_b, close_b)) =
                    find_array_bracket_bounds_for_expr(source, pattern, loc)
                {
                    out.entry("harmony".to_string())
                        .or_default()
                        .push(TrackPatternSpec {
                            target_id: "harmony".to_string(),
                            method: "harmony".to_string(),
                            open_bracket_byte: open_b,
                            close_bracket_byte: close_b,
                            named_pattern_span: None,
                            explicit_step_beats: None,
                            sub_offset_beats,
                        });
                }
            }
            Statement::ExpressionStatement { expression, .. } => {
                if let Expression::FunctionCall { callee, args, .. } = expression
                    && callee.eq_ignore_ascii_case("at")
                {
                    let offset_add = args
                        .first()
                        .map_or(0.0, |e| eval_simple_duration_beats(e, beats_per_bar));
                    if let Some(Expression::Block { statements, .. }) = args.last() {
                        collect_track_patterns_in_block(
                            source,
                            line_starts,
                            statements,
                            sub_offset_beats + offset_add,
                            beats_per_bar,
                            named_patterns,
                            out,
                        );
                    }
                    continue;
                }
                if let Some(spec) = extract_track_pattern_from_expr(
                    source,
                    line_starts,
                    expression,
                    sub_offset_beats,
                    beats_per_bar,
                    named_patterns,
                ) {
                    out.entry(spec.target_id.clone()).or_default().push(spec);
                }
            }
            _ => {}
        }
    }
}

fn extract_track_pattern_from_expr(
    source: &str,
    line_starts: &[usize],
    expr: &Expression,
    sub_offset_beats: f64,
    beats_per_bar: f64,
    named_patterns: &HashMap<String, NamedPatternBinding>,
) -> Option<TrackPatternSpec> {
    let Expression::MethodCall {
        object,
        method,
        args,
        named_args,
        loc,
    } = expr
    else {
        return None;
    };

    if (args.is_empty()
        || matches!(
            method.to_ascii_lowercase().as_str(),
            "reverb"
                | "delay"
                | "ping_pong"
                | "chorus"
                | "ladder"
                | "lpf"
                | "hpf"
                | "tape"
                | "tonband"
                | "drive"
                | "humanize"
                | "swing"
                | "every"
                | "fast"
                | "slow"
        ))
        && let Some(inner) = extract_track_pattern_from_expr(
            source,
            line_starts,
            object,
            sub_offset_beats,
            beats_per_bar,
            named_patterns,
        )
    {
        return Some(inner);
    }

    let target_id = extract_root_ident_name(object)?;
    let pat_arg = if args.len() >= 2 && matches!(args[0], Expression::SymbolTag { .. }) {
        &args[1]
    } else {
        args.first()?
    };

    let explicit_step_beats = named_args
        .as_ref()
        .and_then(|n| {
            n.get("step")
                .or_else(|| n.get("rate"))
                .or_else(|| n.get("div"))
        })
        .or_else(|| {
            (args.len() >= 2 && !matches!(args[0], Expression::SymbolTag { .. }))
                .then(|| args.get(1))
                .flatten()
        })
        .map(|s_expr| eval_step_arg_beats(s_expr, beats_per_bar));

    if let Some((open_b, close_b)) = find_array_bracket_bounds_for_expr(source, pat_arg, loc) {
        return Some(TrackPatternSpec {
            target_id,
            method: method.to_ascii_lowercase(),
            open_bracket_byte: open_b,
            close_bracket_byte: close_b,
            named_pattern_span: None,
            explicit_step_beats,
            sub_offset_beats,
        });
    }

    if let Some((pat_name, ref_loc)) = unwrap_identifier_ref(pat_arg)
        && let Some(binding) = named_patterns.get(pat_name)
    {
        let ref_span = find_ident_span_on_line(source, line_starts, ref_loc.line, pat_name)
            .unwrap_or_else(|| binding.binding_span.clone());
        return Some(TrackPatternSpec {
            target_id,
            method: method.to_ascii_lowercase(),
            open_bracket_byte: binding.open_bracket_byte,
            close_bracket_byte: binding.close_bracket_byte,
            named_pattern_span: Some(ref_span),
            explicit_step_beats,
            sub_offset_beats,
        });
    }
    None
}

fn extract_root_ident_name(expr: &Expression) -> Option<String> {
    match expr {
        Expression::Identifier { name, .. } => Some(name.to_string()),
        Expression::MemberAccess { object, .. } | Expression::MethodCall { object, .. } => {
            extract_root_ident_name(object)
        }
        _ => None,
    }
}

fn eval_simple_duration_beats(expr: &Expression, beats_per_bar: f64) -> f64 {
    match expr {
        Expression::NumberLiteral { value, unit, .. } => match unit.as_deref() {
            Some("bar" | "bars") => *value * beats_per_bar,
            _ => *value,
        },
        Expression::MemberAccess {
            object, property, ..
        } => {
            let base = eval_simple_duration_beats(object, beats_per_bar);
            if matches!(property.to_ascii_lowercase().as_str(), "bar" | "bars") {
                base * beats_per_bar
            } else {
                base
            }
        }
        _ => 0.0,
    }
}

fn eval_step_arg_beats(expr: &Expression, beats_per_bar: f64) -> f64 {
    match expr {
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } if operator == "/" => {
            let num = eval_simple_duration_beats(left, beats_per_bar);
            let den = eval_simple_duration_beats(right, beats_per_bar);
            if den > 0.0 {
                crate::evaluator::values::parse_musical_division(num / den)
            } else {
                DEFAULT_SIXTEENTH_STEP_BEATS
            }
        }
        Expression::NumberLiteral { value, unit, .. } => match unit.as_deref() {
            Some("bar" | "bars") => *value * beats_per_bar,
            Some("beat" | "beats" | "bt") => *value,
            _ => crate::evaluator::values::parse_musical_division(*value),
        },
        _ => DEFAULT_SIXTEENTH_STEP_BEATS,
    }
}

fn build_section_timeline_windows_from_map(
    ast: &Program,
    sections: &HashMap<String, (f64, f64)>,
    beats_per_bar: f64,
) -> Vec<(String, f64, f64)> {
    let mut windows: Vec<(String, f64, f64)> = sections
        .iter()
        .map(|(name, &(start, dur))| {
            (
                name.trim_start_matches(['#', ':']).to_ascii_lowercase(),
                start,
                dur.max(0.25),
            )
        })
        .collect();
    if let Some(song_block) = ast.body.iter().find_map(|s| match s {
        Statement::Song(sb) => Some(sb),
        _ => None,
    }) {
        let mut cursor = 0.0_f64;
        for row in &song_block.rows {
            if let crate::ast::SongRow::Section(sec) = row {
                let clean = sec
                    .section_name
                    .trim_start_matches(['#', ':'])
                    .to_ascii_lowercase();
                let start = sec
                    .pos
                    .as_ref()
                    .map_or(cursor, |p| p.to_beats(beats_per_bar));
                let single_dur = sections
                    .iter()
                    .find(|(k, _)| {
                        k.trim_start_matches(['#', ':'])
                            .eq_ignore_ascii_case(&clean)
                    })
                    .map_or(4.0 * beats_per_bar, |(_, &(_, d))| d.max(0.25));
                let total_dur = single_dur * f64::from(sec.repeats.max(1));
                if !windows
                    .iter()
                    .any(|(n, s, _)| n == &clean && (*s - start).abs() < 1e-4)
                {
                    windows.push((clean, start, total_dur));
                }
                cursor = start + total_dur;
            }
        }
    }
    windows.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(core::cmp::Ordering::Equal));
    windows
}

fn resolve_event_section(
    beat: f64,
    section_windows: &[(String, f64, f64)],
    loop_length_beats: f64,
) -> (&str, f64, f64) {
    for (name, start, dur) in section_windows {
        if beat >= *start - 1e-6 && beat < *start + *dur - 1e-6 {
            return (name.as_str(), *start, *dur);
        }
    }
    ("__global__", 0.0, loop_length_beats.max(16.0))
}

fn find_track_pattern_for_event<'a>(
    sec_name: &str,
    target_id: &str,
    rel_beat: f64,
    section_patterns: &'a HashMap<String, HashMap<String, Vec<TrackPatternSpec>>>,
    section_inherits: &HashMap<String, String>,
) -> Option<&'a TrackPatternSpec> {
    let (mut cur_sec, mut depth) = (Some(sec_name), 0usize);
    while let Some(sec) = cur_sec {
        if depth > 8 {
            break;
        }
        if let Some(specs) = section_patterns
            .get(sec)
            .and_then(|by_t| by_t.get(target_id))
            && let Some(matched) = specs
                .iter()
                .filter(|s| rel_beat >= s.sub_offset_beats - 1e-6)
                .max_by(|a, b| {
                    a.sub_offset_beats
                        .partial_cmp(&b.sub_offset_beats)
                        .unwrap_or(core::cmp::Ordering::Equal)
                })
        {
            return Some(matched);
        }
        cur_sec = section_inherits.get(sec).map(String::as_str);
        depth += 1;
    }
    section_patterns
        .get("__global__")
        .and_then(|by_t| by_t.get(target_id))
        .and_then(|specs| {
            specs
                .iter()
                .rfind(|s| rel_beat >= s.sub_offset_beats - 1e-6)
        })
}
