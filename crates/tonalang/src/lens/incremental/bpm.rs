//! Lossless incremental `bpm:` compilation (`M40.8`).

use alloc::{collections::VecDeque, sync::Arc};

use super::shift_span_after;
use crate::{
    CompileResult,
    ast::{SongClipContent, SongDuration, SongRow},
    evaluator::mix_master::{AUTO_DELAY_ID, auto_delay_time_secs},
    lexer::Lexer,
    optimizer,
    parser::Parser,
    types::{
        CompiledGraph, Expression, Program, Statement,
        constants::{NODE_MASTER, PARAM_TIME, SEVERITY_ERROR},
    },
};

const MIN_VALID_BPM: f64 = 20.0;
const MAX_VALID_BPM: f64 = 300.0;

#[must_use]
fn is_bpm_invariant_builtin_module(callee: &str) -> bool {
    matches!(
        callee,
        "Drum"
            | "DrumRack"
            | "Saw"
            | "Sine"
            | "Square"
            | "Triangle"
            | "Noise"
            | "PolySynth"
            | "Synth"
            | "Fm"
            | "Waveguide"
            | "ModalSynth"
            | "Additive"
            | "Wavetable"
            | "Granular"
            | "Amplifier"
            | "Compressor"
            | "Limiter"
            | "Reverb"
            | "Delay"
            | "Chorus"
            | "Flanger"
            | "Phaser"
            | "Eq"
            | "LowPass"
            | "HighPass"
            | "BandPass"
            | "LadderFilter"
            | "TapeEffect"
            | "Distortion"
            | "Bitcrusher"
            | "MasterBus"
            | "Bus"
    )
}

#[must_use]
fn is_bpm_invariant_chain_fx_method(method: &str) -> bool {
    matches!(
        method.to_ascii_lowercase().as_str(),
        "amp"
            | "compress"
            | "compressor"
            | "limit"
            | "limiter"
            | "reverb"
            | "delay"
            | "chorus"
            | "flanger"
            | "phaser"
            | "eq"
            | "lpf"
            | "hpf"
            | "bpf"
            | "filter"
            | "tape"
            | "distort"
            | "distortion"
            | "bitcrush"
            | "bitcrusher"
            | "pan"
            | "gain"
    )
}

/// Checks whether a module constructor or FX chain expression bakes `bpm` into node parameters
/// (e.g. `3/16` tempo-synced division literals, `beat`/`bar` durations, `Voice`, `Lfo`, `resample`,
/// or non-builtin stdlib presets). Explicit `ms`/`s`/`hz`/`db` literals inside builtin module
/// constructors convert directly to seconds/Hz/linear without reading `bpm`.
#[must_use]
fn ctor_arg_depends_on_bpm(expr: &Expression) -> bool {
    match expr {
        Expression::Identifier { name, .. } => name.eq_ignore_ascii_case("bpm"),
        Expression::NumberLiteral { unit: Some(u), .. } => matches!(
            u.trim_start_matches('.').to_ascii_lowercase().as_str(),
            "beat" | "beats" | "bar" | "bars"
        ),
        Expression::NumberLiteral { unit: None, .. }
        | Expression::StringLiteral { .. }
        | Expression::SymbolTag { .. }
        | Expression::NoteLiteral { .. } => false,
        Expression::UnaryExpression { argument, .. } => ctor_arg_depends_on_bpm(argument),
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => operator == "/" || ctor_arg_depends_on_bpm(left) || ctor_arg_depends_on_bpm(right),
        Expression::ArrayLiteral { elements, .. } => elements.iter().any(ctor_arg_depends_on_bpm),
        _ => true,
    }
}

#[must_use]
fn is_bpm_invariant_module_ctor_or_chain(expr: &Expression) -> bool {
    match expr {
        Expression::FunctionCall {
            callee,
            args,
            named_args,
            ..
        } => {
            is_bpm_invariant_builtin_module(callee)
                && !args.iter().any(ctor_arg_depends_on_bpm)
                && !named_args.as_ref().is_some_and(|na| {
                    na.contains_key("bpm") || na.values().any(ctor_arg_depends_on_bpm)
                })
        }
        Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            ..
        } => {
            is_bpm_invariant_chain_fx_method(method)
                && is_bpm_invariant_module_ctor_or_chain(object)
                && !args.iter().any(ctor_arg_depends_on_bpm)
                && !named_args.as_ref().is_some_and(|na| {
                    na.contains_key("bpm") || na.values().any(ctor_arg_depends_on_bpm)
                })
        }
        _ => false,
    }
}

