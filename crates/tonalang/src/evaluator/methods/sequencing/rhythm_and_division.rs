//! Rhythm-macro, bassline-follow/walk, single-note, and beat-division sequencing handlers.

use super::{
    DEFAULT_VELOCITY, EVENT_NOTE_ON, Environment, Evaluator, Expression, HashMap,
    PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY, RuntimeValue, ScheduledEvent, ToString, Vec,
    parse_musical_division, parse_note, rhythm_macros, routing_graph, theory_melody, vec,
};

impl Evaluator {
    pub(crate) fn eval_seq_roll(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let roll_dur = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration
                .unwrap_or_else(|| self.beats_per_bar.max(4.0))
        };
        let step_dur = if let Some(first) = args.first() {
            let val = self.eval_expression(first, env).as_f64();
            if val >= 1.0 {
                let is_triplet = matches!(
                    first,
                    Expression::NumberLiteral { unit: Some(u), .. }
                        if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet")
                );
                (4.0 / val) * if is_triplet { 2.0 / 3.0 } else { 1.0 }
            } else {
                parse_musical_division(val)
            }
        } else {
            0.25
        } / self.current_time_scale;
        let hits = if let Some(h_expr) =
            named_args.and_then(|n| n.get("hits").or_else(|| n.get("count")))
        {
            self.eval_expression(h_expr, env).as_f64().max(1.0) as usize
        } else {
            (roll_dur / step_dur.max(0.001)).round().max(1.0) as usize
        };
        let accel = named_args
            .and_then(|n| n.get("accel").or_else(|| n.get("accelerando")))
            .is_some_and(|e| self.eval_expression(e, env).as_bool());

