//! Lossless single-track / few-track incremental `song { }` arrangement compiler (`M40.8`).
//!
//! When consecutive `.tona` sources share an identical prefix before a trailing `song { ... }` block
//! and only `SongRow::Track` / `SongRow::Rest` clip rows on 1..=4 declared synth/drum tracks
//! changed (with unchanged section/loop/marker/automation rows and no cross-track harmony/bus/sidechain
//! coupling), re-evaluates only the dirty track(s) through the real [`Evaluator`] + `eval_song_block`
//! + `attach_event_source_spans` and merges them with the unchanged tracks' events from `prev_graph`.

use alloc::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    string::String,
    sync::Arc,
    vec::Vec,
};

use crate::{
    CompileResult,
    ast::{SongBlock, SongClipContent, SongClipProp, SongDuration, SongRow, SongTimePos},
    evaluator::{Evaluator, event_source_spans::attach_event_source_spans},
    lexer::Lexer,
    parser::Parser,
    types::{
        Expression, Program, ScheduledEvent, SourceLocation, Statement,
        constants::{
            EVENT_AUTOMATE, EVENT_CHORD_OFF, EVENT_NOTE_OFF, EVENT_NOTE_ON, NODE_MASTER,
            PARAM_DURATION_BEATS, SEVERITY_ERROR,
        },
    },
};

const MAX_DIRTY_TRACKS_INCREMENTAL: usize = 4;

type PartitionedSongRows<'a> = (Vec<CanonicalRowKey<'a>>, BTreeMap<String, Vec<SongRow>>);

