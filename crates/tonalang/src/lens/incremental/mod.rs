//! Lossless incremental [`CompileResult`] and [`TonaDocumentLens`] derivations (`M40.8`).
//!
//! Accelerates scalar `bpm:` edits and tail-only (`mix {}` / `song {}`) studio mutations on large
//! multi-track sessions while preserving bit-exact compiler graph, source spans, and lens output.

mod bpm;
mod decl_invariant;

use alloc::{
    collections::VecDeque,
    format,
    string::{String, ToString},
    sync::Arc,
    vec::Vec,
};

pub use self::bpm::stmt_uses_bpm_dependent_beats;
pub(super) use self::bpm::try_incremental_bpm_compile;
use self::decl_invariant::try_incremental_decl_invariant_lens;
use super::{
    ByteSpan, TonaDocumentLens, TrackMixMutation, extract_in_code_values,
    find_mix_block_span_with_ast, get_mix_block_rows_with_ast,
};
use crate::{
    CompileResult,
    ast::{MixBlock, MixProp, MixRow},
    completion::get_semantic_tokens_with_tokens,
    lexer::Lexer,
    parser::Parser,
    types::{
        CompiledGraph, Statement,
        constants::{MODULE_AMPLIFIER, PARAM_GAIN, PARAM_MUTED, PARAM_PAN, SEVERITY_ERROR},
    },
};

pub(super) fn shift_span_after(span: &mut ByteSpan, threshold: usize, delta: isize) {
    if span.start_byte >= threshold {
        span.start_byte = (span.start_byte as isize + delta).max(0) as usize;
        span.end_byte = (span.end_byte as isize + delta).max(0) as usize;
    }
}

