//! AST-backed folder-bus & scoped-kit track groups, ungrouping, batch mix/delete, and section
//! inheritance (`< #base`) convenience mutators (`SPEC.md` §8, §10, §12, §19).

mod batch_and_variations;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

pub use batch_and_variations::{
    create_section_variation_in_source, delete_tracks_in_source, set_tracks_color_in_source,
    unmute_all_tracks_in_source,
};
use serde::{Deserialize, Serialize};

use super::{
    SurgicalEditResult, arrangement_and_fx::chain_mutations::sanitize_instrument_identifier,
    compile_cached, mix, workspace::track_directives::delete_track_in_source,
};
use crate::{
    ast::{Expression, MixProp, MixRow, MixSend, Program, Statement},
    formatter::tona_fmt,
    lexer::Lexer,
    parser::Parser,
    types::{Token, TokenType, constants::SEVERITY_ERROR},
    workspace::ownership::{ItemKind, segment_items},
};

const BUS_CALLEE: &str = "Bus";
const SCOPED_KIT_SEP: &str = "__";
pub(super) const MASTER_NAMES: [&str; 4] = ["master", "out", "master1_2", "master 1/2"];

/// Direct-AST projection of a folder `Bus(member1, member2, ...)` or scoped `name = kit { ... }`
/// group declaration (`SPEC.md` §8 & §10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackGroupLens {
    /// Declared summing bus or scoped-kit identifier (e.g. `"drums"`, `"dry"`).
    pub bus_id: String,
    /// Ordered member track identifiers summed by `bus_id`.
    pub members: Vec<String>,
    /// `true` when `bus_id` was desugared from a scoped `name = kit { ... }` block.
    #[serde(default)]
    pub is_scoped_kit: bool,
}

fn peel_base_call(expr: &Expression) -> Option<(&str, &[Expression])> {
    let mut cur = expr;
    loop {
        match cur {
            Expression::MethodCall { object, .. } => cur = object.as_ref(),
            Expression::FunctionCall { callee, args, .. } => {
                return Some((callee.as_str(), args.as_slice()));
            }
            _ => return None,
        }
    }
}

pub(super) fn parse_program_fallback(source: &str) -> Option<Program> {
    let tokens = match Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(err) => {
            tracing::debug!(error = %err, "parse_program_fallback lexer error");
            return None;
        }
    };
    let mut parser = Parser::new(tokens);
    let prog = parser.parse();
    let has_fatal = parser
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR);
    if has_fatal && prog.body.is_empty() {
        None
    } else {
        Some(prog)
    }
}

fn extract_bus_decl_from_stmt(stmt: &Statement) -> Option<TrackGroupLens> {
    let (bus_id, rhs) = match stmt {
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            value,
            ..
        } => (name.as_str(), value),
        Statement::Declaration {
            name,
            init: Some(value),
            ..
        } => (name.as_str(), value),
        _ => return None,
    };
    let (callee, args) = peel_base_call(rhs)?;
    if callee != BUS_CALLEE || args.is_empty() {
        return None;
    }
    let mut members = Vec::with_capacity(args.len());
    for arg in args {
        if let Expression::Identifier { name, .. } = arg {
            let trimmed = name.as_str().trim();
            if !trimmed.is_empty() && !MASTER_NAMES.iter().any(|m| m.eq_ignore_ascii_case(trimmed))
            {
                members.push(trimmed.to_string());
            }
        }
    }
    if members.is_empty() {
        return None;
    }
    let kit_prefix = format!("{bus_id}{SCOPED_KIT_SEP}");
    let is_scoped_kit = members.iter().all(|m| m.starts_with(&kit_prefix));
    Some(TrackGroupLens {
        bus_id: bus_id.to_string(),
        members,
        is_scoped_kit,
    })
}