#[must_use]
fn expr_uses_time_unit_in_beats(expr: &Expression) -> bool {
    match expr {
        Expression::Identifier { name, .. } => name.eq_ignore_ascii_case("bpm"),
        Expression::NumberLiteral { unit: Some(u), .. } => matches!(
            u.trim_start_matches('.').to_ascii_lowercase().as_str(),
            "ms" | "s" | "sec" | "secs"
        ),
        Expression::ArrayLiteral { elements, .. } => {
            elements.iter().any(expr_uses_time_unit_in_beats)
        }
        Expression::ParamLock { target, params, .. } => {
            expr_uses_time_unit_in_beats(target)
                || params.values().any(expr_uses_time_unit_in_beats)
                || params.contains_key("nudge")
                || params.contains_key("offset")
                || params.contains_key("time")
                || params.contains_key("slide")
                || params.contains_key("glide")
                || params.contains_key("strum")
                || params.contains_key("slop")
        }
        Expression::FunctionCall {
            callee,
            args,
            named_args,
            ..
        } => {
            let is_sec_kw = callee == "section"
                || crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str());
            matches!(
                callee.to_ascii_lowercase().as_str(),
                "bpm"
                    | "voice"
                    | "tts"
                    | "vocal"
                    | "resample"
                    | "harmony"
                    | "lyrics"
                    | "lfo"
                    | "audio"
                    | "audioin"
                    | "audio_in"
                    | "sample"
                    | "sampler"
                    | "warp"
            ) || (!is_sec_kw && args.iter().any(ctor_arg_depends_on_bpm))
                || args.iter().any(expr_uses_time_unit_in_beats)
                || named_args.as_ref().is_some_and(|na| {
                    na.contains_key("bpm")
                        || na.contains_key("humanize")
                        || na.contains_key("timing")
                        || na.contains_key("jitter")
                        || (!is_sec_kw && na.values().any(ctor_arg_depends_on_bpm))
                        || na.values().any(expr_uses_time_unit_in_beats)
                })
        }
        Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            ..
        } => {
            let m_low = method.to_ascii_lowercase();
            matches!(
                m_low.as_str(),
                "bend"
                    | "glide"
                    | "slide"
                    | "strum"
                    | "harp"
                    | "comp"
                    | "slop"
                    | "humanize"
                    | "nudge"
                    | "offset"
                    | "flam"
                    | "resample"
                    | "voice"
            ) || expr_uses_time_unit_in_beats(object)
                || (is_bpm_invariant_chain_fx_method(&m_low)
                    && (args.iter().any(ctor_arg_depends_on_bpm)
                        || named_args
                            .as_ref()
                            .is_some_and(|na| na.values().any(ctor_arg_depends_on_bpm))))
                || args.iter().any(expr_uses_time_unit_in_beats)
                || named_args.as_ref().is_some_and(|na| {
                    na.contains_key("humanize")
                        || na.contains_key("timing")
                        || na.contains_key("jitter")
                        || na.values().any(expr_uses_time_unit_in_beats)
                })
        }
        Expression::Sweep {
            from,
            to,
            dur,
            curve,
            ..
        } => {
            expr_uses_time_unit_in_beats(from)
                || expr_uses_time_unit_in_beats(to)
                || dur.as_deref().is_some_and(expr_uses_time_unit_in_beats)
                || curve.as_deref().is_some_and(expr_uses_time_unit_in_beats)
        }
        Expression::Block { statements, .. } => {
            statements.iter().any(stmt_uses_bpm_dependent_beats)
        }
        Expression::Lambda { body, .. } => expr_uses_time_unit_in_beats(body),
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => {
            operator == "->"
                || expr_uses_time_unit_in_beats(left)
                || expr_uses_time_unit_in_beats(right)
        }
        Expression::UnaryExpression { argument, .. } => expr_uses_time_unit_in_beats(argument),
        Expression::MemberAccess { object, .. } => expr_uses_time_unit_in_beats(object),
        Expression::Probabilistic { expr, .. } => expr_uses_time_unit_in_beats(expr),
        Expression::Choose {
            choices, weights, ..
        } => {
            choices.iter().any(expr_uses_time_unit_in_beats)
                || weights
                    .as_ref()
                    .is_some_and(|w| w.iter().any(expr_uses_time_unit_in_beats))
        }
        Expression::Rand { min, max, .. } => {
            expr_uses_time_unit_in_beats(min) || expr_uses_time_unit_in_beats(max)
        }
        Expression::ObjectLiteral { properties, .. } => {
            properties.values().any(expr_uses_time_unit_in_beats)
        }
        _ => false,
    }
}

#[must_use]
fn song_dur_is_seconds(d: &SongDuration) -> bool {
    matches!(
        d.unit.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "ms" | "s" | "sec" | "secs"
    )
}