        let roll_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let roll_start_idx = self.events.len();
        rhythm_macros::schedule_snare_roll(
            &roll_target,
            rhythm_macros::RollSpec {
                hits,
                roll_dur,
                accel,
                velocity,
                loop_offset: self.current_loop_offset,
            },
            &mut self.events,
            &mut self.current_loop_duration,
        );
        if let Some(Expression::Sweep {
            from, to, curve, ..
        }) = named_args.and_then(|n| n.get("vel").or_else(|| n.get("velocity")))
        {
            let from_vel = self.eval_expression(from, env).as_f64();
            let to_vel = self.eval_expression(to, env).as_f64();
            let curve_str = curve
                .as_ref()
                .map(|c| self.eval_expression(c, env).as_str());
            theory_melody::ramp_velocity_scheduled_events(
                &roll_target,
                from_vel,
                to_vel,
                curve_str.as_deref(),
                &mut self.events[roll_start_idx..],
            );
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_seq_four(
        &mut self,
        target_id: &str,
        velocity: f64,
        _args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let duration_beats = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(32.0)
        };

        let floor_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let floor_start_idx = self.events.len();
        rhythm_macros::schedule_four_on_floor(
            &floor_target,
            duration_beats,
            velocity,
            self.current_loop_offset,
            self.current_time_scale,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        if named_args.is_some_and(|n| {
            n.contains_key("humanize") || n.contains_key("timing") || n.contains_key("jitter")
        }) {
            let (timing_beats, vel_spread) = self.parse_humanize_args(&[], named_args, env);
            if floor_start_idx < self.events.len() {
                theory_melody::humanize_scheduled_events_with_floor(
                    &floor_target,
                    timing_beats,
                    vel_spread,
                    self.bpm,
                    self.current_loop_offset,
                    &mut self.events[floor_start_idx..],
                );
            }
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_seq_offbeat(
        &mut self,
        target_id: &str,
        velocity: f64,
        _args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let duration_beats = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(32.0)
        };

        let offbeat_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        rhythm_macros::schedule_offbeats(
            &offbeat_target,
            duration_beats,
            velocity,
            self.current_loop_offset,
            self.current_time_scale,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_seq_follow(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let target_id =
            &routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        if matches!(
            args.first(),
            Some(Expression::Identifier { name, .. }) if name.as_str() == "harmony"
        ) && let Some(steps_expr) = args.get(1)
        {
            let duration_beats = if let Some(dur_expr) =
                named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
            {
                self.eval_expression(dur_expr, env).as_f64()
            } else {
                self.current_section_duration.unwrap_or(16.0)
            };
            return self.eval_follow_harmony(target_id, velocity, steps_expr, duration_beats, env);
        }
        let root_midi = if let Some(first) = args.first() {
            let v = self.eval_expression(first, env);
            match v {
                RuntimeValue::Number(m) => m,
                RuntimeValue::Str(s) => parse_note(&s).map_or(36.0, |n| n.midi),
                _ => 36.0,
            }
        } else {
            parse_note(&self.root).map_or(36.0, |n| n.midi)
        };
        let duration_beats = if let Some(dur_expr) =
            named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
        {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(32.0)
        };
        let step_dur = 0.25 / self.current_time_scale;
        let hit_count = (duration_beats / step_dur).round() as usize;
        for i in 0..hit_count {
            let event_time = self.current_loop_offset + (i as f64) * step_dur;
            let mut params = HashMap::new();
            params.insert(PARAM_NOTE.to_string(), serde_json::json!(root_midi));
            params.insert(
                PARAM_DURATION_BEATS.to_string(),
                serde_json::json!(step_dur * DEFAULT_VELOCITY),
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
            .max(self.current_loop_offset + duration_beats);
        RuntimeValue::NodeRef(target_id.clone())
    }

    pub(crate) fn eval_seq_walk(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let target_id =
            &routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let start_val = if let Some(first) = args.first() {
            let v = self.eval_expression(first, env);
            match v {
                RuntimeValue::Number(m) => m,
                RuntimeValue::Str(s) => parse_note(&s).map_or(48.0, |n| n.midi),
                _ => 48.0,
            }
        } else {
            parse_note(&self.root).map_or(48.0, |n| n.midi)
        };
        let step_size = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64() as i32
        } else {
            2
        };
        let duration_beats = if let Some(dur_expr) =
            named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
        {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(32.0)
        };
        let step_dur = 0.25 / self.current_time_scale;
        let hit_count = (duration_beats / step_dur).round() as usize;
        let scale_notes = crate::theory::get_scale_notes(&self.root, &self.scale, 2, 28);
        let mut current_idx = 0;
        let mut min_diff = 100_000.0_f64;
        for (idx, &m) in scale_notes.iter().enumerate() {
            let diff = (m - start_val).abs();
            if diff < min_diff {
                min_diff = diff;
                current_idx = idx;
            }
        }
        for i in 0..hit_count {
            let event_time = self.current_loop_offset + (i as f64) * step_dur;
            let note = scale_notes[current_idx];
            let mut params = HashMap::new();
            params.insert(PARAM_NOTE.to_string(), serde_json::json!(note));
            params.insert(
                PARAM_DURATION_BEATS.to_string(),
                serde_json::json!(step_dur * DEFAULT_VELOCITY),
            );
            params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(velocity));
            self.events.push(ScheduledEvent {
                time_in_beats: event_time,
                target_id: target_id.clone(),
                event_type: EVENT_NOTE_ON.to_string(),
                params,
                source_spans: alloc::vec::Vec::new(),
            });
            let delta = (self.rng.gen_range(0, 3) as i32 - 1) * step_size;
            let next_idx =
                (current_idx as i32 + delta).clamp(0, (scale_notes.len() - 1) as i32) as usize;
            current_idx = next_idx;
        }
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + duration_beats);
        RuntimeValue::NodeRef(target_id.clone())
    }

    pub(crate) fn eval_seq_backbeat(
        &mut self,
        method_lower: &str,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let duration_beats = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(32.0)
        };

        let mut beat_offsets = Vec::new();
        for arg in args {
            let v = self.eval_expression(arg, env);
            match v {
                RuntimeValue::Number(n) => beat_offsets.push(n),
                RuntimeValue::Array(arr) => {
                    for item in arr {
                        beat_offsets.push(item.as_f64());
                    }
                }
                _ => {}
            }
        }

        if beat_offsets.is_empty() {
            if method_lower == "backbeat" {
                beat_offsets = vec![2.0, 4.0];
            } else {
                beat_offsets = vec![1.0, 2.0, 3.0, 4.0];
            }
        }

        let hits_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        rhythm_macros::schedule_hits_on_beats(
            &hits_target,
            &beat_offsets,
            rhythm_macros::BeatsSpec {
                duration_beats,
                velocity,
                loop_offset: self.current_loop_offset,
                time_scale: self.current_time_scale,
            },
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_seq_single_note(
        &mut self,
        _method_lower: &str,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        _named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let target_id =
            &routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        // Check if this is a single-note call
        let is_single_note_call = if let Some(first) = args.first() {
            let v = self.eval_expression(first, env);
            matches!(v, RuntimeValue::Number(_))
                || matches!(v, RuntimeValue::Str(ref s) if parse_note(s).is_some())
        } else {
            false
        };
        if !is_single_note_call {
            return None;
        }
        let note_midi = if let Some(first) = args.first() {
            let v = self.eval_expression(first, env);
            match v {
                RuntimeValue::Number(m) => m,
                RuntimeValue::Str(s) => parse_note(&s).map_or(60.0, |n| n.midi),
                _ => 60.0,
            }
        } else {
            60.0
        };
        let (at_beat, dur_beats) = match (args.get(1), args.get(2)) {
            (Some(second), Some(third)) => (
                self.eval_expression(second, env).as_f64(),
                self.eval_expression(third, env).as_f64(),
            ),
            (Some(second), None) => (0.0, self.eval_expression(second, env).as_f64()),
            _ => (0.0, 1.0),
        };
        let event_time = self.current_loop_offset + at_beat;
        let mut params = HashMap::new();
        params.insert(PARAM_NOTE.to_string(), serde_json::json!(note_midi));
        params.insert(
            PARAM_DURATION_BEATS.to_string(),
            serde_json::json!(dur_beats),
        );
        params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(velocity));
        self.events.push(ScheduledEvent {
            time_in_beats: event_time,
            target_id: target_id.clone(),
            event_type: EVENT_NOTE_ON.to_string(),
            params,
            source_spans: alloc::vec::Vec::new(),
        });
        self.current_loop_duration = self.current_loop_duration.max(event_time + dur_beats);
        Some(RuntimeValue::NodeRef(target_id.clone()))
    }

    pub(crate) fn eval_seq_every_division(
        &mut self,
        method_lower: &str,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let raw_div = if matches!(method_lower, "16ths" | "sixteenths" | "16") {
            0.25
        } else if matches!(method_lower, "8ths" | "eighths" | "8") {
            0.5
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            0.25
        };

        let duration_beats = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(32.0)
        };

        let div_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        rhythm_macros::schedule_every_division(
            &div_target,
            rhythm_macros::DivisionSpec {
                raw_div,
                duration_beats,
                velocity,
                loop_offset: self.current_loop_offset,
                time_scale: self.current_time_scale,
            },
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::Bool(true)
    }
}
