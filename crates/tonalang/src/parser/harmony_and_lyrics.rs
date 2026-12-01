//! Harmony timelines and Voice lyric lines parsing (`SPEC.md` §7, §14.4).

extern crate alloc;

use alloc::string::{String, ToString};

use hashbrown::HashMap;

use crate::{
    parser::{
        Parser,
        patterns::{
            DEFAULT_PATTERN_BAR_BEATS, MIN_STEP_DURATION_BEATS, PARAM_STEP_SPAN,
            UNIT_BAR_SCALED_BEATS, ast_step_length_spec,
        },
    },
    types::{
        CompactIdent, Diagnostic, DiagnosticCode, Expression, Statement, TokenType,
        constants::SEVERITY_ERROR,
    },
};

/// Quarter-note beats in a standard whole note (`4.0`), divided by `/N` grid suffixes (`SPEC.md` §5.3).
const BEATS_PER_WHOLE_NOTE: f64 = 4.0;
/// Default 16th-note grid step duration in quarter-note beats (`0.25`).
const DEFAULT_GRID_STEP_BEATS: f64 = 0.25;
/// Triplet grid step multiplier (`2/3`) for `/8t`, `/16t`, etc. (`SPEC.md` §5.3).
const TRIPLET_GRID_SCALE: f64 = 2.0 / 3.0;
/// Beat comparison tolerance for bar-boundary alignment.
const BAR_BEAT_EPSILON: f64 = 1e-4;
/// Beat comparison tolerance for `BarLineMisplaced` whole-bar checks (`SPEC.md` §5.3).
const BAR_LINE_TOLERANCE: f64 = 1e-3;
/// Minimum allowed beats per bar (`1/16` time signature).
const MIN_BEATS_PER_BAR: f64 = 0.25;
/// Named argument key attaching a parser-validated lyric line to a `.play(...)` call.
pub(crate) const LYRIC_ARG_KEY: &str = "lyric";
/// Named argument key attaching a lyric line whose `Voice`/count validation was deferred to import resolution.
pub(crate) const DEFERRED_LYRIC_ARG_KEY: &str = "__lyric_line";

impl Parser {
    /// Returns true if the next tokens begin a `harmony [...]` statement (SPEC §7).
    #[must_use]
    pub(crate) fn is_harmony_statement_start(&self) -> bool {
        if self.is_at_end() {
            return false;
        }
        let tok = self.peek();
        tok.value.eq_ignore_ascii_case("harmony")
            && self.peek_ahead(1).token_type == TokenType::LBracket
    }

    /// Parses a `harmony [...]` statement (SPEC §7).
    pub(crate) fn parse_harmony_statement(&mut self) -> Result<Statement, String> {
        let harm_tok = self.advance();
        self.consume(&TokenType::LBracket, "Expected '[' after 'harmony'")?;
        let pattern = self.parse_bracket_pattern()?;
        self.match_semicolon();
        Ok(Statement::Harmony {
            pattern,
            loc: harm_tok.start,
        })
    }

    /// Returns true if `expr` represents a known or inferred `Voice` instrument track.
    #[must_use]
    pub(crate) fn is_voice_track_expr(&self, expr: &Expression) -> bool {
        match expr {
            Expression::Identifier { name, .. } => self.voice_tracks.contains(name.as_str()),
            Expression::FunctionCall { callee, .. } => {
                callee.eq_ignore_ascii_case("Voice") || self.voice_tracks.contains(callee.as_str())
            }
            Expression::MethodCall { object, .. } => self.is_voice_track_expr(object),
            _ => false,
        }
    }

