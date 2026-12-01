//! First-class chord performance and voicing methods for `Tona` (`SPEC.md` §5.4, §7):
//! - `.strum(harmony | chords, spread:, octaves:, direction:, voicing:, bass:, bass_voicing:, slop:)`
//! - `.harp(harmony | chords, spread:, octaves:, direction:, voicing:, bass:, bass_voicing:, slop:)`
//! - `.comp(harmony | chords, #style, voicing:, bass:, bass_voicing:, slop:, strum:, gate:)`
//! - `.voicing(val | from -> to)` & `track.voicing a -> b over dur`
//! - `.slop(time)` unordered finger-drop chord-attack micro-timing without beat-grid drift.
//!
//! All chord-voicing, bass-split, multi-octave expansion, and comping-mask math delegates directly
//! to [`audio_engine::modules::chordifier`] so `tonband` and `tonalang` share a single SSOT.

use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};

use audio_engine::modules::chordifier::{
    CompPattern, DEFAULT_VOICING_OCTAVE_SPAN, MAX_CHORD_NOTES, MAX_STRUM_OCTAVES, StrumDirection,
    apply_continuous_chord_voicing, compute_bass_split_note, expand_multi_octave_notes,
};
use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{
            DEFAULT_VELOCITY, EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_SPREAD,
            PARAM_VELOCITY,
        },
        methods::automation::{SweepSeg, collect_sweep_segs},
        routing_graph,
        values::{Environment, RuntimeValue},
        velocity_overshoot::clamp_note_velocity,
    },
    types::{Expression, ScheduledEvent},
};

const DEFAULT_STRUM_SECS: f64 = 0.022;
const DEFAULT_HARP_SECS: f64 = 0.024;
const DEFAULT_HARP_OCTAVES: u8 = 3;
const DEFAULT_SLOP_SECS: f64 = 0.018;
const MAX_SLOP_SECS: f64 = 0.060;
const SLOP_VELOCITY_SPREAD: f64 = 0.08;
const STRUM_VEL_BASE: f64 = 0.80;
const STRUM_VEL_SLOPE: f64 = 0.04;
const STRUM_VEL_MAX_STEP: f64 = 6.0;
const HARP_VEL_MIN: f64 = 0.68;
const HARP_VEL_SPAN: f64 = 0.28;
const CLUSTER_TIME_EPSILON_BEATS: f64 = 1.0e-5;
const SIXTEENTH_BEATS: f64 = 0.25;
const DEFAULT_COMP_GATE: f64 = 0.80;

/// Resolved chord span shared across `.strum`, `.harp`, `.comp`, and `.voicing`.
#[derive(Debug, Clone)]
struct ResolvedChordSpan {
    start_beat: f64,
    duration_beats: f64,
    root_midi: u8,
    notes: Vec<i32>,
    velocity_override: Option<f64>,
}

/// Optional voicing / bass / articulation arguments shared across chord performance methods.
#[derive(Debug, Clone, Copy)]
struct ChordPerformanceSpec {
    spread_beats: f64,
    octaves: u8,
    direction: StrumDirection,
    voicing_from: f64,
    voicing_to: f64,
    has_voicing: bool,
    bass_split: bool,
    bass_voicing: f64,
    slop_beats: f64,
    gate: f64,
}

/// Timing & velocity payload for emitting a single voiced chord hit.
#[derive(Debug, Clone, Copy)]
struct ChordHitTiming {
    hit_beat: f64,
    hit_dur: f64,
    base_vel: f64,
    voicing_value: Option<f64>,
    is_harp_contour: bool,
    reads_harmony: bool,
}

/// Window & interpolation payload for [`Evaluator::apply_voicing_curve_in_window`].
#[derive(Debug, Clone, Copy)]
struct VoicingWindowSpec<'a> {
    from_v: f64,
    to_v: f64,
    scope_start: f64,
    duration_beats: f64,
    inclusive_end: bool,
    curve: Option<&'a str>,
}

/// Default spread, octave span, and velocity contour separating `.strum` from `.harp`.
#[derive(Debug, Clone, Copy)]
struct StrumOrHarpDefaults {
    spread_secs: f64,
    octaves: u8,
    is_harp_contour: bool,
}

/// Single-SSOT predicate distinguishing rhythmic chord-comping calls
/// (`keys.comp(harmony, #bossa, ...)`, `keys.comp([Am9 Fmaj7], #quarter)`) from legacy
/// `Compressor` FX-chain aliases (`keys.comp(ratio: 4, thresh: -16db)`).
#[must_use]
pub fn is_chord_comp_method_call(
    method: &str,
    args: &[Expression],
    named_args: Option<&HashMap<String, Expression>>,
) -> bool {
    if !method.eq_ignore_ascii_case("comp") {
        return false;
    }
    let first_is_chord_source = match args.first() {
        Some(Expression::Identifier { name, .. }) => name == "harmony",
        Some(Expression::ArrayLiteral { .. } | Expression::SymbolTag { .. }) => true,
        _ => false,
    };
    let second_is_comp_style = matches!(
        args.get(1),
        Some(Expression::SymbolTag { tag, .. }) if parse_comp_pattern(tag).is_some()
    );
    first_is_chord_source
        || second_is_comp_style
        || named_args.is_some_and(|n| {
            n.contains_key("voicing")
                || n.contains_key("bass")
                || n.contains_key("bass_voicing")
                || n.contains_key("slop")
                || n.contains_key("style")
                || n.contains_key("pattern")
                || n.contains_key("strum")
                || n.contains_key("gate")
        })
}

