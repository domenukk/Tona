//! `HarmonyTimeline` SSOT finalization and `HarmonicRhythmMismatch` diagnostics.
//!
//! Covers `.pitch_lock(#chord | #scale)` chord scheduling, chord-cluster / inversion
//! resolution, and compiler diagnostics (`SPEC.md` §7, §14.4, §20, `ML.49`, `ML.51`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{
    Evaluator, Expression, NODE_MASTER, PARAM_DURATION_BEATS, PARAM_VELOCITY, RuntimeValue,
    SEVERITY_WARNING, ScheduledEvent, SourceLocation,
    harmony_and_lyrics::HarmonyChordSpan as EvalHarmonySpan, routing_graph,
};
use crate::{
    analysis::listening::{
        arrangement::section_spans, harmony::find_section_harmonic_rhythm_mismatches,
        notes::extract_pitched_parts,
    },
    theory::{
        HarmonyChordSpan, HarmonyTimeline, infer_cluster_root_pc, is_bare_major_triad_symbol,
        is_chord_symbol, is_harmony_chord_token, parse_note, resolve_chord_degree,
        resolve_harmony_symbol,
    },
    types::{CompiledGraph, Diagnostic, DiagnosticCode},
};

/// Quarter-note beats in a standard whole note (`4.0`), divided by `/N` grid suffixes (`SPEC.md` §5.3).
pub(crate) const BEATS_PER_WHOLE_NOTE: f64 = 4.0;
/// Default 16th-note pattern step duration in quarter-note beats (`0.25`).
pub(crate) const DEFAULT_LYRIC_GRID_STEP_BEATS: f64 = 0.25;
/// Minimum step duration in beats when resolving AST step durations.
pub(crate) const MIN_LYRIC_STEP_BEATS: f64 = 0.01;

impl Evaluator {
    /// Converts internal `EvalHarmonySpan` slice into a `theory::HarmonyTimeline`.
    #[must_use]
    pub fn spans_to_harmony_timeline(spans: &[EvalHarmonySpan]) -> HarmonyTimeline {
        let mut out_spans = Vec::with_capacity(spans.len());
        let mut length_beats = 0.0_f64;
        for s in spans {
            let end_beat = s.start_beat + s.duration_beats;
            length_beats = length_beats.max(end_beat);
            out_spans.push(HarmonyChordSpan {
                start_beat: s.start_beat,
                end_beat,
                root_pc: s.root_midi % 12,
                midi_notes: s.chord_notes.clone(),
                symbol: s.symbol.clone(),
            });
        }
        HarmonyTimeline {
            spans: out_spans,
            length_beats,
            explicit_repeat: None,
        }
    }

    /// Folds a trailing `* N` parsed as a separate `UnaryExpression("*")` statement after
    /// `Statement::Harmony` back into `Statement::Harmony { pattern: BinaryExpression("*") }`.
    #[must_use]
    pub(crate) fn merge_harmony_repeat_suffix(
        stmts: Vec<super::Statement>,
    ) -> Vec<super::Statement> {
        let mut out = Vec::with_capacity(stmts.len());
        let mut iter = stmts.into_iter().peekable();
        while let Some(stmt) = iter.next() {
            if let super::Statement::Harmony {
                ref pattern,
                ref loc,
            } = stmt
                && let Some(super::Statement::ExpressionStatement {
                    expression:
                        Expression::UnaryExpression {
                            operator, argument, ..
                        },
                    ..
                }) = iter.peek()
                && operator == "*"
            {
                let repeat_arg = argument.clone();
                iter.next();
                out.push(super::Statement::Harmony {
                    pattern: Expression::BinaryExpression {
                        operator: "*".to_string(),
                        left: alloc::boxed::Box::new(pattern.clone()),
                        right: repeat_arg,
                        loc: loc.clone(),
                    },
                    loc: loc.clone(),
                });
                continue;
            }
            out.push(stmt);
        }
        out
    }

