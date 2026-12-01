//! Syllable-aligned sung `Voice` lyric line evaluation, grid/group/variable onset collection,
//! per-bar syllable validation, and `->` portamento glide synthesis (`SPEC.md` §5, §6, §14.4).

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use audio_engine::dsp::vocal_synth::parse_lyric_syllables;
use hashbrown::HashMap;

use super::phrase_render::{
    MIN_SUNG_DECAY_SEC, PARAM_REFERENCE_PITCH, PARAM_VOICE_BASE_MIDI, PARAM_VOICE_DURATION_SECS,
    PARAM_VOICE_PHRASE_LEGATO, PARAM_VOICE_SYLLABLES, PARAM_VOICE_TEXT, PRE_PITCHED_SENTINEL,
    SUNG_DECAY_TAIL_SEC, SungVoicePhraseSpec, hash_sung_phrase_request,
};
use crate::{
    evaluator::{
        Environment, Evaluator,
        constants::{
            EVENT_NOTE_ON, PARAM_DECAY, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_SAMPLE,
            PARAM_SLICE_COUNT, PARAM_VELOCITY,
        },
        harmony_ssot::{BEATS_PER_WHOLE_NOTE, DEFAULT_LYRIC_GRID_STEP_BEATS, MIN_LYRIC_STEP_BEATS},
        routing_graph,
        values::RuntimeValue,
    },
    parser::patterns::{PARAM_STEP_SPAN, StepLengthSpec, ast_step_length_spec},
    theory::{SCALE_INTERVALS_MAJOR, get_scale_intervals, parse_note},
    types::{Expression, ScheduledEvent, SourceLocation},
};

/// Triplet grid step multiplier (`2/3`) for `/8t`, `/16t`, etc. (`SPEC.md` §5.3).
const TRIPLET_GRID_SCALE: f64 = 2.0 / 3.0;
/// Minimum MIDI pitch bound for vocal synthesis (`C1` = `24`).
pub(super) const MIN_VOCAL_MIDI: f64 = 24.0;
/// Maximum MIDI pitch bound for vocal synthesis (`C7` = `96`).
pub(super) const MAX_VOCAL_MIDI: f64 = 96.0;
/// Minimum proportional sub-step weight inside a bracket group (`[a b]`).
const MIN_SUB_STEP_WEIGHT: f64 = 0.01;
/// Beat comparison tolerance for per-bar onset bucketing.
const BAR_BEAT_TOLERANCE: f64 = 1e-4;
/// Default rendered vocal phrase sample rate in Hz.
pub(super) const DEFAULT_SUNG_PHRASE_SAMPLE_RATE_HZ: f32 = 44_100.0;
/// Fraction of a glided note's duration spent establishing the onset pitch before gliding to target.
pub(super) const GLIDE_ONSET_HOLD_FRAC: f32 = 0.35;
/// Canonical melisma continuation token extending an active syllable onto a glided target pitch.
pub(super) const MELISMA_TOKEN: &str = "_";
/// Event type loading a synthesized sung phrase buffer onto a `Voice` node.
pub(super) const EVENT_LOAD_VOICE_PHRASE: &str = "load_voice_phrase";
/// Internal event marker key linking a `load_voice_phrase` and its `note_on` events to a [`SungVoicePhraseSpec`].
pub(super) const KEY_VOICE_PHRASE_ID: &str = "__voice_phrase_id";
/// Internal event marker key recording a `note_on`'s 0-based lyric onset index.
pub(super) const KEY_VOICE_ONSET_IDX: &str = "__voice_onset_idx";
/// Internal event marker key recording a `note_on`'s 0-based voice index inside a `<...>` cluster.
pub(super) const KEY_VOICE_VOICE_IDX: &str = "__voice_voice_idx";

/// One pitch voice inside a lyric onset (single note or `<C4 E4 G4>` cluster).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LyricClusterVoice {
    pub start_midi: u8,
    pub slide_target_midi: Option<u8>,
    pub velocity: f64,
}

/// A resolved note or `<...>` cluster onset for a `Voice` lyric pattern (`SPEC.md` §14.4).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LyricNoteOnset {
    pub voices: Vec<LyricClusterVoice>,
    pub start_beat: f64,
    pub nominal_start_beat: f64,
    pub duration_beats: f64,
}

impl LyricNoteOnset {
    #[inline]
    #[must_use]
    pub(super) const fn new(
        voices: Vec<LyricClusterVoice>,
        start_beat: f64,
        duration_beats: f64,
    ) -> Self {
        Self {
            voices,
            start_beat,
            nominal_start_beat: start_beat,
            duration_beats,
        }
    }
}

/// Mutable accumulator threaded through AST and runtime lyric-onset collection.
struct LyricOnsetBuffer<'a> {
    onsets: &'a mut Vec<LyricNoteOnset>,
    cursor: &'a mut f64,
}

