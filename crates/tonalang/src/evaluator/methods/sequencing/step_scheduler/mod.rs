//! Recursive step-array scheduling, articulation macros (`bend`, `grace`, `triplets`, `trill`,
//! `phrase`, `strum`), and window silencing.

mod chord_and_leaf;

use super::{
    DEFAULT_STEP_GATE, DEFAULT_VELOCITY, EVENT_NOTE_ON, Environment, Evaluator, Expression,
    HashMap, LEGATO_GATE, PARAM_DURATION_BEATS, PARAM_FROM, PARAM_NOTE, PARAM_TO, PARAM_VELOCITY,
    RuntimeValue, SHORT_GATE, SLIDE_HANDOFF_FRACTION, SLIDE_PRIMARY_FRACTION, SLIDE_TAIL_FRACTION,
    SLIDE_TAIL_VELOCITY_SCALE, ScheduledEvent, StepTiming, ToString, glyph_velocity, parse_note,
    routing_graph, vec,
};
use crate::evaluator::velocity_overshoot::clamp_note_velocity;

fn eval_midi_arg_or_default(val: RuntimeValue, fallback: f64) -> f64 {
    match val {
        RuntimeValue::Number(n) => n,
        RuntimeValue::Str(ref s) => parse_note(s).map_or(fallback, |n| n.midi),
        _ => fallback,
    }
}

impl Evaluator {
    pub(crate) fn eval_seq_bend(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let target_id =
            &routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let from_midi = if let Some(from_arg) = named_args.and_then(|n| n.get(PARAM_FROM)) {
            eval_midi_arg_or_default(self.eval_expression(from_arg, env), 60.0)
        } else if let Some(first) = args.first() {
            eval_midi_arg_or_default(self.eval_expression(first, env), 60.0)
        } else {
            60.0
        };

        let to_midi = if let Some(to_arg) = named_args.and_then(|n| n.get(PARAM_TO)) {
            eval_midi_arg_or_default(self.eval_expression(to_arg, env), 62.0)
        } else if let Some(second) = args.get(1) {
            eval_midi_arg_or_default(self.eval_expression(second, env), 62.0)
        } else {
            from_midi + 2.0
        };

        let dur =
            if let Some(d) = named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration"))) {
                self.eval_expression(d, env).as_f64()
            } else if let Some(third) = args.get(2) {
                self.eval_expression(third, env).as_f64()
            } else {
                0.5
            };