#[must_use]
pub fn stmt_uses_bpm_dependent_beats(stmt: &Statement) -> bool {
    match stmt {
        Statement::GlobalSetting { setting, value, .. } => {
            !matches!(setting.to_ascii_lowercase().as_str(), "bpm" | "meter")
                && expr_uses_time_unit_in_beats(value)
        }
        Statement::Mix(_) => false,
        Statement::Declaration { init, config, .. } => {
            let init_dep = init.as_ref().is_some_and(|expr| {
                !is_bpm_invariant_module_ctor_or_chain(expr) && expr_uses_time_unit_in_beats(expr)
            });
            let cfg_dep = config
                .as_ref()
                .is_some_and(|cfg| cfg.values().any(ctor_arg_depends_on_bpm));
            init_dep || cfg_dep
        }
        Statement::Assignment {
            target: Expression::Identifier { .. },
            value,
            ..
        } if is_bpm_invariant_module_ctor_or_chain(value) => false,
        Statement::Assignment { value, .. } => expr_uses_time_unit_in_beats(value),
        Statement::PipeStatement {
            source,
            destination,
            chain,
            ..
        } => {
            expr_uses_time_unit_in_beats(source)
                || expr_uses_time_unit_in_beats(destination)
                || chain.iter().any(|hop| {
                    expr_uses_time_unit_in_beats(&hop.source)
                        || expr_uses_time_unit_in_beats(&hop.destination)
                })
        }
        Statement::ExpressionStatement { expression, .. } => {
            expr_uses_time_unit_in_beats(expression)
        }
        Statement::Song(sb) => sb.rows.iter().any(|row| match row {
            SongRow::Section(s) => {
                s.dur.as_ref().is_some_and(song_dur_is_seconds)
                    || s.morph.as_ref().is_some_and(song_dur_is_seconds)
                    || s.from_offset().is_some_and(song_dur_is_seconds)
                    || s.loop_dur().is_some_and(song_dur_is_seconds)
                    || s.fade_in().is_some_and(|(d, _)| song_dur_is_seconds(d))
                    || s.fade_out().is_some_and(|(d, _)| song_dur_is_seconds(d))
            }
            SongRow::Track(t) => {
                matches!(t.content, SongClipContent::AudioFile(_))
                    || t.dur().is_some_and(song_dur_is_seconds)
                    || t.from_offset().is_some_and(song_dur_is_seconds)
                    || t.loop_dur().is_some_and(song_dur_is_seconds)
                    || t.fade_in().is_some_and(|(d, _)| song_dur_is_seconds(d))
                    || t.fade_out().is_some_and(|(d, _)| song_dur_is_seconds(d))
                    || t.bpm().is_some()
                    || t.warp().is_some()
            }
            SongRow::Rest(r) => r.dur.as_ref().is_some_and(song_dur_is_seconds),
            SongRow::Automation(_) => true,
            _ => false,
        }),
        _ => true,
    }
}

#[must_use]
fn graph_has_bpm_dependent_events(graph: &CompiledGraph) -> bool {
    if !graph.sample_buffers.is_empty()
        || graph.nodes.get(NODE_MASTER).is_some_and(|n| {
            n.params.contains_key("song_harmony_spans")
                || n.params.contains_key("section_harmony_spans")
        })
        || graph.nodes.values().any(|n| {
            matches!(
                n.module_type.as_str(),
                "Audio" | "AudioIn" | "Warp" | "Voice" | "Lfo" | "Sampler"
            )
        })
    {
        return true;
    }
    graph.events.iter().any(|e| {
        e.event_type == crate::types::constants::EVENT_NOTE_GLIDE
            || (e.event_type == crate::types::constants::EVENT_AUTOMATE
                && e.params.get("parameter").and_then(|v| v.as_str()) == Some("bpm"))
    })
}

/// Attempts a lossless incremental compile when only a single top-level scalar `bpm: <number>`
/// statement changed relative to a clean cached [`CompileResult`].
#[must_use]
pub(in crate::lens) fn try_incremental_bpm_compile(
    cache: &VecDeque<(String, Arc<CompileResult>)>,
    new_source: &str,
) -> Option<CompileResult> {
    if new_source.contains("// @") {
        return None;
    }
    cache.iter().rev().find_map(|(prev_source, prev_res)| {
        try_incremental_bpm_from_entry(prev_source, prev_res, new_source)
    })
}

fn parse_scalar_bpm_setting_line(line_code: &str) -> Option<f64> {
    let rest = line_code.strip_prefix("bpm")?;
    if rest.is_empty() {
        return None;
    }
    let first = rest.as_bytes()[0];
    if !matches!(first, b':' | b'=' | b' ' | b'\t') {
        return None;
    }
    let raw = rest
        .trim_start_matches([':', '=', ' ', '\t'])
        .trim()
        .trim_end_matches("bpm")
        .trim_end_matches('.');
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let bpm: f64 = match raw.parse() {
        Ok(v) => v,
        Err(err) => {
            tracing::trace!(error = %err, "Incremental BPM parse skipped");
            return None;
        }
    };
    (MIN_VALID_BPM..=MAX_VALID_BPM)
        .contains(&bpm)
        .then_some(bpm)
}