/// Extracts all folder `Bus(member1, member2, ...)` (single- or multi-line, with or without chained
/// `.device(...)` FX) and scoped `name = kit { ... }` groups from `source` / `ast_opt`.
#[must_use]
pub fn extract_track_groups(source: &str, ast_opt: Option<&Program>) -> Vec<TrackGroupLens> {
    let owned_prog;
    let prog = if let Some(p) = ast_opt {
        p
    } else if let Some(parsed) = parse_program_fallback(source) {
        owned_prog = parsed;
        &owned_prog
    } else {
        return Vec::new();
    };

    let mut groups = Vec::new();
    for stmt in &prog.body {
        if let Some(group) = extract_bus_decl_from_stmt(stmt) {
            if let Some(existing) = groups
                .iter_mut()
                .find(|g: &&mut TrackGroupLens| g.bus_id.eq_ignore_ascii_case(&group.bus_id))
            {
                *existing = group;
            } else {
                groups.push(group);
            }
        }
    }
    groups
}

#[derive(Debug, Clone)]
struct BusParenSpan {
    bus_id: String,
    args_start_byte: usize,
    args_end_byte: usize,
    members: Vec<String>,
    preserved_kwargs: Vec<String>,
}

impl BusParenSpan {
    fn format_args(&self, members: &[String]) -> String {
        let mut parts: Vec<&str> = Vec::with_capacity(members.len() + self.preserved_kwargs.len());
        for member in members {
            parts.push(member.as_str());
        }
        for kw in &self.preserved_kwargs {
            parts.push(kw.as_str());
        }
        parts.join(", ")
    }
}

