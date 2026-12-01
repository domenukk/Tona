//! AST-driven section active-instrument resolution and meter extraction (`SPEC.md` §4, §12).

use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::{String, ToString},
    vec::Vec,
};

use super::{InstrumentRoutingLens, SectionLens, is_effect_module_category};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    types::{Expression, Statement},
};

const QUARTERS_PER_WHOLE: f64 = 4.0;
const MIN_BEATS_PER_BAR: f64 = 0.25;
const MAX_BEATS_PER_BAR: f64 = 32.0;

/// Extracts quarter-note beats per bar from top-level `meter:` / `time_signature:` (`numerator * 4.0 / denominator`).
#[must_use]
pub fn extract_meter_beats_per_bar(source: &str) -> f64 {
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        let uncommented = trimmed
            .split("//")
            .next()
            .unwrap_or("")
            .trim()
            .trim_end_matches(';')
            .trim();
        for prefix in ["meter:", "meter =", "time_signature:", "time_sig:"] {
            if let Some(rest) = uncommented.strip_prefix(prefix) {
                let clean = rest
                    .trim_start_matches([':', '=', ' '])
                    .trim()
                    .trim_matches('"')
                    .trim_start_matches('#');
                if let Some((num_s, den_s)) = clean.split_once('/')
                    && let (Ok(num), Ok(den)) = (
                        num_s.trim().parse::<f64>(),
                        den_s
                            .split([',', ' ', '\t'])
                            .next()
                            .unwrap_or("")
                            .trim()
                            .parse::<f64>(),
                    )
                    && num > 0.0
                    && den > 0.0
                {
                    return (num * (QUARTERS_PER_WHOLE / den))
                        .clamp(MIN_BEATS_PER_BAR, MAX_BEATS_PER_BAR);
                }
                let first_num = clean.split([',', ' ', '\t']).next().unwrap_or("").trim();
                match first_num.parse::<f64>() {
                    Ok(n) if n > 0.0 => {
                        return n.clamp(MIN_BEATS_PER_BAR, MAX_BEATS_PER_BAR);
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::trace!(first_num, error = %err, "Meter prefix was non-numeric");
                    }
                }
            }
        }
    }
    QUARTERS_PER_WHOLE
}

/// Returns `true` when `module_type` is a folder/group `Bus` or `Layer` mixer node rather than a playable generator.
#[must_use]
pub fn is_bus_module_type(module_type: &str) -> bool {
    matches!(
        module_type.trim().to_ascii_lowercase().as_str(),
        "bus" | "mixerbus" | "mixer_bus" | "layer" | "group_bus"
    )
}

#[must_use]
fn is_sequence_method_name(method: &str) -> bool {
    matches!(
        method.to_ascii_lowercase().as_str(),
        "play"
            | "step"
            | "steps"
            | "pattern"
            | "notes"
            | "melody"
            | "line"
            | "chord"
            | "chords"
            | "progression"
            | "play_chord"
            | "play_chords"
            | "degrees"
            | "degree_pattern"
            | "arp"
            | "euclid"
            | "roll"
            | "snare_roll"
            | "build"
            | "four"
            | "4"
            | "four_on_the_floor"
            | "four_on_floor"
            | "offbeat"
            | "offbeats"
            | "off"
            | "follow"
            | "drone"
            | "walk"
            | "on"
            | "hits"
            | "hit"
            | "backbeat"
            | "note"
            | "trigger"
            | "every"
            | "repeat"
            | "16ths"
            | "sixteenths"
            | "16"
            | "8ths"
            | "eighths"
            | "8"
            | "bend"
            | "grace"
            | "prenote"
            | "triplets"
            | "triplet"
            | "3t"
            | "trill"
            | "phrase"
            | "expressive"
            | "slide"
            | "strum"
            | "harp"
            | "comp"
            | "voicing"
            | "slop"
            | "scene"
            | "shader"
    )
}

fn root_call_constructor(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::FunctionCall { callee, .. } => Some(callee.as_str()),
        Expression::MethodCall { object, .. } => root_call_constructor(object),
        Expression::Identifier { name, .. } => Some(name.as_str()),
        _ => None,
    }
}

