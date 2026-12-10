//! AST-based transitive dependency digest for per-track frozen-stem freshness (`SPEC.md` §21.3).
//!
//! Computes a deterministic SHA-256 hex digest over everything that can influence a frozen
//! track's pre-insert, pre-mixer instrument output:
//! 1. Song-wide settings & harmonic/structural context (`bpm:`, `meter:`, `swing:`, `root:`,
//!    `scale:`, `harmony`, `alias`, `use sample_pack`, external `use`, section headers/lengths,
//!    `song { }` structural rows and `bpm`/`meter` lanes, and `live { }`).
//! 2. The transitive upstream closure `deps(track_id)` across all `.tona` files: declarations,
//!    functions, synths, presets, macros targeting `deps(track_id)`, incoming modulation/routing
//!    pipes, assignments, section pattern/lyric/automation rows, `song { }` track/rest/automation
//!    rows, and referenced `patches/*.tonarack.json` files.
//!
//! Editing an unrelated track (e.g. `hats`), post-instrument `mix { }` channel-strip levels, or
//! comments/whitespace leaves `track_id`'s digest unchanged so its frozen stem stays `Fresh`.
//! If any `.tona` file fails to lex or parse cleanly, fails closed to a whole-project digest.

use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec,
    vec::Vec,
};

use super::{ProjectTreeSnapshot, composition, compute_sha256_bytes_hex};
use crate::{
    ast::{SongBlock, SongClipContent, SongRow},
    lexer::Lexer,
    parser::Parser,
    types::{Expression, MacroBody, PresetBody, Program, Statement, constants::SEVERITY_ERROR},
};

const TRACK_DEP_DIGEST_DOMAIN: &[u8] = b"tona-track-dep-digest-v1\0";
const TRACK_FALLBACK_DIGEST_DOMAIN: &[u8] = b"tona-track-fallback-digest-v1\0";
const STRUCTURE_AUTOMATION_TARGETS: [&str; 2] = ["bpm", "meter"];

fn norm_ident(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['#', ':'])
        .to_ascii_lowercase()
}

fn root_target_ident(path: &str) -> Option<String> {
    let seg = path.trim().split('.').next()?.trim();
    if seg.is_empty() {
        None
    } else {
        Some(norm_ident(seg))
    }
}

fn root_expr_ident(expr: &Expression) -> Option<String> {
    match expr {
        Expression::Identifier { name, .. } => Some(norm_ident(name)),
        Expression::MemberAccess { object, .. } | Expression::ParamLock { target: object, .. } => {
            root_expr_ident(object)
        }
        Expression::MethodCall { object, .. } => root_expr_ident(object),
        Expression::FunctionCall { callee, .. } => Some(norm_ident(callee)),
        Expression::UnaryExpression { argument, .. } => root_expr_ident(argument),
        Expression::Probabilistic { expr: inner, .. } => root_expr_ident(inner),
        Expression::NumberLiteral { .. }
        | Expression::StringLiteral { .. }
        | Expression::NoteLiteral { .. }
        | Expression::RomanNumeral { .. }
        | Expression::SymbolTag { .. }
        | Expression::ArrayLiteral { .. }
        | Expression::ObjectLiteral { .. }
        | Expression::BinaryExpression { .. }
        | Expression::Block { .. }
        | Expression::Lambda { .. }
        | Expression::Choose { .. }
        | Expression::Rand { .. }
        | Expression::SliceTransform { .. }
        | Expression::Sweep { .. } => None,
    }
}