fn find_matching_rparen(tokens: &[Token], open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open_idx) {
        if tok.token_type == TokenType::LParen {
            depth += 1;
        } else if tok.token_type == TokenType::RParen {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn find_multiline_bus_paren_spans(source: &str, tokens: &[Token]) -> Vec<BusParenSpan> {
    let mut spans = Vec::new();
    let mut idx = 0usize;
    let mut brace_depth = 0usize;
    while idx < tokens.len() {
        match tokens[idx].token_type {
            TokenType::LBrace => {
                brace_depth += 1;
                idx += 1;
                continue;
            }
            TokenType::RBrace => {
                brace_depth = brace_depth.saturating_sub(1);
                idx += 1;
                continue;
            }
            _ => {}
        }
        if brace_depth == 0 {
            let lhs_idx = if tokens[idx].token_type == TokenType::Let {
                idx + 1
            } else {
                idx
            };
            if let Some(lhs_tok) = tokens.get(lhs_idx)
                && lhs_tok.token_type == TokenType::Ident
                && tokens
                    .get(lhs_idx + 1)
                    .is_some_and(|t| t.token_type == TokenType::Assign)
                && let Some(callee_tok) = tokens.get(lhs_idx + 2)
                && callee_tok.token_type == TokenType::Ident
                && callee_tok.value == BUS_CALLEE
                && tokens
                    .get(lhs_idx + 3)
                    .is_some_and(|t| t.token_type == TokenType::LParen)
                && let Some(rparen_idx) = find_matching_rparen(tokens, lhs_idx + 3)
            {
                let args_start_byte = tokens[lhs_idx + 3].end.offset;
                let args_end_byte = tokens[rparen_idx].start.offset;
                let inner_tokens = &tokens[(lhs_idx + 4)..rparen_idx];
                let mut members = Vec::new();
                let mut preserved_kwargs = Vec::new();
                let mut depth = 0usize;
                let mut seg_start = 0usize;
                for (rel_i, tok) in inner_tokens.iter().enumerate() {
                    match tok.token_type {
                        TokenType::LParen | TokenType::LBracket | TokenType::LBrace => depth += 1,
                        TokenType::RParen | TokenType::RBracket | TokenType::RBrace => {
                            depth = depth.saturating_sub(1);
                        }
                        TokenType::Comma if depth == 0 => {
                            let seg = &inner_tokens[seg_start..rel_i];
                            if seg.len() == 1 && seg[0].token_type == TokenType::Ident {
                                members.push(seg[0].value.to_string());
                            } else if let (Some(first), Some(last)) = (seg.first(), seg.last()) {
                                let s = first.start.offset.min(source.len());
                                let e = last.end.offset.min(source.len());
                                if s < e {
                                    let raw_kw = source[s..e].trim();
                                    if !raw_kw.is_empty() {
                                        preserved_kwargs.push(raw_kw.to_string());
                                    }
                                }
                            }
                            seg_start = rel_i + 1;
                        }
                        _ => {}
                    }
                }
                let tail_seg = &inner_tokens[seg_start..];
                if tail_seg.len() == 1 && tail_seg[0].token_type == TokenType::Ident {
                    members.push(tail_seg[0].value.to_string());
                } else if let (Some(first), Some(last)) = (tail_seg.first(), tail_seg.last()) {
                    let s = first.start.offset.min(source.len());
                    let e = last.end.offset.min(source.len());
                    if s < e {
                        let raw_kw = source[s..e].trim();
                        if !raw_kw.is_empty() {
                            preserved_kwargs.push(raw_kw.to_string());
                        }
                    }
                }
                spans.push(BusParenSpan {
                    bus_id: lhs_tok.value.to_string(),
                    args_start_byte,
                    args_end_byte,
                    members,
                    preserved_kwargs,
                });
                idx = rparen_idx + 1;
                continue;
            }
        }
        idx += 1;
    }
    spans
}

pub(super) fn has_mix_send_targeting(source: &str, bus_id: &str) -> bool {
    let Some((rows, _)) = mix::get_mix_block_rows(source) else {
        return false;
    };
    rows.iter().any(|row| {
        row.props.iter().any(|prop| {
            matches!(
                prop,
                MixProp::Send(MixSend { bus, .. }) if bus.eq_ignore_ascii_case(bus_id)
            )
        })
    })
}

pub(super) fn finalize_canonical_result(original: &str, candidate: String) -> SurgicalEditResult {
    let formatted = tona_fmt(&candidate);
    let diagnostics = compile_cached(&formatted).diagnostics;
    SurgicalEditResult {
        new_source: formatted,
        edit_start_byte: 0,
        edit_end_byte: original.len(),
        replacement_text: String::new(),
        diagnostics,
    }
}

fn colocate_group_rows_in_mix(source: &str, bus_id: &str, members: &[String]) -> String {
    let Some((rows, span)) = mix::get_mix_block_rows(source) else {
        return source.to_string();
    };
    if rows.is_empty() {
        return source.to_string();
    }
    let is_member = |target: &str| members.iter().any(|m| m.eq_ignore_ascii_case(target));
    let bus_row = rows
        .iter()
        .find(|r| r.target.eq_ignore_ascii_case(bus_id))
        .cloned();
    let Some(bus_row_val) = bus_row else {
        return source.to_string();
    };
    let mut member_rows: Vec<MixRow> = Vec::new();
    for m in members {
        if let Some(r) = rows.iter().find(|r| r.target.eq_ignore_ascii_case(m)) {
            member_rows.push(r.clone());
        }
    }
    if member_rows.is_empty() {
        return source.to_string();
    }

    let mut reordered: Vec<MixRow> = Vec::with_capacity(rows.len());
    let mut inserted_group = false;
    for row in &rows {
        if row.target.eq_ignore_ascii_case(bus_id) {
            continue;
        }
        if is_member(&row.target) {
            if !inserted_group {
                reordered.push(bus_row_val.clone());
                reordered.extend(member_rows.iter().cloned());
                inserted_group = true;
            }
            continue;
        }
        if !inserted_group && row.target.eq_ignore_ascii_case(mix::KW_MASTER) {
            reordered.push(bus_row_val.clone());
            reordered.extend(member_rows.iter().cloned());
            inserted_group = true;
        }
        reordered.push(row.clone());
    }
    if !inserted_group {
        reordered.push(bus_row_val);
        reordered.extend(member_rows);
    }

    let block_text = mix::format_mix_block_rows(&reordered);
    let s = span.0.min(source.len());
    let e = span.1.min(source.len());
    let mut out = String::with_capacity(source.len() + 16);
    out.push_str(&source[..s]);
    out.push_str(&block_text);
    out.push_str(&source[e..]);
    out
}

fn is_valid_ident_token(s: &str) -> bool {
    let trimmed = s.trim();
    !trimmed.is_empty()
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !trimmed.as_bytes()[0].is_ascii_digit()
}

pub(super) fn is_valid_color_tag(raw: &str) -> bool {
    let trimmed = raw.trim();
    let body = trimmed.strip_prefix('#').unwrap_or(trimmed);
    !body.is_empty() && body.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn has_non_folder_binding_collision(
    source: &str,
    groups: &[TrackGroupLens],
    bus_name: &str,
) -> bool {
    if groups
        .iter()
        .any(|g| !g.is_scoped_kit && g.bus_id.eq_ignore_ascii_case(bus_name))
    {
        return false;
    }
    if groups
        .iter()
        .any(|g| g.is_scoped_kit && g.bus_id.eq_ignore_ascii_case(bus_name))
    {
        return true;
    }
    for item in segment_items(source).items {
        match item.kind {
            ItemKind::Track { name, .. } | ItemKind::Binding { name }
                if name.eq_ignore_ascii_case(bus_name) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn would_introduce_folder_bus_cycle(
    groups: &[TrackGroupLens],
    target_bus: &str,
    added_children: &[String],
) -> bool {
    if added_children
        .iter()
        .any(|c| c.eq_ignore_ascii_case(target_bus))
    {
        return true;
    }
    let mut adj: Vec<(String, Vec<String>)> = Vec::with_capacity(groups.len() + 1);
    let mut saw_target = false;
    for g in groups {
        if g.bus_id.eq_ignore_ascii_case(target_bus) {
            let mut merged = g.members.clone();
            for c in added_children {
                if !merged.iter().any(|m| m.eq_ignore_ascii_case(c)) {
                    merged.push(c.clone());
                }
            }
            adj.push((g.bus_id.clone(), merged));
            saw_target = true;
        } else {
            let filtered: Vec<String> = g
                .members
                .iter()
                .filter(|m| !added_children.iter().any(|c| c.eq_ignore_ascii_case(m)))
                .cloned()
                .collect();
            if !filtered.is_empty() {
                adj.push((g.bus_id.clone(), filtered));
            }
        }
    }
    if !saw_target {
        adj.push((target_bus.to_string(), added_children.to_vec()));
    }

    let mut stack: Vec<String> = added_children.to_vec();
    let mut visited: Vec<String> = Vec::new();
    while let Some(cur) = stack.pop() {
        if cur.eq_ignore_ascii_case(target_bus) {
            return true;
        }
        if visited.iter().any(|v| v.eq_ignore_ascii_case(&cur)) {
            continue;
        }
        visited.push(cur.clone());
        if let Some((_, next_members)) = adj.iter().find(|(b, _)| b.eq_ignore_ascii_case(&cur)) {
            for next in next_members {
                stack.push(next.clone());
            }
        }
    }
    false
}

pub(super) fn dissolve_emptied_folder_buses_fixpoint(
    mut working: String,
    prior_folder_buses: &[String],
) -> String {
    loop {
        let remaining_groups = extract_track_groups(&working, None);
        let mut dissolved_any = false;
        for bus_id in prior_folder_buses {
            let still_has_members = remaining_groups
                .iter()
                .any(|g| g.bus_id.eq_ignore_ascii_case(bus_id));
            if !still_has_members && !has_mix_send_targeting(&working, bus_id) {
                let candidate = delete_track_in_source(&working, bus_id);
                if candidate != working {
                    working = candidate;
                    dissolved_any = true;
                }
            }
        }
        if !dissolved_any {
            break;
        }
    }
    working
}

fn ensure_all_folder_buses_after_members(mut working: String) -> String {
    let max_passes = extract_track_groups(&working, None).len().saturating_add(1);
    for _ in 0..max_passes {
        let groups = extract_track_groups(&working, None);
        let mut moved_any = false;
        for g in &groups {
            if g.is_scoped_kit {
                continue;
            }
            let next =
                ensure_bus_declared_after_members_once(&working, &g.bus_id, &g.members, true);
            if next != working {
                working = next;
                moved_any = true;
                break;
            }
        }
        if !moved_any {
            break;
        }
    }
    working
}

fn ensure_bus_declared_after_members(
    source: &str,
    bus_name: &str,
    members: &[String],
    already_declared: bool,
) -> String {
    let placed =
        ensure_bus_declared_after_members_once(source, bus_name, members, already_declared);
    ensure_all_folder_buses_after_members(placed)
}

fn ensure_bus_declared_after_members_once(
    source: &str,
    bus_name: &str,
    members: &[String],
    already_declared: bool,
) -> String {
    let segmented = segment_items(source);
    let max_member_end = segmented
        .items
        .iter()
        .filter(|item| match &item.kind {
            ItemKind::Track { name, .. } | ItemKind::Binding { name } => {
                members.iter().any(|m| m.eq_ignore_ascii_case(name))
            }
            _ => false,
        })
        .map(|item| item.end)
        .fold(0usize, usize::max);

    if already_declared {
        let Some(bus_item) = segmented.items.iter().find(|item| match &item.kind {
            ItemKind::Track { name, .. } | ItemKind::Binding { name } => {
                name.eq_ignore_ascii_case(bus_name)
            }
            _ => false,
        }) else {
            return source.to_string();
        };
        if bus_item.start >= max_member_end {
            return source.to_string();
        }
        let bus_snippet = &source[bus_item.comment_start..bus_item.end];
        let mut out = String::with_capacity(source.len() + 4);
        out.push_str(&source[..bus_item.comment_start]);
        out.push_str(&source[bus_item.end..max_member_end]);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(bus_snippet);
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&source[max_member_end..]);
        return out;
    }

    let default_insert_byte = segmented
        .items
        .iter()
        .find(|item| {
            matches!(
                item.kind,
                ItemKind::Section { .. } | ItemKind::Mix | ItemKind::Song | ItemKind::Live
            ) || (matches!(item.kind, ItemKind::Statement)
                && mix::TopLevelScanState::is_top_level_routing_or_block_line(
                    &source[item.start..item.end],
                    false,
                ))
        })
        .map_or(source.len(), |item| item.comment_start);

    let insert_byte = default_insert_byte.max(max_member_end).min(source.len());
    let decl = format!("{bus_name} = Bus({})\n", members.join(", "));
    let mut out = String::with_capacity(source.len() + decl.len() + 2);
    out.push_str(&source[..insert_byte]);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&decl);
    out.push_str(&source[insert_byte..]);
    out
}

/// Lists all folder `Bus(member1, ...)` and scoped-kit declarations in `source`.
#[must_use]
pub fn list_declared_buses_ast(source: &str) -> Vec<(String, Vec<String>)> {
    let ast_groups = extract_track_groups(source, None);
    if !ast_groups.is_empty() {
        return ast_groups
            .into_iter()
            .map(|g| (g.bus_id, g.members))
            .collect();
    }
    let tokens = match Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(err) => {
            tracing::debug!(error = %err, "list_declared_buses_ast lexer error");
            return Vec::new();
        }
    };
    find_multiline_bus_paren_spans(source, &tokens)
        .into_iter()
        .filter(|s| !s.members.is_empty())
        .map(|s| (s.bus_id, s.members))
        .collect()
}

/// Routes `track_id` into `<target_bus> = Bus(...)` (single- or multi-line) or back to `master`
/// when `target_bus` is `None`, dissolving emptied 1-member folder buses cleanly.
///
/// # Errors
/// Returns an error if `track_id` or `target_bus` is invalid, collides with a non-folder track
/// or return bus, or would introduce a folder bus cycle.
pub fn route_track_to_bus_in_source_multiline_safe(
    source: &str,
    track_id: &str,
    target_bus: Option<&str>,
) -> Result<String, String> {
    let clean_track = track_id.trim();
    if !is_valid_ident_token(clean_track) {
        return Err(format!("Invalid track identifier '{track_id}'"));
    }
    let target_clean = target_bus
        .map(str::trim)
        .filter(|b| !b.is_empty() && !MASTER_NAMES.iter().any(|m| m.eq_ignore_ascii_case(b)));
    if let Some(bus_name) = target_clean
        && !is_valid_ident_token(bus_name)
    {
        return Err(format!("Invalid bus identifier '{bus_name}'"));
    }

    let groups = extract_track_groups(source, None);
    if let Some(tgt) = target_clean {
        if has_non_folder_binding_collision(source, &groups, tgt) {
            return Err(format!(
                "Cannot route into '{tgt}': identifier already belongs to a non-folder track, return bus, or scoped kit"
            ));
        }
        let single_child = [String::from(clean_track)];
        if would_introduce_folder_bus_cycle(&groups, tgt, &single_child) {
            return Err(format!(
                "Cannot route '{clean_track}' into '{tgt}': cyclic folder bus routing is not allowed"
            ));
        }
    }

    let tokens = Lexer::new(source)
        .tokenize()
        .map_err(|e| format!("Lexer error while routing track to bus: {e}"))?;
    let bus_spans = find_multiline_bus_paren_spans(source, &tokens);

    let prior_folder_buses: Vec<String> = groups
        .iter()
        .filter(|g| !g.is_scoped_kit)
        .map(|g| g.bus_id.clone())
        .collect();

    let mut working = source.to_string();
    let mut target_bus_found = false;
    let mut target_members = alloc::vec![String::from(clean_track)];

    for span in bus_spans.iter().rev() {
        let is_target = target_clean.is_some_and(|t| span.bus_id.eq_ignore_ascii_case(t));
        if span.members.is_empty() && !is_target {
            continue;
        }
        if span.members.is_empty() && is_target {
            return Err(format!(
                "Cannot route into '{}': 0-argument Bus() is an FX return bus",
                span.bus_id
            ));
        }
        let mut updated_members: Vec<String> = span
            .members
            .iter()
            .filter(|m| !m.eq_ignore_ascii_case(clean_track))
            .cloned()
            .collect();
        if is_target {
            updated_members.push(String::from(clean_track));
            target_members.clone_from(&updated_members);
            target_bus_found = true;
        }
        if updated_members != span.members {
            working.replace_range(
                span.args_start_byte..span.args_end_byte,
                &span.format_args(&updated_members),
            );
        }
    }

    working = dissolve_emptied_folder_buses_fixpoint(working, &prior_folder_buses);

    if let Some(tgt) = target_clean {
        working =
            ensure_bus_declared_after_members(&working, tgt, &target_members, target_bus_found);
    }

    if !working.ends_with('\n') {
        working.push('\n');
    }
    Ok(working)
}

/// Groups `child_tracks` into `<bus_name> = Bus(child1, child2, ...)`.
///
/// Supports both single- and multi-line `Bus(...)` declarations, deduplicates children, dissolves
/// emptied source folder buses, co-locates `mix { }` rows, and formats canonically via `tona_fmt`.
///
/// # Errors
/// Returns an error when `bus_name` or `child_tracks` are empty, when `bus_name` collides with
/// a scoped `kit { }`, return `Bus()`, or non-`Bus` track, or when cyclic folder nesting is requested.
pub fn group_tracks_into_folder_bus_ast(
    source: &str,
    bus_name: &str,
    child_tracks: &[&str],
) -> Result<SurgicalEditResult, String> {
    let clean_bus = sanitize_instrument_identifier(bus_name);
    if clean_bus.is_empty()
        || MASTER_NAMES
            .iter()
            .any(|m| m.eq_ignore_ascii_case(&clean_bus))
    {
        return Err(String::from(
            "Folder bus name must be a non-master track identifier",
        ));
    }

    let groups = extract_track_groups(source, None);
    if groups
        .iter()
        .any(|g| g.is_scoped_kit && g.bus_id.eq_ignore_ascii_case(&clean_bus))
    {
        return Err(format!(
            "Cannot group tracks into scoped kit '{clean_bus}'; choose a distinct folder bus name"
        ));
    }
    if has_non_folder_binding_collision(source, &groups, &clean_bus) {
        return Err(format!(
            "Cannot group tracks into '{clean_bus}': identifier already belongs to a non-folder track or return bus"
        ));
    }

    let mut valid_children: Vec<String> = Vec::new();
    for raw in child_tracks {
        let c = sanitize_instrument_identifier(raw);
        if c.is_empty()
            || c.eq_ignore_ascii_case(&clean_bus)
            || MASTER_NAMES.iter().any(|m| m.eq_ignore_ascii_case(&c))
        {
            continue;
        }
        if !valid_children.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
            valid_children.push(c);
        }
    }
    if valid_children.is_empty() {
        return Err(String::from(
            "At least one child track is required to create a folder bus",
        ));
    }
    if would_introduce_folder_bus_cycle(&groups, &clean_bus, &valid_children) {
        return Err(format!(
            "Cannot group into '{clean_bus}': cyclic folder bus routing is not allowed"
        ));
    }

    let tokens = Lexer::new(source)
        .tokenize()
        .map_err(|e| format!("Lexer error while grouping tracks: {e}"))?;
    let bus_spans = find_multiline_bus_paren_spans(source, &tokens);

    let prior_folder_buses: Vec<String> = groups
        .iter()
        .filter(|g| !g.is_scoped_kit && !g.bus_id.eq_ignore_ascii_case(&clean_bus))
        .map(|g| g.bus_id.clone())
        .collect();

    let mut working = source.to_string();
    let mut target_updated = false;
    let mut final_target_members = valid_children.clone();

    for span in bus_spans.iter().rev() {
        let is_target = span.bus_id.eq_ignore_ascii_case(&clean_bus);
        if span.members.is_empty() && !is_target {
            continue;
        }
        let mut updated_members: Vec<String> = span
            .members
            .iter()
            .filter(|m| {
                is_target
                    || !valid_children
                        .iter()
                        .any(|vc| vc.eq_ignore_ascii_case(m.as_str()))
            })
            .cloned()
            .collect();

        if is_target {
            for child in &valid_children {
                if !updated_members
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(child.as_str()))
                {
                    updated_members.push(child.clone());
                }
            }
            final_target_members.clone_from(&updated_members);
            target_updated = true;
        }

        if updated_members != span.members {
            let replacement = span.format_args(&updated_members);
            working.replace_range(span.args_start_byte..span.args_end_byte, &replacement);
        }
    }

    working = dissolve_emptied_folder_buses_fixpoint(working, &prior_folder_buses);

    working = ensure_bus_declared_after_members(
        &working,
        &clean_bus,
        &final_target_members,
        target_updated,
    );

    if mix::find_mix_block_span(&working).is_some() {
        let has_bus_row = mix::get_mix_block_rows(&working).is_some_and(|(rows, _)| {
            rows.iter()
                .any(|r| r.target.eq_ignore_ascii_case(&clean_bus))
        });
        if !has_bus_row {
            working =
                mix::update_mix_row(&working, &clean_bus, &mix::TrackMixMutation::volume(0.0))?;
        }
        working = colocate_group_rows_in_mix(&working, &clean_bus, &final_target_members);
    }

    Ok(finalize_canonical_result(source, working))
}

/// Dissolves a folder `Bus(member1, member2, ...)` declaration while keeping all member tracks.
///
/// Accepts either the folder bus ID or one of its member track IDs, preserving every child track,
/// pattern, clip, FX chain, and child `mix { }` row intact.
///
/// # Errors
/// Returns an error if `bus_or_child_id` does not match an active folder bus (or targets a scoped
/// `kit { }`).
pub fn ungroup_folder_bus_in_source(
    source: &str,
    bus_or_child_id: &str,
) -> Result<SurgicalEditResult, String> {
    let clean = sanitize_instrument_identifier(bus_or_child_id);
    if clean.is_empty() {
        return Err(String::from(
            "Target folder bus identifier must not be empty",
        ));
    }
    let groups = extract_track_groups(source, None);
    let matched = groups
        .iter()
        .find(|g| g.bus_id.eq_ignore_ascii_case(&clean))
        .or_else(|| {
            groups.iter().find(|g| {
                g.members
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(clean.as_str()))
            })
        })
        .ok_or_else(|| format!("Track '{clean}' is not a folder bus or inside a folder bus"))?;

    if matched.is_scoped_kit {
        return Err(format!(
            "Scoped kit '{}' owns its drum voices directly; edit or delete the kit block instead",
            matched.bus_id
        ));
    }

    let prior_folder_buses: Vec<String> = groups
        .iter()
        .filter(|g| !g.is_scoped_kit && !g.bus_id.eq_ignore_ascii_case(&matched.bus_id))
        .map(|g| g.bus_id.clone())
        .collect();
    let updated = delete_track_in_source(source, &matched.bus_id);
    let cascaded = dissolve_emptied_folder_buses_fixpoint(updated, &prior_folder_buses);
    Ok(finalize_canonical_result(source, cascaded))
}