/// Scans top-level brace depth `0` (respecting `//` comments and `"..."` strings) for a unique `mix { ... }` block.
#[must_use]
pub fn find_single_mix_block_byte_span(source: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut i = 0usize;
    let mut found: Option<(usize, usize)> = None;
    let mut active_mix_start: Option<usize> = None;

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
        if depth == 0 && active_mix_start.is_none() && (i == 0 || bytes[i - 1] == b'\n') {
            let mut cur = i;
            while cur < bytes.len() && matches!(bytes[cur], b' ' | b'\t') {
                cur += 1;
            }
            if source[cur..].starts_with("mix") {
                let after_kw = cur + 3;
                let mut brace_scan = after_kw;
                while brace_scan < bytes.len() && bytes[brace_scan].is_ascii_whitespace() {
                    brace_scan += 1;
                }
                if bytes.get(brace_scan) == Some(&b'{') {
                    if found.is_some() {
                        return None;
                    }
                    active_mix_start = Some(cur);
                    depth = 1;
                    i = brace_scan + 1;
                    continue;
                }
            }
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => {
                depth -= 1;
                if depth == 0
                    && b == b'}'
                    && let Some(ms) = active_mix_start.take()
                {
                    found = Some((ms, i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    found
}

/// Surgically updates `track_id` inside `source`'s `mix { }` block by parsing only the `mix { }` slice.
pub(super) fn update_mix_row_fast_slice(
    source: &str,
    track_id: &str,
    mutation: &TrackMixMutation,
) -> Result<String, String> {
    let Some((ms, me)) = find_single_mix_block_byte_span(source) else {
        let updated = super::mix::update_mix_row(source, track_id, mutation)?;
        return Ok(strip_harmony_from_mix_if_present(&updated));
    };
    let mix_slice = &source[ms..me];
    let updated_mix = super::mix::update_mix_row(mix_slice, track_id, mutation)?;
    let clean_mix = strip_harmony_lines_in_mix_slice(&updated_mix);
    let mut out = String::with_capacity(source.len() - (me - ms) + clean_mix.len());
    out.push_str(&source[..ms]);
    out.push_str(&clean_mix);
    out.push_str(&source[me..]);
    Ok(out)
}

fn strip_harmony_lines_in_mix_slice(mix_slice: &str) -> String {
    if !mix_slice.contains("harmony") && !mix_slice.contains("Harmony") {
        return String::from(mix_slice);
    }
    let filtered: Vec<&str> = mix_slice
        .lines()
        .filter(|line| {
            line.split_whitespace()
                .next()
                .is_none_or(|tok| !tok.eq_ignore_ascii_case("harmony"))
        })
        .collect();
    filtered.join("\n")
}

fn strip_harmony_from_mix_if_present(source: &str) -> String {
    let Some((ms, me)) = find_single_mix_block_byte_span(source) else {
        return String::from(source);
    };
    let mix_slice = &source[ms..me];
    let cleaned = strip_harmony_lines_in_mix_slice(mix_slice);
    if cleaned.len() == mix_slice.len() {
        return String::from(source);
    }
    let mut out = String::with_capacity(source.len());
    out.push_str(&source[..ms]);
    out.push_str(&cleaned);
    out.push_str(&source[me..]);
    out
}

fn parse_shifted_mix_slice(
    mix_slice: &str,
    base_byte: usize,
    base_lines: usize,
) -> Option<MixBlock> {
    let mut lexer = Lexer::new(mix_slice);
    let tokens = match lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Incremental mix slice lexer fallback");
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
    let Statement::Mix(mut mb) = prog.body.pop()? else {
        return None;
    };
    mb.loc.line += base_lines;
    mb.loc.offset += base_byte;
    mb.span = mb.span.map(|(s, e)| (s + base_byte, e + base_byte));
    for row in &mut mb.rows {
        row.loc.line += base_lines;
        row.loc.offset += base_byte;
        row.span = row.span.map(|(s, e)| (s + base_byte, e + base_byte));
        row.gain_span = row.gain_span.map(|(s, e)| (s + base_byte, e + base_byte));
        for prop in &mut row.props {
            match prop {
                MixProp::Pan { span, .. }
                | MixProp::Mute { span }
                | MixProp::Color { span, .. }
                | MixProp::Send(crate::ast::MixSend { span, .. }) => {
                    *span = span.map(|(s, e)| (s + base_byte, e + base_byte));
                }
            }
        }
    }
    Some(mb)
}

fn mix_rows_eligible_for_strip_patch(
    old_rows: &[MixRow],
    new_rows: &[MixRow],
    prev_graph: &CompiledGraph,
) -> bool {
    if old_rows.len() != new_rows.len() {
        return false;
    }
    for (o, n) in old_rows.iter().zip(new_rows.iter()) {
        if o.target != n.target {
            return false;
        }
        if n.is_master() {
            if o.gain_db != n.gain_db || !n.props.is_empty() {
                return false;
            }
            continue;
        }
        if o.is_muted() != n.is_muted() {
            return false;
        }
        if o.pan().is_some() && n.pan().is_none() {
            return false;
        }
        let o_sends: Vec<_> = o.sends().map(|s| (&s.bus, s.gain_db)).collect();
        let n_sends: Vec<_> = n.sends().map(|s| (&s.bus, s.gain_db)).collect();
        if o_sends != n_sends {
            return false;
        }
        let strip_id = format!("{}_strip", n.target.trim());
        if prev_graph
            .nodes
            .get(&strip_id)
            .is_none_or(|cfg| cfg.module_type != MODULE_AMPLIFIER)
        {
            return false;
        }
    }
    true
}

/// Attempts a lossless incremental compile when only channel-strip fader/pan/color values inside
/// an existing `mix { }` block changed relative to a clean cached [`CompileResult`] (`M40.8`).
#[must_use]
pub(super) fn try_incremental_mix_compile(
    cache: &VecDeque<(String, Arc<CompileResult>)>,
    new_source: &str,
) -> Option<CompileResult> {
    if new_source.contains("// @") {
        return None;
    }
    let (new_ms, new_me) = find_single_mix_block_byte_span(new_source)?;
    cache.iter().rev().find_map(|(prev_source, prev_res)| {
        try_incremental_mix_from_entry(prev_source, prev_res, new_source, (new_ms, new_me))
    })
}

#[must_use]
fn try_incremental_mix_from_entry(
    prev_source: &str,
    prev_res: &CompileResult,
    new_source: &str,
    (new_ms, new_me): (usize, usize),
) -> Option<CompileResult> {
    if prev_res
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
        || prev_source.contains("// @")
    {
        return None;
    }
    let prev_graph = prev_res.graph.as_ref()?;
    let prev_ast = prev_res.ast.as_ref()?;
    let (old_ms, old_me) = find_mix_block_span_with_ast(prev_source, Some(prev_ast))
        .or_else(|| find_single_mix_block_byte_span(prev_source))?;
    if old_ms != new_ms
        || prev_source.as_bytes().get(..old_ms) != new_source.as_bytes().get(..new_ms)
        || prev_source.as_bytes().get(old_me..) != new_source.as_bytes().get(new_me..)
    {
        return None;
    }
    let old_mb = prev_ast.body.iter().find_map(|s| match s {
        Statement::Mix(b) => Some(b),
        _ => None,
    })?;
    let old_end_line = 1 + prev_source[..old_me]
        .bytes()
        .filter(|&b| b == b'\n')
        .count();
    let new_end_line = 1 + new_source[..new_me].bytes().filter(|&b| b == b'\n').count();
    if old_end_line != new_end_line && !prev_res.diagnostics.is_empty() {
        return None;
    }
    let base_lines = new_source[..new_ms].bytes().filter(|&b| b == b'\n').count();
    let new_mb = parse_shifted_mix_slice(&new_source[new_ms..new_me], new_ms, base_lines)?;
    if !mix_rows_eligible_for_strip_patch(&old_mb.rows, &new_mb.rows, prev_graph) {
        return None;
    }

    let mut graph = prev_graph.clone();
    for (o_row, n_row) in old_mb.rows.iter().zip(new_mb.rows.iter()) {
        if n_row.is_master() || o_row == n_row {
            continue;
        }
        let target_id = n_row.target.trim();
        let is_muted = n_row.is_muted();
        let fader_gain_lin = if is_muted {
            0.0
        } else if let Some(db) = n_row.gain_db {
            if !db.is_finite() || db <= -119.9 {
                0.0
            } else {
                f64::from(audio_engine::fast_math::db_to_linear(db as f32))
            }
        } else {
            1.0
        };
        let pan_val = n_row.pan().unwrap_or(0.0) as f32;
        if n_row.pan().is_some() {
            let root_id = crate::evaluator::routing_graph::find_root_generator(
                target_id,
                &graph.nodes,
                &graph.connections,
            );
            if let Some(root_node) = graph.nodes.get_mut(&root_id) {
                root_node
                    .params
                    .entry("keyboard_pan".to_string())
                    .or_insert_with(|| serde_json::Value::from(0.0_f64));
            }
        }
        let strip_id = format!("{target_id}_strip");
        if let Some(strip) = graph.nodes.get_mut(&strip_id) {
            strip.params.insert(
                PARAM_GAIN.to_string(),
                serde_json::Value::from(fader_gain_lin),
            );
            if pan_val.abs() > 1e-6 {
                strip
                    .params
                    .insert(PARAM_PAN.to_string(), serde_json::Value::from(pan_val));
            } else {
                strip.params.remove(PARAM_PAN);
            }
            if is_muted {
                strip
                    .params
                    .insert(PARAM_MUTED.to_string(), serde_json::Value::Bool(true));
            } else {
                strip.params.remove(PARAM_MUTED);
            }
            if let Some(color) = n_row.color() {
                let color_val = serde_json::Value::String(String::from(color));
                strip.params.insert("color".to_string(), color_val.clone());
                if let Some(tnode) = graph.nodes.get_mut(target_id) {
                    tnode.params.insert("color".to_string(), color_val);
                }
            } else {
                strip.params.remove("color");
            }
        }
    }

    let byte_delta = (new_source.len() as isize) - (prev_source.len() as isize);
    if byte_delta != 0 {
        let mut any_shifted = false;
        for ev in &mut graph.events {
            for sp in &mut ev.source_spans {
                if sp.start_byte >= old_me {
                    shift_span_after(sp, old_me, byte_delta);
                    any_shifted = true;
                }
            }
        }
        if any_shifted {
            graph.reserve_lazy_active_source_spans_index();
        }
    }

    let mut new_ast = prev_ast.clone();
    for stmt in &mut new_ast.body {
        match stmt {
            Statement::Mix(mb) => *mb = new_mb.clone(),
            Statement::Song(sb) if byte_delta != 0 => {
                if let Some((ss, se)) = &mut sb.span
                    && *ss >= old_me
                {
                    *ss = (*ss as isize + byte_delta).max(0) as usize;
                    *se = (*se as isize + byte_delta).max(0) as usize;
                }
            }
            _ => {}
        }
    }

    Some(CompileResult {
        ast: Some(new_ast),
        graph: Some(graph),
        diagnostics: prev_res.diagnostics.clone(),
    })
}

/// Finds the byte offset of the trailing top-level `mix { }` / `song { }` / `live { }` tail block.
#[must_use]
pub fn find_clean_tail_block_byte_start(source: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let bytes = source.as_bytes();
    let mut i = 0usize;
    let mut first_tail: Option<usize> = None;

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
        match b {
            b'"' => in_str = true,
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth -= 1,
            b'\n' => {
                let line_start = i + 1;
                if depth == 0 && line_start < bytes.len() {
                    let rest = &source[line_start..];
                    let trimmed = rest.trim_start_matches([' ', '\t']);
                    let is_mix = trimmed
                        .strip_prefix("mix")
                        .is_some_and(|r| r.trim_start().starts_with('{'));
                    let is_song = trimmed
                        .strip_prefix("song")
                        .is_some_and(|r| r.trim_start().starts_with('{'));
                    if is_mix || is_song {
                        first_tail.get_or_insert(line_start);
                    } else if first_tail.is_some()
                        && !trimmed.is_empty()
                        && !trimmed.starts_with("//")
                        && !trimmed.starts_with('\n')
                        && !trimmed.starts_with('\r')
                    {
                        // Canonical `vibe fmt` places `mix {}` before `#section` blocks (`SPEC.md` §2):
                        // reset `first_tail` so a trailing `song {}` block still resolves cleanly.
                        first_tail = None;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    first_tail
}

struct PrefixByteShift {
    threshold: usize,
    delta: isize,
}

fn apply_prefix_shifts(span: &mut ByteSpan, shifts: &[PrefixByteShift]) {
    for s in shifts {
        shift_span_after(span, s.threshold, s.delta);
    }
}

fn apply_prefix_shifts_opt(span: &mut Option<ByteSpan>, shifts: &[PrefixByteShift]) {
    if let Some(sp) = span {
        apply_prefix_shifts(sp, shifts);
    }
}

fn find_single_bpm_line_span(prefix: &str) -> Option<(usize, usize)> {
    let mut found = None;
    let mut offset = 0usize;
    for line in prefix.split_inclusive('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.starts_with("bpm:") {
            if found.is_some() {
                return None;
            }
            let end = offset + line.trim_end_matches(['\r', '\n']).len();
            found = Some((offset, end));
        }
        offset += line.len();
    }
    found
}

fn match_prefix_bpm_mix_shifts(old_prefix: &str, new_prefix: &str) -> Option<Vec<PrefixByteShift>> {
    if old_prefix.bytes().filter(|&b| b == b'\n').count()
        != new_prefix.bytes().filter(|&b| b == b'\n').count()
    {
        return None;
    }
    let old_bpm = find_single_bpm_line_span(old_prefix);
    let new_bpm = find_single_bpm_line_span(new_prefix);
    let old_mix = find_single_mix_block_byte_span(old_prefix);
    let new_mix = find_single_mix_block_byte_span(new_prefix);

    let mut pairs: Vec<((usize, usize), (usize, usize))> = Vec::new();
    match (old_bpm, new_bpm) {
        (Some(ob), Some(nb)) if old_prefix[ob.0..ob.1] != new_prefix[nb.0..nb.1] => {
            pairs.push((ob, nb));
        }
        (None, None) | (Some(_), Some(_)) => {}
        _ => return None,
    }
    match (old_mix, new_mix) {
        (Some(om), Some(nm)) if old_prefix[om.0..om.1] != new_prefix[nm.0..nm.1] => {
            if old_prefix[om.0..om.1]
                .bytes()
                .filter(|&b| b == b'\n')
                .count()
                != new_prefix[nm.0..nm.1]
                    .bytes()
                    .filter(|&b| b == b'\n')
                    .count()
            {
                return None;
            }
            pairs.push((om, nm));
        }
        (None, None) | (Some(_), Some(_)) => {}
        _ => return None,
    }
    if pairs.is_empty() {
        return None;
    }
    pairs.sort_by_key(|(o, _)| o.0);
    for w in pairs.windows(2) {
        if w[0].0.1 > w[1].0.0 || w[0].1.1 > w[1].1.0 {
            return None;
        }
    }
    let mut old_cur = 0usize;
    let mut new_cur = 0usize;
    let mut cum_delta = 0isize;
    let mut shifts = Vec::with_capacity(pairs.len());
    for ((os, oe), (ns, ne)) in pairs {
        if old_prefix.get(old_cur..os) != new_prefix.get(new_cur..ns) {
            return None;
        }
        let delta = ((ne - ns) as isize) - ((oe - os) as isize);
        if delta != 0 {
            let shifted_end = (oe as isize + cum_delta).max(0) as usize;
            shifts.push(PrefixByteShift {
                threshold: shifted_end,
                delta,
            });
            cum_delta += delta;
        }
        old_cur = oe;
        new_cur = ne;
    }
    if old_prefix.get(old_cur..) != new_prefix.get(new_cur..) {
        return None;
    }
    Some(shifts)
}

fn clone_and_shift_lens_prefix(
    prev_lens: &TonaDocumentLens,
    shifts: &[PrefixByteShift],
) -> TonaDocumentLens {
    let mut out = prev_lens.clone();
    if shifts.is_empty() {
        return out;
    }
    for seq in &mut out.melodic_sequences {
        apply_prefix_shifts(&mut seq.array_span, shifts);
        apply_prefix_shifts_opt(&mut seq.expression_span, shifts);
    }
    for pat in &mut out.drum_patterns {
        apply_prefix_shifts(&mut pat.call_span, shifts);
    }
    for rack in &mut out.drum_racks {
        apply_prefix_shifts(&mut rack.declaration_span, shifts);
    }
    for inst in &mut out.instruments {
        apply_prefix_shifts(&mut inst.declaration_span, shifts);
        apply_prefix_shifts_opt(&mut inst.pipe_span, shifts);
        for fx in &mut inst.effects {
            apply_prefix_shifts(&mut fx.hop_span, shifts);
        }
    }
    for chain in &mut out.device_chains {
        apply_prefix_shifts(&mut chain.base_span, shifts);
        apply_prefix_shifts(&mut chain.declaration_span, shifts);
        for dev in &mut chain.devices {
            for s in shifts {
                if dev.leading_ws_start_byte >= s.threshold {
                    dev.leading_ws_start_byte =
                        (dev.leading_ws_start_byte as isize + s.delta).max(0) as usize;
                }
            }
            apply_prefix_shifts(&mut dev.span, shifts);
        }
    }
    for eq in &mut out.eq_lenses {
        apply_prefix_shifts_opt(&mut eq.call_span, shifts);
        for band in &mut eq.bands {
            apply_prefix_shifts_opt(&mut band.freq_span, shifts);
            apply_prefix_shifts_opt(&mut band.gain_span, shifts);
            apply_prefix_shifts_opt(&mut band.q_span, shifts);
            apply_prefix_shifts_opt(&mut band.shape_span, shifts);
        }
    }
    for flt in &mut out.filter_lenses {
        apply_prefix_shifts_opt(&mut flt.cutoff_span, shifts);
        apply_prefix_shifts_opt(&mut flt.resonance_span, shifts);
        apply_prefix_shifts_opt(&mut flt.call_span, shifts);
    }
    for adsr in &mut out.adsr_lenses {
        apply_prefix_shifts_opt(&mut adsr.attack_span, shifts);
        apply_prefix_shifts_opt(&mut adsr.decay_span, shifts);
        apply_prefix_shifts_opt(&mut adsr.sustain_span, shifts);
        apply_prefix_shifts_opt(&mut adsr.release_span, shifts);
        apply_prefix_shifts_opt(&mut adsr.call_span, shifts);
    }
    for m in &mut out.modulators.declarations {
        apply_prefix_shifts(&mut m.span, shifts);
    }
    for r in &mut out.modulators.routes {
        apply_prefix_shifts(&mut r.span, shifts);
        apply_prefix_shifts_opt(&mut r.depth_span, shifts);
    }
    for r in &mut out.modulation_routes {
        apply_prefix_shifts(&mut r.span, shifts);
        apply_prefix_shifts_opt(&mut r.depth_span, shifts);
    }
    for tm in &mut out.track_modulators {
        apply_prefix_shifts(&mut tm.span, shifts);
    }
    out
}

/// Attempts a lossless incremental [`TonaDocumentLens`] update when `new_source` shares the entire
/// declaration + `#section` prefix with a cached lens (exact or differing only in scalar `bpm:` /
/// `mix {}`) and only the `mix {}` / `song {}` tail changed.
#[must_use]
pub(super) fn try_incremental_tail_lens(
    cache: &VecDeque<(String, Arc<TonaDocumentLens>)>,
    new_source: &str,
    compile_res: &CompileResult,
) -> Option<TonaDocumentLens> {
    let graph = compile_res.graph.as_ref()?;
    let new_tail = find_clean_tail_block_byte_start(new_source)?;
    if new_tail == 0 {
        return None;
    }
    let (split_byte, prev_lens, exact_tail) = if let Some((_, exact_l)) =
        cache.iter().rev().find(|(prev_source, _)| {
            find_clean_tail_block_byte_start(prev_source) == Some(new_tail)
                && prev_source.as_bytes().get(..new_tail) == new_source.as_bytes().get(..new_tail)
        }) {
        (new_tail, exact_l, true)
    } else if let Some((prev_tail, ext_l)) = cache.iter().rev().find_map(|(prev_source, prev_l)| {
        let pt = find_clean_tail_block_byte_start(prev_source)?;
        let appended = new_source.get(pt..new_tail)?;
        (pt < new_tail
            && prev_source.as_bytes().get(..pt) == new_source.as_bytes().get(..pt)
            && appended.trim_start().starts_with('#')
            && !appended.contains("\nmix "))
        .then_some((pt, prev_l))
    }) {
        (prev_tail, ext_l, false)
    } else {
        return try_incremental_decl_invariant_lens(cache, new_source, new_tail, compile_res)
            .or_else(|| {
                try_incremental_prefix_shifted_lens(cache, new_source, new_tail, compile_res)
            });
    };
    let tail_slice = &new_source[split_byte..];
    if tail_slice.contains("->")
        || tail_slice.contains("VideoOut")
        || tail_slice.contains("sidechain")
        || tail_slice.contains("DrumRack")
        || tail_slice.contains("drum_rack")
    {
        return None;
    }

    let prefix_lines = new_source[..split_byte]
        .bytes()
        .filter(|&b| b == b'\n')
        .count();
    let mut tail_lexer = Lexer::new(tail_slice);
    let mut tail_tokens = match tail_lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Incremental tail lens lexer fallback");
            return None;
        }
    };
    let mut tail_sem = get_semantic_tokens_with_tokens(tail_slice, &tail_tokens);
    for st in &mut tail_sem {
        st.line += prefix_lines;
    }
    for tok in &mut tail_tokens {
        tok.start.line += prefix_lines;
        tok.end.line += prefix_lines;
        tok.start.offset += split_byte;
        tok.end.offset += split_byte;
    }

    let prefix_sem_len = prev_lens
        .semantic_tokens
        .partition_point(|t| t.line <= prefix_lines);
    let mut semantic_tokens = Vec::with_capacity(prefix_sem_len + tail_sem.len());
    semantic_tokens.extend_from_slice(&prev_lens.semantic_tokens[..prefix_sem_len]);
    semantic_tokens.append(&mut tail_sem);

    let mut in_code_values: Vec<_> = prev_lens
        .in_code_values
        .iter()
        .filter(|v| v.span.end_byte <= split_byte)
        .cloned()
        .collect();
    let initial_vars: Vec<(String, String)> = prev_lens
        .instruments
        .iter()
        .map(|inst| (inst.instrument_id.clone(), inst.module_type.clone()))
        .collect();
    let prior_sections: Vec<String> = prev_lens
        .sections
        .iter()
        .filter(|s| s.statement_span.end_byte <= split_byte)
        .map(|s| s.name.clone())
        .collect();
    let mut init_owner = "global".to_string();
    let mut init_module = String::new();
    let mut last_owner_byte = 0usize;
    for inst in &prev_lens.instruments {
        if inst.declaration_span.end_byte <= split_byte
            && inst.declaration_span.end_byte >= last_owner_byte
        {
            init_owner.clone_from(&inst.instrument_id);
            init_module.clone_from(&inst.module_type);
            last_owner_byte = inst.declaration_span.end_byte;
        }
    }
    if let Some((_, me)) = find_single_mix_block_byte_span(&new_source[..split_byte])
        && me >= last_owner_byte
    {
        init_owner = "global".to_string();
        init_module.clear();
        last_owner_byte = me;
    }
    for v in &in_code_values {
        if v.span.start_byte >= last_owner_byte
            && let Some((_, m)) = initial_vars.iter().find(|(id, _)| id == &v.owner_id)
        {
            init_owner.clone_from(&v.owner_id);
            init_module.clone_from(m);
            last_owner_byte = v.span.end_byte;
        }
    }
    let mut tail_values = super::values::extract_in_code_values_with_context(
        new_source,
        &tail_tokens,
        &initial_vars,
        &prior_sections,
        &init_owner,
        &init_module,
    );
    in_code_values.append(&mut tail_values);

    let sections_reusable = exact_tail
        && tail_slice
            .trim_start_matches([' ', '\t'])
            .strip_prefix("song")
            .is_some_and(|r| r.trim_start().starts_with('{'))
        && !prev_lens.sections.is_empty()
        && prev_lens.sections.iter().all(|sec| {
            let key = sec.name.trim_start_matches('#').to_ascii_lowercase();
            graph.sections.iter().any(|(gk, &(gs, gd))| {
                gk.eq_ignore_ascii_case(&key)
                    && (gs - sec.start_beat).abs() < 1e-4
                    && (gd - sec.duration_beats).abs() < 1e-4
            })
        });
    let sections = if sections_reusable {
        prev_lens.sections.clone()
    } else if !exact_tail {
        let mut secs: Vec<_> = prev_lens
            .sections
            .iter()
            .filter(|s| s.statement_span.end_byte <= split_byte)
            .cloned()
            .collect();
        let initial_beat = secs.last().map_or(0.0, |s| s.start_beat + s.duration_beats);
        let mut appended_secs = super::arrangement_and_fx::extract_appended_sections_with_ast(
            new_source,
            &tail_tokens,
            compile_res.ast.as_ref(),
            &prev_lens.instruments,
            secs.len(),
            initial_beat,
        );
        secs.append(&mut appended_secs);
        secs
    } else {
        let mut full_lexer = Lexer::new(new_source);
        let full_tokens = match full_lexer.tokenize() {
            Ok(toks) => toks,
            Err(err) => {
                tracing::debug!(error = %err, "Incremental full lens lexer fallback");
                return None;
            }
        };
        super::arrangement_and_fx::extract_sections_and_routing_with_ast(
            new_source,
            &full_tokens,
            compile_res.ast.as_ref(),
        )
        .0
    };
    let (melodic_sequences, drum_patterns) = if exact_tail {
        (
            prev_lens.melodic_sequences.clone(),
            prev_lens.drum_patterns.clone(),
        )
    } else {
        let mut mels: Vec<_> = prev_lens
            .melodic_sequences
            .iter()
            .filter(|m| m.array_span.end_byte <= split_byte)
            .cloned()
            .collect();
        let base_mel = mels.len();
        let mut tail_mels = super::piano_roll::extract_melodic_sequences_with_base(
            new_source,
            &tail_tokens,
            &graph.root,
            &graph.scale,
            base_mel,
        );
        mels.append(&mut tail_mels);

        let mut drms: Vec<_> = prev_lens
            .drum_patterns
            .iter()
            .filter(|d| d.call_span.end_byte <= split_byte)
            .cloned()
            .collect();
        let base_drm = drms.len();
        let mut tail_drms = super::drums::extract_drum_patterns_with_instruments(
            new_source,
            &tail_tokens,
            &prev_lens.instruments,
            base_drm,
        );
        drms.append(&mut tail_drms);
        (mels, drms)
    };
    let mix_rows = get_mix_block_rows_with_ast(new_source, compile_res.ast.as_ref())
        .map_or_else(Vec::new, |(rows, _)| rows);

    Some(TonaDocumentLens {
        bpm: graph.bpm,
        root: graph.root.clone(),
        scale: graph.scale.clone(),
        scale_pitches: prev_lens.scale_pitches.clone(),
        chromatic_pitches: prev_lens.chromatic_pitches.clone(),
        semantic_tokens,
        diagnostics: compile_res.diagnostics.clone(),
        in_code_values,
        melodic_sequences,
        drum_patterns,
        drum_racks: prev_lens.drum_racks.clone(),
        sections,
        instruments: prev_lens.instruments.clone(),
        device_chains: prev_lens.device_chains.clone(),
        eq_lenses: prev_lens.eq_lenses.clone(),
        filter_lenses: prev_lens.filter_lenses.clone(),
        adsr_lenses: prev_lens.adsr_lenses.clone(),
        modulators: prev_lens.modulators.clone(),
        modulation_routes: prev_lens.modulation_routes.clone(),
        track_modulators: prev_lens.track_modulators.clone(),
        mix_rows,
        track_groups: prev_lens.track_groups.clone(),
        factory_presets: prev_lens.factory_presets.clone(),
        active_preset_args: prev_lens.active_preset_args.clone(),
        sidechain_routes: prev_lens.sidechain_routes.clone(),
        available_sidechain_sources: prev_lens.available_sidechain_sources.clone(),
        loop_region_beats: graph.loop_region_beats,
        loop_enabled: graph.loop_enabled,
        entry_beat: graph.entry_beat,
        markers: graph.markers.clone(),
        video_stage: prev_lens.video_stage.clone(),
    })
}

/// Fallback incremental [`TonaDocumentLens`] refresh when `bpm:` and/or `mix {}` before `#section`
/// changed byte width (preserving line counts) alongside a `mix {}` / `song {}` tail update.
#[must_use]
fn try_incremental_prefix_shifted_lens(
    cache: &VecDeque<(String, Arc<TonaDocumentLens>)>,
    new_source: &str,
    new_tail: usize,
    compile_res: &CompileResult,
) -> Option<TonaDocumentLens> {
    let graph = compile_res.graph.as_ref()?;
    let tail_slice = &new_source[new_tail..];
    if tail_slice.contains("->")
        || tail_slice.contains("VideoOut")
        || tail_slice.contains("sidechain")
        || tail_slice.contains("DrumRack")
        || tail_slice.contains("drum_rack")
    {
        return None;
    }
    let new_prefix = &new_source[..new_tail];
    let mut shifted = cache.iter().rev().find_map(|(prev_source, pl)| {
        let old_tail = find_clean_tail_block_byte_start(prev_source)?;
        if old_tail == 0 {
            return None;
        }
        let shifts = match_prefix_bpm_mix_shifts(&prev_source[..old_tail], new_prefix)?;
        Some(clone_and_shift_lens_prefix(pl, &shifts))
    })?;

    let mut full_lexer = Lexer::new(new_source);
    let full_tokens = match full_lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Shifted-prefix lens lexer fallback");
            return None;
        }
    };
    shifted.bpm = graph.bpm;
    shifted.root.clone_from(&graph.root);
    shifted.scale.clone_from(&graph.scale);
    shifted.semantic_tokens = get_semantic_tokens_with_tokens(new_source, &full_tokens);
    shifted.diagnostics.clone_from(&compile_res.diagnostics);
    shifted.in_code_values = extract_in_code_values(new_source, &full_tokens);
    shifted.sections = super::arrangement_and_fx::extract_sections_and_routing_with_ast(
        new_source,
        &full_tokens,
        compile_res.ast.as_ref(),
    )
    .0;
    shifted.mix_rows = get_mix_block_rows_with_ast(new_source, compile_res.ast.as_ref())
        .map_or_else(Vec::new, |(rows, _)| rows);
    shifted.loop_region_beats = graph.loop_region_beats;
    shifted.loop_enabled = graph.loop_enabled;
    shifted.entry_beat = graph.entry_beat;
    shifted.markers.clone_from(&graph.markers);
    Some(shifted)
}