    /// Marks `target_id` and its root generator as reading `harmony` (`reads_harmony = true`).
    pub(crate) fn mark_track_reads_harmony(&mut self, target_id: &str) {
        let root_id = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        self.harmony_readers.insert(target_id.to_string());
        self.harmony_readers.insert(root_id.clone());
        if self.current_section_duration.is_some() {
            let cur_offset = self.current_loop_offset;
            for (sec_name, &(start, _)) in &self.recorded_sections {
                if (start - cur_offset).abs() <= 1e-3 {
                    self.sections_reading_harmony.insert(sec_name.clone());
                }
            }
        }
        if let Some(node) = self.nodes.get_mut(target_id) {
            node.params
                .insert("reads_harmony".to_string(), serde_json::json!(true));
        }
        if let Some(node) = self.nodes.get_mut(&root_id) {
            node.params
                .insert("reads_harmony".to_string(), serde_json::json!(true));
        }
    }

    /// Resolves an evaluated [`RuntimeValue`] chord step (cluster `<A3 E4 C#5>`, inverted voicing
    /// `Dm9.inv(1)`, or chord symbol string) into `(symbol, root_midi, chord_notes)`.
    #[must_use]
    pub fn resolve_runtime_harmony_chord_step(
        &self,
        val: &RuntimeValue,
    ) -> Option<(String, u8, Vec<u8>)> {
        match val {
            RuntimeValue::ParamLocked { base, params } => {
                if let Some(sym_val) = params.get("chord_symbol") {
                    let sym = sym_val.as_str();
                    let trimmed = sym.trim();
                    if let Some((root_pc, midi_notes)) =
                        resolve_harmony_symbol(trimmed, &self.root, &self.scale)
                    {
                        return Some((trimmed.to_string(), 60 + (root_pc % 12), midi_notes));
                    }
                }
                if params.contains_key("chord_cluster")
                    && let RuntimeValue::Array(elements) = base.as_ref()
                {
                    return self.resolve_runtime_cluster_slice(elements);
                }
                self.resolve_runtime_harmony_chord_step(base)
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() || matches!(trimmed, "_" | "." | "~" | "-" | "rest") {
                    return None;
                }
                let (root_pc, midi_notes) =
                    resolve_harmony_symbol(trimmed, &self.root, &self.scale)?;
                Some((trimmed.to_string(), 60 + (root_pc % 12), midi_notes))
            }
            RuntimeValue::Number(n) if *n > 0.0 => {
                let m = n.round().clamp(0.0, 127.0) as u8;
                Some((format!("<[{m}]>"), 60 + (m % 12), alloc::vec![m]))
            }
            _ => None,
        }
    }

    fn resolve_runtime_cluster_slice(
        &self,
        elements: &[RuntimeValue],
    ) -> Option<(String, u8, Vec<u8>)> {
        let mut midi_notes = Vec::new();
        let mut names = Vec::new();
        for sub in elements {
            Self::collect_runtime_cluster_notes(
                sub,
                &self.root,
                &self.scale,
                &mut midi_notes,
                &mut names,
            );
        }
        if midi_notes.is_empty() {
            return None;
        }
        midi_notes.sort_unstable();
        let root_pc = infer_cluster_root_pc(&midi_notes);
        let sym = if names.is_empty() {
            format!("<{midi_notes:?}>")
        } else {
            format!("<{}>", names.join(" "))
        };
        Some((sym, 60 + (root_pc % 12), midi_notes))
    }

