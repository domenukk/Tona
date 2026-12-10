//! Single-dialect `harmony [...]` timeline (SSOT, `ML.49`), `ProgressionLoopsInSection` (`ML.50`),
//! and syllable-aligned sung `Voice` lyric lines (`ML.52`).

mod follow;
mod lyrics;
pub(crate) mod phrase_render;
mod roman_numerals;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};
pub(crate) use phrase_render::SungVoicePhraseSpec;

use crate::{
    evaluator::{
        Environment, Evaluator,
        constants::{
            EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY, SEVERITY_ERROR,
        },
        values::{RuntimeValue, parse_musical_division},
    },
    theory::{parse_note, resolve_chord_notes},
    types::{CompactIdent, Diagnostic, Expression, ScheduledEvent, SourceLocation, Statement},
};

/// Spans shorter than this (in beats) after window clipping are dropped as rounding residue.
const HARMONY_BEAT_EPSILON: f64 = 1e-6;

/// A single chord span on the non-sounding `harmony [...]` timeline (`SPEC.md` §7, `ML.49`).
#[derive(Debug, Clone)]
pub struct HarmonyChordSpan {
    pub start_beat: f64,
    pub duration_beats: f64,
    pub root_midi: u8,
    pub chord_notes: Vec<u8>,
    pub symbol: String,
    pub velocity: Option<f64>,
    pub loc: SourceLocation,
}

impl Evaluator {
    /// Emits a named `SEVERITY_ERROR` diagnostic with its canonical code in `code`, `message`, and `help`.
    pub(crate) fn push_named_error_diag(&mut self, code: &str, detail: &str, loc: &SourceLocation) {
        let msg = if detail.starts_with(code) {
            detail.to_string()
        } else {
            format!("{code}: {detail}")
        };
        let line = loc.line.max(1);
        let col = loc.column.max(1);
        let diag_code = match code {
            "HarmonyIsNotATrack" => Some(crate::types::DiagnosticCode::HarmonyIsNotATrack),
            "HarmonyLengthMismatch" => Some(crate::types::DiagnosticCode::HarmonyLengthMismatch),
            "ProgressionLoopsInSection" => {
                Some(crate::types::DiagnosticCode::ProgressionLoopsInSection)
            }
            "HarmonicRhythmMismatch" => Some(crate::types::DiagnosticCode::HarmonicRhythmMismatch),
            "LyricCountMismatch" => Some(crate::types::DiagnosticCode::LyricCountMismatch),
            "LyricWithoutVoice" => Some(crate::types::DiagnosticCode::LyricWithoutVoice),
            "ModelNotInstalled" => Some(crate::types::DiagnosticCode::ModelNotInstalled),
            "BarLineMisplaced" => Some(crate::types::DiagnosticCode::BarLineMisplaced),
            "RemovedSpelling" => Some(crate::types::DiagnosticCode::RemovedSpelling),
            "AudioFeedbackLoop" => Some(crate::types::DiagnosticCode::AudioFeedbackLoop),
            "HostCapabilityUnavailable" => {
                Some(crate::types::DiagnosticCode::HostCapabilityUnavailable)
            }
            _ => None,
        };
        if diag_code == Some(crate::types::DiagnosticCode::LyricWithoutVoice)
            && self.diagnostics.iter().any(|d| {
                d.code == Some(crate::types::DiagnosticCode::LyricWithoutVoice) && d.line == line
            })
        {
            return;
        }
        let mut diag = Diagnostic::new(msg, line, col, SEVERITY_ERROR);
        diag.help = Some(CompactIdent::new(code));
        diag.code = diag_code;
        self.diagnostics.push(diag);
    }