#[must_use]
fn expr_has_time_unit(expr: &Expression) -> bool {
    match expr {
        Expression::NumberLiteral { unit: Some(u), .. } => matches!(
            u.to_ascii_lowercase().as_str(),
            "ms" | "s"
                | "sec"
                | "secs"
                | "beat"
                | "beats"
                | "bt"
                | "bar"
                | "bars"
                | "m"
                | "measures"
        ),
        Expression::UnaryExpression { argument, .. } => expr_has_time_unit(argument),
        Expression::MemberAccess { property, .. } => matches!(
            property.to_ascii_lowercase().as_str(),
            "ms" | "s" | "sec" | "secs" | "beat" | "beats" | "bt" | "bar" | "bars"
        ),
        _ => false,
    }
}

/// Returns `true` when `.slop(...)` carries a timing argument (e.g. `22ms`, `0.02s`, `0.05beats`)
/// or no argument (default chord finger-drop spread), preserving scalar `PolySynth.slop(0.5)`.
#[must_use]
pub fn is_chord_slop_method_call(
    method: &str,
    args: &[Expression],
    named_args: Option<&HashMap<String, Expression>>,
) -> bool {
    if !method.eq_ignore_ascii_case("slop")
        || args.iter().any(|a| matches!(a, Expression::Sweep { .. }))
    {
        return false;
    }
    if let Some(first) = args.first() {
        return expr_has_time_unit(first);
    }
    named_args.is_none_or(|n| {
        n.get("slop")
            .or_else(|| n.get("amount"))
            .is_none_or(expr_has_time_unit)
    })
}

/// Parses a `#up` / `#down` / `#updown` strum/harp direction tag into [`StrumDirection`].
#[must_use]
pub fn parse_strum_direction(raw: &str) -> StrumDirection {
    match raw
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase()
        .as_str()
    {
        "down" | "desc" | "descending" => StrumDirection::Down,
        "updown" | "up_down" | "harp" | "bounce" => StrumDirection::UpDown,
        _ => StrumDirection::Up,
    }
}

/// Parses a comping style symbol (`#bossa`, `#quarter`, `#offbeat`, `#broken`, `#syncopated`,
/// `#waltz`, `#pad`/`#sustained`) into [`CompPattern`].
#[must_use]
pub fn parse_comp_pattern(raw: &str) -> Option<CompPattern> {
    match raw
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase()
        .as_str()
    {
        "off" | "pad" | "sustained" | "hold" => Some(CompPattern::Off),
        "quarter" | "pulse" | "four" => Some(CompPattern::QuarterPulse),
        "offbeat" | "stab" | "stabs" | "dub" => Some(CompPattern::OffbeatStab),
        "bossa" | "latin" => Some(CompPattern::Bossa),
        "broken" | "harp" | "arpeggiated" => Some(CompPattern::BrokenHarp),
        "syncopated" | "pop" | "house" => Some(CompPattern::SyncopatedPop),
        "waltz" | "3_4" => Some(CompPattern::Waltz),
        _ => None,
    }
}

/// Applies continuous note-by-note chord voicing (`-1.0..=+1.0`) to a mutable `f64` MIDI list
/// using [`apply_continuous_chord_voicing`] (`tonband` SSOT).
pub fn apply_voicing_to_f64_notes(notes: &mut [f64], voicing: f64) {
    if notes.is_empty() || !voicing.is_finite() {
        return;
    }
    let mut ints: Vec<i32> = notes.iter().map(|&n| n.round() as i32).collect();
    apply_continuous_chord_voicing(&mut ints, voicing as f32, DEFAULT_VOICING_OCTAVE_SPAN);
    for (dst, src) in notes.iter_mut().zip(ints) {
        *dst = f64::from(src.clamp(0, 127));
    }
}