#[must_use]
pub fn find_trailing_song_block_span(source: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut i = 0usize;
    let mut last_song: Option<(usize, usize)> = None;
    let mut active_song_start: Option<usize> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if depth == 0 && active_song_start.is_none() && (i == 0 || bytes[i - 1] == b'\n') {
            let mut cur = i;
            while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                cur += 1;
            }
            if source[cur..].starts_with("song") {
                let after_kw = cur + 4;
                let mut brace_scan = after_kw;
                while brace_scan < bytes.len() && bytes[brace_scan].is_ascii_whitespace() {
                    brace_scan += 1;
                }
                if bytes.get(brace_scan) == Some(&b'{') {
                    active_song_start = Some(cur);
                    depth = 1;
                    i = brace_scan + 1;
                    continue;
                }
            } else if last_song.is_some()
                && cur < bytes.len()
                && !matches!(bytes[cur], b'\n' | b'\r')
                && !source[cur..].starts_with("//")
            {
                last_song = None;
            }
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => {
                depth -= 1;
                if depth == 0
                    && b == b'}'
                    && let Some(ss) = active_song_start.take()
                {
                    last_song = Some((ss, i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    let (ss, se) = last_song?;
    if source[se..]
        .lines()
        .all(|l| l.trim().is_empty() || l.trim_start().starts_with("//"))
    {
        Some((ss, se))
    } else {
        None
    }
}

fn shift_pos_span(pos: &mut SongTimePos, base_byte: usize) {
    pos.span = pos.span.map(|(s, e)| (s + base_byte, e + base_byte));
}

fn shift_dur_span(dur: &mut SongDuration, base_byte: usize) {
    dur.span = dur.span.map(|(s, e)| (s + base_byte, e + base_byte));
}

fn parse_shifted_song_slice(
    song_slice: &str,
    base_byte: usize,
    base_lines: usize,
) -> Option<SongBlock> {
    let mut lexer = Lexer::new(song_slice);
    let tokens = match lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Incremental song slice lexer fallback");
            return None;
        }
    };
    if !lexer.diagnostics.is_empty() {
        return None;
    }
    let mut parser = Parser::new(tokens);
    let mut prog = parser.parse();
    if !parser.diagnostics.is_empty() || prog.body.len() != 1 {
        return None;
    }
    let Statement::Song(mut sb) = prog.body.pop()? else {
        return None;
    };
    sb.loc.line += base_lines;
    sb.loc.offset += base_byte;
    sb.span = sb.span.map(|(s, e)| (s + base_byte, e + base_byte));
    for row in &mut sb.rows {
        match row {
            SongRow::Section(s) => {
                s.loc.line += base_lines;
                s.loc.offset += base_byte;
                s.span = s.span.map(|(a, b)| (a + base_byte, b + base_byte));
                if let Some(ref mut p) = s.pos {
                    shift_pos_span(p, base_byte);
                }
                if let Some(ref mut d) = s.dur {
                    shift_dur_span(d, base_byte);
                }
                if let Some(ref mut m) = s.morph {
                    shift_dur_span(m, base_byte);
                }
                for entry in &mut s.props {
                    entry.span = entry.span.map(|(a, b)| (a + base_byte, b + base_byte));
                }
            }
            SongRow::Track(t) => {
                t.loc.line += base_lines;
                t.loc.offset += base_byte;
                t.span = t.span.map(|(a, b)| (a + base_byte, b + base_byte));
                shift_pos_span(&mut t.pos, base_byte);
                for entry in &mut t.props {
                    entry.span = entry.span.map(|(a, b)| (a + base_byte, b + base_byte));
                    match &mut entry.prop {
                        SongClipProp::Dur(d)
                        | SongClipProp::From(d)
                        | SongClipProp::Loop(d)
                        | SongClipProp::Morph(d)
                        | SongClipProp::FadeIn { dur: d, .. }
                        | SongClipProp::FadeOut { dur: d, .. } => shift_dur_span(d, base_byte),
                        _ => {}
                    }
                }
            }
            SongRow::Rest(r) => {
                r.loc.line += base_lines;
                r.loc.offset += base_byte;
                r.span = r.span.map(|(a, b)| (a + base_byte, b + base_byte));
                shift_pos_span(&mut r.pos, base_byte);
                if let Some(ref mut d) = r.dur {
                    shift_dur_span(d, base_byte);
                }
            }
            SongRow::Loop(l) => {
                l.loc.line += base_lines;
                l.loc.offset += base_byte;
                l.span = l.span.map(|(a, b)| (a + base_byte, b + base_byte));
                shift_pos_span(&mut l.start, base_byte);
                shift_pos_span(&mut l.end, base_byte);
            }
            SongRow::Marker(m) => {
                m.loc.line += base_lines;
                m.loc.offset += base_byte;
                m.span = m.span.map(|(a, b)| (a + base_byte, b + base_byte));
                shift_pos_span(&mut m.pos, base_byte);
            }
            SongRow::Automation(a) => {
                a.loc.line += base_lines;
                a.loc.offset += base_byte;
                a.span = a.span.map(|(x, y)| (x + base_byte, y + base_byte));
                for pt in &mut a.points {
                    shift_pos_span(&mut pt.pos, base_byte);
                    pt.span = pt.span.map(|(x, y)| (x + base_byte, y + base_byte));
                    pt.value.span = pt.value.span.map(|(x, y)| (x + base_byte, y + base_byte));
                }
            }
        }
    }
    Some(sb)
}

#[derive(Debug, PartialEq)]
enum CanonicalRowKey<'a> {
    Section {
        pos_bar: Option<u32>,
        pos_beat: Option<u32>,
        name: &'a str,
        repeats: u32,
    },
    Loop {
        s_bar: u32,
        s_beat: Option<u32>,
        e_bar: u32,
        e_beat: Option<u32>,
        enabled: bool,
    },
    Marker {
        bar: u32,
        beat: Option<u32>,
        label: &'a str,
    },
}

fn partition_song_rows(sb: &SongBlock) -> Option<PartitionedSongRows<'_>> {
    let mut globals = Vec::new();
    let mut by_track: BTreeMap<String, Vec<SongRow>> = BTreeMap::new();
    for row in &sb.rows {
        match row {
            SongRow::Section(s) => {
                if s.dur.is_some()
                    || s.morph.is_some()
                    || !s.props.is_empty()
                    || s.pos.as_ref().is_some_and(|p| p.offset.is_some())
                {
                    return None;
                }
                globals.push(CanonicalRowKey::Section {
                    pos_bar: s.pos.as_ref().map(|p| p.bar),
                    pos_beat: s.pos.as_ref().and_then(|p| p.beat),
                    name: s.section_name.as_str(),
                    repeats: s.repeats,
                });
            }
            SongRow::Loop(l) => {
                if l.start.offset.is_some() || l.end.offset.is_some() {
                    return None;
                }
                globals.push(CanonicalRowKey::Loop {
                    s_bar: l.start.bar,
                    s_beat: l.start.beat,
                    e_bar: l.end.bar,
                    e_beat: l.end.beat,
                    enabled: l.enabled,
                });
            }
            SongRow::Marker(m) => {
                if m.pos.offset.is_some() {
                    return None;
                }
                globals.push(CanonicalRowKey::Marker {
                    bar: m.pos.bar,
                    beat: m.pos.beat,
                    label: m.label.as_str(),
                });
            }
            SongRow::Automation(_) => return None,
            SongRow::Track(t) => {
                if matches!(t.content, SongClipContent::AudioFile(_)) {
                    return None;
                }
                let mut norm = t.clone();
                norm.loc = SourceLocation::default();
                norm.span = None;
                norm.pos.span = None;
                for p in &mut norm.props {
                    p.span = None;
                }
                by_track
                    .entry(t.track.to_ascii_lowercase())
                    .or_default()
                    .push(SongRow::Track(norm));
            }
            SongRow::Rest(r) => {
                let mut norm = r.clone();
                norm.loc = SourceLocation::default();
                norm.span = None;
                norm.pos.span = None;
                if let Some(ref mut d) = norm.dur {
                    d.span = None;
                }
                by_track
                    .entry(r.track.to_ascii_lowercase())
                    .or_default()
                    .push(SongRow::Rest(norm));
            }
        }
    }
    Some((globals, by_track))
}