    /// Returns true if `expr` roots at a name that may resolve to a `Voice` via an unresolved `use` import.
    #[must_use]
    pub(crate) fn is_unresolved_imported_track_expr(&self, expr: &Expression) -> bool {
        if !self.has_imports {
            return false;
        }
        match expr {
            Expression::Identifier { name, .. } => {
                !self.voice_tracks.contains(name.as_str())
                    && !self.known_non_voice_tracks.contains(name.as_str())
            }
            Expression::FunctionCall { callee, .. } => {
                !callee.eq_ignore_ascii_case("Voice")
                    && !self.voice_tracks.contains(callee.as_str())
                    && !self.known_non_voice_tracks.contains(callee.as_str())
                    && !crate::audio_engine_bridge::module_registry().is_registered(
                        &crate::audio_engine_bridge::resolve_canonical_module(callee),
                    )
            }
            Expression::MethodCall { object, .. } => self.is_unresolved_imported_track_expr(object),
            _ => false,
        }
    }

    /// Records whether a locally bound identifier is a `Voice`, a known non-`Voice`, or deferred to import resolution.
    pub(crate) fn record_track_voice_classification(&mut self, name: &str, expr: &Expression) {
        if self.is_voice_track_expr(expr) {
            self.voice_tracks.insert(name.to_string());
            self.known_non_voice_tracks.remove(name);
        } else if self.is_unresolved_imported_track_expr(expr) {
            self.voice_tracks.remove(name);
            self.known_non_voice_tracks.remove(name);
        } else {
            self.voice_tracks.remove(name);
            self.known_non_voice_tracks.insert(name.to_string());
        }
    }

    /// Checks whether an expression can take a bare content/pattern statement (SPEC §0.8, §6, §14.4):
    /// `track [pattern]`, `track "clip.wav"`, `track #tag`, `track harmony`, `track (expression)`.
    #[must_use]
    pub(crate) fn is_bare_track_pattern_start(&self, expr: &Expression) -> bool {
        let same_line_tok = match expr {
            Expression::Identifier { loc: id_loc, .. } => {
                if self.is_at_end() || self.peek().start.line != id_loc.line {
                    return false;
                }
                self.peek()
            }
            Expression::MemberAccess {
                property,
                loc: m_loc,
                ..
            } => {
                if self.is_at_end() || self.peek().start.line != m_loc.line {
                    return false;
                }
                if crate::theory::drum_voice_note(property).is_none() {
                    return false;
                }
                self.peek()
            }
            _ => return false,
        };

        match same_line_tok.token_type {
            TokenType::LBracket | TokenType::String | TokenType::SymbolTag | TokenType::LParen => {
                true
            }
            TokenType::Ident
                if matches!(expr, Expression::Identifier { .. })
                    && same_line_tok.value.as_str() != "then"
                    && !matches!(
                        self.peek_ahead(1).token_type,
                        TokenType::Colon | TokenType::Assign | TokenType::LBrace | TokenType::Arrow
                    ) =>
            {
                true
            }
            _ => false,
        }
    }