    fn collect_runtime_cluster_notes(
        val: &RuntimeValue,
        root: &str,
        scale: &str,
        midi_notes: &mut Vec<u8>,
        names: &mut Vec<String>,
    ) {
        let mut cur = val;
        while let RuntimeValue::ParamLocked { base, .. } = cur {
            cur = base.as_ref();
        }
        match cur {
            RuntimeValue::Number(n) if *n > 0.0 => {
                midi_notes.push(n.round().clamp(0.0, 127.0) as u8);
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                let trimmed = s.trim();
                if let Some(info) = parse_note(trimmed) {
                    midi_notes.push(info.midi.round().clamp(0.0, 127.0) as u8);
                    names.push(trimmed.to_string());
                } else if let Some((_, ch_notes)) = resolve_harmony_symbol(trimmed, root, scale) {
                    midi_notes.extend(ch_notes);
                }
            }
            RuntimeValue::Array(inner) => {
                for item in inner {
                    Self::collect_runtime_cluster_notes(item, root, scale, midi_notes, names);
                }
            }
            _ => {}
        }
    }

    /// Resolves an AST chord step (bound variable in `env`, chord symbol, roman numeral, slash
    /// chord, `Cm9^1` inversion, or `<C3 Eb3 G3>` chord cluster) into `(symbol, root_midi, chord_notes)`.
    pub fn resolve_ast_harmony_chord_step(
        &mut self,
        base_expr: &Expression,
        outer_expr: &Expression,
        env: &mut super::Environment,
    ) -> Option<(String, u8, Vec<u8>)> {
        if let Expression::ParamLock { params, .. } = outer_expr
            && let Some(Expression::StringLiteral { value: sym, .. }) = params.get("chord_symbol")
            && let Some((root_pc, midi_notes)) =
                resolve_harmony_symbol(sym, &self.root, &self.scale)
        {
            return Some((sym.clone(), 60 + (root_pc % 12), midi_notes));
        }

        if let Expression::Identifier { name, .. } = base_expr
            && let Some(bound) = env.get(name.as_str()).cloned()
        {
            return self.resolve_runtime_harmony_chord_step(&bound);
        }

        match base_expr {
            Expression::ArrayLiteral { elements, .. } => {
                let mut midi_notes = Vec::new();
                let mut names = Vec::new();
                for sub in elements {
                    match sub {
                        Expression::NoteLiteral { note, midi, .. } => {
                            midi_notes.push(midi.round().clamp(0.0, 127.0) as u8);
                            names.push(note.clone());
                        }
                        Expression::Identifier { name, .. } => {
                            if let Some(bound) = env.get(name.as_str()).cloned() {
                                Self::collect_runtime_cluster_notes(
                                    &bound,
                                    &self.root,
                                    &self.scale,
                                    &mut midi_notes,
                                    &mut names,
                                );
                            } else if let Some(info) = parse_note(name.as_str()) {
                                midi_notes.push(info.midi.round().clamp(0.0, 127.0) as u8);
                                names.push(name.to_string());
                            }
                        }
                        Expression::NumberLiteral { value, .. } => {
                            midi_notes.push(value.round().clamp(0.0, 127.0) as u8);
                        }
                        Expression::ParamLock { .. } => {
                            let evaluated = self.eval_expression(sub, env);
                            Self::collect_runtime_cluster_notes(
                                &evaluated,
                                &self.root,
                                &self.scale,
                                &mut midi_notes,
                                &mut names,
                            );
                        }
                        _ => {}
                    }
                }
                if midi_notes.is_empty() {
                    return None;
                }
                midi_notes.sort_unstable();
                let root_pc = infer_cluster_root_pc(&midi_notes);
                let sym = if names.is_empty() {
                    format!("<{midi_notes:?}>")
                } else {
                    format!("<{}>", names.join(" "))
                };
                Some((sym, 60 + (root_pc % 12), midi_notes))
            }
            Expression::MethodCall {
                object,
                method,
                args,
                ..
            } => {
                if let Expression::Identifier { name, .. } = object.as_ref()
                    && env.get(name.as_str()).is_some()
                {
                    let evaluated = self.eval_expression(base_expr, env);
                    return self.resolve_runtime_harmony_chord_step(&evaluated);
                }
                if method == "inv" {
                    let base_sym = Self::extract_step_symbol(object);
                    let inv_n = args.first().map_or(1, |a| {
                        self.eval_expression(a, env).as_f64().round().max(1.0) as usize
                    });
                    let full_sym = format!("{}^{inv_n}", base_sym.trim());
                    let (root_pc, midi_notes) =
                        resolve_harmony_symbol(&full_sym, &self.root, &self.scale)?;
                    return Some((full_sym, 60 + (root_pc % 12), midi_notes));
                }
                let evaluated = self.eval_expression(base_expr, env);
                self.resolve_runtime_harmony_chord_step(&evaluated)
            }
            _ => {
                let sym = Self::extract_step_symbol(base_expr);
                let trimmed = sym.trim();
                if trimmed.is_empty() || matches!(trimmed, "_" | "." | "~" | "-" | "rest") {
                    return None;
                }
                let (root_pc, midi_notes) =
                    resolve_harmony_symbol(trimmed, &self.root, &self.scale)?;
                Some((trimmed.to_string(), 60 + (root_pc % 12), midi_notes))
            }
        }
    }