        let event_time = self.current_loop_offset;
        let mut params = HashMap::new();
        params.insert(PARAM_NOTE.to_string(), serde_json::json!(from_midi));
        params.insert(
            PARAM_DURATION_BEATS.to_string(),
            serde_json::json!(dur * LEGATO_GATE),
        );
        params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(velocity));
        params.insert("slide".to_string(), serde_json::json!(true));
        params.insert("target_note".to_string(), serde_json::json!(to_midi));

        self.events.push(ScheduledEvent {
            time_in_beats: event_time,
            target_id: target_id.clone(),
            event_type: EVENT_NOTE_ON.to_string(),
            params,
            source_spans: alloc::vec::Vec::new(),
        });
        self.push_glide_target(target_id, from_midi, to_midi, velocity, dur, event_time);
        self.current_loop_duration = self.current_loop_duration.max(event_time + dur);
        RuntimeValue::NodeRef(target_id.clone())
    }

    pub(crate) fn eval_seq_grace(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        const GRACE_DURATION_BEATS: f64 = 0.0625;
        const GRACE_VEL_SCALE: f64 = 0.65;
        const MAIN_GATE_SCALE: f64 = 0.9;
        let target_id =
            &routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let grace_midi = if let Some(g) = named_args.and_then(|n| {
            n.get("note")
                .or_else(|| n.get(PARAM_FROM))
                .or_else(|| n.get("grace"))
        }) {
            eval_midi_arg_or_default(self.eval_expression(g, env), 60.0)
        } else if let Some(first) = args.first() {
            eval_midi_arg_or_default(self.eval_expression(first, env), 60.0)
        } else {
            60.0
        };

        let target_midi =
            if let Some(t) = named_args.and_then(|n| n.get(PARAM_TO).or_else(|| n.get("target"))) {
                eval_midi_arg_or_default(self.eval_expression(t, env), 62.0)
            } else if let Some(second) = args.get(1) {
                eval_midi_arg_or_default(self.eval_expression(second, env), 62.0)
            } else {
                grace_midi + 2.0
            };

        let main_dur =
            if let Some(d) = named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration"))) {
                self.eval_expression(d, env).as_f64()
            } else {
                0.5
            };

        let event_time = self.current_loop_offset;
        self.events.push(ScheduledEvent {
            time_in_beats: event_time,
            target_id: target_id.clone(),
            event_type: EVENT_NOTE_ON.to_string(),
            params: HashMap::from([
                (PARAM_NOTE.to_string(), serde_json::json!(grace_midi)),
                (
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::json!(GRACE_DURATION_BEATS * SHORT_GATE),
                ),
                (
                    PARAM_VELOCITY.to_string(),
                    serde_json::json!(velocity * GRACE_VEL_SCALE),
                ),
            ]),
            source_spans: alloc::vec::Vec::new(),
        });
        self.events.push(ScheduledEvent {
            time_in_beats: event_time + GRACE_DURATION_BEATS,
            target_id: target_id.clone(),
            event_type: EVENT_NOTE_ON.to_string(),
            params: HashMap::from([
                (PARAM_NOTE.to_string(), serde_json::json!(target_midi)),
                (
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::json!(main_dur * MAIN_GATE_SCALE),
                ),
                (PARAM_VELOCITY.to_string(), serde_json::json!(velocity)),
            ]),
            source_spans: alloc::vec::Vec::new(),
        });

        self.current_loop_duration = self
            .current_loop_duration
            .max(event_time + GRACE_DURATION_BEATS + main_dur);
        RuntimeValue::NodeRef(target_id.clone())
    }

    pub(crate) fn eval_seq_triplets(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let target_id =
            &routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let notes_val = if let Some(first) = args.first() {
            self.eval_expression(first, env)
        } else if let Some(n) = named_args.and_then(|n| n.get("notes")) {
            self.eval_expression(n, env)
        } else {
            RuntimeValue::Array(vec![])
        };
        let raw_step = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else if let Some(s) = named_args.and_then(|n| n.get("step").or_else(|| n.get("div"))) {
            self.eval_expression(s, env).as_f64()
        } else {
            1.0 / 3.0
        };
        let dur =
            if let Some(d) = named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration"))) {
                self.eval_expression(d, env).as_f64()
            } else {
                4.0
            };

        if let RuntimeValue::Array(arr) = notes_val {
            let step_dur = raw_step / self.current_time_scale;
            for (i, item) in arr.iter().enumerate() {
                let midi = match item {
                    RuntimeValue::Number(n) => *n,
                    RuntimeValue::Str(s) => parse_note(s).map_or(60.0, |n| n.midi),
                    _ => 60.0,
                };
                let event_time = self.current_loop_offset + (i as f64) * step_dur;
                let mut params = HashMap::new();
                params.insert(PARAM_NOTE.to_string(), serde_json::json!(midi));
                params.insert(
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::json!(step_dur * DEFAULT_STEP_GATE),
                );
                params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(velocity));
                self.events.push(ScheduledEvent {
                    time_in_beats: event_time,
                    target_id: target_id.clone(),
                    event_type: EVENT_NOTE_ON.to_string(),
                    params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
            self.current_loop_duration = self
                .current_loop_duration
                .max(self.current_loop_offset + dur);
            return Some(RuntimeValue::NodeRef(target_id.clone()));
        }
        None
    }

    pub(crate) fn eval_seq_trill(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        const TRILL_STEP_BEATS: f64 = 0.0625;
        let target_id =
            &routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let m1 = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_str()
        } else {
            "D4".to_string()
        };
        let m2 = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_str()
        } else {
            "Eb4".to_string()
        };
        let dur =
            if let Some(d) = named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration"))) {
                self.eval_expression(d, env).as_f64()
            } else {
                1.0
            };
        let count = (dur / TRILL_STEP_BEATS).round() as usize;
        let midi1 = parse_note(&m1).map_or(62.0, |n| n.midi);
        let midi2 = parse_note(&m2).map_or(63.0, |n| n.midi);

        for i in 0..count {
            let midi = if i % 2 == 0 { midi1 } else { midi2 };
            let event_time = self.current_loop_offset + (i as f64) * TRILL_STEP_BEATS;
            let mut params = HashMap::new();
            params.insert(PARAM_NOTE.to_string(), serde_json::json!(midi));
            params.insert(
                PARAM_DURATION_BEATS.to_string(),
                serde_json::json!(TRILL_STEP_BEATS * DEFAULT_VELOCITY),
            );
            params.insert(
                PARAM_VELOCITY.to_string(),
                serde_json::json!(
                    velocity * (SHORT_GATE + (LEGATO_GATE - SHORT_GATE) * (i % 2) as f64)
                ),
            );
            self.events.push(ScheduledEvent {
                time_in_beats: event_time,
                target_id: target_id.clone(),
                event_type: EVENT_NOTE_ON.to_string(),
                params,
                source_spans: alloc::vec::Vec::new(),
            });
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + dur);
        RuntimeValue::NodeRef(target_id.clone())
    }

    fn push_phrase_note_event(
        &mut self,
        target_id: &str,
        time: f64,
        midi: f64,
        dur: f64,
        vel: f64,
    ) {
        self.events.push(ScheduledEvent {
            time_in_beats: time,
            target_id: target_id.to_string(),
            event_type: EVENT_NOTE_ON.to_string(),
            params: HashMap::from([
                (PARAM_NOTE.to_string(), serde_json::json!(midi)),
                (PARAM_DURATION_BEATS.to_string(), serde_json::json!(dur)),
                (
                    PARAM_VELOCITY.to_string(),
                    serde_json::json!(clamp_note_velocity(vel)),
                ),
            ]),
            source_spans: alloc::vec::Vec::new(),
        });
    }

    pub(crate) fn eval_seq_phrase(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        const PAIR_GATE_SCALE: f64 = 0.9;
        let target_id =
            &routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let notes_val = if let Some(first) = args.first() {
            self.eval_expression(first, env)
        } else if let Some(n) = named_args.and_then(|n| n.get("notes").or_else(|| n.get("phrase")))
        {
            self.eval_expression(n, env)
        } else {
            RuntimeValue::Array(vec![])
        };
        let raw_step = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else if let Some(s) = named_args.and_then(|n| n.get("step").or_else(|| n.get("div"))) {
            self.eval_expression(s, env).as_f64()
        } else {
            0.25
        };
        let duration_beats =
            if let Some(d) = named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration"))) {
                self.eval_expression(d, env).as_f64()
            } else {
                4.0
            };

        if let RuntimeValue::Array(arr) = notes_val {
            let step_dur = raw_step / self.current_time_scale;
            let mut cur_time = self.current_loop_offset;
            for item in arr {
                match item {
                    RuntimeValue::Number(m) => {
                        self.push_phrase_note_event(
                            target_id,
                            cur_time,
                            m,
                            step_dur * DEFAULT_STEP_GATE,
                            velocity,
                        );
                        cur_time += step_dur;
                    }
                    RuntimeValue::Str(s) => {
                        let clean = s.trim().to_ascii_lowercase();
                        if clean == "_" || clean == "rest" {
                            cur_time += step_dur;
                        } else if let Some(n) = parse_note(&clean) {
                            self.push_phrase_note_event(
                                target_id,
                                cur_time,
                                n.midi,
                                step_dur * DEFAULT_STEP_GATE,
                                velocity,
                            );
                            cur_time += step_dur;
                        }
                    }
                    RuntimeValue::Array(pair) => {
                        let m = match pair.first() {
                            Some(RuntimeValue::Number(num)) => *num,
                            Some(RuntimeValue::Str(s)) => parse_note(s).map_or(60.0, |n| n.midi),
                            _ => 60.0,
                        };
                        let dur = pair.get(1).map_or(step_dur, RuntimeValue::as_f64);
                        let vel = pair.get(2).map_or(velocity, RuntimeValue::as_f64);
                        self.push_phrase_note_event(
                            target_id,
                            cur_time,
                            m,
                            dur * PAIR_GATE_SCALE,
                            vel,
                        );
                        cur_time += dur;
                    }
                    _ => {}
                }
            }
            self.current_loop_duration = self
                .current_loop_duration
                .max(cur_time.max(self.current_loop_offset + duration_beats));
            return Some(RuntimeValue::NodeRef(target_id.clone()));
        }
        None
    }

    #[must_use]
    pub fn compute_step_durs(
        &self,
        arr: &[RuntimeValue],
        default_step_dur: f64,
    ) -> (alloc::vec::Vec<f64>, f64) {
        let durs: alloc::vec::Vec<f64> = arr
            .iter()
            .map(|it| {
                super::theory_melody::pattern_transforms::item_step_duration_beats(
                    it,
                    default_step_dur,
                    self.current_time_scale,
                )
            })
            .collect();
        let total: f64 = durs.iter().sum();
        (durs, total)
    }

    #[must_use]
    fn parse_custom_scale_semitones(&self) -> Option<alloc::vec::Vec<f64>> {
        let rest = self
            .scale
            .strip_prefix(crate::evaluator::routing_graph::CUSTOM_SCALE_PREFIX)?;
        let mut intervals = alloc::vec::Vec::new();
        for tok in rest.split(',') {
            match tok.trim().parse::<f64>() {
                Ok(n) if n.is_finite() => intervals.push(n),
                Ok(_) => return None,
                Err(err) => {
                    tracing::debug!(token = tok, error = %err, "Invalid custom scale interval");
                    return None;
                }
            }
        }
        (!intervals.is_empty()).then_some(intervals)
    }

    #[must_use]
    fn resolve_custom_degree_str(raw: &str, root_midi: f64, intervals: &[f64]) -> Option<f64> {
        const SEMITONES_PER_OCTAVE: f64 = 12.0;
        let trimmed = raw.trim();
        let (accidental, rest) = if let Some(s) = trimmed.strip_prefix('b') {
            (-1.0, s)
        } else if let Some(s) = trimmed.strip_prefix('#') {
            (1.0, s)
        } else {
            (0.0, trimmed)
        };
        let deg_num = match rest.parse::<usize>() {
            Ok(n) if n > 0 => n,
            Ok(_) => return None,
            Err(err) => {
                tracing::trace!(degree = raw, error = %err, "Non-numeric custom scale degree");
                return None;
            }
        };
        let deg_0 = deg_num - 1;
        let scale_len = intervals.len().max(1);
        let octave = deg_0 / scale_len;
        let idx = deg_0 % scale_len;
        let semitones = intervals.get(idx).copied().unwrap_or(0.0) + accidental;
        Some(root_midi + (octave as f64) * SEMITONES_PER_OCTAVE + semitones)
    }

    #[must_use]
    fn resolve_custom_degree_item(
        item: RuntimeValue,
        root_midi: f64,
        intervals: &[f64],
    ) -> RuntimeValue {
        match item {
            RuntimeValue::Number(n) if n >= 1.0 && n.fract() == 0.0 => {
                let deg_str = alloc::format!("{}", n as usize);
                Self::resolve_custom_degree_str(&deg_str, root_midi, intervals)
                    .map_or(RuntimeValue::Number(n), RuntimeValue::Number)
            }
            RuntimeValue::Str(ref s) => Self::resolve_custom_degree_str(s, root_midi, intervals)
                .map_or(item, RuntimeValue::Number),
            RuntimeValue::SliceTransform {
                index,
                duration,
                velocity: vel_opt,
                ..
            } => {
                let deg_str = alloc::format!("{index}");
                let base = Self::resolve_custom_degree_str(&deg_str, root_midi, intervals)
                    .map_or(RuntimeValue::Number(index as f64), RuntimeValue::Number);
                let mut params = HashMap::new();
                if let Some(d) = duration {
                    params.insert("duration".to_string(), RuntimeValue::Number(d));
                    params.insert(
                        crate::parser::patterns::PARAM_STEP_SPAN.to_string(),
                        RuntimeValue::Number(d),
                    );
                }
                if let Some(v) = vel_opt {
                    params.insert("velocity".to_string(), RuntimeValue::Number(v));
                }
                if params.is_empty() {
                    base
                } else {
                    RuntimeValue::ParamLocked {
                        base: alloc::boxed::Box::new(base),
                        params,
                    }
                }
            }
            RuntimeValue::ParamLocked { base, params } => RuntimeValue::ParamLocked {
                base: alloc::boxed::Box::new(Self::resolve_custom_degree_item(
                    *base, root_midi, intervals,
                )),
                params,
            },
            RuntimeValue::Array(items) => RuntimeValue::Array(
                items
                    .into_iter()
                    .map(|el| Self::resolve_custom_degree_item(el, root_midi, intervals))
                    .collect(),
            ),
            RuntimeValue::Stochastic {
                options,
                weights,
                probability,
            } => RuntimeValue::Stochastic {
                options: options
                    .into_iter()
                    .map(|el| Self::resolve_custom_degree_item(el, root_midi, intervals))
                    .collect(),
                weights,
                probability,
            },
            other => other,
        }
    }

    #[must_use]
    pub(crate) fn resolve_degree_step_item(&self, item: RuntimeValue) -> RuntimeValue {
        if let Some(custom_intervals) = self.parse_custom_scale_semitones() {
            let root_midi = parse_note(&self.root).map_or(60.0, |n| n.midi);
            return Self::resolve_custom_degree_item(item, root_midi, &custom_intervals);
        }
        match item {
            RuntimeValue::SliceTransform {
                index,
                duration,
                velocity: vel_opt,
                ..
            } => {
                let base = super::theory_melody::resolve_degree_item(
                    RuntimeValue::Number(index as f64),
                    &self.root,
                    &self.scale,
                );
                let mut params = HashMap::new();
                if let Some(d) = duration {
                    params.insert("duration".to_string(), RuntimeValue::Number(d));
                    params.insert(
                        crate::parser::patterns::PARAM_STEP_SPAN.to_string(),
                        RuntimeValue::Number(d),
                    );
                }
                if let Some(v) = vel_opt {
                    params.insert("velocity".to_string(), RuntimeValue::Number(v));
                }
                if params.is_empty() {
                    base
                } else {
                    RuntimeValue::ParamLocked {
                        base: alloc::boxed::Box::new(base),
                        params,
                    }
                }
            }
            other => super::theory_melody::resolve_degree_item(other, &self.root, &self.scale),
        }
    }

    pub fn silence_target_in_window(&mut self, target_id: &str, win_start: f64, win_end: f64) {
        const WIN_EPS: f64 = 1.0e-6;
        const MIN_CLAMPED_DUR: f64 = 0.01;
        let root_gen =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        self.events.retain_mut(|ev| {
            let is_target = ev.target_id == target_id || ev.target_id == root_gen;
            let is_note = ev.event_type == EVENT_NOTE_ON || ev.event_type == "play_chord";
            if !is_target || !is_note {
                return true;
            }
            if ev.time_in_beats >= win_start - WIN_EPS && ev.time_in_beats < win_end - WIN_EPS {
                return false;
            }
            if ev.time_in_beats < win_start - WIN_EPS
                && let Some(dur_val) = ev.params.get_mut(PARAM_DURATION_BEATS)
                && let Some(dur) = dur_val.as_f64()
                && ev.time_in_beats + dur > win_start
            {
                let clamped = (win_start - ev.time_in_beats).max(MIN_CLAMPED_DUR);
                *dur_val = serde_json::json!(clamped);
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::compile;

    #[test]
    fn test_step_scheduler_handles_accents_ghosts_and_glides() {
        let res = compile(
            "hat = Drum(#hat_closed)\nacid = Synth()\n#main 1bar {\n    hat [X:4 o:4 _:4 x:4]\n    acid [F1->Gb1:4 _:4 C2:4 _:4]\n}",
        );
        let g = res.graph.expect("compiled graph");
        assert_eq!(g.events.iter().filter(|e| e.target_id == "hat").count(), 3);
        assert!(g.events.iter().filter(|e| e.target_id == "acid").count() >= 2);
    }
}