    /// Attaches an optional trailing lyric string literal to a `.play(...)` call (SPEC §14.4).
    /// Emits `LyricWithoutVoice` if the target track is not a `Voice` instrument,
    /// and `LyricCountMismatch` if syllable count differs from note onsets per bar.
    pub(crate) fn attach_trailing_lyric_if_present(
        &mut self,
        target_expr: &Expression,
        trailing_args: &mut Vec<Expression>,
        named_args: &mut Option<HashMap<String, Expression>>,
    ) {
        if self.is_voice_track_expr(target_expr) {
            let inline_lyric_arr_loc = if trailing_args.len() > 1
                && matches!(
                    trailing_args.last(),
                    Some(Expression::ArrayLiteral { elements, .. })
                        if !elements.is_empty()
                            && elements.iter().all(|e| matches!(e, Expression::StringLiteral { .. }))
                ) {
                trailing_args.pop().map(|e| e.location().clone())
            } else if !self.is_at_end()
                && self.check(&TokenType::LBracket)
                && self.peek_ahead(1).token_type == TokenType::String
            {
                let arr_loc = self.advance().start;
                match self.parse_bracket_pattern() {
                    Ok(_) => Some(arr_loc),
                    Err(err) => {
                        tracing::debug!(error = %err, "Failed to parse removed lyric array");
                        Some(arr_loc)
                    }
                }
            } else {
                None
            };
            if let Some(arr_loc) = inline_lyric_arr_loc {
                self.push_removed_literal_diag(
                    "RemovedSpelling: '[\"...\"]' lyric array is removed per SPEC.md §14.4 & Appendix B; write a lyric string on the line under the Voice pattern instead.".to_string(),
                    arr_loc.line,
                    arr_loc.column,
                    "\"lyrics\"".to_string(),
                );
                return;
            }
        }

        let lyric_info = if trailing_args.len() > 1
            && matches!(trailing_args.last(), Some(Expression::StringLiteral { .. }))
        {
            if let Some(Expression::StringLiteral { value, loc }) = trailing_args.pop() {
                Some((value, loc))
            } else {
                None
            }
        } else if !self.is_at_end() && self.check(&TokenType::String) {
            let tok = self.advance();
            Some((tok.value.to_string(), tok.start))
        } else {
            None
        };

        let Some((lyric_value, lyric_loc)) = lyric_info else {
            return;
        };

        let is_voice = self.is_voice_track_expr(target_expr);
        let defer_to_evaluator = !is_voice && self.is_unresolved_imported_track_expr(target_expr);

        if !is_voice && !defer_to_evaluator {
            let mut diag = Diagnostic::new(
                "LyricWithoutVoice: a lyric line follows a pattern on a track that is not a Voice",
                lyric_loc.line,
                lyric_loc.column,
                SEVERITY_ERROR,
            );
            diag.code = Some(DiagnosticCode::LyricWithoutVoice);
            diag.help = Some(CompactIdent::new("LyricWithoutVoice"));
            self.diagnostics.push(diag);
        }

        // Validate syllable count against note onset count per bar for purely literal Voice patterns
        // (SPEC §14.4); patterns containing identifier bindings defer to the evaluator.
        if is_voice
            && let Some(pat) = trailing_args.first()
            && let Some(onset_counts) = self.count_note_onsets_per_bar(pat)
        {
            let lyric_lines: Vec<&str> = lyric_value
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();

            let max_bars = onset_counts.len().max(lyric_lines.len());
            for i in 0..max_bars {
                let notes_in_bar = onset_counts.get(i).map_or(0, |&count| count);
                let syl_count = lyric_lines.get(i).map_or(0, |line| {
                    audio_engine::dsp::vocal_synth::parse_lyric_syllables(line).len()
                });
                if syl_count != notes_in_bar {
                    let bar_num = i + 1;
                    let mut diag = Diagnostic::new(
                        alloc::format!(
                            "LyricCountMismatch: bar {bar_num}: {syl_count} syllables, {notes_in_bar} notes"
                        ),
                        lyric_loc.line,
                        lyric_loc.column,
                        SEVERITY_ERROR,
                    );
                    diag.code = Some(DiagnosticCode::LyricCountMismatch);
                    diag.help = Some(CompactIdent::new("LyricCountMismatch"));
                    self.diagnostics.push(diag);
                }
            }
        }

        let lyric_key = if defer_to_evaluator {
            DEFERRED_LYRIC_ARG_KEY
        } else {
            LYRIC_ARG_KEY
        };
        let map = named_args.get_or_insert_with(HashMap::new);
        map.insert(
            lyric_key.to_string(),
            Expression::StringLiteral {
                value: lyric_value,
                loc: lyric_loc,
            },
        );
    }