fn collect_expr_refs(
    expr: &Expression,
    bound: &BTreeSet<String>,
    idents: &mut BTreeSet<String>,
    strings: &mut BTreeSet<String>,
) {
    match expr {
        Expression::NumberLiteral { .. }
        | Expression::NoteLiteral { .. }
        | Expression::RomanNumeral { .. }
        | Expression::SliceTransform { .. } => {}
        Expression::StringLiteral { value, .. } => {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                strings.insert(String::from(trimmed));
            }
        }
        Expression::SymbolTag { tag, .. } => {
            let clean = norm_ident(tag);
            if !clean.is_empty() && !bound.contains(&clean) {
                idents.insert(clean);
            }
        }
        Expression::Identifier { name, .. } => {
            let clean = norm_ident(name);
            if !clean.is_empty() && !bound.contains(&clean) {
                idents.insert(clean);
            }
        }
        Expression::MemberAccess { object, .. } => {
            collect_expr_refs(object, bound, idents, strings);
        }
        Expression::ArrayLiteral { elements, .. } => {
            for el in elements {
                collect_expr_refs(el, bound, idents, strings);
            }
        }
        Expression::ObjectLiteral { properties, .. } => {
            for val in properties.values() {
                collect_expr_refs(val, bound, idents, strings);
            }
        }
        Expression::BinaryExpression { left, right, .. } => {
            collect_expr_refs(left, bound, idents, strings);
            collect_expr_refs(right, bound, idents, strings);
        }
        Expression::UnaryExpression { argument, .. } => {
            collect_expr_refs(argument, bound, idents, strings);
        }
        Expression::FunctionCall {
            callee,
            args,
            named_args,
            ..
        } => {
            let clean = norm_ident(callee);
            if !clean.is_empty() && !bound.contains(&clean) {
                idents.insert(clean);
            }
            for arg in args {
                collect_expr_refs(arg, bound, idents, strings);
            }
            if let Some(named) = named_args {
                for val in named.values() {
                    collect_expr_refs(val, bound, idents, strings);
                }
            }
        }
        Expression::MethodCall {
            object,
            args,
            named_args,
            ..
        } => {
            collect_expr_refs(object, bound, idents, strings);
            for arg in args {
                collect_expr_refs(arg, bound, idents, strings);
            }
            if let Some(named) = named_args {
                for val in named.values() {
                    collect_expr_refs(val, bound, idents, strings);
                }
            }
        }
        Expression::Block { statements, .. } => {
            for st in statements {
                collect_stmt_refs(st, bound, idents, strings);
            }
        }
        Expression::Lambda { params, body, .. } => {
            let mut inner_bound = bound.clone();
            for p in params {
                inner_bound.insert(norm_ident(p));
            }
            collect_expr_refs(body, &inner_bound, idents, strings);
        }
        Expression::Choose {
            choices, weights, ..
        } => {
            for c in choices {
                collect_expr_refs(c, bound, idents, strings);
            }
            if let Some(ws) = weights {
                for w in ws {
                    collect_expr_refs(w, bound, idents, strings);
                }
            }
        }
        Expression::Rand { min, max, .. } => {
            collect_expr_refs(min, bound, idents, strings);
            collect_expr_refs(max, bound, idents, strings);
        }
        Expression::Probabilistic { expr: inner, .. } => {
            collect_expr_refs(inner, bound, idents, strings);
        }
        Expression::ParamLock { target, params, .. } => {
            collect_expr_refs(target, bound, idents, strings);
            for val in params.values() {
                collect_expr_refs(val, bound, idents, strings);
            }
        }
        Expression::Sweep {
            from,
            to,
            dur,
            curve,
            ..
        } => {
            collect_expr_refs(from, bound, idents, strings);
            collect_expr_refs(to, bound, idents, strings);
            if let Some(d) = dur {
                collect_expr_refs(d, bound, idents, strings);
            }
            if let Some(c) = curve {
                collect_expr_refs(c, bound, idents, strings);
            }
        }
    }
}

