//! Continuous chord voicing curves (`.voicing(...)`, `track.voicing a -> b over dur`) and
//! unordered finger-drop chord-attack micro-timing (`.slop(time)`).

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::modules::chordifier::{
    DEFAULT_VOICING_OCTAVE_SPAN, apply_continuous_chord_voicing,
};
use hashbrown::HashMap;

use super::{
    CLUSTER_TIME_EPSILON_BEATS, DEFAULT_SLOP_SECS, MAX_SLOP_SECS, SLOP_VELOCITY_SPREAD,
    StrumOrHarpDefaults,
};
use crate::{
    evaluator::{
        Evaluator,
        constants::{
            DEFAULT_VELOCITY, EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY,
        },
        methods::automation::{SweepSeg, collect_sweep_segs},
        routing_graph,
        values::{Environment, RuntimeValue},
        velocity_overshoot::clamp_note_velocity,
    },
    types::{Expression, ScheduledEvent},
};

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

/// Applies continuous note-by-note chord voicing (`-1.0..=+1.0`) to a mutable `f64` MIDI list
/// using [`apply_continuous_chord_voicing`] (`tonband` SSOT).
fn apply_voicing_to_f64_notes(notes: &mut [f64], voicing: f64) {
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