#[must_use]
fn try_incremental_bpm_from_entry(
    prev_source: &str,
    prev_res: &CompileResult,
    new_source: &str,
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
    if graph_has_bpm_dependent_events(prev_graph) {
        return None;
    }

    let mut common_prefix = prev_source
        .bytes()
        .zip(new_source.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while common_prefix > 0
        && (!prev_source.is_char_boundary(common_prefix)
            || !new_source.is_char_boundary(common_prefix))
    {
        common_prefix -= 1;
    }
    let p_rem = &prev_source.as_bytes()[common_prefix..];
    let n_rem = &new_source.as_bytes()[common_prefix..];
    let mut common_suffix = p_rem
        .iter()
        .rev()
        .zip(n_rem.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while common_suffix > 0
        && (!prev_source.is_char_boundary(prev_source.len() - common_suffix)
            || !new_source.is_char_boundary(new_source.len() - common_suffix))
    {
        common_suffix -= 1;
    }
    let old_end = prev_source.len() - common_suffix;
    let new_end = new_source.len() - common_suffix;
    if prev_source[common_prefix..old_end].contains('\n')
        || new_source[common_prefix..new_end].contains('\n')
    {
        return None;
    }
    let line_start = new_source[..common_prefix]
        .rfind('\n')
        .map_or(0, |idx| idx + 1);
    let new_line_end = new_source[new_end..]
        .find('\n')
        .map_or(new_source.len(), |rel| new_end + rel);
    let old_line_end = prev_source[old_end..]
        .find('\n')
        .map_or(prev_source.len(), |rel| old_end + rel);
    let new_line_code = new_source[line_start..new_line_end]
        .split("//")
        .next()
        .unwrap_or("")
        .trim();
    let old_line_code = prev_source[line_start..old_line_end]
        .split("//")
        .next()
        .unwrap_or("")
        .trim();
    let new_bpm = parse_scalar_bpm_setting_line(new_line_code)?;
    let _old_bpm = parse_scalar_bpm_setting_line(old_line_code)?;
    let bpm_setting_count = prev_ast
        .body
        .iter()
        .filter(|s| {
            matches!(
                s,
                Statement::GlobalSetting { setting, .. } if setting.eq_ignore_ascii_case("bpm")
            )
        })
        .count();
    if bpm_setting_count != 1 || prev_ast.body.iter().any(stmt_uses_bpm_dependent_beats) {
        return None;
    }

    let byte_delta = (new_source.len() as isize) - (prev_source.len() as isize);
    let new_ast = if byte_delta == 0 {
        let mut cloned = prev_ast.clone();
        let mut updated_bpm = 0usize;
        for stmt in &mut cloned.body {
            if let Statement::GlobalSetting {
                setting,
                value: Expression::NumberLiteral { value, .. },
                ..
            } = stmt
                && setting.eq_ignore_ascii_case("bpm")
            {
                *value = new_bpm;
                updated_bpm += 1;
            }
        }
        if updated_bpm != 1 {
            return None;
        }
        cloned
    } else {
        let mut lexer = Lexer::new(new_source);
        let tokens = match lexer.tokenize() {
            Ok(toks) => toks,
            Err(err) => {
                tracing::debug!(error = %err, "Incremental BPM lexer fallback");
                return None;
            }
        };
        if !lexer.diagnostics.is_empty() {
            return None;
        }
        let mut parser = Parser::new(tokens);
        let mut parsed: Program = parser.parse();
        if !parser.diagnostics.is_empty() {
            return None;
        }
        optimizer::optimize_program(&mut parsed);
        if parsed.body.len() != prev_ast.body.len() {
            return None;
        }
        parsed
    };

    let mut graph = prev_graph.clone();
    graph.bpm = new_bpm;
    if let Some(auto_delay) = graph.nodes.get_mut(AUTO_DELAY_ID) {
        auto_delay.params.insert(
            PARAM_TIME.to_string(),
            serde_json::Value::from(auto_delay_time_secs(new_bpm)),
        );
    }
    if byte_delta != 0 {
        let mut any_shifted = false;
        for ev in &mut graph.events {
            for sp in &mut ev.source_spans {
                if sp.start_byte >= old_line_end {
                    shift_span_after(sp, old_line_end, byte_delta);
                    any_shifted = true;
                }
            }
        }
        if any_shifted {
            graph.reserve_lazy_active_source_spans_index();
        }
    }

    Some(CompileResult {
        ast: Some(new_ast),
        graph: Some(graph),
        diagnostics: prev_res.diagnostics.clone(),
    })
}