/// Removes a single member `track_id` from its parent folder `Bus(...)` (dissolving the parent
/// folder bus cleanly if `track_id` was its final member and no return sends target that bus).
///
/// # Errors
/// Returns an error if `track_id` is not currently a member of any non-scoped-kit folder bus.
pub fn remove_track_from_folder_bus_in_source(
    source: &str,
    track_id: &str,
) -> Result<SurgicalEditResult, String> {
    let clean = sanitize_instrument_identifier(track_id);
    if clean.is_empty() {
        return Err(String::from("Track identifier must not be empty"));
    }
    let groups = extract_track_groups(source, None);
    let parent = groups
        .iter()
        .find(|g| {
            g.members
                .iter()
                .any(|m| m.eq_ignore_ascii_case(clean.as_str()))
        })
        .ok_or_else(|| format!("Track '{clean}' is not inside a folder bus"))?;

    if parent.is_scoped_kit {
        return Err(format!(
            "Voice '{clean}' belongs to scoped kit '{}'; edit the kit block directly",
            parent.bus_id
        ));
    }

    if parent.members.len() <= 1 && !has_mix_send_targeting(source, &parent.bus_id) {
        return ungroup_folder_bus_in_source(source, &parent.bus_id);
    }

    let tokens = Lexer::new(source)
        .tokenize()
        .map_err(|e| format!("Lexer error while removing track from group: {e}"))?;
    let bus_spans = find_multiline_bus_paren_spans(source, &tokens);
    let span = bus_spans
        .iter()
        .find(|s| s.bus_id.eq_ignore_ascii_case(&parent.bus_id))
        .ok_or_else(|| {
            format!(
                "Could not locate Bus(...) declaration for '{}'",
                parent.bus_id
            )
        })?;

    let remaining: Vec<String> = span
        .members
        .iter()
        .filter(|m| !m.eq_ignore_ascii_case(&clean))
        .cloned()
        .collect();
    let mut working = source.to_string();
    working.replace_range(
        span.args_start_byte..span.args_end_byte,
        &span.format_args(&remaining),
    );
    Ok(finalize_canonical_result(source, working))
}