    /// Counts note onsets per bar for a purely literal pattern expression (including `/8`, `/8t`,
    /// `/32` grid division suffixes and `* N` repeats). Returns `None` for pattern references or
    /// steps containing identifier bindings so validation defers cleanly to the evaluator.
    fn count_note_onsets_per_bar(&self, pattern_expr: &Expression) -> Option<Vec<usize>> {
        if !Self::is_pure_literal_lyric_pattern(pattern_expr) {
            return None;
        }
        let mut steps: Vec<(&Expression, f64)> = Vec::new();
        if !Self::collect_pattern_steps_with_grid(pattern_expr, DEFAULT_GRID_STEP_BEATS, &mut steps)
        {
            return None;
        }

        let mut bar_counts = Vec::new();
        let mut cur_onsets = 0usize;
        let mut cur_beats = 0.0_f64;
        let bpb = self.effective_beats_per_bar();

        for (step, grid_step_beats) in steps {
            cur_onsets += Self::step_onset_count(step);
            cur_beats += Self::expr_step_beats(step, grid_step_beats, bpb);
            let completed_bars = ((cur_beats + BAR_BEAT_EPSILON) / bpb).floor().max(0.0) as usize;
            for _ in 0..completed_bars {
                bar_counts.push(cur_onsets);
                cur_onsets = 0;
                cur_beats = (cur_beats - bpb).max(0.0);
            }
        }

        if cur_onsets > 0 || cur_beats > BAR_BEAT_EPSILON || bar_counts.is_empty() {
            bar_counts.push(cur_onsets);
        }

        Some(bar_counts)
    }