    fn push_harmony_note(&mut self, time: f64, target: &str, note: f64, dur: f64, vel: f64) {
        let mut params = HashMap::new();
        params.insert(PARAM_NOTE.to_string(), serde_json::json!(note));
        params.insert(PARAM_DURATION_BEATS.to_string(), serde_json::json!(dur));
        params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(vel));
        self.events.push(ScheduledEvent {
            time_in_beats: time,
            target_id: target.to_string(),
            event_type: EVENT_NOTE_ON.to_string(),
            params,
            source_spans: alloc::vec::Vec::new(),
        });
    }

    /// Synchronizes section-scoped harmony state when entering a new section or returning to top-level.
    pub(crate) fn sync_section_harmony_scope(&mut self, stmt: &Statement, env: &mut Environment) {
        if self.current_section_duration.is_none() {
            self.section_harmony = None;
            self.section_harmony_offset = None;
        } else if self.section_harmony_offset != Some(self.current_loop_offset)
            && self.section_harmony_window_start().is_none()
        {
            self.section_harmony = None;
            self.section_harmony_offset = Some(self.current_loop_offset);
        }

        if let Statement::ExpressionStatement {
            expression:
                Expression::FunctionCall {
                    callee,
                    args,
                    named_args: Some(na),
                    ..
                },
            ..
        } = stmt
            && (callee == "section"
                || crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str()))
            && let Some(inh_expr) = na.get("inherit")
        {
            let base_raw = self.eval_expression(inh_expr, env).as_str();
            let base_clean = base_raw.trim().trim_start_matches(['#', ':']).to_string();
            if let Some(inherited) = self.section_harmonies_by_name.get(&base_clean).cloned() {
                if let Some(first) = args.first() {
                    let s_raw = self.eval_expression(first, env).as_str();
                    let sec_name = s_raw.trim_start_matches(['#', ':']).to_string();
                    if !sec_name.is_empty() {
                        self.section_harmonies_by_name
                            .insert(sec_name, inherited.clone());
                    }
                }
                self.section_harmony = Some(inherited);
            }
        }
    }

    /// Checks whether a statement illegally uses `harmony` as an audio track, pipe node, or FX receiver.
    pub(crate) fn check_harmony_is_not_a_track_in_stmt(&mut self, stmt: &Statement) -> bool {
        let loc_opt = match stmt {
            Statement::Declaration { name, loc, .. } if name == "harmony" => Some(loc.clone()),
            Statement::Assignment { target, loc, .. } if Self::expr_roots_at_harmony(target) => {
                Some(loc.clone())
            }
            Statement::PipeStatement {
                source,
                destination,
                chain,
                loc,
                ..
            } if Self::expr_mentions_harmony(source)
                || Self::expr_mentions_harmony(destination)
                || chain.iter().any(|h| {
                    Self::expr_mentions_harmony(&h.source)
                        || Self::expr_mentions_harmony(&h.destination)
                }) =>
            {
                Some(loc.clone())
            }
            Statement::Mix(mix_block) => mix_block
                .rows
                .iter()
                .find(|r| {
                    r.target.trim() == "harmony" || r.sends().any(|s| s.bus.trim() == "harmony")
                })
                .map(|r| r.loc.clone()),
            Statement::ExpressionStatement { expression, loc }
                if Self::is_invalid_harmony_expression(expression) =>
            {
                Some(loc.clone())
            }
            _ => None,
        };
        if let Some(loc) = loc_opt {
            self.push_named_error_diag(
                "HarmonyIsNotATrack",
                "`harmony` is a non-sounding chord timeline, not an audio track (`harmony [...]` only)",
                &loc,
            );
            true
        } else {
            false
        }
    }

    fn expr_roots_at_harmony(expr: &Expression) -> bool {
        match expr {
            Expression::Identifier { name, .. } => name.as_str() == "harmony",
            Expression::MemberAccess { object, .. } | Expression::MethodCall { object, .. } => {
                Self::expr_roots_at_harmony(object)
            }
            _ => false,
        }
    }

    fn expr_mentions_harmony(expr: &Expression) -> bool {
        match expr {
            Expression::Identifier { name, .. } => name.as_str() == "harmony",
            Expression::MemberAccess { object, .. } => Self::expr_mentions_harmony(object),
            Expression::MethodCall { object, args, .. } => {
                Self::expr_mentions_harmony(object) || args.iter().any(Self::expr_mentions_harmony)
            }
            Expression::BinaryExpression { left, right, .. } => {
                Self::expr_mentions_harmony(left) || Self::expr_mentions_harmony(right)
            }
            _ => false,
        }
    }

    fn is_invalid_harmony_expression(expr: &Expression) -> bool {
        match expr {
            Expression::MethodCall {
                object,
                method,
                loc,
                ..
            } if Self::expr_roots_at_harmony(object) => {
                !(method == "play"
                    && matches!(object.as_ref(), Expression::Identifier { name, loc: id_loc } if name.as_str() == "harmony" && id_loc.line == loc.line))
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if matches!(operator.as_str(), ">" | "<~" | "<+>") => {
                Self::expr_mentions_harmony(left) || Self::expr_mentions_harmony(right)
            }
            _ => false,
        }
    }

    /// Evaluates `harmony [...]` timeline declaration (`ML.49`).
    pub(crate) fn eval_harmony_timeline(
        &mut self,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        self.nodes.remove("harmony");
        self.connections
            .retain(|c| c.source_id != "harmony" && c.target_id != "harmony");
        let Some(first_expr) = args.first() else {
            return RuntimeValue::Bool(true);
        };
        let spans = self.parse_harmony_expr_to_spans(first_expr, env);
        let total_dur: f64 = spans
            .last()
            .map_or(0.0, |s| s.start_beat + s.duration_beats);

        if let Some(sec_dur) = self.current_section_duration {
            if total_dur <= 1e-6 || (total_dur - sec_dur).abs() > 1e-3 {
                let loc = first_expr.location().clone();
                self.push_named_error_diag(
                    "HarmonyLengthMismatch",
                    &format!(
                        "`harmony` duration ({total_dur}) does not equal section ({sec_dur}) without an explicit `* n` repeat"
                    ),
                    &loc,
                );
            }
            let cur_offset = self.current_loop_offset;
            let matching_secs: Vec<String> = self
                .recorded_sections
                .iter()
                .filter(|&(_, &(start, _))| (start - cur_offset).abs() <= 1e-3)
                .map(|(name, _)| name.clone())
                .collect();
            for sec_name in matching_secs {
                self.section_harmonies_by_name
                    .insert(sec_name, spans.clone());
            }
            self.section_harmony = Some(spans);
            self.section_harmony_offset = Some(cur_offset);
        } else {
            self.song_harmony = spans;
        }
        RuntimeValue::Bool(true)
    }

    fn parse_harmony_expr_to_spans(
        &mut self,
        expr: &Expression,
        env: &mut Environment,
    ) -> Vec<HarmonyChordSpan> {
        match expr {
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                let base_spans = self.parse_harmony_expr_to_spans(left, env);
                let count = self.eval_expression(right, env).as_f64().round().max(1.0) as usize;
                let base_dur = base_spans
                    .last()
                    .map_or(0.0, |s| s.start_beat + s.duration_beats);
                let mut out = Vec::with_capacity(base_spans.len() * count);
                for rep in 0..count {
                    let offset = (rep as f64) * base_dur;
                    for s in &base_spans {
                        let mut c = s.clone();
                        c.start_beat += offset;
                        out.push(c);
                    }
                }
                out
            }
            Expression::ArrayLiteral { elements, .. } => {
                if elements.len() == 1
                    && (matches!(&elements[0], Expression::ArrayLiteral { .. })
                        || matches!(
                            &elements[0],
                            Expression::BinaryExpression { operator, .. } if operator == "*"
                        ))
                {
                    return self.parse_harmony_expr_to_spans(&elements[0], env);
                }
                let mut spans: Vec<HarmonyChordSpan> = Vec::new();
                let mut cursor = 0.0_f64;
                for el in elements {
                    self.append_harmony_element_spans(el, &mut spans, &mut cursor, env);
                }
                spans
            }
            _ => {
                let mut spans = Vec::new();
                let mut cursor = 0.0_f64;
                self.append_harmony_element_spans(expr, &mut spans, &mut cursor, env);
                spans
            }
        }
    }

    fn append_harmony_element_spans(
        &mut self,
        el: &Expression,
        spans: &mut Vec<HarmonyChordSpan>,
        cursor: &mut f64,
        env: &mut Environment,
    ) {
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = el
            && operator == "*"
        {
            let count = self.eval_expression(right, env).as_f64().round().max(1.0) as usize;
            for _ in 0..count {
                self.append_harmony_element_spans(left, spans, cursor, env);
            }
            return;
        }
        let has_outer_dur = Self::ast_expr_has_explicit_dur_lock(el);
        let outer_vel = self.extract_ast_velocity_lock(el, env);
        let (base_expr, step_dur_beats) = self.extract_ast_step_duration(el, env);

        if let Expression::Identifier { name, .. } = base_expr
            && let Some(bound_val) = env.get(name.as_str()).cloned()
        {
            self.append_bound_harmony_value_spans(
                &bound_val,
                (has_outer_dur, step_dur_beats, outer_vel),
                el.location(),
                spans,
                cursor,
            );
            return;
        }

        let sym = Self::extract_step_symbol(base_expr);
        let trimmed = sym.trim();
        if matches!(trimmed, "~" | "-") {
            if let Some(last) = spans.last_mut() {
                last.duration_beats += step_dur_beats;
            }
        } else if !trimmed.starts_with('<')
            && let Some((root_midi, chord_notes)) =
                Self::try_resolve_roman_numeral(trimmed, &self.root, &self.scale)
        {
            spans.push(HarmonyChordSpan {
                start_beat: *cursor,
                duration_beats: step_dur_beats,
                root_midi,
                chord_notes,
                symbol: trimmed.to_string(),
                velocity: outer_vel,
                loc: el.location().clone(),
            });
        } else if let Some((resolved_sym, root_midi, chord_notes)) =
            self.resolve_ast_harmony_chord_step(base_expr, el, env)
        {
            spans.push(HarmonyChordSpan {
                start_beat: *cursor,
                duration_beats: step_dur_beats,
                root_midi,
                chord_notes,
                symbol: resolved_sym,
                velocity: outer_vel,
                loc: el.location().clone(),
            });
        }
        *cursor += step_dur_beats;
    }

    fn append_bound_harmony_value_spans(
        &self,
        bound_val: &RuntimeValue,
        (has_outer_dur, ast_step_dur, outer_vel): (bool, f64, Option<f64>),
        loc: &SourceLocation,
        spans: &mut Vec<HarmonyChordSpan>,
        cursor: &mut f64,
    ) {
        if !has_outer_dur
            && let RuntimeValue::Array(items) = bound_val
            && Self::is_harmony_progression_runtime_items(items)
        {
            for item in items {
                self.append_single_runtime_harmony_span(item, None, outer_vel, loc, spans, cursor);
            }
            return;
        }
        let dur_override = has_outer_dur.then_some(ast_step_dur);
        self.append_single_runtime_harmony_span(
            bound_val,
            dur_override,
            outer_vel,
            loc,
            spans,
            cursor,
        );
    }

    fn append_single_runtime_harmony_span(
        &self,
        item: &RuntimeValue,
        dur_override: Option<f64>,
        outer_vel: Option<f64>,
        loc: &SourceLocation,
        spans: &mut Vec<HarmonyChordSpan>,
        cursor: &mut f64,
    ) {
        let step_dur = dur_override.unwrap_or_else(|| {
            crate::parser::patterns::runtime_step_length_spec(item)
                .to_beats(super::harmony_ssot::DEFAULT_LYRIC_GRID_STEP_BEATS, 1.0)
        });
        let combined_vel = match (outer_vel, Self::extract_runtime_velocity_lock(item)) {
            (Some(a), Some(b)) => Some((a * b).clamp(0.0, 1.0)),
            (Some(a), None) => Some(a.clamp(0.0, 1.0)),
            (None, Some(b)) => Some(b.clamp(0.0, 1.0)),
            (None, None) => None,
        };
        let mut unwrapped = item;
        while let RuntimeValue::ParamLocked { base, .. } = unwrapped {
            unwrapped = base.as_ref();
        }
        if let RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) = unwrapped {
            let trimmed = s.trim();
            if matches!(trimmed, "~" | "-") {
                if let Some(last) = spans.last_mut() {
                    last.duration_beats += step_dur;
                }
                *cursor += step_dur;
                return;
            }
            if matches!(trimmed, "_" | "." | "" | "rest") {
                *cursor += step_dur;
                return;
            }
        }
        if let Some((resolved_sym, root_midi, chord_notes)) =
            self.resolve_runtime_harmony_chord_step(item)
        {
            spans.push(HarmonyChordSpan {
                start_beat: *cursor,
                duration_beats: step_dur,
                root_midi,
                chord_notes,
                symbol: resolved_sym,
                velocity: combined_vel,
                loc: loc.clone(),
            });
        }
        *cursor += step_dur;
    }

    #[must_use]
    fn is_harmony_progression_runtime_items(items: &[RuntimeValue]) -> bool {
        if items.is_empty() {
            return false;
        }
        if Self::is_chord_progression_array(items) {
            return true;
        }
        items.iter().any(|it| match it {
            RuntimeValue::Array(_) => true,
            RuntimeValue::ParamLocked { base, params } => {
                params.contains_key("chord_cluster")
                    || params.contains_key("duration")
                    || params.contains_key("dur")
                    || params.contains_key(crate::parser::patterns::PARAM_STEP_SPAN)
                    || matches!(base.as_ref(), RuntimeValue::Array(_))
            }
            _ => false,
        })
    }

    #[must_use]
    pub(crate) fn ast_expr_has_explicit_dur_lock(expr: &Expression) -> bool {
        match expr {
            Expression::ParamLock { target, params, .. } => {
                params.contains_key(crate::parser::patterns::PARAM_STEP_SPAN)
                    || params.contains_key("duration")
                    || params.contains_key("dur")
                    || Self::ast_expr_has_explicit_dur_lock(target)
            }
            Expression::SliceTransform { duration, .. } => duration.is_some(),
            Expression::BinaryExpression { operator, left, .. } if operator == "*" => {
                Self::ast_expr_has_explicit_dur_lock(left)
            }
            _ => false,
        }
    }

    fn extract_ast_velocity_lock(
        &mut self,
        expr: &Expression,
        env: &mut Environment,
    ) -> Option<f64> {
        let Expression::ParamLock { target, params, .. } = expr else {
            return None;
        };
        let outer = params
            .get("velocity")
            .or_else(|| params.get("vel"))
            .or_else(|| params.get("vol"))
            .map(|v_expr| self.eval_expression(v_expr, env).as_f64());
        let inner = self.extract_ast_velocity_lock(target, env);
        match (outer, inner) {
            (Some(a), Some(b)) => Some(a * b),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    #[must_use]
    fn extract_runtime_velocity_lock(val: &RuntimeValue) -> Option<f64> {
        let RuntimeValue::ParamLocked { base, params } = val else {
            return None;
        };
        let outer = params
            .get("velocity")
            .or_else(|| params.get("vel"))
            .or_else(|| params.get("vol"))
            .map(RuntimeValue::as_f64);
        let inner = Self::extract_runtime_velocity_lock(base);
        match (outer, inner) {
            (Some(a), Some(b)) => Some(a * b),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    pub(crate) fn extract_ast_step_duration<'a>(
        &mut self,
        el: &'a Expression,
        env: &mut Environment,
    ) -> (&'a Expression, f64) {
        self.extract_ast_step_duration_with_grid(
            el,
            super::harmony_ssot::DEFAULT_LYRIC_GRID_STEP_BEATS,
            env,
        )
    }

    pub(crate) fn extract_step_symbol(expr: &Expression) -> String {
        match expr {
            Expression::Identifier { name, .. } => {
                if name.starts_with('_') && name[1..].chars().all(|c| c.is_ascii_digit()) {
                    "_".to_string()
                } else {
                    name.to_string()
                }
            }
            Expression::NoteLiteral { note, .. } => note.clone(),
            Expression::RomanNumeral { numeral, .. } => numeral.clone(),
            Expression::StringLiteral { value, .. } => value.clone(),
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "/" => {
                let l = Self::extract_step_symbol(left);
                let r = Self::extract_step_symbol(right);
                format!("{l}/{r}")
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "->" => {
                let l = Self::extract_step_symbol(left);
                let r = Self::extract_step_symbol(right);
                format!("{l}->{r}")
            }
            Expression::Sweep { from, to, .. } => {
                let l = Self::extract_step_symbol(from);
                let r = Self::extract_step_symbol(to);
                format!("{l}->{r}")
            }
            Expression::BinaryExpression { operator, left, .. } if operator == "*" => {
                Self::extract_step_symbol(left)
            }
            Expression::ParamLock { target, .. } => Self::extract_step_symbol(target),
            Expression::SliceTransform { index, .. } => format!("{index}"),
            Expression::NumberLiteral { value, .. } => format!("{value}"),
            Expression::SymbolTag { tag, .. } => tag.clone(),
            _ => String::new(),
        }
    }

    /// Resolves a chord symbol (`Fm`, `Dbmaj7/F`, `Ab`, `Eb`) or Roman numeral (`i`, `bVI`, `bIII`,
    /// `bVII`, `iv`, `V7`) against `(root_note, scale_name)` into `(root_midi, chord_notes)`.
    #[must_use]
    pub fn resolve_harmony_symbol(
        symbol: &str,
        root_note: &str,
        scale_name: &str,
    ) -> Option<(u8, Vec<u8>)> {
        let clean = symbol.trim().trim_matches(['"', '\'']);
        if clean.is_empty() || matches!(clean, "_" | "." | "~" | "-" | "rest") {
            return None;
        }
        if let Some(roman_res) = Self::try_resolve_roman_numeral(clean, root_note, scale_name) {
            return Some(roman_res);
        }
        let first_char = clean.chars().next()?;
        if !('A'..='G').contains(&first_char.to_ascii_uppercase()) {
            return None;
        }
        let notes_f64 = resolve_chord_notes(clean, root_note, scale_name);
        if notes_f64.is_empty() {
            return None;
        }
        let chord_notes: Vec<u8> = notes_f64
            .iter()
            .map(|&m| m.round().clamp(12.0, 120.0) as u8)
            .collect();
        let root_midi = chord_notes.first().copied().unwrap_or(60);
        Some((root_midi, chord_notes))
    }

    /// Position of the current window inside the section that owns the section-local `harmony`,
    /// in beats from that section's start. `None` outside sections, without a section-local
    /// `harmony`, or once the window lies outside the progression's span (a later section).
    ///
    /// `at(...)`, `last(...)` and similar sub-windows move the window start within the section;
    /// they keep hearing the section's progression from their own position.
    #[must_use]
    pub(crate) fn section_harmony_window_start(&self) -> Option<f64> {
        self.current_section_duration?;
        let spans = self.section_harmony.as_deref()?;
        let section_start = self.section_harmony_offset?;
        let last = spans.last()?;
        let progression_beats = last.start_beat + last.duration_beats;
        let window_start = self.current_loop_offset - section_start;
        (window_start > -HARMONY_BEAT_EPSILON
            && window_start < progression_beats - HARMONY_BEAT_EPSILON)
            .then_some(window_start.max(0.0))
    }

    /// Returns the harmony spans heard by a consumer in the current window, relative to the
    /// window start. A section-local `harmony` starts at the section; the song-wide `harmony` is
    /// read at the section's song position, so a 4-bar section in an 80-bar song only sees its
    /// own 4 bars. Outside sections the whole song harmony is returned (at least once).
    #[must_use]
    pub(crate) fn active_harmony_spans(&self, duration_beats: f64) -> Vec<HarmonyChordSpan> {
        let in_section = self.current_section_duration.is_some();
        let (base_slice, window_start): (&[HarmonyChordSpan], f64) = if let Some(sec_h) =
            self.section_harmony.as_deref()
            && let Some(section_window_start) = self.section_harmony_window_start()
        {
            (sec_h, section_window_start)
        } else if in_section {
            (self.song_harmony.as_slice(), self.current_loop_offset)
        } else {
            (self.song_harmony.as_slice(), 0.0)
        };
        let Some(last) = base_slice.last() else {
            return Vec::new();
        };
        let base_dur = last.start_beat + last.duration_beats;
        if base_dur <= HARMONY_BEAT_EPSILON {
            return base_slice.to_vec();
        }
        let window_dur = if in_section {
            duration_beats
        } else {
            duration_beats.max(base_dur)
        };
        Self::harmony_window_spans(base_slice, base_dur, window_start, window_dur)
    }

    /// Tiles `base` (a looping progression of `base_dur` beats) across
    /// `[window_start, window_start + window_dur)`, clipping spans at both window edges and
    /// re-basing their start beats onto the window.
    fn harmony_window_spans(
        base: &[HarmonyChordSpan],
        base_dur: f64,
        window_start: f64,
        window_dur: f64,
    ) -> Vec<HarmonyChordSpan> {
        let window_end = window_start + window_dur;
        let first_rep = (window_start / base_dur).floor().max(0.0) as usize;
        let end_rep = (window_end / base_dur).ceil().max(1.0) as usize;
        let mut windowed = Vec::with_capacity(base.len() * end_rep.saturating_sub(first_rep));
        for rep in first_rep..end_rep {
            let rep_offset = (rep as f64) * base_dur;
            for span in base {
                let abs_start = rep_offset + span.start_beat;
                let clipped_start = abs_start.max(window_start);
                let clipped_end = (abs_start + span.duration_beats).min(window_end);
                if clipped_end - clipped_start <= HARMONY_BEAT_EPSILON {
                    continue;
                }
                let mut clipped = span.clone();
                clipped.start_beat = clipped_start - window_start;
                clipped.duration_beats = clipped_end - clipped_start;
                windowed.push(clipped);
            }
        }
        windowed
    }

    #[must_use]
    pub(crate) fn harmony_span_at(
        spans: &[HarmonyChordSpan],
        beat_in_section: f64,
    ) -> Option<&HarmonyChordSpan> {
        let total_dur = spans.last()?.start_beat + spans.last()?.duration_beats;
        let wrapped = if total_dur > 1e-6 {
            beat_in_section.rem_euclid(total_dur)
        } else {
            beat_in_section
        };
        spans
            .iter()
            .find(|s| {
                wrapped >= s.start_beat - 1e-4 && wrapped < s.start_beat + s.duration_beats - 1e-4
            })
            .or_else(|| spans.last())
    }

    /// Consumer 1: `track harmony` (`pad harmony`, `choir harmony`).
    pub(crate) fn schedule_track_from_harmony(
        &mut self,
        target_id: &str,
        velocity: f64,
        duration_beats: f64,
    ) -> RuntimeValue {
        self.mark_track_reads_harmony(target_id);
        let spans = self.active_harmony_spans(duration_beats);
        if spans.is_empty() {
            return RuntimeValue::NodeRef(target_id.to_string());
        }
        let pitch_lock_id = self.find_downstream_pitch_lock(target_id);
        if pitch_lock_id.is_none()
            && self.try_schedule_wordless_voice_harmony(target_id, &spans, velocity, duration_beats)
        {
            self.current_loop_duration = self
                .current_loop_duration
                .max(self.current_loop_offset + duration_beats);
            return RuntimeValue::NodeRef(target_id.to_string());
        }
        for span in &spans {
            let event_time = self.current_loop_offset + span.start_beat;
            let notes_f64: Vec<f64> = span.chord_notes.iter().map(|&n| f64::from(n)).collect();
            let span_vel = span
                .velocity
                .map_or(velocity, |v| (velocity * v).clamp(0.0, 1.0));
            let mut chord_params = HashMap::new();
            chord_params.insert("notes".to_string(), serde_json::json!(notes_f64));
            chord_params.insert(
                PARAM_DURATION_BEATS.to_string(),
                serde_json::json!(span.duration_beats),
            );
            chord_params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(span_vel));
            chord_params.insert("reads_harmony".to_string(), serde_json::json!(true));
            self.events.push(ScheduledEvent {
                time_in_beats: event_time,
                target_id: target_id.to_string(),
                event_type: "play_chord".to_string(),
                params: chord_params.clone(),
                source_spans: alloc::vec::Vec::new(),
            });
            if let Some(ref pl_id) = pitch_lock_id {
                self.events.push(ScheduledEvent {
                    time_in_beats: event_time,
                    target_id: pl_id.clone(),
                    event_type: "play_chord".to_string(),
                    params: chord_params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + duration_beats);
        RuntimeValue::NodeRef(target_id.to_string())
    }

    /// Consumer 3: `track.arp(harmony, div, mode:, octaves:)`.
    pub(crate) fn eval_arp_harmony(
        &mut self,
        target_id: &str,
        raw_step: f64,
        (mode_str, octaves): (&str, usize),
        (gate, velocity, duration_beats): (f64, f64, f64),
    ) -> RuntimeValue {
        /// Downbeat / offbeat velocity accents cycled per arpeggio step.
        const ARP_METRICAL_ACCENTS: [f64; 4] = [1.06, 0.86, 0.96, 0.88];
        self.mark_track_reads_harmony(target_id);
        let spans = self.active_harmony_spans(duration_beats);
        if spans.is_empty() {
            return RuntimeValue::NodeRef(target_id.to_string());
        }
        let step_dur = parse_musical_division(raw_step) / self.current_time_scale;
        let total_steps = (duration_beats / step_dur).floor().max(1.0) as usize;
        let oct_count = octaves.clamp(1, 4);
        let mode_lower = mode_str
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();

        for step_idx in 0..total_steps {
            let beat_rel = (step_idx as f64) * step_dur;
            let Some(span) = Self::harmony_span_at(&spans, beat_rel) else {
                continue;
            };
            if span.chord_notes.is_empty() {
                continue;
            }
            let mut sorted_base = span.chord_notes.clone();
            sorted_base.sort_unstable();
            let base_f64: Vec<f64> = sorted_base.iter().map(|&n| f64::from(n)).collect();
            let seq = crate::evaluator::theory_melody::chord_and_arp_scheduler::build_arp_sequence(
                &base_f64,
                oct_count,
                &mode_lower,
            );
            if seq.is_empty() {
                continue;
            }
            let chosen = if mode_lower == "random" {
                seq[self.rng.gen_range(0, seq.len())]
            } else {
                seq[step_idx % seq.len()]
            };
            let midi_note = chosen.round().clamp(0.0, 127.0) as u8;
            let base_vel = span.velocity.map_or(velocity, |v| velocity * v);
            let step_vel = (base_vel * ARP_METRICAL_ACCENTS[step_idx % 4]).clamp(0.05, 1.0);
            self.push_harmony_note(
                self.current_loop_offset + beat_rel,
                target_id,
                f64::from(midi_note),
                step_dur * gate,
                step_vel,
            );
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + duration_beats);
        RuntimeValue::NodeRef(target_id.to_string())
    }

    /// `ML.50`: Checks if a non-`harmony` track pattern in a section implicitly loops a multi-chord
    /// progression without an explicit `* N` multiplier.
    pub(crate) fn check_progression_loops_in_section(
        &mut self,
        target_id: &str,
        first_arg: &Expression,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) {
        if target_id == "harmony"
            || self.is_drum_target(target_id)
            || self.is_sampler_target(target_id)
        {
            return;
        }
        let Some(sec_dur) = self.current_section_duration else {
            return;
        };
        if matches!(first_arg, Expression::BinaryExpression { operator, .. } if operator == "*")
            || named_args.is_some_and(|n| {
                n.contains_key("repeat")
                    || n.contains_key("rep")
                    || n.contains_key("count")
                    || n.contains_key("times")
            })
        {
            return;
        }
        let Expression::ArrayLiteral { elements, loc } = first_arg else {
            return;
        };
        let explicit_step_beats = named_args
            .and_then(|n| n.get("step"))
            .map(|s_expr| self.eval_step_duration_beats(s_expr, env));
        let mut natural_dur = 0.0_f64;
        let mut has_explicit_dur = false;
        let mut has_unambiguous_chord = false;
        let mut distinct_chords: HashSet<String> = HashSet::new();
        for el in elements {
            let mut is_cluster = false;
            if let Expression::ParamLock { params, .. } = el {
                if params.contains_key("duration") || params.contains_key("dur") {
                    has_explicit_dur = true;
                }
                if params.contains_key("chord_cluster") {
                    has_unambiguous_chord = true;
                    is_cluster = true;
                }
            }
            let (base_expr, raw_dur) = self.extract_ast_step_duration(el, env);
            natural_dur +=
                explicit_step_beats.map_or(raw_dur, |sb| Self::ast_element_step_slots(el) * sb);
            if matches!(base_expr, Expression::ArrayLiteral { .. }) && !is_cluster {
                continue;
            }
            if let Some((sym, root_midi, _)) =
                self.resolve_ast_harmony_chord_step(base_expr, el, env)
            {
                let is_single_pitched_note =
                    parse_note(&sym).is_some() && !crate::theory::is_chord_symbol(&sym);
                if !is_single_pitched_note {
                    if crate::theory::is_chord_symbol(&sym)
                        || sym.starts_with('<')
                        || Self::try_resolve_roman_numeral(&sym, &self.root, &self.scale).is_some()
                    {
                        has_unambiguous_chord = true;
                    }
                    distinct_chords.insert(format!("pc_{}", root_midi % 12));
                }
            }
        }
        if !has_explicit_dur
            && explicit_step_beats.is_none()
            && has_unambiguous_chord
            && elements.len() < 16
        {
            let auto_step = (sec_dur / (elements.len().max(1) as f64)).min(self.beats_per_bar);
            natural_dur = (elements.len() as f64) * auto_step;
        }
        let is_long_section_multi_bar_bed =
            sec_dur >= 8.0 * self.beats_per_bar && natural_dur >= 4.0 * self.beats_per_bar;
        let is_odd_meter_multi_bar = (self.beats_per_bar - 4.0).abs() > 1e-3 && natural_dur >= 12.0;
        if (has_explicit_dur || has_unambiguous_chord)
            && distinct_chords.len() >= 2
            && natural_dur > 0.0
            && natural_dur < sec_dur - 1e-3
            && !is_long_section_multi_bar_bed
            && !is_odd_meter_multi_bar
        {
            let loc_clone = loc.clone();
            self.push_named_error_diag(
                "ProgressionLoopsInSection",
                &format!(
                    "chord progression on '{target_id}' is {natural_dur} beats inside a {sec_dur}-beat section; declare shared harmony via `harmony [...]` or add `* N`"
                ),
                &loc_clone,
            );
        }
    }

    fn ast_element_step_slots(el: &Expression) -> f64 {
        match el {
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                let count = match right.as_ref() {
                    Expression::NumberLiteral { value, .. } => (*value).max(1.0),
                    _ => 1.0,
                };
                Self::ast_element_step_slots(left) * count
            }
            Expression::Identifier { name, .. } => match name.strip_prefix('_') {
                Some(t) => match t.parse::<f64>() {
                    Ok(s) => s.max(1.0),
                    Err(err) => {
                        tracing::debug!(ident = %name, error = %err, "Rest suffix is not a numeric step count");
                        1.0
                    }
                },
                None => 1.0,
            },
            _ => 1.0,
        }
    }
}