    /// Resolves a chord-relative degree token (`1`, `3`, `5`, `7`, `b7`, `9`, `11`, `13`, `b3`, `#4`,
    /// `b6`, `+1`, `-1`, `+2`, `-2`) against `span` using [`resolve_chord_degree`].
    #[must_use]
    pub fn resolve_ssot_follow_degree(
        tok: &str,
        span: &EvalHarmonySpan,
        base_octave_midi: u8,
        prev_midi: &mut Option<u8>,
    ) -> Option<u8> {
        let theory_span = HarmonyChordSpan {
            start_beat: span.start_beat,
            end_beat: span.start_beat + span.duration_beats,
            root_pc: span.root_midi % 12,
            midi_notes: span.chord_notes.clone(),
            symbol: span.symbol.clone(),
        };
        let resolved = resolve_chord_degree(&theory_span, tok, *prev_midi, base_octave_midi)?;
        *prev_midi = Some(resolved);
        Some(resolved)
    }

    /// Returns `true` if `arr` is a chord progression array (contains at least one unambiguous
    /// chord symbol like `Fm`, `Cm9`, `i`, `bVI`, and all other items are chord symbols, bare
    /// major triads like `Db`, `Ab`, `Eb`, or rests/ties).
    #[must_use]
    pub fn is_chord_progression_array(arr: &[RuntimeValue]) -> bool {
        let mut saw_unambiguous = false;
        for it in arr {
            let (inner, has_bar_or_beat_dur) = match it {
                RuntimeValue::ParamLocked { base, params } => {
                    let has_long_dur = params
                        .get("duration")
                        .or_else(|| params.get("dur"))
                        .is_some_and(|v| v.as_f64() >= 1.0);
                    (base.as_ref(), has_long_dur)
                }
                other => (other, false),
            };
            match inner {
                RuntimeValue::Number(n) if *n == 0.0 => {}
                RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                    let t = s.trim();
                    if matches!(t, "." | "_" | "-" | "~" | "" | "rest") {
                        continue;
                    }
                    if parse_note(t).is_none() && (is_chord_symbol(t) || is_harmony_chord_token(t))
                    {
                        saw_unambiguous = true;
                    } else if is_chord_symbol(t) {
                        // Ambiguous note-vs-chord spelling (`C5`, `C6`, `G7` where `parse_note(t).is_some()`):
                        // allowed inside a progression that also contains an unambiguous chord (`[Dm7 G7 Cmaj7]`),
                        // while standalone note patterns (`[C5]`, `[C6@0.9:2bars]`, `[C5 E5 G5]`) stay melodic notes.
                    } else if is_bare_major_triad_symbol(t) {
                        if has_bar_or_beat_dur {
                            saw_unambiguous = true;
                        }
                    } else {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        saw_unambiguous
    }

    /// Schedules chord MIDI notes from the active `harmony` spans onto any `PitchLock` node in
    /// `#chord` (`2.0`) or `#scale` (`0.0`) mode that has no explicit `chord:` override.
    pub(crate) fn schedule_pitch_lock_harmony_for_section(&mut self, win_start: f64, win_dur: f64) {
        let spans = self.active_harmony_spans(win_dur);
        if spans.is_empty() || win_dur <= 0.0 {
            return;
        }
        let mut pitch_lock_ids: Vec<String> = self
            .nodes
            .iter()
            .filter_map(|(id, cfg)| {
                let canon = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
                if canon != "PitchLock" || cfg.params.contains_key("chord") {
                    return None;
                }
                let mode = cfg
                    .params
                    .get("mode")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0)
                    .round() as i32;
                (mode == 0 || mode == 2).then(|| id.clone())
            })
            .collect();
        pitch_lock_ids.sort();
        for pl_id in pitch_lock_ids {
            let root_gen =
                routing_graph::find_root_generator(&pl_id, &self.nodes, &self.connections);
            self.mark_track_reads_harmony(&root_gen);
            for span in &spans {
                let event_time = win_start + span.start_beat;
                let already_scheduled = self.events.iter().any(|ev| {
                    ev.target_id == pl_id
                        && ev.event_type == "play_chord"
                        && (ev.time_in_beats - event_time).abs() < 1e-4
                });
                if already_scheduled {
                    continue;
                }
                let notes_f64: Vec<f64> = span.chord_notes.iter().map(|&m| f64::from(m)).collect();
                let mut params = HashMap::new();
                params.insert("notes".to_string(), serde_json::json!(notes_f64));
                params.insert(
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::json!(span.duration_beats.max(0.05)),
                );
                params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(0.85));
                params.insert("reads_harmony".to_string(), serde_json::json!(true));
                self.events.push(ScheduledEvent {
                    time_in_beats: event_time,
                    target_id: pl_id.clone(),
                    event_type: "play_chord".to_string(),
                    params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        }
    }

    /// Finalizes `harmony` SSOT metadata, validates top-level `HarmonyLengthMismatch`, and emits
    /// `HarmonicRhythmMismatch` compiler warnings (`SPEC.md` §7, §20, `ML.49`, `ML.51`).
    pub(crate) fn finalize_harmony_ssot_and_diagnostics(&mut self, max_end_beat: f64) {
        if self.recorded_sections.is_empty() && !self.song_harmony.is_empty() {
            self.schedule_pitch_lock_harmony_for_section(0.0, max_end_beat);
        }

        if !self.song_harmony.is_empty() {
            let song_tl = Self::spans_to_harmony_timeline(&self.song_harmony);
            let loc = self
                .song_harmony
                .first()
                .map_or_else(SourceLocation::default, |s| s.loc.clone());
            if !self.recorded_sections.is_empty() {
                let total_song_dur: f64 = self.recorded_sections.values().map(|&(_, d)| d).sum();
                for (sec_name, &(_start, sec_dur)) in &self.recorded_sections.clone() {
                    let section_checks_top_harmony = self.sections_reading_harmony.is_empty()
                        || self.sections_reading_harmony.contains(sec_name);
                    if section_checks_top_harmony
                        && !self.section_harmonies_by_name.contains_key(sec_name)
                        && (song_tl.length_beats - sec_dur).abs() > 1e-3
                        && (song_tl.length_beats - total_song_dur).abs() > 1e-3
                    {
                        self.push_named_error_diag(
                            "HarmonyLengthMismatch",
                            &format!(
                                "top-level `harmony` duration ({}) does not match section '#{sec_name}' ({sec_dur})",
                                song_tl.length_beats
                            ),
                            &loc,
                        );
                        break;
                    }
                }
            }
        }

        for reader in self.harmony_readers.clone() {
            if let Some(node) = self.nodes.get_mut(&reader) {
                node.params
                    .insert("reads_harmony".to_string(), serde_json::json!(true));
            }
            for ev in &mut self.events {
                if ev.target_id == reader {
                    ev.params
                        .insert("reads_harmony".to_string(), serde_json::json!(true));
                }
            }
        }

        if let Some(master) = self.nodes.get_mut(NODE_MASTER) {
            if !self.song_harmony.is_empty() {
                let tl = Self::spans_to_harmony_timeline(&self.song_harmony);
                match serde_json::to_value(&tl.spans) {
                    Ok(val) => {
                        master.params.insert("song_harmony_spans".to_string(), val);
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "Failed to serialize song_harmony_spans");
                    }
                }
            }
            if !self.section_harmonies_by_name.is_empty() {
                let mut sec_map = serde_json::Map::new();
                for (sec, spans) in &self.section_harmonies_by_name {
                    let tl = Self::spans_to_harmony_timeline(spans);
                    match serde_json::to_value(&tl.spans) {
                        Ok(val) => {
                            sec_map.insert(sec.clone(), val);
                        }
                        Err(err) => {
                            tracing::warn!(section = %sec, error = %err, "Failed to serialize section_harmony_spans");
                        }
                    }
                }
                master.params.insert(
                    "section_harmony_spans".to_string(),
                    serde_json::Value::Object(sec_map),
                );
            }
        }

        let snapshot = CompiledGraph {
            bpm: self.bpm,
            root: self.root.clone(),
            scale: self.scale.clone(),
            nodes: core::mem::take(&mut self.nodes),
            connections: core::mem::take(&mut self.connections),
            events: core::mem::take(&mut self.events),
            loop_length_beats: max_end_beat,
            loop_region_beats: self.loop_region_beats,
            loop_enabled: self.loop_enabled,
            entry_beat: self.entry_beat,
            markers: core::mem::take(&mut self.markers),
            sections: core::mem::take(&mut self.recorded_sections),
            section_time_scales: core::mem::take(&mut self.section_time_scales),
            sample_buffers: HashMap::new(),
        };
        let parts = extract_pitched_parts(&snapshot);
        let total_bars = (max_end_beat / self.beats_per_bar.max(1.0)).ceil() as usize;
        let spans = section_spans(&snapshot, 0, total_bars.max(1));
        let mismatches = find_section_harmonic_rhythm_mismatches(Some(&snapshot), &parts, &spans);
        self.nodes = snapshot.nodes;
        self.connections = snapshot.connections;
        self.events = snapshot.events;
        self.markers = snapshot.markers;
        self.recorded_sections = snapshot.sections;
        self.section_time_scales = snapshot.section_time_scales;
        for m in mismatches {
            let bar_num =
                (m.first_disagree_beat / self.beats_per_bar.max(1.0)).floor() as usize + 1;
            let beat_in_bar = (m.first_disagree_beat % self.beats_per_bar.max(1.0)) + 1.0;
            let msg = format!(
                "HarmonicRhythmMismatch in section '#{}': '{}' (period {:.1} beats) and '{}' (period {:.1} beats) disagree on chord root at bar {} beat {:.1}",
                m.section,
                m.part_a,
                m.period_a_beats,
                m.part_b,
                m.period_b_beats,
                bar_num,
                beat_in_bar
            );
            let loc = self.resolve_mismatch_loc(&m.section, &m.part_a, &m.part_b);
            let mut diag =
                Diagnostic::new(msg, loc.line.max(1), loc.column.max(1), SEVERITY_WARNING)
                    .with_code(DiagnosticCode::HarmonicRhythmMismatch);
            diag.help = Some("HarmonicRhythmMismatch".into());
            self.diagnostics.push(diag);
        }
    }

    fn resolve_mismatch_loc(&self, section: &str, part_a: &str, part_b: &str) -> SourceLocation {
        let Some(sec_expr) = self.section_bodies.get(section) else {
            return SourceLocation::default();
        };
        if let Expression::Block { statements, .. } = sec_expr {
            for stmt in statements {
                if let super::Statement::ExpressionStatement { expression, loc } = stmt
                    && (Self::expr_targets_part(expression, part_b)
                        || Self::expr_targets_part(expression, part_a))
                {
                    return loc.clone();
                }
            }
        }
        sec_expr.location().clone()
    }

    fn expr_targets_part(expr: &Expression, part_name: &str) -> bool {
        match expr {
            Expression::Identifier { name, .. } => name.as_str() == part_name,
            Expression::MethodCall { object, .. } | Expression::MemberAccess { object, .. } => {
                Self::expr_targets_part(object, part_name)
            }
            _ => false,
        }
    }

    pub(crate) fn resolve_follow_harmony_base_octave(&self, target_id: &str) -> u8 {
        let root_id = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let role = match audio_engine::dsp::role_from_name(target_id) {
            audio_engine::dsp::InstrumentRole::Other => self
                .nodes
                .get(&root_id)
                .map_or(audio_engine::dsp::InstrumentRole::Other, |n| {
                    audio_engine::dsp::role_from_name(&n.module_type)
                }),
            r => r,
        };
        let root_has_octave =
            self.root != super::DEFAULT_ROOT_NOTE && self.root.chars().any(|c| c.is_ascii_digit());
        let root_octave_midi = root_has_octave
            .then(|| {
                parse_note(&self.root)
                    .map(|n| ((n.midi.round() as i32 / 12) * 12).clamp(12, 84) as u8)
            })
            .flatten();
        match role {
            audio_engine::dsp::InstrumentRole::Sub => 24,
            audio_engine::dsp::InstrumentRole::Bass => {
                root_octave_midi.filter(|&m| m <= 36).unwrap_or(36)
            }
            _ => root_octave_midi.unwrap_or(48),
        }
    }

    #[must_use]
    pub(crate) fn find_downstream_pitch_lock(&self, target_id: &str) -> Option<String> {
        let mut cur = target_id.to_string();
        let mut visited = hashbrown::HashSet::new();
        while visited.insert(cur.clone()) {
            if self
                .nodes
                .get(&cur)
                .is_some_and(|n| n.module_type == "PitchLock")
            {
                return Some(cur);
            }
            let next = self
                .connections
                .iter()
                .find(|c| c.source_id == cur && !c.is_modulation && c.target_param.is_none())
                .map(|c| c.target_id.clone());
            cur = next?;
        }
        None
    }

    pub(crate) fn reconstruct_voice_synth_config(
        &self,
        root_id: &str,
    ) -> audio_engine::dsp::vocal_synth::VoiceSynthConfig {
        use audio_engine::dsp::vocal_synth::{VoicePreset, VoiceSynthConfig, VoiceSynthModel};
        let mut cfg = VoiceSynthConfig::default();
        if let Some(node) = self.nodes.get(root_id) {
            if let Some(p) = node.params.get("voice_preset").and_then(|v| v.as_str()) {
                cfg.voice = VoicePreset::from_name(p);
            }
            if let Some(m) = node.params.get("voice_model").and_then(|v| v.as_str()) {
                cfg.model = VoiceSynthModel::from_name(m);
            }
            if let Some(bm) = node.params.get("voice_base_midi").and_then(|v| v.as_f64()) {
                cfg.base_midi = bm.round().clamp(24.0, 96.0) as u8;
            }
            if let Some(vib) = node
                .params
                .get("vibrato_depth")
                .or_else(|| node.params.get("vibrato"))
                .and_then(|v| v.as_f64())
            {
                cfg.vibrato_depth = vib.clamp(0.0, 2.0) as f32;
            }
            if let Some(fs) = node
                .params
                .get("voice_formant_shift")
                .or_else(|| node.params.get("formant"))
                .or_else(|| node.params.get("formant_shift"))
                .and_then(|v| v.as_f64())
            {
                let clamped = fs.clamp(-12.0, 12.0) as f32;
                cfg.formant_shift = clamped;
                cfg.formant_shift_semitones = clamped;
            }
            if let Some(br) = node
                .params
                .get("voice_breathiness")
                .or_else(|| node.params.get("breath"))
                .or_else(|| node.params.get("breathiness"))
                .and_then(|v| v.as_f64())
            {
                let clamped = br.clamp(0.0, 1.0) as f32;
                cfg.breathiness = clamped;
                cfg.breathiness_override = Some(clamped);
            }
            if let Some(vw) = node
                .params
                .get("voice_vowel")
                .or_else(|| node.params.get("vowel"))
                .and_then(|v| v.as_str())
            {
                let clean = vw.trim().trim_start_matches(['#', ':']).to_string();
                if !clean.is_empty() {
                    cfg.vowel = Some(clean);
                }
            }
        }
        cfg
    }

    pub(crate) fn extract_ast_step_duration_with_grid<'a>(
        &mut self,
        el: &'a Expression,
        grid_step_beats: f64,
        env: &mut super::Environment,
    ) -> (&'a Expression, f64) {
        match el {
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                let (base, unit_dur) =
                    self.extract_ast_step_duration_with_grid(left, grid_step_beats, env);
                let count = match right.as_ref() {
                    Expression::NumberLiteral { value, .. } => (*value).max(1.0),
                    _ => 1.0,
                };
                (base, unit_dur * count)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "->" => {
                let (_, l_dur) =
                    self.extract_ast_step_duration_with_grid(left, grid_step_beats, env);
                let (_, r_dur) =
                    self.extract_ast_step_duration_with_grid(right, grid_step_beats, env);
                (el, l_dur.max(r_dur))
            }
            Expression::ParamLock { target, params, .. } => {
                let (inner_base, inner_dur) =
                    self.extract_ast_step_duration_with_grid(target, grid_step_beats, env);
                if let Some(Expression::NumberLiteral { value, .. }) =
                    params.get(crate::parser::patterns::PARAM_STEP_SPAN)
                {
                    return (
                        inner_base,
                        (grid_step_beats * (*value)).max(MIN_LYRIC_STEP_BEATS),
                    );
                }
                if let Some(dur_expr) = params.get("duration").or_else(|| params.get("dur")) {
                    let dur_beats = match dur_expr {
                        Expression::NumberLiteral { value, unit, .. } => match unit.as_deref() {
                            Some("bar" | "bars") => *value * self.beats_per_bar,
                            Some(crate::parser::patterns::UNIT_BAR_SCALED_BEATS) => {
                                *value * (self.beats_per_bar / BEATS_PER_WHOLE_NOTE)
                            }
                            Some("beat" | "beats") => *value,
                            Some(_) => self.eval_expression(dur_expr, env).as_f64(),
                            None => grid_step_beats * (*value),
                        },
                        _ => self.eval_expression(dur_expr, env).as_f64(),
                    };
                    (inner_base, dur_beats.max(MIN_LYRIC_STEP_BEATS))
                } else {
                    (inner_base, inner_dur)
                }
            }
            Expression::SliceTransform {
                duration: Some(d), ..
            } => (el, grid_step_beats * (*d)),
            Expression::Identifier { name, .. } => {
                if let Some(rest_tail) = name.strip_prefix('_')
                    && !rest_tail.is_empty()
                    && let Ok(steps) = rest_tail.parse::<f64>()
                {
                    return (el, grid_step_beats * steps);
                }
                (el, grid_step_beats)
            }
            Expression::Probabilistic { expr: inner, .. } => {
                self.extract_ast_step_duration_with_grid(inner, grid_step_beats, env)
            }
            _ => (el, grid_step_beats),
        }
    }
}