fn collect_stmt_refs(
    stmt: &Statement,
    bound: &BTreeSet<String>,
    idents: &mut BTreeSet<String>,
    strings: &mut BTreeSet<String>,
) {
    match stmt {
        Statement::GlobalSetting { value, .. } | Statement::Harmony { pattern: value, .. } => {
            collect_expr_refs(value, bound, idents, strings);
        }
        Statement::Declaration {
            module_type,
            init,
            config,
            ..
        } => {
            if let Some(mt) = module_type {
                let clean = norm_ident(mt);
                if !clean.is_empty() && !bound.contains(&clean) {
                    idents.insert(clean);
                }
            }
            if let Some(expr) = init {
                collect_expr_refs(expr, bound, idents, strings);
            }
            if let Some(cfg) = config {
                for val in cfg.values() {
                    collect_expr_refs(val, bound, idents, strings);
                }
            }
        }
        Statement::FunctionDef { params, body, .. } => {
            let mut inner = bound.clone();
            for p in params {
                inner.insert(norm_ident(p));
            }
            for s in body {
                collect_stmt_refs(s, &inner, idents, strings);
            }
        }
        Statement::SynthDef { params, body, .. } => {
            let mut inner = bound.clone();
            for (p, def) in params {
                if let Some(d) = def {
                    collect_expr_refs(d, bound, idents, strings);
                }
                inner.insert(norm_ident(p));
            }
            for s in body {
                collect_stmt_refs(s, &inner, idents, strings);
            }
        }
        Statement::PresetDef { params, body, .. } => {
            let mut inner = bound.clone();
            for (p, def) in params {
                if let Some(d) = def {
                    collect_expr_refs(d, bound, idents, strings);
                }
                inner.insert(norm_ident(p));
            }
            match body {
                PresetBody::Instrument(expr) => collect_expr_refs(expr, &inner, idents, strings),
                PresetBody::Fragment(steps) => {
                    for step in steps {
                        for a in &step.args {
                            collect_expr_refs(a, &inner, idents, strings);
                        }
                        for v in step.named_args.values() {
                            collect_expr_refs(v, &inner, idents, strings);
                        }
                    }
                }
            }
        }
        Statement::LegacyMacroDef { body, .. } => match body {
            MacroBody::Transform(expr) => collect_expr_refs(expr, bound, idents, strings),
            MacroBody::Block(stmts) => {
                for s in stmts {
                    collect_stmt_refs(s, bound, idents, strings);
                }
            }
        },
        Statement::MacroDef(m) => {
            collect_expr_refs(&m.initial_value, bound, idents, strings);
            for t in &m.targets {
                if let Some(root) = root_target_ident(&t.path)
                    && !bound.contains(&root)
                {
                    idents.insert(root);
                }
                collect_expr_refs(&t.min, bound, idents, strings);
                collect_expr_refs(&t.max, bound, idents, strings);
            }
        }
        Statement::Assignment { target, value, .. } => {
            collect_expr_refs(target, bound, idents, strings);
            collect_expr_refs(value, bound, idents, strings);
        }
        Statement::PipeStatement {
            source,
            destination,
            chain,
            ..
        } => {
            collect_expr_refs(source, bound, idents, strings);
            collect_expr_refs(destination, bound, idents, strings);
            for hop in chain {
                collect_expr_refs(&hop.source, bound, idents, strings);
                collect_expr_refs(&hop.destination, bound, idents, strings);
            }
        }
        Statement::LoopStatement { duration, body, .. } => {
            collect_expr_refs(duration, bound, idents, strings);
            for s in body {
                collect_stmt_refs(s, bound, idents, strings);
            }
        }
        Statement::ExpressionStatement { expression, .. } => {
            collect_expr_refs(expression, bound, idents, strings);
        }
        Statement::Return { value, .. } => {
            if let Some(v) = value {
                collect_expr_refs(v, bound, idents, strings);
            }
        }
        Statement::ModuleDef { body, .. } | Statement::TestBlock { body, .. } => {
            for s in body {
                collect_stmt_refs(s, bound, idents, strings);
            }
        }
        Statement::Use { source, .. } => {
            collect_expr_refs(source, bound, idents, strings);
        }
        Statement::UseSamplePack { source, .. } => {
            strings.insert(source.clone());
        }
        Statement::AliasDirective { .. }
        | Statement::Song(_)
        | Statement::Mix(_)
        | Statement::Live(_) => {}
    }
}

mod ast_writer;

use self::ast_writer::AstDigestWriter;

struct IndexedItem<'a> {
    section: Option<String>,
    /// Symbols defined or directly mutated/targeted by this item.
    targets: BTreeSet<String>,
    /// Symbols referenced by this item (pulled into `deps` if this item is relevant).
    refs: BTreeSet<String>,
    /// Referenced string literals (used to match sidecar `patches/*.tonarack.json`).
    strings: BTreeSet<String>,
    payload: IndexedPayload<'a>,
}