    fn collect_pattern_steps_with_grid<'a>(
        expr: &'a Expression,
        grid_step_beats: f64,
        out: &mut Vec<(&'a Expression, f64)>,
    ) -> bool {
        match expr {
            Expression::ArrayLiteral { elements, .. } => {
                for el in elements {
                    out.push((el, grid_step_beats));
                }
                true
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "/" => {
                let Some(div_step_beats) = Self::grid_division_step_beats(right) else {
                    return false;
                };
                Self::collect_pattern_steps_with_grid(left, div_step_beats, out)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                let count = match right.as_ref() {
                    Expression::NumberLiteral { value, .. } if *value > 0.0 => {
                        (*value).round().max(1.0) as usize
                    }
                    _ => return false,
                };
                let mut inner = Vec::new();
                if !Self::collect_pattern_steps_with_grid(left, grid_step_beats, &mut inner) {
                    return false;
                }
                for _ in 0..count {
                    out.extend_from_slice(&inner);
                }
                true
            }
            _ => false,
        }
    }

    /// Returns `true` when `expr` is a purely literal lyric pattern (containing no identifier
    /// steps that could resolve to bound variables in `Environment`).
    #[must_use]
    pub(crate) fn is_pure_literal_lyric_pattern(expr: &Expression) -> bool {
        match expr {
            Expression::ArrayLiteral { elements, .. } => {
                elements.iter().all(Self::is_pure_literal_lyric_step)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "/" => {
                Self::grid_division_step_beats(right).is_some()
                    && Self::is_pure_literal_lyric_pattern(left)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                matches!(right.as_ref(), Expression::NumberLiteral { value, .. } if *value > 0.0)
                    && Self::is_pure_literal_lyric_pattern(left)
            }
            _ => false,
        }
    }

    #[must_use]
    fn is_pure_literal_lyric_step(step: &Expression) -> bool {
        match step {
            Expression::NoteLiteral { .. }
            | Expression::NumberLiteral { .. }
            | Expression::SliceTransform { .. } => true,
            Expression::Identifier { name, .. } => {
                let s = name.as_str();
                matches!(s, "_" | "~" | "." | "rest")
                    || (s.starts_with('_') && s[1..].chars().all(|c| c.is_ascii_digit()))
            }
            Expression::ParamLock { target, params, .. } => {
                !params.contains_key("polyrhythm_layers")
                    && params
                        .get("duration")
                        .or_else(|| params.get("dur"))
                        .is_none_or(|d| matches!(d, Expression::NumberLiteral { .. }))
                    && Self::is_pure_literal_lyric_step(target)
            }
            Expression::ArrayLiteral { elements, .. } => {
                elements.iter().all(Self::is_pure_literal_lyric_step)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                matches!(right.as_ref(), Expression::NumberLiteral { value, .. } if *value > 0.0)
                    && Self::is_pure_literal_lyric_step(left)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "->" => {
                Self::is_pure_literal_lyric_step(left) && Self::is_pure_literal_lyric_step(right)
            }
            _ => false,
        }
    }

    fn grid_division_step_beats(right: &Expression) -> Option<f64> {
        let Expression::NumberLiteral { value, unit, .. } = right else {
            return None;
        };
        if !value.is_finite() || *value <= 0.0 {
            return None;
        }
        let scale = match unit.as_deref() {
            None => 1.0,
            Some(u) if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet") => {
                TRIPLET_GRID_SCALE
            }
            Some(_) => return None,
        };
        Some((BEATS_PER_WHOLE_NOTE / *value) * scale)
    }

    /// Computes the duration in quarter-note beats of a single parsed pattern step expression
    /// on `grid_step_beats` under `beats_per_bar` (`SPEC.md` §5.2–§5.3).
    #[must_use]
    pub(crate) fn expr_step_beats(
        expr: &Expression,
        grid_step_beats: f64,
        beats_per_bar: f64,
    ) -> f64 {
        match expr {
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                let count = match right.as_ref() {
                    Expression::NumberLiteral { value, .. } => *value,
                    _ => 1.0,
                };
                (Self::expr_step_beats(left, grid_step_beats, beats_per_bar) * count)
                    .max(MIN_STEP_DURATION_BEATS)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "->" => Self::expr_step_beats(left, grid_step_beats, beats_per_bar)
                .max(Self::expr_step_beats(right, grid_step_beats, beats_per_bar)),
            Expression::ParamLock { target, params, .. }
                if !params.contains_key(PARAM_STEP_SPAN) =>
            {
                if let Some(Expression::NumberLiteral { value, unit, .. }) =
                    params.get("duration").or_else(|| params.get("dur"))
                {
                    return match unit.as_deref() {
                        Some("bar" | "bars") => {
                            (*value * beats_per_bar).max(MIN_STEP_DURATION_BEATS)
                        }
                        Some(UNIT_BAR_SCALED_BEATS) => (*value
                            * (beats_per_bar / DEFAULT_PATTERN_BAR_BEATS))
                            .max(MIN_STEP_DURATION_BEATS),
                        Some("beat" | "beats") => (*value).max(MIN_STEP_DURATION_BEATS),
                        Some(u)
                            if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet") =>
                        {
                            grid_step_beats.max(MIN_STEP_DURATION_BEATS)
                        }
                        Some(_) => (*value).max(MIN_STEP_DURATION_BEATS),
                        None => (*value * grid_step_beats).max(MIN_STEP_DURATION_BEATS),
                    };
                }
                if let Some(Expression::StringLiteral { value, .. }) = params.get("condition")
                    && let Some((num_s, den_s)) = value.split_once('/')
                    && let (Ok(num), Ok(den)) = (num_s.parse::<f64>(), den_s.parse::<f64>())
                    && den > 0.0
                {
                    return (beats_per_bar * (num / den)).max(MIN_STEP_DURATION_BEATS);
                }
                Self::expr_step_beats(target, grid_step_beats, beats_per_bar)
            }
            Expression::Probabilistic { expr: inner, .. } => {
                Self::expr_step_beats(inner, grid_step_beats, beats_per_bar)
            }
            _ => ast_step_length_spec(expr).to_beats(grid_step_beats, 1.0),
        }
    }

    /// Validates `|` bar-line boundaries inside a `[...]` pattern, accounting for any trailing
    /// `/N` or `/Nt` grid division suffix and the active section/song `meter:` (`SPEC.md` §5.3).
    pub(crate) fn validate_pattern_bar_lines(
        &mut self,
        completed_bars: &[(alloc::vec::Vec<Expression>, crate::types::SourceLocation)],
    ) {
        let grid_step_beats = if self.check(&TokenType::Slash) {
            let Some(div_beats) = self.peek_trailing_grid_step_beats() else {
                return;
            };
            div_beats
        } else {
            DEFAULT_GRID_STEP_BEATS
        };
        let bpb = self.effective_beats_per_bar();
        for (idx, (bar_steps, loc)) in completed_bars.iter().enumerate() {
            let bar_beats: f64 = bar_steps
                .iter()
                .map(|step| Self::expr_step_beats(step, grid_step_beats, bpb))
                .sum();
            let nearest_bars = (bar_beats / bpb).round();
            if nearest_bars < 1.0 || (bar_beats - nearest_bars * bpb).abs() > BAR_LINE_TOLERANCE {
                let bar_idx = idx + 1;
                let mut diag = Diagnostic::new(
                    alloc::format!(
                        "BarLineMisplaced: bar {bar_idx} before '|' has {bar_beats} beats (expected whole bar)"
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                );
                diag.code = Some(DiagnosticCode::BarLineMisplaced);
                diag.help = Some(CompactIdent::new("BarLineMisplaced"));
                self.diagnostics.push(diag);
            }
        }
    }

    fn peek_trailing_grid_step_beats(&self) -> Option<f64> {
        if !self.check(&TokenType::Slash) {
            return None;
        }
        let num_tok = self.peek_ahead(1);
        if num_tok.token_type != TokenType::Number {
            return None;
        }
        let denom = if let Some(val) = num_tok.num_value {
            val
        } else {
            match num_tok.value.parse::<f64>() {
                Ok(val) => val,
                Err(err) => {
                    tracing::debug!(token = %num_tok.value, error = %err, "Failed to parse grid division denominator");
                    return None;
                }
            }
        };
        if !denom.is_finite() || denom <= 0.0 {
            return None;
        }
        let scale = match num_tok.unit.as_deref() {
            None => 1.0,
            Some(u) if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet") => {
                TRIPLET_GRID_SCALE
            }
            Some(_) => return None,
        };
        Some((BEATS_PER_WHOLE_NOTE / denom) * scale)
    }

    pub(crate) fn effective_beats_per_bar(&self) -> f64 {
        let end = self.current.min(self.tokens.len());
        let mut scope_stack: alloc::vec::Vec<f64> = alloc::vec![self.beats_per_bar];
        let mut section_meters: HashMap<String, f64> = HashMap::new();
        let mut current_section_name: Option<String> = None;
        let mut pending_parent_section: Option<String> = None;
        let mut in_section_header = false;
        let mut pending_section_meter: Option<f64> = None;
        let mut idx = 0;
        while idx < end {
            let tok = &self.tokens[idx];
            if tok.token_type == TokenType::SymbolTag
                && scope_stack.len() == 1
                && (idx == 0 || self.tokens[idx - 1].end.line < tok.start.line)
            {
                current_section_name = Some(tok.value.trim_start_matches(['#', ':']).to_string());
                pending_parent_section = None;
                in_section_header = true;
                pending_section_meter = None;
                idx += 1;
                continue;
            }
            if in_section_header
                && scope_stack.len() == 1
                && tok.token_type == TokenType::PipeRev
                && idx + 1 < end
            {
                let parent_tok = &self.tokens[idx + 1];
                if matches!(
                    parent_tok.token_type,
                    TokenType::SymbolTag | TokenType::Ident
                ) {
                    pending_parent_section =
                        Some(parent_tok.value.trim_start_matches(['#', ':']).to_string());
                    idx += 2;
                    continue;
                }
            }
            if tok.token_type == TokenType::LBrace {
                let inherited = if scope_stack.len() == 1 {
                    let resolved = pending_section_meter
                        .take()
                        .or_else(|| {
                            pending_parent_section
                                .take()
                                .and_then(|p| section_meters.get(&p).copied())
                        })
                        .or_else(|| {
                            current_section_name
                                .as_ref()
                                .and_then(|s| section_meters.get(s).copied())
                        })
                        .or_else(|| scope_stack.last().copied())
                        .unwrap_or(self.beats_per_bar);
                    if let Some(ref sec_name) = current_section_name {
                        section_meters.insert(sec_name.clone(), resolved);
                    }
                    resolved
                } else {
                    pending_section_meter
                        .take()
                        .or_else(|| scope_stack.last().copied())
                        .unwrap_or(self.beats_per_bar)
                };
                scope_stack.push(inherited);
                in_section_header = false;
                idx += 1;
                continue;
            }
            if tok.token_type == TokenType::RBrace {
                if scope_stack.len() > 1 {
                    scope_stack.pop();
                }
                if scope_stack.len() == 1 {
                    current_section_name = None;
                    pending_parent_section = None;
                }
                in_section_header = false;
                pending_section_meter = None;
                idx += 1;
                continue;
            }
            if idx + 4 < end
                && matches!(
                    tok.value.to_ascii_lowercase().as_str(),
                    "meter" | "time_sig" | "time_signature"
                )
                && self.tokens[idx + 1].token_type == TokenType::Colon
                && self.tokens[idx + 2].token_type == TokenType::Number
                && self.tokens[idx + 3].token_type == TokenType::Slash
                && self.tokens[idx + 4].token_type == TokenType::Number
                && let (Ok(num), Ok(den)) = (
                    self.tokens[idx + 2].value.parse::<f64>(),
                    self.tokens[idx + 4].value.parse::<f64>(),
                )
                && num > 0.0
                && den > 0.0
            {
                let parsed_bpb = num * (BEATS_PER_WHOLE_NOTE / den);
                if in_section_header && scope_stack.len() == 1 {
                    pending_section_meter = Some(parsed_bpb);
                } else if let Some(active) = scope_stack.last_mut() {
                    *active = parsed_bpb;
                    if scope_stack.len() == 2
                        && let Some(ref sec_name) = current_section_name
                    {
                        section_meters.insert(sec_name.clone(), parsed_bpb);
                    }
                }
                idx += 5;
                continue;
            }
            idx += 1;
        }
        scope_stack
            .last()
            .copied()
            .unwrap_or(self.beats_per_bar)
            .max(MIN_BEATS_PER_BAR)
    }

    fn step_onset_count(step: &Expression) -> usize {
        match step {
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                let count = match right.as_ref() {
                    Expression::NumberLiteral { value, .. } => (*value).round().max(1.0) as usize,
                    _ => 1,
                };
                Self::step_onset_count(left) * count
            }
            Expression::ArrayLiteral { elements, .. } => {
                elements.iter().map(Self::step_onset_count).sum()
            }
            Expression::ParamLock { target, params, .. } => {
                if params.contains_key("chord_cluster") {
                    usize::from(match target.as_ref() {
                        Expression::ArrayLiteral { elements, .. } => {
                            elements.iter().any(|el| Self::step_onset_count(el) > 0)
                        }
                        other => Self::step_onset_count(other) > 0,
                    })
                } else {
                    Self::step_onset_count(target)
                }
            }
            Expression::Probabilistic { expr: inner, .. } => Self::step_onset_count(inner),
            _ => usize::from(Self::is_note_onset(step)),
        }
    }

    /// Returns true if a pattern step expression represents an auditory note onset.
    /// Ties (`~`) and rests (`_`) are not onsets; notes, scale degrees, chords, and glides (`C4->Eb4`) are.
    fn is_note_onset(step: &Expression) -> bool {
        match step {
            Expression::NoteLiteral { .. }
            | Expression::RomanNumeral { .. }
            | Expression::NumberLiteral { .. }
            | Expression::SliceTransform { .. }
            | Expression::Sweep { .. } => true,
            Expression::Identifier { name, .. } => {
                let s = name.as_str();
                if s == "_" || s.starts_with('_') || s == "~" || s == "." || s == "rest" {
                    false
                } else {
                    let deg_tail = s.trim_start_matches(['b', '#']);
                    let is_scale_deg =
                        !deg_tail.is_empty() && deg_tail.chars().all(|c| c.is_ascii_digit());
                    crate::theory::parse_note(s).is_some()
                        || crate::theory::is_chord_symbol(s)
                        || is_scale_deg
                }
            }
            Expression::ParamLock { target, .. } => Self::is_note_onset(target),
            Expression::BinaryExpression { operator, .. } if operator == "->" => true,
            Expression::UnaryExpression { operator, .. }
                if matches!(operator.as_str(), "+" | "-") =>
            {
                true
            }
            _ => false,
        }
    }
}