fn expr_root_ident_lower(expr: &Expression) -> Option<String> {
    match expr {
        Expression::Identifier { name, .. } => Some(name.as_str().to_ascii_lowercase()),
        Expression::MemberAccess { object, .. } | Expression::MethodCall { object, .. } => {
            expr_root_ident_lower(object)
        }
        _ => None,
    }
}

fn collect_inner_stmt_tracks_and_filter(
    statements: &[Statement],
    dirty_lower: Option<&BTreeSet<String>>,
    seen_tracks: &mut BTreeSet<String>,
) -> Option<Vec<Statement>> {
    let mut kept = Vec::new();
    for inner in statements {
        match inner {
            Statement::ExpressionStatement {
                expression:
                    Expression::FunctionCall {
                        callee,
                        args,
                        named_args,
                        loc: fn_loc,
                    },
                loc: st_loc,
            } if callee == "at" => {
                let mut new_at_args = Vec::with_capacity(args.len());
                let mut any_inner_kept = false;
                for at_arg in args {
                    if let Expression::Block {
                        statements: sub_stmts,
                        loc: sub_loc,
                    } = at_arg
                    {
                        let sub_kept = collect_inner_stmt_tracks_and_filter(
                            sub_stmts,
                            dirty_lower,
                            seen_tracks,
                        )?;
                        if !sub_kept.is_empty() {
                            any_inner_kept = true;
                        }
                        new_at_args.push(Expression::Block {
                            statements: sub_kept,
                            loc: sub_loc.clone(),
                        });
                    } else {
                        new_at_args.push(at_arg.clone());
                    }
                }
                if dirty_lower.is_none() || any_inner_kept {
                    kept.push(Statement::ExpressionStatement {
                        expression: Expression::FunctionCall {
                            callee: callee.clone(),
                            args: new_at_args,
                            named_args: named_args.clone(),
                            loc: fn_loc.clone(),
                        },
                        loc: st_loc.clone(),
                    });
                }
            }
            Statement::ExpressionStatement { expression, .. } => {
                if let Some(id) = expr_root_ident_lower(expression) {
                    seen_tracks.insert(id.clone());
                    if dirty_lower.is_none_or(|d| d.contains(&id)) {
                        kept.push(inner.clone());
                    }
                } else if dirty_lower.is_some() {
                    return None;
                }
            }
            Statement::Assignment { target, .. } => {
                if let Some(id) = expr_root_ident_lower(target) {
                    seen_tracks.insert(id.clone());
                    if dirty_lower.is_none_or(|d| d.contains(&id)) {
                        kept.push(inner.clone());
                    }
                } else if dirty_lower.is_some() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(kept)
}

fn shift_expr_locs(expr: &mut Expression, base_byte: usize, base_lines: usize) {
    match expr {
        Expression::NumberLiteral { loc, .. }
        | Expression::StringLiteral { loc, .. }
        | Expression::NoteLiteral { loc, .. }
        | Expression::RomanNumeral { loc, .. }
        | Expression::SymbolTag { loc, .. }
        | Expression::Identifier { loc, .. }
        | Expression::SliceTransform { loc, .. } => {
            loc.line += base_lines;
            loc.offset += base_byte;
        }
        Expression::ArrayLiteral { elements, loc } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            for e in elements {
                shift_expr_locs(e, base_byte, base_lines);
            }
        }
        Expression::FunctionCall {
            args,
            named_args,
            loc,
            ..
        } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            for a in args {
                shift_expr_locs(a, base_byte, base_lines);
            }
            if let Some(na) = named_args {
                for v in na.values_mut() {
                    shift_expr_locs(v, base_byte, base_lines);
                }
            }
        }
        Expression::MethodCall {
            object,
            args,
            named_args,
            loc,
            ..
        } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            shift_expr_locs(object, base_byte, base_lines);
            for a in args {
                shift_expr_locs(a, base_byte, base_lines);
            }
            if let Some(na) = named_args {
                for v in na.values_mut() {
                    shift_expr_locs(v, base_byte, base_lines);
                }
            }
        }
        Expression::Block { statements, loc } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            for s in statements {
                shift_stmt_locs(s, base_byte, base_lines);
            }
        }
        Expression::ParamLock {
            target,
            params,
            loc,
        } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            shift_expr_locs(target, base_byte, base_lines);
            for v in params.values_mut() {
                shift_expr_locs(v, base_byte, base_lines);
            }
        }
        Expression::BinaryExpression {
            left, right, loc, ..
        } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            shift_expr_locs(left, base_byte, base_lines);
            shift_expr_locs(right, base_byte, base_lines);
        }
        Expression::UnaryExpression { argument, loc, .. }
        | Expression::MemberAccess {
            object: argument,
            loc,
            ..
        }
        | Expression::Lambda {
            body: argument,
            loc,
            ..
        }
        | Expression::Probabilistic {
            expr: argument,
            loc,
            ..
        } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            shift_expr_locs(argument, base_byte, base_lines);
        }
        Expression::Sweep {
            from,
            to,
            dur,
            curve,
            loc,
        } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            shift_expr_locs(from, base_byte, base_lines);
            shift_expr_locs(to, base_byte, base_lines);
            if let Some(d) = dur {
                shift_expr_locs(d, base_byte, base_lines);
            }
            if let Some(c) = curve {
                shift_expr_locs(c, base_byte, base_lines);
            }
        }
        _ => {}
    }
}