#[must_use]
fn eval_curve_progress(p: f64, curve: Option<&str>) -> f64 {
    let t = p.clamp(0.0, 1.0);
    match curve.map(|c| c.trim().trim_start_matches('#').to_ascii_lowercase()) {
        Some(ref s) if s == "lin" || s == "linear" => t,
        Some(ref s) if s == "exp" || s == "exponential" => t * t,
        Some(ref s) if s == "step" => {
            if t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        _ => t * t * (3.0 - 2.0 * t),
    }
}

impl Evaluator {
    /// Returns `true` when `target_id` or its root generator refers to a `Chordifier` DSP node.
    #[must_use]
    pub(crate) fn is_chordifier_node(&self, target_id: &str) -> bool {
        let is_direct = |id: &str| {
            self.nodes.get(id).is_some_and(|n| {
                crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                    == audio_engine::modules::names::MODULE_CHORDIFIER
            })
        };
        if is_direct(target_id) {
            return true;
        }
        let root = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        root != target_id && is_direct(&root)
    }

    fn extract_chord_item_notes(&self, item: &RuntimeValue) -> (Vec<i32>, Option<f64>) {
        let mut vel_override: Option<f64> = None;
        let mut cur = item;
        while let RuntimeValue::ParamLocked { base, params } = cur {
            if vel_override.is_none() {
                vel_override = params
                    .get(PARAM_VELOCITY)
                    .or_else(|| params.get("vel"))
                    .or_else(|| params.get("vol"))
                    .map(RuntimeValue::as_f64);
            }
            cur = base.as_ref();
        }
        if let RuntimeValue::Array(sub_items) = cur {
            let notes = sub_items
                .iter()
                .filter_map(|sub| {
                    let mut inner = sub;
                    while let RuntimeValue::ParamLocked { base, .. } = inner {
                        inner = base.as_ref();
                    }
                    match inner {
                        RuntimeValue::Number(n) if n.is_finite() => Some(n.round() as i32),
                        RuntimeValue::Str(s) => {
                            crate::theory::parse_note(s).map(|n| n.midi.round() as i32)
                        }
                        _ => None,
                    }
                })
                .collect();
            return (notes, vel_override);
        }
        let sym = cur.as_str();
        let trimmed = sym.trim();
        if matches!(trimmed, "" | "_" | "." | "rest") {
            return (Vec::new(), vel_override);
        }
        let notes_f = crate::theory::resolve_chord_notes(trimmed, &self.root, &self.scale);
        let notes = notes_f.iter().map(|&n| n.round() as i32).collect();
        (notes, vel_override)
    }

    fn has_explicit_abs_duration(item: &RuntimeValue) -> bool {
        let mut cur = item;
        while let RuntimeValue::ParamLocked { base, params } = cur {
            if params.contains_key("duration") || params.contains_key("dur") {
                return true;
            }
            cur = base.as_ref();
        }
        false
    }

    fn resolve_chord_source_spans(
        &mut self,
        source_expr: Option<&Expression>,
        duration_beats: f64,
        env: &mut Environment,
    ) -> (Vec<ResolvedChordSpan>, bool) {
        let is_harmony_ident = matches!(
            source_expr,
            Some(Expression::Identifier { name, .. }) if name.as_str() == "harmony"
        );
        let loop_offset = self.current_loop_offset;
        if is_harmony_ident || source_expr.is_none() {
            let spans = self
                .active_harmony_spans(duration_beats)
                .into_iter()
                .map(|sp| ResolvedChordSpan {
                    start_beat: loop_offset + sp.start_beat,
                    duration_beats: sp.duration_beats,
                    root_midi: sp.root_midi,
                    notes: sp.chord_notes.into_iter().map(i32::from).collect(),
                    velocity_override: sp.velocity,
                })
                .collect();
            return (spans, true);
        }
        let Some(expr) = source_expr else {
            return (Vec::new(), false);
        };
        let evaluated = self.eval_expression(expr, env);
        let spans = match evaluated {
            RuntimeValue::Array(arr) if !arr.is_empty() => {
                let default_step = duration_beats / (arr.len() as f64);
                let (raw_durs, total_raw) = self.compute_step_durs(&arr, default_step);
                let use_raw = arr.iter().any(Self::has_explicit_abs_duration);
                let scale = if !use_raw && total_raw > 0.0 {
                    duration_beats / total_raw
                } else {
                    1.0
                };
                let mut cursor_beat = loop_offset;
                let mut out = Vec::with_capacity(arr.len());
                for (item, raw_d) in arr.iter().zip(raw_durs) {
                    let step_dur = (raw_d * scale).max(0.03125);
                    let (notes, velocity_override) = self.extract_chord_item_notes(item);
                    if !notes.is_empty() {
                        let root_midi = notes.first().copied().unwrap_or(60).clamp(0, 127) as u8;
                        out.push(ResolvedChordSpan {
                            start_beat: cursor_beat,
                            duration_beats: step_dur,
                            root_midi,
                            notes,
                            velocity_override,
                        });
                    }
                    cursor_beat += step_dur;
                }
                out
            }
            other => {
                let (notes, velocity_override) = self.extract_chord_item_notes(&other);
                if notes.is_empty() {
                    Vec::new()
                } else {
                    let root_midi = notes.first().copied().unwrap_or(60).clamp(0, 127) as u8;
                    vec![ResolvedChordSpan {
                        start_beat: loop_offset,
                        duration_beats,
                        root_midi,
                        notes,
                        velocity_override,
                    }]
                }
            }
        };
        (spans, false)
    }

    fn parse_chord_perf_spec(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        default_spread_secs: f64,
        default_octaves: u8,
        env: &mut Environment,
    ) -> ChordPerformanceSpec {
        let spread_beats = named_args
            .and_then(|n| n.get(PARAM_SPREAD).or_else(|| n.get("strum")))
            .map_or(default_spread_secs * (self.bpm / 60.0), |e| {
                self.eval_timing_expr_to_beats(e, env).max(0.0)
            });
        let octaves = named_args
            .and_then(|n| n.get("octaves").or_else(|| n.get("oct")))
            .map_or(default_octaves, |e| {
                (self.eval_expression(e, env).as_f64().round() as i32)
                    .clamp(1, i32::from(MAX_STRUM_OCTAVES)) as u8
            });
        let direction = named_args
            .and_then(|n| {
                n.get("direction")
                    .or_else(|| n.get("dir"))
                    .or_else(|| n.get("mode"))
            })
            .map_or(StrumDirection::Up, |e| {
                parse_strum_direction(&self.eval_expression(e, env).as_str())
            });
        let (has_voicing, voicing_from, voicing_to) =
            if let Some(v_expr) = named_args.and_then(|n| n.get("voicing")) {
                if let Expression::Sweep { from, to, .. } = v_expr {
                    (
                        true,
                        self.eval_expression(from, env).as_f64().clamp(-1.0, 1.0),
                        self.eval_expression(to, env).as_f64().clamp(-1.0, 1.0),
                    )
                } else {
                    let v = self.eval_expression(v_expr, env).as_f64().clamp(-1.0, 1.0);
                    (true, v, v)
                }
            } else {
                (false, 0.0, 0.0)
            };
        let bass_voicing_opt = named_args
            .and_then(|n| n.get("bass_voicing"))
            .map(|e| self.eval_expression(e, env).as_f64().clamp(-2.0, 2.0));
        let explicit_bass = named_args
            .and_then(|n| n.get("bass").or_else(|| n.get("bass_split")))
            .map(|e| self.eval_expression(e, env).as_f64() > 0.5);
        let bass_split = explicit_bass.unwrap_or_else(|| bass_voicing_opt.is_some());
        let bass_voicing = bass_voicing_opt.unwrap_or(-1.0);
        let max_slop_beats = MAX_SLOP_SECS * (self.bpm / 60.0);
        let slop_beats = named_args.and_then(|n| n.get("slop")).map_or(0.0, |e| {
            self.eval_timing_expr_to_beats(e, env)
                .clamp(0.0, max_slop_beats)
        });
        let gate = named_args
            .and_then(|n| n.get("gate"))
            .map_or(DEFAULT_COMP_GATE, |e| {
                self.eval_expression(e, env).as_f64().clamp(0.05, 1.5)
            });
        ChordPerformanceSpec {
            spread_beats,
            octaves,
            direction,
            voicing_from,
            voicing_to,
            has_voicing,
            bass_split,
            bass_voicing,
            slop_beats,
            gate,
        }
    }

    fn emit_chord_hit(
        &mut self,
        target_id: &str,
        span: &ResolvedChordSpan,
        timing: ChordHitTiming,
        spec: ChordPerformanceSpec,
    ) {
        let ChordHitTiming {
            hit_beat,
            hit_dur,
            base_vel,
            voicing_value,
            is_harp_contour,
            reads_harmony,
        } = timing;
        let mut voiced = span.notes.clone();
        if let Some(v) = voicing_value {
            apply_continuous_chord_voicing(&mut voiced, v as f32, DEFAULT_VOICING_OCTAVE_SPAN);
        }
        let bass_opt = if spec.bass_split {
            compute_bass_split_note(span.root_midi, &span.notes, spec.bass_voicing as f32)
        } else {
            None
        };
        let mut expanded = [0_i32; MAX_CHORD_NOTES];
        let exp_len =
            expand_multi_octave_notes(&voiced, spec.octaves, spec.direction, &mut expanded);
        let mut out_notes = Vec::with_capacity(exp_len + usize::from(bass_opt.is_some()));
        let is_up_down = spec.direction == StrumDirection::UpDown;
        if let Some(bass) = bass_opt {
            out_notes.push(i32::from(bass));
        }
        for (idx, &p) in expanded[..exp_len].iter().enumerate() {
            if !(0..=127).contains(&p) {
                continue;
            }
            let dup_of_bass = idx == 0 && bass_opt.is_some_and(|b| i32::from(b) == p);
            if is_up_down {
                if !dup_of_bass {
                    out_notes.push(p);
                }
            } else if !out_notes.contains(&p) {
                out_notes.push(p);
            }
        }
        if out_notes.is_empty() {
            return;
        }
        let count = out_notes.len();
        let mut slop_offsets = vec![0.0_f64; count];
        let mut slop_vel_mults = vec![1.0_f64; count];
        if spec.slop_beats > 0.0 && count > 1 {
            let mut order: Vec<usize> = (0..count).collect();
            for i in (1..count).rev() {
                let j = self.rng.gen_range(0, i + 1);
                order.swap(i, j);
            }
            for (pos, &voice_idx) in order.iter().enumerate() {
                slop_offsets[voice_idx] = if pos == 0 {
                    0.0
                } else {
                    (self.rng.gen_range(1, 1001) as f64 / 1000.0) * spec.slop_beats
                };
                let rnd = (self.rng.gen_range(0, 201) as f64 / 100.0) - 1.0;
                slop_vel_mults[voice_idx] = 1.0 + rnd * SLOP_VELOCITY_SPREAD;
            }
        }
        let denom = (count.saturating_sub(1)).max(1) as f64;
        for (n_idx, &midi) in out_notes.iter().enumerate() {
            let contour = if is_harp_contour {
                let norm = (n_idx as f64) / denom;
                let arc = 1.0 - (2.0 * norm - 1.0).abs() * 0.45;
                HARP_VEL_MIN + HARP_VEL_SPAN * arc
            } else {
                STRUM_VEL_BASE + STRUM_VEL_SLOPE * (n_idx as f64).min(STRUM_VEL_MAX_STEP)
            };
            let vel = clamp_note_velocity(base_vel * contour * slop_vel_mults[n_idx]);
            let start = hit_beat + (n_idx as f64) * spec.spread_beats + slop_offsets[n_idx];
            let dur = (hit_dur * spec.gate).max(0.03125);
            let mut params = HashMap::new();
            params.insert(
                PARAM_NOTE.to_string(),
                serde_json::Value::from(f64::from(midi)),
            );
            params.insert(
                PARAM_DURATION_BEATS.to_string(),
                serde_json::Value::from(dur),
            );
            params.insert(PARAM_VELOCITY.to_string(), serde_json::Value::from(vel));
            if reads_harmony {
                params.insert(String::from("reads_harmony"), serde_json::Value::Bool(true));
            }
            self.events.push(ScheduledEvent {
                time_in_beats: start,
                target_id: target_id.to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params,
                source_spans: Vec::new(),
            });
        }
    }

    fn eval_strum_or_harp(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        defaults: StrumOrHarpDefaults,
        env: &mut Environment,
    ) -> RuntimeValue {
        let root_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let dur = match named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration"))) {
            Some(d) => self.eval_expression(d, env).as_f64().max(0.25),
            None => self.current_section_duration.unwrap_or(16.0),
        };
        let source_expr = args
            .first()
            .or_else(|| named_args.and_then(|n| n.get("chords").or_else(|| n.get("chord"))));
        let (spans, consumed_harmony) = self.resolve_chord_source_spans(source_expr, dur, env);
        if consumed_harmony {
            self.mark_track_reads_harmony(&root_target);
        }
        if spans.is_empty() {
            return RuntimeValue::NodeRef(root_target);
        }
        let spec =
            self.parse_chord_perf_spec(named_args, defaults.spread_secs, defaults.octaves, env);
        let total = (spans.len().saturating_sub(1)).max(1) as f64;
        for (idx, span) in spans.iter().enumerate() {
            let v_val = spec.has_voicing.then(|| {
                let p = (idx as f64) / total;
                spec.voicing_from + (spec.voicing_to - spec.voicing_from) * p
            });
            let eff_vel = span.velocity_override.unwrap_or(velocity);
            self.emit_chord_hit(
                &root_target,
                span,
                ChordHitTiming {
                    hit_beat: span.start_beat,
                    hit_dur: span.duration_beats,
                    base_vel: eff_vel,
                    voicing_value: v_val,
                    is_harp_contour: defaults.is_harp_contour,
                    reads_harmony: consumed_harmony,
                },
                spec,
            );
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + dur);
        RuntimeValue::NodeRef(root_target)
    }

    /// Upgraded `.strum(...)` supporting `harmony`, multi-octave `octaves:`, `direction:`,
    /// `voicing:`, `bass:` / `bass_voicing:`, and unordered finger-drop `slop:`.
    pub(crate) fn eval_seq_strum_extended(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        self.eval_strum_or_harp(
            target_id,
            velocity,
            args,
            named_args,
            StrumOrHarpDefaults {
                spread_secs: DEFAULT_STRUM_SECS,
                octaves: 1,
                is_harp_contour: false,
            },
            env,
        )
    }

    /// Multi-octave `.harp(...)` sweep across chord tones with arched harp velocity contour.
    pub(crate) fn eval_seq_harp(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        self.eval_strum_or_harp(
            target_id,
            velocity,
            args,
            named_args,
            StrumOrHarpDefaults {
                spread_secs: DEFAULT_HARP_SECS,
                octaves: DEFAULT_HARP_OCTAVES,
                is_harp_contour: true,
            },
            env,
        )
    }

    /// Idiomatic rhythmic chord comping `.comp(harmony, #bossa | #quarter | #offbeat | #broken | #syncopated | #waltz | #pad)`.
    pub(crate) fn eval_seq_comp(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let root_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let dur = match named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration"))) {
            Some(d) => self.eval_expression(d, env).as_f64().max(0.25),
            None => self.current_section_duration.unwrap_or(16.0),
        };
        let (source_expr, style_expr) = match args {
            [first, second, ..] => (Some(first), Some(second)),
            [only] if matches!(only, Expression::SymbolTag { .. }) => (None, Some(only)),
            [only] => (Some(only), None),
            [] => (None, None),
        };
        let style_raw = style_expr
            .or_else(|| {
                named_args.and_then(|n| {
                    n.get("style")
                        .or_else(|| n.get("pattern"))
                        .or_else(|| n.get("mode"))
                })
            })
            .map_or_else(
                || String::from("bossa"),
                |e| self.eval_expression(e, env).as_str(),
            );
        let pattern = parse_comp_pattern(&style_raw).unwrap_or(CompPattern::Bossa);
        let (spans, consumed_harmony) = self.resolve_chord_source_spans(source_expr, dur, env);
        if consumed_harmony {
            self.mark_track_reads_harmony(&root_target);
        }
        if spans.is_empty() {
            return RuntimeValue::NodeRef(root_target);
        }
        let spec = self.parse_chord_perf_spec(named_args, 0.0, 1, env);
        let mask = pattern.step_mask();
        if mask.is_empty() {
            let total = (spans.len().saturating_sub(1)).max(1) as f64;
            for (idx, span) in spans.iter().enumerate() {
                let v_val = spec.has_voicing.then(|| {
                    let p = (idx as f64) / total;
                    spec.voicing_from + (spec.voicing_to - spec.voicing_from) * p
                });
                self.emit_chord_hit(
                    &root_target,
                    span,
                    ChordHitTiming {
                        hit_beat: span.start_beat,
                        hit_dur: span.duration_beats,
                        base_vel: span.velocity_override.unwrap_or(velocity),
                        voicing_value: v_val,
                        is_harp_contour: false,
                        reads_harmony: consumed_harmony,
                    },
                    spec,
                );
            }
        } else {
            let step_beats = SIXTEENTH_BEATS / self.current_time_scale;
            let total_steps = ((dur / step_beats).round() as usize).max(1);
            let section_start = self.current_loop_offset;
            for step_idx in 0..total_steps {
                let tier = mask[step_idx % mask.len()];
                if tier == 0 {
                    continue;
                }
                let hit_beat = section_start + (step_idx as f64) * step_beats;
                let Some(span) = spans.iter().find(|sp| {
                    hit_beat + CLUSTER_TIME_EPSILON_BEATS >= sp.start_beat
                        && hit_beat < sp.start_beat + sp.duration_beats - CLUSTER_TIME_EPSILON_BEATS
                }) else {
                    continue;
                };
                let mut rest_steps = 1_usize;
                while step_idx + rest_steps < total_steps
                    && mask[(step_idx + rest_steps) % mask.len()] == 0
                {
                    let next_beat = section_start + ((step_idx + rest_steps) as f64) * step_beats;
                    if next_beat
                        >= span.start_beat + span.duration_beats - CLUSTER_TIME_EPSILON_BEATS
                    {
                        break;
                    }
                    rest_steps += 1;
                }
                let hit_dur = (rest_steps as f64) * step_beats;
                let vel_mult = match tier {
                    1 => 0.58,
                    2 => 0.80,
                    _ => 1.0,
                };
                let progress = (step_idx as f64) / (total_steps.saturating_sub(1).max(1) as f64);
                let v_val = spec.has_voicing.then_some(
                    spec.voicing_from + (spec.voicing_to - spec.voicing_from) * progress,
                );
                let (hit_span, hit_voicing, hit_spec) =
                    if pattern == CompPattern::BrokenHarp && tier == 1 && span.notes.len() > 1 {
                        let mut voiced_full = span.notes.clone();
                        if let Some(v) = v_val {
                            apply_continuous_chord_voicing(
                                &mut voiced_full,
                                v as f32,
                                DEFAULT_VOICING_OCTAVE_SPAN,
                            );
                        }
                        let top = voiced_full.iter().copied().max().unwrap_or(60);
                        let mut broken_spec = spec;
                        broken_spec.bass_split = false;
                        (
                            ResolvedChordSpan {
                                notes: vec![top],
                                ..span.clone()
                            },
                            None,
                            broken_spec,
                        )
                    } else {
                        (span.clone(), v_val, spec)
                    };
                self.emit_chord_hit(
                    &root_target,
                    &hit_span,
                    ChordHitTiming {
                        hit_beat,
                        hit_dur,
                        base_vel: span.velocity_override.unwrap_or(velocity) * vel_mult,
                        voicing_value: hit_voicing,
                        is_harp_contour: false,
                        reads_harmony: consumed_harmony,
                    },
                    hit_spec,
                );
            }
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + dur);
        RuntimeValue::NodeRef(root_target)
    }

    /// Re-voices scheduled simultaneous chord clusters for `target_id` across
    /// `[scope_start, scope_start + duration_beats]` along `from_v -> to_v` (`-1.0..=+1.0`).
    fn apply_voicing_curve_in_window(&mut self, target_id: &str, spec: VoicingWindowSpec<'_>) {
        let VoicingWindowSpec {
            from_v,
            to_v,
            scope_start,
            duration_beats,
            inclusive_end,
            curve,
        } = spec;
        let root_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let pitch_lock_id = self.find_downstream_pitch_lock(&root_target);
        let span_beats = duration_beats.max(1.0e-4);
        let scope_end = scope_start + span_beats;
        let in_window = |t: f64| {
            t >= scope_start - CLUSTER_TIME_EPSILON_BEATS
                && if inclusive_end {
                    t <= scope_end + CLUSTER_TIME_EPSILON_BEATS
                } else {
                    t < scope_end - CLUSTER_TIME_EPSILON_BEATS
                }
        };
        // 1. Re-voice `play_chord` events emitted by `track harmony` (and mirrored `PitchLock`).
        for ev in &mut self.events {
            let matches_target = ev.target_id == root_target
                || pitch_lock_id.as_deref() == Some(ev.target_id.as_str());
            if matches_target
                && ev.event_type == "play_chord"
                && in_window(ev.time_in_beats)
                && let Some(arr) = ev.params.get("notes").and_then(serde_json::Value::as_array)
            {
                let mut pitches: Vec<f64> =
                    arr.iter().filter_map(serde_json::Value::as_f64).collect();
                if pitches.len() >= 2 {
                    let norm_t = ((ev.time_in_beats - scope_start) / span_beats).clamp(0.0, 1.0);
                    let shaped = eval_curve_progress(norm_t, curve);
                    let voicing = (from_v + (to_v - from_v) * shaped).clamp(-1.0, 1.0);
                    apply_voicing_to_f64_notes(&mut pitches, voicing);
                    ev.params.insert(
                        String::from("notes"),
                        serde_json::Value::Array(
                            pitches.into_iter().map(serde_json::Value::from).collect(),
                        ),
                    );
                }
            }
        }
        // 2. Re-voice simultaneous `note_on` chord clusters.
        let mut indices: Vec<usize> = self
            .events
            .iter()
            .enumerate()
            .filter_map(|(i, ev)| {
                (ev.target_id == root_target
                    && ev.event_type == EVENT_NOTE_ON
                    && in_window(ev.time_in_beats))
                .then_some(i)
            })
            .collect();
        if indices.is_empty() {
            return;
        }
        indices.sort_by(|&a, &b| {
            self.events[a]
                .time_in_beats
                .total_cmp(&self.events[b].time_in_beats)
        });
        let mut cursor = 0_usize;
        while cursor < indices.len() {
            let group_time = self.events[indices[cursor]].time_in_beats;
            let mut end = cursor + 1;
            while end < indices.len()
                && (self.events[indices[end]].time_in_beats - group_time).abs()
                    <= CLUSTER_TIME_EPSILON_BEATS
            {
                end += 1;
            }
            let group = &indices[cursor..end];
            if group.len() >= 2 {
                let norm_t = ((group_time - scope_start) / span_beats).clamp(0.0, 1.0);
                let shaped = eval_curve_progress(norm_t, curve);
                let voicing = (from_v + (to_v - from_v) * shaped).clamp(-1.0, 1.0);
                let mut pitches: Vec<f64> = group
                    .iter()
                    .filter_map(|&idx| self.events[idx].params.get(PARAM_NOTE)?.as_f64())
                    .collect();
                if pitches.len() == group.len() {
                    apply_voicing_to_f64_notes(&mut pitches, voicing);
                    for (&ev_idx, pitch) in group.iter().zip(pitches) {
                        self.events[ev_idx]
                            .params
                            .insert(PARAM_NOTE.to_string(), serde_json::Value::from(pitch));
                    }
                }
            }
            cursor = end;
        }
    }

    /// Evaluates single- or multi-segment `.voicing` sweeps (`a -> b over d1 -> c over d2`),
    /// advancing each segment window sequentially so boundary chords are rotated once.
    pub(crate) fn eval_voicing_sweep_segments(
        &mut self,
        target_id: &str,
        segments: &[SweepSeg],
        initial_from: Option<f64>,
        fallback_dur_expr: Option<&Expression>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let root_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let default_dur = self.current_section_duration.unwrap_or(16.0);
        let split_even_dur = if segments.len() > 1
            && segments[..segments.len() - 1]
                .iter()
                .all(|s| s.dur.is_none())
        {
            let total_d = segments
                .last()
                .and_then(|s| s.dur.as_ref())
                .or(fallback_dur_expr)
                .map_or(default_dur, |de| self.eval_expression(de, env).as_f64());
            Some((total_d / (segments.len() as f64)).max(1.0e-4))
        } else {
            None
        };
        let mut seg_start = self.current_loop_offset;
        let mut prev_to = initial_from;
        for (idx, seg) in segments.iter().enumerate() {
            let from_v = match prev_to {
                Some(v) => v,
                None => self
                    .eval_expression(&seg.from, env)
                    .as_f64()
                    .clamp(-1.0, 1.0),
            };
            let to_v = self.eval_expression(&seg.to, env).as_f64().clamp(-1.0, 1.0);
            let dur = split_even_dur.unwrap_or_else(|| {
                seg.dur
                    .as_ref()
                    .or(fallback_dur_expr)
                    .map_or(default_dur, |de| self.eval_expression(de, env).as_f64())
                    .max(1.0e-4)
            });
            let curve = seg
                .curve
                .as_ref()
                .map(|ce| self.eval_expression(ce, env).as_str());
            let is_last = idx + 1 == segments.len();
            self.apply_voicing_curve_in_window(
                &root_target,
                VoicingWindowSpec {
                    from_v,
                    to_v,
                    scope_start: seg_start,
                    duration_beats: dur,
                    inclusive_end: is_last,
                    curve: curve.as_deref(),
                },
            );
            seg_start += dur;
            prev_to = Some(to_v);
        }
        RuntimeValue::NodeRef(root_target)
    }

    /// Evaluates `.voicing(...)` on a track: either `keys.voicing(harmony, 0.2 -> 0.8)` to
    /// schedule voiced harmony directly, or `keys.voicing(0.35)` / `keys.voicing 0.2 -> 0.8 over 8bars`
    /// to rotate already-scheduled chord clusters in the current section.
    pub(crate) fn eval_seq_voicing(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let root_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        if matches!(
            args.first(),
            Some(Expression::Identifier { name, .. }) if name.as_str() == "harmony"
        ) {
            let mut merged = named_args.map_or_else(HashMap::new, Clone::clone);
            if let Some(v_arg) = args.get(1) {
                merged.insert(String::from("voicing"), v_arg.clone());
            }
            return self.eval_strum_or_harp(
                &root_target,
                velocity,
                &args[..1],
                Some(&merged),
                StrumOrHarpDefaults {
                    spread_secs: 0.0,
                    octaves: 1,
                    is_harp_contour: false,
                },
                env,
            );
        }
        let fallback_dur = named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")));
        if let Some(sweep_expr @ Expression::Sweep { .. }) = args.first() {
            let mut segments = Vec::new();
            collect_sweep_segs(sweep_expr, &mut segments);
            return self.eval_voicing_sweep_segments(
                &root_target,
                &segments,
                None,
                fallback_dur,
                env,
            );
        }
        let default_dur = self.current_section_duration.unwrap_or(16.0);
        let dur = fallback_dur.map_or(default_dur, |de| self.eval_expression(de, env).as_f64());
        let (from_v, to_v) = if let Some(expr) = args.first() {
            let v = self.eval_expression(expr, env).as_f64().clamp(-1.0, 1.0);
            (v, v)
        } else {
            let f = named_args
                .and_then(|n| n.get("from").or_else(|| n.get("amount")))
                .map_or(0.0, |e| {
                    self.eval_expression(e, env).as_f64().clamp(-1.0, 1.0)
                });
            let t = named_args.and_then(|n| n.get("to")).map_or(f, |e| {
                self.eval_expression(e, env).as_f64().clamp(-1.0, 1.0)
            });
            (f, t)
        };
        let scope_start = self.current_loop_offset;
        self.apply_voicing_curve_in_window(
            &root_target,
            VoicingWindowSpec {
                from_v,
                to_v,
                scope_start,
                duration_beats: dur,
                inclusive_end: true,
                curve: None,
            },
        );
        RuntimeValue::NodeRef(root_target)
    }

    /// Evaluates `.slop(20ms)` on a track, applying deterministic unordered finger-drop timing
    /// spread (`[0, slop]`) and `±8%` velocity micro-variation to simultaneous chord clusters
    /// without shifting the beat grid.
    pub(crate) fn eval_seq_slop(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let root_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let max_slop_beats = MAX_SLOP_SECS * (self.bpm / 60.0);
        let slop_beats = args
            .first()
            .or_else(|| named_args.and_then(|n| n.get("slop").or_else(|| n.get("amount"))))
            .map_or(DEFAULT_SLOP_SECS * (self.bpm / 60.0), |e| {
                self.eval_timing_expr_to_beats(e, env)
                    .clamp(0.0, max_slop_beats)
            });
        if slop_beats <= 0.0 {
            return RuntimeValue::NodeRef(root_target);
        }
        let scope_start = self.current_loop_offset;
        // Expand `play_chord` events emitted by `track harmony` into individual `note_on` voices
        // so unordered finger-drop timing slop applies identically to `track harmony` and `[<...>]`.
        let mut expanded_play_chords: Vec<ScheduledEvent> = Vec::new();
        self.events.retain(|ev| {
            if ev.target_id == root_target
                && ev.event_type == "play_chord"
                && ev.time_in_beats >= scope_start - CLUSTER_TIME_EPSILON_BEATS
                && let Some(arr) = ev.params.get("notes").and_then(serde_json::Value::as_array)
            {
                let dur = ev
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                let vel = ev
                    .params
                    .get(PARAM_VELOCITY)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(DEFAULT_VELOCITY);
                for n_val in arr {
                    if let Some(midi) = n_val.as_f64() {
                        let mut p = ev.params.clone();
                        p.remove("notes");
                        p.insert(PARAM_NOTE.to_string(), serde_json::Value::from(midi));
                        p.insert(
                            PARAM_DURATION_BEATS.to_string(),
                            serde_json::Value::from(dur),
                        );
                        p.insert(PARAM_VELOCITY.to_string(), serde_json::Value::from(vel));
                        expanded_play_chords.push(ScheduledEvent {
                            time_in_beats: ev.time_in_beats,
                            target_id: ev.target_id.clone(),
                            event_type: EVENT_NOTE_ON.to_string(),
                            params: p,
                            source_spans: ev.source_spans.clone(),
                        });
                    }
                }
                return false;
            }
            true
        });
        self.events.extend(expanded_play_chords);
        let mut indices: Vec<usize> = self
            .events
            .iter()
            .enumerate()
            .filter_map(|(i, ev)| {
                (ev.target_id == root_target
                    && ev.event_type == EVENT_NOTE_ON
                    && ev.time_in_beats >= scope_start - CLUSTER_TIME_EPSILON_BEATS)
                    .then_some(i)
            })
            .collect();
        indices.sort_by(|&a, &b| {
            self.events[a]
                .time_in_beats
                .total_cmp(&self.events[b].time_in_beats)
        });
        let mut cursor = 0_usize;
        while cursor < indices.len() {
            let group_time = self.events[indices[cursor]].time_in_beats;
            let mut end = cursor + 1;
            while end < indices.len()
                && (self.events[indices[end]].time_in_beats - group_time).abs()
                    <= CLUSTER_TIME_EPSILON_BEATS
            {
                end += 1;
            }
            let group = &indices[cursor..end];
            if group.len() >= 2 {
                let mut order: Vec<usize> = (0..group.len()).collect();
                for i in (1..group.len()).rev() {
                    let j = self.rng.gen_range(0, i + 1);
                    order.swap(i, j);
                }
                for (pos, &member_idx) in order.iter().enumerate() {
                    let ev_idx = group[member_idx];
                    if pos > 0 {
                        let frac = self.rng.gen_range(1, 1001) as f64 / 1000.0;
                        self.events[ev_idx].time_in_beats += frac * slop_beats;
                    }
                    let rnd = (self.rng.gen_range(0, 201) as f64 / 100.0) - 1.0;
                    let cur_vel = self.events[ev_idx]
                        .params
                        .get(PARAM_VELOCITY)
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(DEFAULT_VELOCITY);
                    let next_vel =
                        clamp_note_velocity(cur_vel * (1.0 + rnd * SLOP_VELOCITY_SPREAD));
                    self.events[ev_idx].params.insert(
                        PARAM_VELOCITY.to_string(),
                        serde_json::Value::from(next_vel),
                    );
                }
            }
            cursor = end;
        }
        RuntimeValue::NodeRef(root_target)
    }
}