impl Evaluator {
    #[must_use]
    pub(crate) fn is_voice_node(&self, target_id: &str) -> bool {
        let root_id = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        self.voice_configs.contains_key(target_id)
            || self.voice_configs.contains_key(&root_id)
            || self
                .nodes
                .get(&root_id)
                .or_else(|| self.nodes.get(target_id))
                .is_some_and(|n| {
                    n.params.contains_key("voice_preset") || n.params.contains_key("voice_text")
                })
    }

    /// `ML.52`: Evaluates a `Voice` pattern with an attached lyric string (`SPEC.md` §14.4).
    pub(crate) fn eval_voice_pattern_with_lyric_line(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        (lyric_expr, parser_deferred): (&Expression, bool),
        duration_beats: f64,
        env: &mut Environment,
    ) -> RuntimeValue {
        let loc = lyric_expr.location().clone();
        if !self.is_voice_node(target_id) {
            if parser_deferred {
                self.push_named_error_diag(
                    "LyricWithoutVoice",
                    "a lyric line follows a pattern on a track that is not a Voice",
                    &loc,
                );
            }
            return RuntimeValue::NodeRef(target_id.to_string());
        }
        let lyric_str = self.eval_expression(lyric_expr, env).as_str();
        let syllables = parse_lyric_syllables(&lyric_str);
        let Some(first_arg) = args.first() else {
            return RuntimeValue::NodeRef(target_id.to_string());
        };
        let mut note_onsets = Vec::new();
        let mut cursor = 0.0_f64;
        {
            let mut buf = LyricOnsetBuffer {
                onsets: &mut note_onsets,
                cursor: &mut cursor,
            };
            self.collect_lyric_onsets_from_pattern_ast(
                first_arg,
                (DEFAULT_LYRIC_GRID_STEP_BEATS, velocity),
                &mut buf,
                env,
            );
        }
        let parser_already_validated =
            !parser_deferred && crate::parser::Parser::is_pure_literal_lyric_pattern(first_arg);
        if !self.validate_per_bar_lyric_count(
            &lyric_str,
            &syllables,
            &note_onsets,
            cursor,
            &loc,
            !parser_already_validated,
        ) {
            return RuntimeValue::NodeRef(target_id.to_string());
        }

        let sec_per_beat = (60.0 / self.bpm.max(1.0)) as f32;
        let max_end_beat = note_onsets
            .iter()
            .map(|o| o.start_beat + o.duration_beats)
            .fold(duration_beats, f64::max);
        let phrase_dur_beats = self.current_section_duration.unwrap_or(max_end_beat);
        let phrase_dur_sec = (phrase_dur_beats as f32) * sec_per_beat;
        let root_id = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let mut cfg = self
            .voice_configs
            .get(target_id)
            .or_else(|| self.voice_configs.get(&root_id))
            .cloned()
            .unwrap_or_else(|| self.reconstruct_voice_synth_config(&root_id));
        cfg.text.clone_from(&lyric_str);

        let initial_state = self.capture_initial_voice_node_state(&root_id);
        let phrase_id = self.inline_counter as u64;
        self.inline_counter += 1;
        self.sung_voice_phrases.insert(
            phrase_id,
            SungVoicePhraseSpec {
                lyric_str: lyric_str.clone(),
                syllables: syllables.clone(),
                nominal_onset_beats: note_onsets.iter().map(|o| o.nominal_start_beat).collect(),
                phrase_dur_beats,
                bpm_at_eval: self.bpm.max(1.0),
                initial_state,
            },
        );

        // Defer PCM synthesis to `finalize_sung_voice_phrases` so every phrase renders once
        // with final pre-roll, `.vel()`, `.dynamics()`, `.humanize()`, and `.nudge()` applied.
        let phrase_hash =
            hash_sung_phrase_request(&cfg, &syllables, &note_onsets, sec_per_beat, phrase_dur_sec);
        let offset_bits = self.current_loop_offset.to_bits();
        let sample_name = format!("@voice/{root_id}_sung_{offset_bits:016x}_{phrase_hash:016x}");
        self.emit_voice_phrase_events(
            &root_id,
            phrase_id,
            (&sample_name, &lyric_str),
            (phrase_dur_beats, phrase_dur_sec, sec_per_beat),
            &note_onsets,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    /// Schedules a wordless `Voice` / choir progression (`choir harmony`) for native per-chord-tone
    /// rendering in [`Evaluator::finalize_sung_voice_phrases`] so upper chord voices preserve
    /// invariant human vocal formants, natural 5 Hz vibrato, and full bar sustain without varispeed.
    pub(super) fn try_schedule_wordless_voice_harmony(
        &mut self,
        target_id: &str,
        spans: &[super::HarmonyChordSpan],
        velocity: f64,
        duration_beats: f64,
    ) -> bool {
        if !self.is_voice_node(target_id) {
            return false;
        }
        let root_id = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let mut cfg = self
            .voice_configs
            .get(target_id)
            .or_else(|| self.voice_configs.get(&root_id))
            .cloned()
            .unwrap_or_else(|| self.reconstruct_voice_synth_config(&root_id));
        if cfg.vowel.is_none() && cfg.text.trim().contains(' ') {
            return false;
        }

        let vowel_tok = cfg
            .vowel
            .clone()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| {
                let t = cfg.text.trim();
                if t.is_empty() {
                    "aah".to_string()
                } else {
                    t.to_string()
                }
            });
        let mut syllables = Vec::with_capacity(spans.len());
        let mut note_onsets = Vec::with_capacity(spans.len());
        for span in spans {
            if span.chord_notes.is_empty() {
                continue;
            }
            let span_vel = span
                .velocity
                .map_or(velocity, |v| (velocity * v).clamp(0.0, 1.0));
            let voices: Vec<LyricClusterVoice> = span
                .chord_notes
                .iter()
                .map(|&n| LyricClusterVoice {
                    start_midi: f64::from(n).clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8,
                    slide_target_midi: None,
                    velocity: span_vel,
                })
                .collect();
            syllables.push(vowel_tok.clone());
            note_onsets.push(LyricNoteOnset::new(
                voices,
                span.start_beat,
                span.duration_beats.max(MIN_LYRIC_STEP_BEATS),
            ));
        }
        if note_onsets.is_empty() {
            return false;
        }

        let lyric_str = syllables.join(" ");
        cfg.text.clone_from(&lyric_str);
        let sec_per_beat = (60.0 / self.bpm.max(1.0)) as f32;
        let max_end_beat = note_onsets
            .iter()
            .map(|o| o.start_beat + o.duration_beats)
            .fold(duration_beats, f64::max);
        let phrase_dur_beats = self.current_section_duration.unwrap_or(max_end_beat);
        let phrase_dur_sec = (phrase_dur_beats as f32) * sec_per_beat;

        let initial_state = self.capture_initial_voice_node_state(&root_id);
        let phrase_id = self.inline_counter as u64;
        self.inline_counter += 1;
        self.sung_voice_phrases.insert(
            phrase_id,
            SungVoicePhraseSpec {
                lyric_str: lyric_str.clone(),
                syllables: syllables.clone(),
                nominal_onset_beats: note_onsets.iter().map(|o| o.nominal_start_beat).collect(),
                phrase_dur_beats,
                bpm_at_eval: self.bpm.max(1.0),
                initial_state,
            },
        );
        let phrase_hash =
            hash_sung_phrase_request(&cfg, &syllables, &note_onsets, sec_per_beat, phrase_dur_sec);
        let offset_bits = self.current_loop_offset.to_bits();
        let sample_name = format!("@voice/{root_id}_sung_{offset_bits:016x}_{phrase_hash:016x}");
        self.emit_voice_phrase_events(
            &root_id,
            phrase_id,
            (&sample_name, &lyric_str),
            (phrase_dur_beats, phrase_dur_sec, sec_per_beat),
            &note_onsets,
        );
        true
    }

    fn emit_voice_phrase_events(
        &mut self,
        root_id: &str,
        phrase_id: u64,
        (sample_name, lyric_str): (&str, &str),
        (phrase_dur_beats, phrase_dur_sec, sec_per_beat): (f64, f32, f32),
        note_onsets: &[LyricNoteOnset],
    ) {
        let first_note_beat = note_onsets
            .iter()
            .map(|onset| onset.start_beat)
            .fold(f64::INFINITY, f64::min);
        let first_rel = if first_note_beat.is_finite() {
            first_note_beat
        } else {
            0.0
        };
        let last_note_end_beat = note_onsets
            .iter()
            .map(|onset| onset.start_beat + onset.duration_beats)
            .fold(first_rel, f64::max);
        let active_phrase_beats = (last_note_end_beat - first_rel).max(0.25);
        let active_phrase_sec = (active_phrase_beats as f32) * sec_per_beat;

        let mut set_params = HashMap::new();
        set_params.insert(
            PARAM_SAMPLE.to_string(),
            serde_json::Value::from(sample_name),
        );
        set_params.insert(
            PARAM_VOICE_TEXT.to_string(),
            serde_json::Value::from(lyric_str),
        );
        set_params.insert(
            PARAM_VOICE_PHRASE_LEGATO.to_string(),
            serde_json::Value::Bool(true),
        );
        set_params.insert(
            PARAM_VOICE_SYLLABLES.to_string(),
            serde_json::Value::Bool(false),
        );
        set_params.insert(
            PARAM_VOICE_BASE_MIDI.to_string(),
            serde_json::Value::from(PRE_PITCHED_SENTINEL),
        );
        set_params.insert(
            PARAM_VOICE_DURATION_SECS.to_string(),
            serde_json::Value::from(f64::from(active_phrase_sec)),
        );
        set_params.insert(
            PARAM_DECAY.to_string(),
            serde_json::Value::from(
                (f64::from(phrase_dur_sec) + SUNG_DECAY_TAIL_SEC).max(MIN_SUNG_DECAY_SEC),
            ),
        );
        set_params.insert(PARAM_SLICE_COUNT.to_string(), serde_json::Value::from(1));

        let has_prior_events = self
            .events
            .iter()
            .any(|e| e.target_id == root_id && e.time_in_beats < self.current_loop_offset - 1e-6);
        if !has_prior_events && let Some(node) = self.nodes.get_mut(root_id) {
            for (k, v) in &set_params {
                node.params.insert(k.clone(), v.clone());
            }
        }
        set_params.insert(
            KEY_VOICE_PHRASE_ID.to_string(),
            serde_json::Value::from(phrase_id),
        );
        self.events.push(ScheduledEvent {
            time_in_beats: self.current_loop_offset,
            target_id: root_id.to_string(),
            event_type: EVENT_LOAD_VOICE_PHRASE.to_string(),
            params: set_params,
            source_spans: Vec::new(),
        });
        for (onset_idx, onset) in note_onsets.iter().enumerate() {
            for (voice_idx, voice) in onset.voices.iter().enumerate() {
                let mut params = HashMap::new();
                params.insert(
                    PARAM_NOTE.to_string(),
                    serde_json::Value::from(f64::from(voice.start_midi)),
                );
                params.insert(
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::Value::from(onset.duration_beats),
                );
                params.insert(
                    PARAM_VELOCITY.to_string(),
                    serde_json::Value::from(voice.velocity),
                );
                params.insert(
                    KEY_VOICE_PHRASE_ID.to_string(),
                    serde_json::Value::from(phrase_id),
                );
                params.insert(
                    KEY_VOICE_ONSET_IDX.to_string(),
                    serde_json::Value::from(onset_idx as u64),
                );
                params.insert(
                    KEY_VOICE_VOICE_IDX.to_string(),
                    serde_json::Value::from(voice_idx as u64),
                );
                if let Some(target_midi) = voice.slide_target_midi {
                    params.insert("slide".to_string(), serde_json::Value::Bool(true));
                    params.insert(
                        "target_note".to_string(),
                        serde_json::Value::from(f64::from(target_midi)),
                    );
                }
                self.events.push(ScheduledEvent {
                    time_in_beats: self.current_loop_offset + onset.start_beat,
                    target_id: root_id.to_string(),
                    event_type: EVENT_NOTE_ON.to_string(),
                    params,
                    source_spans: Vec::new(),
                });
            }
        }
        if let Some(pl_id) = self.find_downstream_pitch_lock(root_id)
            && let Some(pl_node) = self.nodes.get_mut(&pl_id)
        {
            pl_node.params.insert(
                PARAM_REFERENCE_PITCH.to_string(),
                serde_json::Value::from(PRE_PITCHED_SENTINEL),
            );
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + phrase_dur_beats);
    }

    fn push_dedup_lyric_count_mismatch(
        &mut self,
        bar_num: usize,
        syl_count: usize,
        notes_in_bar: usize,
        loc: &SourceLocation,
    ) {
        let bar_prefix = format!("LyricCountMismatch: bar {bar_num}:");
        let line = loc.line.max(1);
        let col = loc.column.max(1);
        let already_emitted = self.diagnostics.iter().any(|d| {
            d.code == Some(crate::types::DiagnosticCode::LyricCountMismatch)
                && d.line == line
                && d.column == col
                && d.message.starts_with(&bar_prefix)
        });
        if !already_emitted {
            self.push_named_error_diag(
                "LyricCountMismatch",
                &format!("bar {bar_num}: {syl_count} syllables, {notes_in_bar} notes"),
                loc,
            );
        }
    }

    fn validate_per_bar_lyric_count(
        &mut self,
        lyric_str: &str,
        syllables: &[String],
        note_onsets: &[LyricNoteOnset],
        total_beats: f64,
        loc: &SourceLocation,
        emit_diagnostics: bool,
    ) -> bool {
        let bpb = self.beats_per_bar.max(0.25);
        let num_bars = if total_beats > BAR_BEAT_TOLERANCE {
            ((total_beats / bpb) - BAR_BEAT_TOLERANCE).ceil().max(1.0) as usize
        } else {
            1
        };
        let lyric_lines: Vec<&str> = lyric_str
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let max_bars = num_bars.max(lyric_lines.len());
        let mut ok = true;
        if lyric_lines.len() > 1 || num_bars > 1 {
            for bar_idx in 0..max_bars {
                let bar_start = (bar_idx as f64) * bpb;
                let bar_end = bar_start + bpb;
                let notes_in_bar = if bar_idx < num_bars {
                    note_onsets
                        .iter()
                        .filter(|onset| {
                            onset.nominal_start_beat >= bar_start - BAR_BEAT_TOLERANCE
                                && onset.nominal_start_beat < bar_end - BAR_BEAT_TOLERANCE
                        })
                        .count()
                } else {
                    0
                };
                let syl_count = lyric_lines
                    .get(bar_idx)
                    .map_or(0, |line| parse_lyric_syllables(line).len());
                if syl_count != notes_in_bar {
                    if emit_diagnostics {
                        self.push_dedup_lyric_count_mismatch(
                            bar_idx + 1,
                            syl_count,
                            notes_in_bar,
                            loc,
                        );
                    }
                    ok = false;
                }
            }
        }
        if ok && syllables.len() != note_onsets.len() {
            if emit_diagnostics {
                self.push_dedup_lyric_count_mismatch(1, syllables.len(), note_onsets.len(), loc);
            }
            ok = false;
        }
        ok
    }

    /// Resolves a single lyric step token (`"C4"`, `"C3->C5"`, `"b3"`, `"1->5"`) into
    /// `(start_midi, optional_slide_target_midi)` (`SPEC.md` §14.4).
    #[must_use]
    fn resolve_lyric_step_pitch(&self, trimmed: &str) -> Option<(u8, Option<u8>)> {
        if let Some((from_raw, to_raw)) = trimmed.split_once("->") {
            let start_m = self.resolve_lyric_step_midi(from_raw.trim())?;
            let target_m = self.resolve_lyric_step_midi(to_raw.trim())?;
            let start_u8 = start_m.round().clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8;
            let target_u8 = target_m.round().clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8;
            return Some((start_u8, (target_u8 != start_u8).then_some(target_u8)));
        }
        if let Some(info) = parse_note(trimmed) {
            let start_u8 = info.midi.round().clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8;
            let slide_u8 = info
                .slide_target
                .map(|t| t.round().clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8)
                .filter(|&t| t != start_u8);
            return Some((start_u8, slide_u8));
        }
        let midi = self.resolve_lyric_step_midi(trimmed)?;
        Some((
            midi.round().clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8,
            None,
        ))
    }

    #[must_use]
    fn resolve_lyric_step_midi(&self, trimmed: &str) -> Option<f64> {
        if let Some(n) = parse_note(trimmed) {
            return Some(n.midi);
        }
        match trimmed.parse::<f64>() {
            Ok(n) if n >= 12.0 => return Some(n),
            Ok(_) => {}
            Err(err) => {
                tracing::trace!(token = trimmed, error = %err, "Lyric step token is not a numeric MIDI literal");
            }
        }
        let mut acc = 0i32;
        let mut rest = trimmed;
        while let Some(c) = rest.chars().next() {
            match c {
                'b' => acc -= 1,
                '#' => acc += 1,
                _ => break,
            }
            rest = &rest[c.len_utf8()..];
        }
        let deg = match rest.parse::<usize>() {
            Ok(d) if (1..=14).contains(&d) => d,
            Ok(_) => return None,
            Err(err) => {
                tracing::trace!(token = trimmed, error = %err, "Lyric step token is not a scale degree");
                return None;
            }
        };
        let root_midi = parse_note(&self.root).map_or(60.0, |n| n.midi);
        let intervals = get_scale_intervals(&self.scale);
        let idx = deg - 1;
        let oct = (idx / intervals.len()) as i32;
        let semi = if acc != 0 {
            SCALE_INTERVALS_MAJOR[idx % 7] + oct * 12 + acc
        } else {
            intervals[idx % intervals.len()] + oct * 12
        };
        Some(root_midi + f64::from(semi))
    }

    fn collect_lyric_onsets_from_pattern_ast(
        &mut self,
        expr: &Expression,
        (grid_step_beats, default_vel): (f64, f64),
        buf: &mut LyricOnsetBuffer<'_>,
        env: &mut Environment,
    ) {
        match expr {
            Expression::ArrayLiteral { elements, .. } => {
                for el in elements {
                    self.append_onset_from_ast_with_grid(
                        el,
                        (grid_step_beats, default_vel),
                        buf,
                        env,
                    );
                }
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "/" => {
                if let Some(div_step_beats) = self.resolve_grid_division_step_beats(right, env) {
                    self.collect_lyric_onsets_from_pattern_ast(
                        left,
                        (div_step_beats, default_vel),
                        buf,
                        env,
                    );
                }
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                let count = self.eval_expression(right, env).as_f64().round().max(1.0) as usize;
                for _ in 0..count {
                    self.collect_lyric_onsets_from_pattern_ast(
                        left,
                        (grid_step_beats, default_vel),
                        buf,
                        env,
                    );
                }
            }
            other => {
                let evaluated = self.eval_expression(other, env);
                self.append_onsets_from_runtime_value(
                    &evaluated,
                    (grid_step_beats, default_vel),
                    buf,
                );
            }
        }
    }

    fn resolve_grid_division_step_beats(
        &mut self,
        right: &Expression,
        env: &mut Environment,
    ) -> Option<f64> {
        let is_triplet = if let Expression::NumberLiteral { unit: Some(u), .. } = right {
            if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet") {
                true
            } else {
                return None;
            }
        } else {
            false
        };
        let denom = self.eval_expression(right, env).as_f64();
        if !denom.is_finite() || denom <= 0.0 {
            return None;
        }
        let scale = if is_triplet { TRIPLET_GRID_SCALE } else { 1.0 };
        Some((BEATS_PER_WHOLE_NOTE / denom) * scale)
    }

    fn append_onset_from_ast_with_grid(
        &mut self,
        el: &Expression,
        (grid_step_beats, default_vel): (f64, f64),
        buf: &mut LyricOnsetBuffer<'_>,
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
                self.append_onset_from_ast_with_grid(
                    left,
                    (grid_step_beats, default_vel),
                    buf,
                    env,
                );
            }
            return;
        }
        let has_outer_dur = Self::ast_expr_has_explicit_dur_lock(el);
        let (base_expr, step_dur) =
            self.extract_ast_step_duration_with_grid(el, grid_step_beats, env);
        let step_vel = if let Expression::ParamLock { params, .. } = el
            && let Some(v_expr) = params.get("velocity").or_else(|| params.get("vel"))
        {
            self.eval_expression(v_expr, env).as_f64() * default_vel
        } else {
            default_vel
        };
        if let Expression::ArrayLiteral {
            elements: sub_elements,
            ..
        } = base_expr
        {
            self.append_ast_group_onsets(
                el,
                sub_elements,
                (step_dur, grid_step_beats, step_vel),
                buf,
                env,
            );
            return;
        }
        if let Expression::Identifier { name, .. } = base_expr
            && let Some(bound_val) = env.get(name.as_str()).cloned()
        {
            self.append_bound_lyric_runtime_onset(
                &bound_val,
                has_outer_dur,
                (step_dur, grid_step_beats, step_vel),
                buf,
            );
            return;
        }
        let sym = Self::extract_step_symbol(base_expr);
        self.append_resolved_lyric_symbol(sym.trim(), step_dur, step_vel, buf);
    }

    fn append_bound_lyric_runtime_onset(
        &self,
        bound_val: &RuntimeValue,
        has_outer_dur: bool,
        (step_dur, grid_step_beats, step_vel): (f64, f64, f64),
        buf: &mut LyricOnsetBuffer<'_>,
    ) {
        if has_outer_dur {
            if let RuntimeValue::ParamLocked { base, params } = bound_val {
                let mut clean_params = params.clone();
                clean_params.remove(PARAM_STEP_SPAN);
                clean_params.remove("duration");
                clean_params.remove("dur");
                clean_params.remove("step_dur");
                self.append_param_locked_runtime_onset(
                    base,
                    &clean_params,
                    (step_dur, step_vel),
                    buf,
                );
            } else {
                self.append_single_runtime_step_onset(bound_val, (step_dur, step_vel), buf);
            }
            return;
        }
        if let RuntimeValue::Array(items) = bound_val
            && items.iter().any(|it| {
                matches!(
                    it,
                    RuntimeValue::ParamLocked { params, .. }
                        if params.contains_key(PARAM_STEP_SPAN)
                            || params.contains_key("duration")
                            || params.contains_key("dur")
                )
            })
        {
            self.append_onsets_from_runtime_value(bound_val, (grid_step_beats, step_vel), buf);
        } else {
            self.append_single_runtime_step_onset(bound_val, (grid_step_beats, step_vel), buf);
        }
    }

    fn append_ast_group_onsets(
        &mut self,
        outer_el: &Expression,
        sub_elements: &[Expression],
        (step_dur, grid_step_beats, step_vel): (f64, f64, f64),
        buf: &mut LyricOnsetBuffer<'_>,
        env: &mut Environment,
    ) {
        let group_start = *buf.cursor;
        let is_chord_cluster = matches!(
            outer_el,
            Expression::ParamLock { params, .. } if params.contains_key("chord_cluster")
        );
        if is_chord_cluster {
            let mut voices = Vec::with_capacity(sub_elements.len());
            for sub in sub_elements {
                let sub_vel = if let Expression::ParamLock { params, .. } = sub
                    && let Some(v_expr) = params.get("velocity").or_else(|| params.get("vel"))
                {
                    self.eval_expression(v_expr, env).as_f64() * step_vel
                } else {
                    step_vel
                };
                let sym = if let Expression::Identifier { name, .. } = sub
                    && let Some(bound) = env.get(name.as_str())
                {
                    bound.as_str()
                } else {
                    Self::extract_step_symbol(sub)
                };
                if let Some((start_midi, slide_target_midi)) =
                    self.resolve_lyric_step_pitch(sym.trim())
                {
                    voices.push(LyricClusterVoice {
                        start_midi,
                        slide_target_midi,
                        velocity: sub_vel,
                    });
                }
            }
            if !voices.is_empty() {
                buf.onsets
                    .push(LyricNoteOnset::new(voices, group_start, step_dur));
            }
            *buf.cursor = group_start + step_dur;
            return;
        }
        let is_polyrhythm = matches!(
            outer_el,
            Expression::ParamLock { params, .. } if params.contains_key("polyrhythm_layers")
        );
        if is_polyrhythm {
            for layer in sub_elements {
                let mut layer_cursor = group_start;
                let mut layer_buf = LyricOnsetBuffer {
                    onsets: buf.onsets,
                    cursor: &mut layer_cursor,
                };
                if let Expression::ArrayLiteral { elements, .. } = layer {
                    self.append_ast_group_onsets(
                        layer,
                        elements,
                        (step_dur, grid_step_beats, step_vel),
                        &mut layer_buf,
                        env,
                    );
                } else {
                    self.append_onset_from_ast_with_grid(
                        layer,
                        (step_dur, step_vel),
                        &mut layer_buf,
                        env,
                    );
                }
            }
            *buf.cursor = group_start + step_dur;
            return;
        }
        if sub_elements.is_empty() {
            *buf.cursor = group_start + step_dur;
            return;
        }
        let total_weight: f64 = sub_elements
            .iter()
            .map(|sub| Self::ast_sub_step_weight(sub, grid_step_beats))
            .sum::<f64>()
            .max(MIN_SUB_STEP_WEIGHT);
        let sub_grid_step = step_dur / total_weight;
        for sub in sub_elements {
            self.append_onset_from_ast_with_grid(sub, (sub_grid_step, step_vel), buf, env);
        }
        *buf.cursor = group_start + step_dur;
    }

    #[must_use]
    fn ast_sub_step_weight(sub: &Expression, outer_grid_step_beats: f64) -> f64 {
        match ast_step_length_spec(sub) {
            StepLengthSpec::Steps(s) => s.max(MIN_SUB_STEP_WEIGHT),
            StepLengthSpec::Beats(b) => {
                (b / outer_grid_step_beats.max(MIN_LYRIC_STEP_BEATS)).max(MIN_SUB_STEP_WEIGHT)
            }
        }
    }

    fn append_onsets_from_runtime_value(
        &self,
        val: &RuntimeValue,
        (grid_step_beats, default_vel): (f64, f64),
        buf: &mut LyricOnsetBuffer<'_>,
    ) {
        if let RuntimeValue::Array(items) = val {
            for item in items {
                self.append_single_runtime_step_onset(item, (grid_step_beats, default_vel), buf);
            }
        } else {
            self.append_single_runtime_step_onset(val, (grid_step_beats, default_vel), buf);
        }
    }

    fn append_single_runtime_step_onset(
        &self,
        item: &RuntimeValue,
        (grid_step_beats, default_vel): (f64, f64),
        buf: &mut LyricOnsetBuffer<'_>,
    ) {
        match item {
            RuntimeValue::Array(sub_items) => {
                let group_start = *buf.cursor;
                let sub_step = grid_step_beats / (sub_items.len().max(1) as f64);
                for sub in sub_items {
                    self.append_single_runtime_step_onset(sub, (sub_step, default_vel), buf);
                }
                *buf.cursor = group_start + grid_step_beats;
            }
            RuntimeValue::ParamLocked { base, params } => {
                self.append_param_locked_runtime_onset(
                    base,
                    params,
                    (grid_step_beats, default_vel),
                    buf,
                );
            }
            RuntimeValue::SliceTransform {
                index,
                duration,
                velocity,
                ..
            } => {
                let step_dur =
                    (duration.unwrap_or(1.0) * grid_step_beats).max(MIN_LYRIC_STEP_BEATS);
                let step_vel = velocity.map_or(default_vel, |v| v * default_vel);
                if *index >= 12 {
                    buf.onsets.push(LyricNoteOnset::new(
                        vec![LyricClusterVoice {
                            start_midi: (*index as f64).clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8,
                            slide_target_midi: None,
                            velocity: step_vel,
                        }],
                        *buf.cursor,
                        step_dur,
                    ));
                }
                *buf.cursor += step_dur;
            }
            RuntimeValue::Stochastic { options, .. } => {
                if let Some(first) = options.first() {
                    self.append_single_runtime_step_onset(
                        first,
                        (grid_step_beats, default_vel),
                        buf,
                    );
                } else {
                    *buf.cursor += grid_step_beats;
                }
            }
            other => {
                self.append_runtime_leaf_onset(other, grid_step_beats, default_vel, buf);
            }
        }
    }

    fn append_param_locked_runtime_onset(
        &self,
        base: &RuntimeValue,
        params: &HashMap<String, RuntimeValue>,
        (grid_step_beats, default_vel): (f64, f64),
        buf: &mut LyricOnsetBuffer<'_>,
    ) {
        let eff_grid_step = params
            .get("step_dur")
            .map_or(grid_step_beats, RuntimeValue::as_f64);
        let step_dur = if let Some(span) = params.get(PARAM_STEP_SPAN) {
            (span.as_f64() * eff_grid_step).max(MIN_LYRIC_STEP_BEATS)
        } else if !params.contains_key("step_dur")
            && let Some(d_lock) = params.get("duration").or_else(|| params.get("dur"))
        {
            d_lock.as_f64().max(MIN_LYRIC_STEP_BEATS)
        } else {
            eff_grid_step.max(MIN_LYRIC_STEP_BEATS)
        };
        let step_vel = params
            .get("velocity")
            .or_else(|| params.get("vel"))
            .map_or(default_vel, |v| v.as_f64() * default_vel);
        let nudge_beats = params.get("nudge").map_or(0.0, RuntimeValue::as_f64);
        let prev_onset_len = buf.onsets.len();
        let RuntimeValue::Array(sub_items) = base else {
            self.append_runtime_leaf_onset(base, step_dur, step_vel, buf);
            if nudge_beats.abs() > 1.0e-9 {
                for onset in &mut buf.onsets[prev_onset_len..] {
                    onset.start_beat += nudge_beats;
                }
            }
            return;
        };
        let group_start = *buf.cursor;
        if params.contains_key("chord_cluster") {
            let mut voices = Vec::with_capacity(sub_items.len());
            for s in sub_items {
                let (sym_str, sub_vel) = if let RuntimeValue::ParamLocked {
                    base: inner_b,
                    params: inner_p,
                } = s
                {
                    let v = inner_p
                        .get("velocity")
                        .or_else(|| inner_p.get("vel"))
                        .map_or(step_vel, |vl| vl.as_f64() * step_vel);
                    (inner_b.as_str(), v)
                } else {
                    (s.as_str(), step_vel)
                };
                if let Some((start_midi, slide_target_midi)) =
                    self.resolve_lyric_step_pitch(sym_str.trim())
                {
                    voices.push(LyricClusterVoice {
                        start_midi,
                        slide_target_midi,
                        velocity: sub_vel,
                    });
                }
            }
            if !voices.is_empty() {
                buf.onsets
                    .push(LyricNoteOnset::new(voices, group_start, step_dur));
            }
        } else if params.contains_key("polyrhythm_layers") {
            for layer in sub_items {
                let mut layer_cursor = group_start;
                let mut layer_buf = LyricOnsetBuffer {
                    onsets: buf.onsets,
                    cursor: &mut layer_cursor,
                };
                self.append_single_runtime_step_onset(layer, (step_dur, step_vel), &mut layer_buf);
            }
        } else {
            let sub_step = step_dur / (sub_items.len().max(1) as f64);
            for sub in sub_items {
                self.append_single_runtime_step_onset(sub, (sub_step, step_vel), buf);
            }
        }
        if nudge_beats.abs() > 1.0e-9 {
            for onset in &mut buf.onsets[prev_onset_len..] {
                onset.start_beat += nudge_beats;
            }
        }
        *buf.cursor = group_start + step_dur;
    }

    fn append_runtime_leaf_onset(
        &self,
        leaf: &RuntimeValue,
        step_dur: f64,
        step_vel: f64,
        buf: &mut LyricOnsetBuffer<'_>,
    ) {
        match leaf {
            RuntimeValue::Number(n) => {
                if *n != 0.0 && *n >= 12.0 {
                    buf.onsets.push(LyricNoteOnset::new(
                        vec![LyricClusterVoice {
                            start_midi: n.round().clamp(MIN_VOCAL_MIDI, MAX_VOCAL_MIDI) as u8,
                            slide_target_midi: None,
                            velocity: step_vel,
                        }],
                        *buf.cursor,
                        step_dur,
                    ));
                }
                *buf.cursor += step_dur;
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                self.append_resolved_lyric_symbol(s.trim(), step_dur, step_vel, buf);
            }
            _ => {
                *buf.cursor += step_dur;
            }
        }
    }

    fn append_resolved_lyric_symbol(
        &self,
        trimmed: &str,
        step_dur: f64,
        step_vel: f64,
        buf: &mut LyricOnsetBuffer<'_>,
    ) {
        if matches!(trimmed, "~" | "-") {
            if let Some(last) = buf.onsets.last_mut() {
                last.duration_beats += step_dur;
            }
        } else if !matches!(trimmed, "_" | "." | "" | "rest")
            && let Some((start_midi, slide_target_midi)) = self.resolve_lyric_step_pitch(trimmed)
        {
            buf.onsets.push(LyricNoteOnset::new(
                vec![LyricClusterVoice {
                    start_midi,
                    slide_target_midi,
                    velocity: step_vel,
                }],
                *buf.cursor,
                step_dur,
            ));
        }
        *buf.cursor += step_dur;
    }
}