fn shift_stmt_locs(stmt: &mut Statement, base_byte: usize, base_lines: usize) {
    match stmt {
        Statement::ExpressionStatement { expression, loc } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            shift_expr_locs(expression, base_byte, base_lines);
        }
        Statement::Assignment { target, value, loc } => {
            loc.line += base_lines;
            loc.offset += base_byte;
            shift_expr_locs(target, base_byte, base_lines);
            shift_expr_locs(value, base_byte, base_lines);
        }
        _ => {}
    }
}

fn parse_shifted_appended_sections(
    slice: &str,
    base_byte: usize,
    base_lines: usize,
) -> Option<(Vec<Statement>, BTreeSet<String>)> {
    let mut lexer = Lexer::new(slice);
    let tokens = match lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Appended section lexer fallback");
            return None;
        }
    };
    if !lexer.diagnostics.is_empty() {
        return None;
    }
    let mut parser = Parser::new(tokens);
    let mut prog = parser.parse();
    if !parser.diagnostics.is_empty() || prog.body.is_empty() {
        return None;
    }
    let mut seen_tracks = BTreeSet::new();
    for stmt in &mut prog.body {
        shift_stmt_locs(stmt, base_byte, base_lines);
        let Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args: None,
                    ..
                },
            ..
        } = stmt
        else {
            return None;
        };
        if callee != "section"
            && !crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str())
        {
            return None;
        }
        for arg in args {
            if let Expression::Block { statements, .. } = arg {
                collect_inner_stmt_tracks_and_filter(statements, None, &mut seen_tracks)?;
            }
        }
    }
    Some((prog.body, seen_tracks))
}