enum IndexedPayload<'a> {
    Stmt(&'a Statement),
    SongRow(usize, &'a SongRow),
}

fn parse_clean_program(source: &str) -> Option<Program> {
    let mut lexer = Lexer::new(source);
    let tokens = match lexer.tokenize() {
        Ok(toks) => toks,
        Err(err) => {
            tracing::debug!(error = %err, "Lexer error in dependency digest; falling back to project digest");
            return None;
        }
    };
    if lexer
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
    {
        return None;
    }
    let mut parser = Parser::new(tokens);
    let prog = parser.parse();
    if parser
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
    {
        return None;
    }
    Some(prog)
}

fn is_internal_lane_import(stmt: &Statement, track_files: &BTreeMap<String, String>) -> bool {
    if let Statement::Use {
        source: Expression::StringLiteral { value, .. },
        items: None,
        alias: None,
        ..
    } = stmt
    {
        let clean = value.trim().trim_start_matches("./");
        track_files.contains_key(clean)
    } else {
        false
    }
}

fn is_downstream_duck_call(expr: &Expression) -> bool {
    matches!(
        expr,
        Expression::MethodCall { method, .. } if method.eq_ignore_ascii_case("duck")
    )
}

fn index_statement<'a>(
    section: Option<&str>,
    stmt: &'a Statement,
    track_files: &BTreeMap<String, String>,
    global_writer: &mut AstDigestWriter,
    items: &mut Vec<IndexedItem<'a>>,
) {
    if is_internal_lane_import(stmt, track_files) {
        return;
    }
    if composition::is_section_statement(stmt)
        && let Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args,
                    ..
                },
            ..
        } = stmt
    {
        let sec_name = composition::section_header_info(stmt)
            .map_or_else(|| norm_ident(callee), |info| norm_ident(&info.name));
        global_writer.tag(0xA1);
        global_writer.str(&sec_name);
        for arg in args {
            if let Expression::Block { statements, .. } = arg {
                for body_stmt in statements {
                    index_statement(
                        Some(&sec_name),
                        body_stmt,
                        track_files,
                        global_writer,
                        items,
                    );
                }
            } else {
                global_writer.expr(arg);
            }
        }
        if let Some(named) = named_args {
            global_writer.sorted_expr_map(named);
        }
        return;
    }

    match stmt {
        Statement::GlobalSetting { .. }
        | Statement::Harmony { .. }
        | Statement::AliasDirective { .. }
        | Statement::UseSamplePack { .. }
        | Statement::Use { .. }
        | Statement::Live(_) => {
            global_writer.tag(0xA2);
            if let Some(sec) = section {
                global_writer.opt_str(Some(sec));
            } else {
                global_writer.opt_str(None);
            }
            global_writer.stmt(stmt);
        }
        Statement::Mix(_) | Statement::TestBlock { .. } | Statement::Return { .. } => {}
        Statement::Song(SongBlock { rows, .. }) => {
            for (idx, row) in rows.iter().enumerate() {
                match row {
                    SongRow::Section(_) | SongRow::Marker(_) | SongRow::Loop(_) => {
                        global_writer.tag(0xA3);
                        global_writer.u64(idx as u64);
                        global_writer.song_row(row);
                    }
                    SongRow::Automation(lane) => {
                        let Some(root) = root_target_ident(&lane.target) else {
                            continue;
                        };
                        if STRUCTURE_AUTOMATION_TARGETS
                            .iter()
                            .any(|t| root.eq_ignore_ascii_case(t))
                        {
                            global_writer.tag(0xA3);
                            global_writer.u64(idx as u64);
                            global_writer.song_row(row);
                        } else {
                            let mut targets = BTreeSet::new();
                            targets.insert(root);
                            items.push(IndexedItem {
                                section: None,
                                targets,
                                refs: BTreeSet::new(),
                                strings: BTreeSet::new(),
                                payload: IndexedPayload::SongRow(idx, row),
                            });
                        }
                    }
                    SongRow::Track(trk) => {
                        let mut targets = BTreeSet::new();
                        targets.insert(norm_ident(&trk.track));
                        let mut refs = BTreeSet::new();
                        let mut strings = BTreeSet::new();
                        match &trk.content {
                            SongClipContent::AudioFile(p) => {
                                strings.insert(p.clone());
                            }
                            SongClipContent::PatternOrFn(p) => {
                                refs.insert(norm_ident(p));
                            }
                            SongClipContent::SectionRef(_)
                            | SongClipContent::SceneTag(_)
                            | SongClipContent::Rest => {}
                        }
                        items.push(IndexedItem {
                            section: None,
                            targets,
                            refs,
                            strings,
                            payload: IndexedPayload::SongRow(idx, row),
                        });
                    }
                    SongRow::Rest(rst) => {
                        let mut targets = BTreeSet::new();
                        targets.insert(norm_ident(&rst.track));
                        items.push(IndexedItem {
                            section: None,
                            targets,
                            refs: BTreeSet::new(),
                            strings: BTreeSet::new(),
                            payload: IndexedPayload::SongRow(idx, row),
                        });
                    }
                }
            }
        }
        Statement::LoopStatement { duration, body, .. } => {
            global_writer.tag(0xA4);
            global_writer.expr(duration);
            for inner in body {
                index_statement(section, inner, track_files, global_writer, items);
            }
        }
        Statement::Declaration { name, .. }
        | Statement::FunctionDef { name, .. }
        | Statement::SynthDef { name, .. }
        | Statement::PresetDef { name, .. }
        | Statement::LegacyMacroDef { name, .. }
        | Statement::ModuleDef { name, .. } => {
            let mut targets = BTreeSet::new();
            targets.insert(norm_ident(name));
            let mut refs = BTreeSet::new();
            let mut strings = BTreeSet::new();
            collect_stmt_refs(stmt, &BTreeSet::new(), &mut refs, &mut strings);
            items.push(IndexedItem {
                section: section.map(String::from),
                targets,
                refs,
                strings,
                payload: IndexedPayload::Stmt(stmt),
            });
        }
        Statement::MacroDef(m) => {
            let mut targets = BTreeSet::new();
            let macro_id = norm_ident(&m.name);
            targets.insert(macro_id.clone());
            for t in &m.targets {
                if let Some(root) = root_target_ident(&t.path) {
                    targets.insert(root);
                }
            }
            let mut refs = BTreeSet::new();
            refs.insert(macro_id);
            let mut strings = BTreeSet::new();
            collect_stmt_refs(stmt, &BTreeSet::new(), &mut refs, &mut strings);
            items.push(IndexedItem {
                section: section.map(String::from),
                targets,
                refs,
                strings,
                payload: IndexedPayload::Stmt(stmt),
            });
        }
        Statement::Assignment { target, .. } => {
            let mut targets = BTreeSet::new();
            if let Some(root) = root_expr_ident(target) {
                targets.insert(root);
            }
            let mut refs = BTreeSet::new();
            let mut strings = BTreeSet::new();
            collect_stmt_refs(stmt, &BTreeSet::new(), &mut refs, &mut strings);
            items.push(IndexedItem {
                section: section.map(String::from),
                targets,
                refs,
                strings,
                payload: IndexedPayload::Stmt(stmt),
            });
        }
        Statement::PipeStatement {
            source,
            destination,
            chain,
            ..
        } => {
            // Only modulation/routing pipes whose destination touches `deps(T)` can feed or
            // modulate `T`'s instrument node (`lfo * 0.2 -> vox.formant`); `vox -> reverb` feeds
            // a downstream effect after the instrument tap.
            let mut targets = BTreeSet::new();
            let mut refs = BTreeSet::new();
            let mut strings = BTreeSet::new();
            let mut hops: Vec<(&Expression, &Expression)> = vec![(source, destination)];
            for hop in chain {
                hops.push((&hop.source, &hop.destination));
            }
            for (src_expr, dst_expr) in hops {
                if let Some(dst_root) = root_expr_ident(dst_expr) {
                    targets.insert(dst_root);
                }
                collect_expr_refs(src_expr, &BTreeSet::new(), &mut refs, &mut strings);
            }
            items.push(IndexedItem {
                section: section.map(String::from),
                targets,
                refs,
                strings,
                payload: IndexedPayload::Stmt(stmt),
            });
        }
        Statement::ExpressionStatement { expression, .. } => {
            // `kick.duck(vox, ...)` inserts a downstream compressor after `vox`'s instrument node,
            // so editing `kick` does not alter `vox`'s pre-insert instrument output.
            if is_downstream_duck_call(expression) {
                return;
            }
            let mut targets = BTreeSet::new();
            if let Some(root) = root_expr_ident(expression) {
                targets.insert(root);
            }
            let mut refs = BTreeSet::new();
            let mut strings = BTreeSet::new();
            collect_expr_refs(expression, &BTreeSet::new(), &mut refs, &mut strings);
            items.push(IndexedItem {
                section: section.map(String::from),
                targets,
                refs,
                strings,
                payload: IndexedPayload::Stmt(stmt),
            });
        }
    }
}