fn collect_declared_tracks_and_fns<'a>(
    stmts: &'a [Statement],
    instruments: &[InstrumentRoutingLens],
    declared_tracks: &mut BTreeMap<String, String>,
    fn_bodies: &mut BTreeMap<String, &'a [Statement]>,
) {
    for inst in instruments {
        declared_tracks.insert(
            inst.instrument_id.to_ascii_lowercase(),
            inst.instrument_id.clone(),
        );
    }
    for stmt in stmts {
        match stmt {
            Statement::FunctionDef { name, body, .. } => {
                fn_bodies.insert(name.to_ascii_lowercase(), body.as_slice());
            }
            Statement::ModuleDef { body, .. } => {
                collect_declared_tracks_and_fns(body, &[], declared_tracks, fn_bodies);
            }
            Statement::Declaration {
                kind,
                name,
                module_type,
                init,
                ..
            } => {
                let lower = name.to_ascii_lowercase();
                if declared_tracks.contains_key(&lower) {
                    continue;
                }
                if kind.starts_with("drums_block:") || kind == "kit_voice" {
                    declared_tracks.insert(lower, name.clone());
                    continue;
                }
                if let Some(mt) = module_type {
                    let canon = resolve_canonical_module(mt);
                    if !is_effect_module_category(&canon) {
                        declared_tracks.insert(lower, name.clone());
                    }
                    continue;
                }
                if let Some(init_expr) = init
                    && matches!(
                        init_expr,
                        Expression::FunctionCall { .. } | Expression::MethodCall { .. }
                    )
                    && let Some(ctor) = root_call_constructor(init_expr)
                {
                    let canon = resolve_canonical_module(ctor);
                    let ctor_lower = ctor.to_ascii_lowercase();
                    if !is_effect_module_category(&canon)
                        && !matches!(
                            ctor_lower.as_str(),
                            "lfo" | "env" | "envelope" | "macro" | "resample" | "choose" | "rand"
                        )
                    {
                        declared_tracks.insert(lower, name.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

fn extract_sequence_receiver_from_method_chain(
    expr: &Expression,
    saw_seq_method: bool,
    declared_tracks: &BTreeMap<String, String>,
) -> Option<String> {
    match expr {
        Expression::MethodCall { object, method, .. } => {
            let is_seq = saw_seq_method || is_sequence_method_name(method);
            extract_sequence_receiver_from_method_chain(object, is_seq, declared_tracks)
        }
        Expression::Identifier { name, .. } if saw_seq_method => declared_tracks
            .get(&name.as_str().to_ascii_lowercase())
            .cloned(),
        Expression::MemberAccess {
            object, property, ..
        } if saw_seq_method => {
            if let Expression::Identifier { name, .. } = object.as_ref()
                && let Some(kit) = declared_tracks.get(&name.as_str().to_ascii_lowercase())
            {
                return Some(kit.clone());
            }
            declared_tracks.get(&property.to_ascii_lowercase()).cloned()
        }
        _ => None,
    }
}

fn collect_active_tracks_in_statements<'a>(
    stmts: &'a [Statement],
    declared_tracks: &BTreeMap<String, String>,
    fn_bodies: &BTreeMap<String, &'a [Statement]>,
    visited_fns: &mut BTreeSet<String>,
    out: &mut Vec<String>,
) {
    let push_unique = |out: &mut Vec<String>, track: String| {
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&track))
        {
            out.push(track);
        }
    };

    for stmt in stmts {
        match stmt {
            Statement::ExpressionStatement { expression, .. } => match expression {
                Expression::MethodCall { .. } => {
                    if let Some(track) = extract_sequence_receiver_from_method_chain(
                        expression,
                        false,
                        declared_tracks,
                    ) {
                        push_unique(out, track);
                    }
                }
                Expression::FunctionCall { callee, args, .. } => {
                    let callee_lower = callee.to_ascii_lowercase();
                    if matches!(
                        callee_lower.as_str(),
                        "at" | "last" | "every" | "section" | "pickup"
                    ) {
                        for arg in args {
                            if let Expression::Block { statements, .. } = arg {
                                collect_active_tracks_in_statements(
                                    statements,
                                    declared_tracks,
                                    fn_bodies,
                                    visited_fns,
                                    out,
                                );
                            }
                        }
                    } else if let Some(fn_body) = fn_bodies.get(&callee_lower)
                        && visited_fns.insert(callee_lower.clone())
                    {
                        collect_active_tracks_in_statements(
                            fn_body,
                            declared_tracks,
                            fn_bodies,
                            visited_fns,
                            out,
                        );
                        visited_fns.remove(&callee_lower);
                    }
                }
                Expression::Block { statements, .. } => {
                    collect_active_tracks_in_statements(
                        statements,
                        declared_tracks,
                        fn_bodies,
                        visited_fns,
                        out,
                    );
                }
                _ => {}
            },
            Statement::LoopStatement { body, .. } => {
                collect_active_tracks_in_statements(
                    body,
                    declared_tracks,
                    fn_bodies,
                    visited_fns,
                    out,
                );
            }
            _ => {}
        }
    }
}

fn extract_section_ast_name_and_body(
    stmt: &Statement,
) -> Option<(String, Option<String>, &[Statement])> {
    match stmt {
        Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args,
                    ..
                },
            ..
        } => {
            let Some(Expression::Block { statements, .. }) = args.last() else {
                return None;
            };
            let callee_lower = callee.to_ascii_lowercase();
            if matches!(callee_lower.as_str(), "at" | "last" | "every" | "pickup") {
                return None;
            }
            let raw_name = args
                .first()
                .and_then(|first| match first {
                    Expression::SymbolTag { tag, .. } => Some(tag.trim_start_matches(['#', ':'])),
                    Expression::StringLiteral { value, .. } => Some(value.as_str()),
                    Expression::Identifier { name, .. } => Some(name.as_str()),
                    _ => None,
                })
                .unwrap_or_else(|| callee.trim_start_matches(['#', ':']));
            if raw_name.is_empty() {
                return None;
            }
            let inherit_base = named_args
                .as_ref()
                .and_then(|m| m.get("inherit"))
                .and_then(|e| match e {
                    Expression::SymbolTag { tag, .. } => {
                        Some(tag.trim_start_matches(['#', ':']).to_string())
                    }
                    Expression::Identifier { name, .. } => Some(name.to_string()),
                    _ => None,
                });
            Some((raw_name.to_string(), inherit_base, statements.as_slice()))
        }
        _ => None,
    }
}

/// Replaces heuristic token-level `active_instruments` on `sections` with exact AST-resolved tracks.
///
/// Supports bare juxtapositions, pattern variables, `(pat * N).vel(...)`, `"audio.wav"`, `#scene`,
/// `harmony`, `at`/`last`/`every` sub-blocks, `fn` calls, and `< #base` inheritance while excluding
/// pattern variable names and parameter-only automation targets.
pub fn enrich_sections_active_instruments_from_ast(
    source: &str,
    sections: &mut [SectionLens],
    instruments: &[InstrumentRoutingLens],
) {
    enrich_sections_active_instruments_with_ast(None, source, sections, instruments);
}

/// Enriches `sections` with AST-resolved `active_instruments`, reusing a pre-parsed [`crate::types::Program`] when available (`M40.8`).
pub fn enrich_sections_active_instruments_with_ast(
    ast: Option<&crate::types::Program>,
    source: &str,
    sections: &mut [SectionLens],
    instruments: &[InstrumentRoutingLens],
) {
    if sections.is_empty() {
        return;
    }
    let owned_prog = if ast.is_none() {
        Some(crate::parser::parse_script_lenient(source))
    } else {
        None
    };
    let Some(prog) = ast.or(owned_prog.as_ref()) else {
        return;
    };
    let mut declared_tracks: BTreeMap<String, String> = BTreeMap::new();
    let mut fn_bodies: BTreeMap<String, &[Statement]> = BTreeMap::new();
    collect_declared_tracks_and_fns(
        &prog.body,
        instruments,
        &mut declared_tracks,
        &mut fn_bodies,
    );
    if declared_tracks.is_empty() {
        return;
    }

    let mut by_sec_lower: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut inherits: BTreeMap<String, String> = BTreeMap::new();
    let mut parsed_any_section = false;

    for stmt in &prog.body {
        if let Some((sec_name, maybe_base, body)) = extract_section_ast_name_and_body(stmt) {
            parsed_any_section = true;
            let key = sec_name.trim_start_matches('#').to_ascii_lowercase();
            if let Some(base) = maybe_base {
                inherits.insert(
                    key.clone(),
                    base.trim_start_matches('#').to_ascii_lowercase(),
                );
            }
            let entry = by_sec_lower.entry(key).or_default();
            let mut visited = BTreeSet::new();
            collect_active_tracks_in_statements(
                body,
                &declared_tracks,
                &fn_bodies,
                &mut visited,
                entry,
            );
        }
    }

    if !parsed_any_section {
        return;
    }

    // Propagate `< #base` section inheritance (bounded by section count to prevent cycles).
    for _ in 0..inherits.len() {
        let mut changed = false;
        for (child, parent) in &inherits {
            if let Some(parent_tracks) = by_sec_lower.get(parent).cloned() {
                let child_tracks = by_sec_lower.entry(child.clone()).or_default();
                for pt in parent_tracks {
                    if !child_tracks.iter().any(|x| x.eq_ignore_ascii_case(&pt)) {
                        child_tracks.push(pt);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    for sec in sections.iter_mut() {
        let key = sec.name.trim_start_matches('#').to_ascii_lowercase();
        if let Some(ast_tracks) = by_sec_lower.get(&key) {
            sec.active_instruments.clone_from(ast_tracks);
        }
    }
}