fn filter_ast_for_dirty_tracks(
    prev_ast: &Program,
    prev_nodes: &hashbrown::HashMap<String, crate::types::AudioNodeConfig>,
    dirty_lower: &BTreeSet<String>,
    appended_secs: &[Statement],
    new_sb: &SongBlock,
) -> Option<Program> {
    let mut body = Vec::new();
    for stmt in &prev_ast.body {
        match stmt {
            Statement::GlobalSetting { .. } => body.push(stmt.clone()),
            Statement::Declaration { name, .. } => {
                let low = name.to_ascii_lowercase();
                let is_audio_node = prev_nodes.keys().any(|k| k.eq_ignore_ascii_case(name));
                if !is_audio_node || dirty_lower.contains(&low) {
                    body.push(stmt.clone());
                }
            }
            Statement::Assignment {
                target: Expression::Identifier { name, .. },
                ..
            } => {
                let low = name.as_str().to_ascii_lowercase();
                let is_audio_node = prev_nodes
                    .keys()
                    .any(|k| k.eq_ignore_ascii_case(name.as_str()));
                if !is_audio_node || dirty_lower.contains(&low) {
                    body.push(stmt.clone());
                }
            }
            Statement::Mix(mb) => {
                if mb
                    .rows
                    .iter()
                    .any(|r| dirty_lower.contains(&r.target.to_ascii_lowercase()) && r.is_muted())
                {
                    return None;
                }
                let kept_mix_rows: Vec<_> = mb
                    .rows
                    .iter()
                    .filter(|r| {
                        r.is_master() || dirty_lower.contains(&r.target.to_ascii_lowercase())
                    })
                    .cloned()
                    .collect();
                if !kept_mix_rows.is_empty() {
                    body.push(Statement::Mix(crate::ast::MixBlock::new(
                        kept_mix_rows,
                        mb.loc.clone(),
                        mb.span,
                    )));
                }
            }
            Statement::ExpressionStatement {
                expression:
                    Expression::FunctionCall {
                        callee,
                        args,
                        named_args,
                        loc: fn_loc,
                    },
                loc: st_loc,
            } if callee == "section"
                || crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str()) =>
            {
                if named_args.is_some() {
                    return None;
                }
                let mut new_args = Vec::with_capacity(args.len());
                let mut dummy_seen = BTreeSet::new();
                for arg in args {
                    if let Expression::Block {
                        statements,
                        loc: blk_loc,
                    } = arg
                    {
                        let kept = collect_inner_stmt_tracks_and_filter(
                            statements,
                            Some(dirty_lower),
                            &mut dummy_seen,
                        )?;
                        new_args.push(Expression::Block {
                            statements: kept,
                            loc: blk_loc.clone(),
                        });
                    } else {
                        new_args.push(arg.clone());
                    }
                }
                body.push(Statement::ExpressionStatement {
                    expression: Expression::FunctionCall {
                        callee: callee.clone(),
                        args: new_args,
                        named_args: None,
                        loc: fn_loc.clone(),
                    },
                    loc: st_loc.clone(),
                });
            }
            Statement::Song(_) => {}
            _ => return None,
        }
    }
    body.extend_from_slice(appended_secs);

    let mut filtered_rows = Vec::new();
    for row in &new_sb.rows {
        match row {
            SongRow::Section(_) | SongRow::Loop(_) | SongRow::Marker(_) => {
                filtered_rows.push(row.clone());
            }
            SongRow::Track(t) if dirty_lower.contains(&t.track.to_ascii_lowercase()) => {
                filtered_rows.push(row.clone());
            }
            SongRow::Rest(r) if dirty_lower.contains(&r.track.to_ascii_lowercase()) => {
                filtered_rows.push(row.clone());
            }
            _ => {}
        }
    }
    body.push(Statement::Song(SongBlock::new(
        filtered_rows,
        new_sb.loc.clone(),
        new_sb.span,
    )));
    Some(Program { body })
}