fn fallback_whole_project_track_digest(tree: &ProjectTreeSnapshot, track_id: &str) -> String {
    let project_hex = super::freeze::project_source_digest(tree);
    let mut buf = Vec::from(TRACK_FALLBACK_DIGEST_DOMAIN);
    let clean = norm_ident(track_id);
    buf.extend_from_slice(&(clean.len() as u64).to_le_bytes());
    buf.extend_from_slice(clean.as_bytes());
    buf.extend_from_slice(project_hex.as_bytes());
    compute_sha256_bytes_hex(&buf)
}

/// Computes the transitive dependency SHA-256 hex digest for `track_id` inside `tree`.
#[must_use]
pub fn compute_track_dependency_digest(tree: &ProjectTreeSnapshot, track_id: &str) -> String {
    let imported_lanes: BTreeSet<String> =
        super::discover_tracks_from_main_imports(&tree.main_source)
            .into_iter()
            .map(|(path, _)| path)
            .collect();
    let joined_source = tree.to_joined_single_file_source();
    let mut parsed_files: Vec<Program> = Vec::with_capacity(1 + tree.track_files.len());
    let Some(master_prog) = parse_clean_program(&joined_source) else {
        return fallback_whole_project_track_digest(tree, track_id);
    };
    parsed_files.push(master_prog);
    // In modular trees, `to_joined_single_file_source()` already spliced every imported lane file;
    // in Studio snapshots where `main_source` is already joined (`imported_lanes.is_empty()`),
    // `track_files` holds mirror copies of those lanes and must not be parsed a second time.
    if !imported_lanes.is_empty() {
        for (path, content) in &tree.track_files {
            if imported_lanes.contains(path) {
                continue;
            }
            let Some(prog) = parse_clean_program(content) else {
                return fallback_whole_project_track_digest(tree, track_id);
            };
            parsed_files.push(prog);
        }
    }

    let mut global_writer = AstDigestWriter::default();
    global_writer.buf.extend_from_slice(TRACK_DEP_DIGEST_DOMAIN);
    let root_track = norm_ident(track_id);
    global_writer.str(&root_track);

    let mut items: Vec<IndexedItem<'_>> = Vec::new();
    for prog in &parsed_files {
        for stmt in &prog.body {
            index_statement(
                None,
                stmt,
                &tree.track_files,
                &mut global_writer,
                &mut items,
            );
        }
    }

    let mut deps: BTreeSet<String> = BTreeSet::new();
    deps.insert(root_track);
    let mut referenced_strings: BTreeSet<String> = BTreeSet::new();
    let mut included = alloc::vec![false; items.len()];

    loop {
        let mut changed = false;
        for (idx, item) in items.iter().enumerate() {
            if included[idx] {
                continue;
            }
            if item.targets.iter().any(|t| deps.contains(t)) {
                included[idx] = true;
                changed = true;
                for r in &item.refs {
                    if deps.insert(r.clone()) {
                        changed = true;
                    }
                }
                for s in &item.strings {
                    referenced_strings.insert(s.clone());
                }
            }
        }
        if !changed {
            break;
        }
    }

    global_writer.tag(0xB0);
    for (idx, item) in items.iter().enumerate() {
        if !included[idx] {
            continue;
        }
        global_writer.opt_str(item.section.as_deref());
        match item.payload {
            IndexedPayload::Stmt(stmt) => {
                global_writer.tag(1);
                global_writer.stmt(stmt);
            }
            IndexedPayload::SongRow(row_idx, row) => {
                global_writer.tag(2);
                global_writer.u64(row_idx as u64);
                global_writer.song_row(row);
            }
        }
    }

    global_writer.tag(0xB1);
    for (patch_path, patch_json) in &tree.patch_files {
        let clean_patch = patch_path.trim().trim_start_matches("./");
        let base = clean_patch.rsplit('/').next().unwrap_or(clean_patch);
        let is_referenced = referenced_strings.iter().any(|s| {
            let cs = s.trim().trim_start_matches("./");
            cs.eq_ignore_ascii_case(clean_patch) || cs.eq_ignore_ascii_case(base)
        });
        if is_referenced {
            global_writer.str(clean_patch);
            global_writer.str(patch_json);
        }
    }

    global_writer.tag(0xB2);
    for (sample_path, sample_bytes) in &tree.samples {
        let clean_sample = sample_path.trim().trim_start_matches("./");
        if clean_sample.starts_with(super::FROZEN_STEMS_SUBDIR_PREFIX) {
            continue;
        }
        let stripped = clean_sample
            .strip_prefix(super::SAMPLES_SUBDIR_PREFIX)
            .or_else(|| clean_sample.strip_prefix(super::AUDIO_SUBDIR_PREFIX))
            .unwrap_or(clean_sample);
        let base = clean_sample.rsplit('/').next().unwrap_or(clean_sample);
        let is_referenced = referenced_strings.iter().any(|s| {
            let cs = s.trim().trim_start_matches("./");
            let cs_stripped = cs
                .strip_prefix(super::SAMPLES_SUBDIR_PREFIX)
                .or_else(|| cs.strip_prefix(super::AUDIO_SUBDIR_PREFIX))
                .unwrap_or(cs);
            cs.eq_ignore_ascii_case(clean_sample)
                || cs_stripped.eq_ignore_ascii_case(stripped)
                || cs.eq_ignore_ascii_case(base)
        });
        if is_referenced {
            global_writer.str(clean_sample);
            global_writer.str(&compute_sha256_bytes_hex(sample_bytes));
        }
    }

    compute_sha256_bytes_hex(&global_writer.buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::build_canonical_project_tree;

    fn make_tree(src: &str) -> ProjectTreeSnapshot {
        build_canonical_project_tree(src, &BTreeMap::new(), &BTreeMap::new(), Some("dep_test"))
            .expect("build tree")
    }

    #[test]
    fn unrelated_track_mix_and_comment_edits_keep_digest_fresh_while_upstream_edits_invalidate() {
        let base_src = r#"
bpm: 130
root: D1
scale: #minor

vox_pat = [D3:4 F3:4 A3:4 D4:4]
lfo_vox = Lfo(rate: 0.25hz)
lfo_hat = Lfo(rate: 0.5hz)

vox = Voice(voice: #fable, model: #formant)
hats = Drum(#hat)
kick = Drum(#kick)

lfo_vox * 0.2 -> vox.formant
lfo_hat * 0.3 -> hats.decay
kick.duck(vox, amount: 0.6)

mix {
    vox -2.0 pan: -0.1
    hats -4.0 pan: 0.2
}

#verse 1bar {
    vox vox_pat "one two three four"
    hats [_ x _ x]
    kick [X _ X _]
}

song {
    #verse
}
"#;
        let base_tree = make_tree(base_src);
        let base_vox = compute_track_dependency_digest(&base_tree, "vox");

        // Modular tree (`main.tona` + `tracks/*.tona`) and Studio joined `code_text` snapshot
        // (carrying mirror `tracks/*.tona` entries) MUST produce the exact same digest!
        let mut studio_joined_tree = base_tree.clone();
        studio_joined_tree.main_source = base_tree.to_joined_single_file_source();
        assert_eq!(
            compute_track_dependency_digest(&studio_joined_tree, "vox"),
            base_vox,
            "modular tree and Studio joined snapshot must yield identical digest"
        );

        // 1. Editing `hats` pattern, `lfo_hat`, `kick` pattern, `mix { }`, or comments MUST NOT change `vox`'s digest.
        let unrelated_edits = [
            base_src.replace("[_ x _ x]", "[x x x x]"),
            base_src.replace("Lfo(rate: 0.5hz)", "Lfo(rate: 4.0hz)"),
            base_src.replace("[X _ X _]", "[X X X X]"),
            base_src.replace("vox -2.0 pan: -0.1", "vox -6.5 pan: 0.35"),
            base_src.replace("hats -4.0 pan: 0.2", "hats -9.0 mute"),
            alloc::format!("// extra header comment\n\n{base_src}\n// trailing comment\n"),
        ];
        for (i, edited_src) in unrelated_edits.iter().enumerate() {
            let edited_tree = make_tree(edited_src);
            assert_eq!(
                compute_track_dependency_digest(&edited_tree, "vox"),
                base_vox,
                "unrelated edit #{i} should keep `vox` stem fresh"
            );
        }

        // 2. Editing tempo, scale, section length, song structure, `vox` lyrics, `vox_pat`, or `lfo_vox` MUST change `vox`'s digest.
        let invalidating_edits = [
            ("tempo", base_src.replace("bpm: 130", "bpm: 95")),
            ("scale", base_src.replace("scale: #minor", "scale: #dorian")),
            (
                "section_len",
                base_src.replace("#verse 1bar", "#verse 2bars"),
            ),
            ("song_arr", base_src.replace("    #verse", "    #verse x2")),
            (
                "lyrics",
                base_src.replace("one two three four", "five six seven eight"),
            ),
            (
                "pattern_var",
                base_src.replace("[D3:4 F3:4 A3:4 D4:4]", "[D3:4 G3:4 A3:4 C4:4]"),
            ),
            (
                "upstream_lfo",
                base_src.replace("Lfo(rate: 0.25hz)", "Lfo(rate: 1.5hz)"),
            ),
        ];
        for (label, edited_src) in invalidating_edits {
            let edited_tree = make_tree(&edited_src);
            assert_ne!(
                compute_track_dependency_digest(&edited_tree, "vox"),
                base_vox,
                "{label} edit must invalidate `vox` stem"
            );
        }

        // 3. Swapping bytes of a referenced audio sample invalidates the track's digest, whereas
        //    swapping an unrelated sample file leaves the digest unchanged.
        let ref_src = r#"
bpm: 120
vox = Voice(voice: "samples/vox_ref.wav", model: #formant)
kick = Sample("samples/kick_hit.wav")
#verse 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
    kick [X _ X _]
}
"#;
        let mut sample_tree = make_tree(ref_src);
        sample_tree
            .samples
            .insert(String::from("samples/vox_ref.wav"), alloc::vec![1, 2, 3, 4]);
        sample_tree
            .samples
            .insert(String::from("samples/kick_hit.wav"), alloc::vec![9, 9, 9]);
        let ref_base = compute_track_dependency_digest(&sample_tree, "vox");

        let mut unrelated_sample_tree = sample_tree.clone();
        unrelated_sample_tree.samples.insert(
            String::from("samples/kick_hit.wav"),
            alloc::vec![7, 7, 7, 7],
        );
        assert_eq!(
            compute_track_dependency_digest(&unrelated_sample_tree, "vox"),
            ref_base,
            "swapping unrelated sample must keep `vox` stem fresh"
        );

        let mut swapped_ref_tree = sample_tree;
        swapped_ref_tree
            .samples
            .insert(String::from("samples/vox_ref.wav"), alloc::vec![5, 6, 7, 8]);
        assert_ne!(
            compute_track_dependency_digest(&swapped_ref_tree, "vox"),
            ref_base,
            "swapping referenced voice sample bytes must invalidate `vox` stem"
        );
    }
}