fn is_non_extending_event(evt: &ScheduledEvent) -> bool {
    evt.event_type == EVENT_NOTE_OFF
        || evt.event_type == EVENT_CHORD_OFF
        || (evt.event_type == EVENT_AUTOMATE
            && evt
                .params
                .get("end_beat")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|eb| (eb - evt.time_in_beats).abs() <= 1e-6))
}

fn parse_track_fx_counter_suffix(node_id: &str, trk_lower: &str) -> Option<(usize, String)> {
    let low = node_id.to_ascii_lowercase();
    let rest = low.strip_prefix(trk_lower)?.strip_prefix('_')?;
    let (slug, num_str) = rest.rsplit_once('_')?;
    if slug.is_empty() || num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let counter: usize = match num_str.parse() {
        Ok(n) => n,
        Err(err) => {
            tracing::trace!(error = %err, "FX counter parse skipped");
            return None;
        }
    };
    Some((counter, String::from(slug)))
}

fn build_dirty_fx_id_remap(
    dirty_lower: &BTreeSet<String>,
    focused_nodes: &hashbrown::HashMap<String, crate::types::AudioNodeConfig>,
    prev_nodes: &hashbrown::HashMap<String, crate::types::AudioNodeConfig>,
) -> Option<(BTreeMap<String, String>, BTreeSet<String>)> {
    let mut remap: BTreeMap<String, String> = BTreeMap::new();
    let mut owned_prev_lower: BTreeSet<String> = dirty_lower.clone();

    for trk in dirty_lower {
        let mut foc_fx: Vec<(usize, String, String, String)> = Vec::new();
        for (id, cfg) in focused_nodes {
            if id == NODE_MASTER || id == "out" || id.starts_with("__auto") {
                continue;
            }
            if let Some((cnt, slug)) = parse_track_fx_counter_suffix(id, trk) {
                foc_fx.push((cnt, slug, id.clone(), cfg.module_type.clone()));
            } else if id
                .to_ascii_lowercase()
                .starts_with(&alloc::format!("{trk}_"))
            {
                if !prev_nodes.contains_key(id) {
                    return None;
                }
                owned_prev_lower.insert(id.to_ascii_lowercase());
            }
        }
        let mut prev_fx: Vec<(usize, String, String, String)> = Vec::new();
        for (id, cfg) in prev_nodes {
            if let Some((cnt, slug)) = parse_track_fx_counter_suffix(id, trk) {
                prev_fx.push((cnt, slug, id.clone(), cfg.module_type.clone()));
            } else if id
                .to_ascii_lowercase()
                .starts_with(&alloc::format!("{trk}_"))
            {
                owned_prev_lower.insert(id.to_ascii_lowercase());
            }
        }
        foc_fx.sort_by_key(|x| x.0);
        prev_fx.sort_by_key(|x| x.0);
        if foc_fx.len() != prev_fx.len() {
            return None;
        }
        for ((_, f_slug, f_id, f_mod), (_, p_slug, p_id, p_mod)) in foc_fx.into_iter().zip(prev_fx)
        {
            if f_slug != p_slug || f_mod != p_mod {
                return None;
            }
            owned_prev_lower.insert(p_id.to_ascii_lowercase());
            remap.insert(f_id, p_id);
        }
    }
    Some((remap, owned_prev_lower))
}

fn has_polyphonic_triad_on_dirty_events(events: &[ScheduledEvent]) -> bool {
    let mut note_times: Vec<f64> = events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    note_times.sort_by(|a, b| a.total_cmp(b));
    note_times.windows(3).any(|w| (w[2] - w[0]).abs() < 1e-4)
}

/// Attempts a lossless incremental `song { }` compile when only 1..=4 tracks' clip rows changed (`M40.8`).
#[must_use]
pub(super) fn try_incremental_song_compile(
    cache: &VecDeque<(String, Arc<CompileResult>)>,
    new_source: &str,
) -> Option<CompileResult> {
    if new_source.contains("// @") {
        return None;
    }
    let (new_ss, new_se) = find_trailing_song_block_span(new_source)?;
    if new_ss == 0 {
        return None;
    }
    cache.iter().rev().find_map(|(prev_source, prev_res)| {
        try_incremental_song_from_entry(prev_source, prev_res, new_source, (new_ss, new_se))
    })
}

#[must_use]
fn try_incremental_song_from_entry(
    prev_source: &str,
    prev_res: &CompileResult,
    new_source: &str,
    (new_ss, new_se): (usize, usize),
) -> Option<CompileResult> {
    if !prev_res.diagnostics.is_empty() || prev_source.contains("// @") {
        return None;
    }
    let prev_graph = prev_res.graph.as_ref()?;
    let prev_ast = prev_res.ast.as_ref()?;
    if prev_graph.nodes.get(NODE_MASTER).is_some_and(|n| {
        n.params.contains_key("song_harmony_spans")
            || n.params.contains_key("section_harmony_spans")
    }) || prev_graph
        .connections
        .iter()
        .any(|c| c.is_modulation || c.target_param.is_some())
        || prev_graph
            .nodes
            .values()
            .any(|n| n.params.contains_key("bus_members"))
    {
        return None;
    }

    let (old_ss, _) = find_trailing_song_block_span(prev_source)?;
    if new_ss < old_ss
        || prev_source.as_bytes().get(..old_ss) != new_source.as_bytes().get(..old_ss)
    {
        return None;
    }
    let (appended_secs, appended_tracks) = if new_ss > old_ss {
        let app_lines = new_source[..old_ss].bytes().filter(|&b| b == b'\n').count();
        parse_shifted_appended_sections(&new_source[old_ss..new_ss], old_ss, app_lines)?
    } else {
        (Vec::new(), BTreeSet::new())
    };
    let old_sb = prev_ast.body.iter().find_map(|s| match s {
        Statement::Song(b) => Some(b),
        _ => None,
    })?;
    let base_lines = new_source[..new_ss].bytes().filter(|&b| b == b'\n').count();
    let new_sb = parse_shifted_song_slice(&new_source[new_ss..new_se], new_ss, base_lines)?;

    let (old_globals, old_tracks) = partition_song_rows(old_sb)?;
    let (new_globals, new_tracks) = partition_song_rows(&new_sb)?;
    if old_globals != new_globals {
        return None;
    }

    let mut dirty_lower = appended_tracks;
    for (trk, rows) in &new_tracks {
        if old_tracks.get(trk) != Some(rows) {
            dirty_lower.insert(trk.clone());
        }
    }
    for trk in old_tracks.keys() {
        if !new_tracks.contains_key(trk) {
            dirty_lower.insert(trk.clone());
        }
    }
    if dirty_lower.len() > MAX_DIRTY_TRACKS_INCREMENTAL {
        return None;
    }
    for trk in &dirty_lower {
        if !prev_graph.nodes.keys().any(|k| k.eq_ignore_ascii_case(trk)) {
            return None;
        }
    }

    let mut new_ast_body = Vec::with_capacity(prev_ast.body.len() + appended_secs.len());
    for stmt in &prev_ast.body {
        if matches!(stmt, Statement::Song(_)) {
            new_ast_body.extend_from_slice(&appended_secs);
            new_ast_body.push(Statement::Song(new_sb.clone()));
        } else {
            new_ast_body.push(stmt.clone());
        }
    }
    let new_ast = Program { body: new_ast_body };
    if dirty_lower.is_empty() && appended_secs.is_empty() {
        return Some(CompileResult {
            ast: Some(new_ast),
            graph: Some(prev_graph.clone()),
            diagnostics: Vec::new(),
        });
    }

    let focused_prog = filter_ast_for_dirty_tracks(
        prev_ast,
        &prev_graph.nodes,
        &dirty_lower,
        &appended_secs,
        &new_sb,
    )?;
    let mut evaluator = Evaluator::new();
    let mut focused_graph = evaluator.compile_with_source(&focused_prog, Some(new_source));
    if evaluator
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
    {
        return None;
    }
    if has_polyphonic_triad_on_dirty_events(&focused_graph.events) {
        return None;
    }
    attach_event_source_spans(new_source, &focused_prog, &mut focused_graph);

    let (fx_id_remap, owned_dirty_ids) =
        build_dirty_fx_id_remap(&dirty_lower, &focused_graph.nodes, &prev_graph.nodes)?;

    let mut merged_events =
        Vec::with_capacity(prev_graph.events.len() + focused_graph.events.len());
    for ev in &prev_graph.events {
        if !owned_dirty_ids.contains(&ev.target_id.to_ascii_lowercase()) {
            merged_events.push(ev.clone());
        }
    }
    for mut ev in focused_graph.events {
        if let Some(mapped) = fx_id_remap.get(&ev.target_id) {
            ev.target_id.clone_from(mapped);
        }
        let target_low = ev.target_id.to_ascii_lowercase();
        if owned_dirty_ids.contains(&target_low) {
            if !prev_graph.nodes.contains_key(&ev.target_id) {
                return None;
            }
            merged_events.push(ev);
        }
    }
    merged_events.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));

    let bpb = prev_graph.beats_per_bar().max(0.25);
    let mut max_end_beat = focused_graph.loop_length_beats.max(bpb);
    for evt in &merged_events {
        if is_non_extending_event(evt) {
            continue;
        }
        let dur = evt
            .params
            .get(PARAM_DURATION_BEATS)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        let eb = evt.time_in_beats + dur;
        if eb > max_end_beat {
            max_end_beat = eb;
        }
    }

    let cleaned_diags: Vec<_> = evaluator
        .diagnostics
        .into_iter()
        .filter(|d| !d.message.to_ascii_lowercase().contains("unused"))
        .collect();

    let scheduled_lower: BTreeSet<String> = new_sb
        .rows
        .iter()
        .filter_map(|row| match row {
            SongRow::Section(s) => Some(
                s.section_name
                    .trim_start_matches('#')
                    .trim_start_matches(':')
                    .to_ascii_lowercase(),
            ),
            _ => None,
        })
        .collect();
    let mut merged_sections =
        hashbrown::HashMap::with_capacity(prev_graph.sections.len() + focused_graph.sections.len());
    let mut prev_unscheduled = Vec::new();
    for (k, &(s, d)) in &prev_graph.sections {
        if scheduled_lower.contains(&k.to_ascii_lowercase()) {
            merged_sections.insert(k.clone(), (s, d));
        } else {
            prev_unscheduled.push((s, k.clone(), d));
        }
    }
    prev_unscheduled.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut appended_unscheduled = Vec::new();
    let mut focused_unscheduled_min: Option<f64> = None;
    for (k, &(s, d)) in &focused_graph.sections {
        if !scheduled_lower.contains(&k.to_ascii_lowercase()) {
            focused_unscheduled_min = Some(focused_unscheduled_min.map_or(s, |cur| cur.min(s)));
        }
        if !prev_graph.sections.contains_key(k) {
            appended_unscheduled.push((s, k.clone(), d));
        }
    }
    appended_unscheduled.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut fallback_cursor = focused_unscheduled_min.unwrap_or(focused_graph.loop_length_beats);
    for evt in &merged_events {
        if is_non_extending_event(evt) {
            continue;
        }
        let dur = evt
            .params
            .get("duration")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        fallback_cursor = fallback_cursor.max(evt.time_in_beats + dur);
    }
    for (_, k, d) in prev_unscheduled.into_iter().chain(appended_unscheduled) {
        merged_sections.insert(k, (fallback_cursor, d));
        fallback_cursor += d;
    }

    let mut merged_time_scales = prev_graph.section_time_scales.clone();
    for (k, v) in focused_graph.section_time_scales {
        merged_time_scales.entry(k).or_insert(v);
    }

    let mut graph = crate::types::CompiledGraph {
        bpm: prev_graph.bpm,
        root: prev_graph.root.clone(),
        scale: prev_graph.scale.clone(),
        nodes: prev_graph.nodes.clone(),
        connections: prev_graph.connections.clone(),
        events: merged_events,
        loop_length_beats: max_end_beat,
        loop_region_beats: prev_graph.loop_region_beats,
        loop_enabled: prev_graph.loop_enabled,
        entry_beat: prev_graph.entry_beat,
        markers: prev_graph.markers.clone(),
        sections: merged_sections,
        section_time_scales: merged_time_scales,
        sample_buffers: prev_graph.sample_buffers.clone(),
    };
    graph.reserve_lazy_active_source_spans_index();

    Some(CompileResult {
        ast: Some(new_ast),
        graph: Some(graph),
        diagnostics: cleaned_diags,
    })
}
