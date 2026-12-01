//! Melodic, chord, arpeggiator, bassline, and step-sequencer method evaluation.

use super::{
    EVENT_NOTE_ON, Environment, Evaluator, Expression, HashMap, PARAM_DURATION_BEATS, PARAM_NOTE,
    PARAM_VELOCITY, RuntimeValue, ScheduledEvent, ToString, Vec, parse_musical_division,
    rhythm_macros, routing_graph, theory_melody,
};
use crate::{
    evaluator::velocity_overshoot::PatternKind,
    parser::patterns::{
        DEFAULT_SIXTEENTH_STEP_BEATS, PARAM_RELATIVE_STEP, StepLengthSpec, runtime_step_length_spec,
    },
};

const LEGACY_MELODY_DEFAULT_STEP_BEATS: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChordCycleMode {
    FillWindow,
    SingleCycleForTopLevelTiling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MelodyGridOrigin {
    LegacyMelodyMethod,
    PlayPattern,
}

impl MelodyGridOrigin {
    #[must_use]
    const fn default_step_beats(self) -> f64 {
        match self {
            Self::LegacyMelodyMethod => LEGACY_MELODY_DEFAULT_STEP_BEATS,
            Self::PlayPattern => DEFAULT_SIXTEENTH_STEP_BEATS,
        }
    }
}

#[must_use]
fn contains_relative_step(val: &RuntimeValue) -> bool {
    match val {
        RuntimeValue::RelativeStep { .. } => true,
        RuntimeValue::Array(items) => items.iter().any(contains_relative_step),
        RuntimeValue::ParamLocked { base, params } => {
            params.contains_key(PARAM_RELATIVE_STEP) || contains_relative_step(base)
        }
        RuntimeValue::Stochastic { options, .. } => options.iter().any(contains_relative_step),
        _ => false,
    }
}

impl Evaluator {
    /// Extracts a scalar gate override or a cycling per-step gates array from `gate:` / `gates:`.
    pub(crate) fn resolve_step_gates(
        &mut self,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> (Option<f64>, Option<Vec<f64>>) {
        if let Some(g_expr) = named_args.and_then(|n| {
            n.get("gates")
                .or_else(|| n.get("gate"))
                .or_else(|| n.get("legato"))
        }) {
            let v = self.eval_expression(g_expr, env);
            match v {
                RuntimeValue::Array(arr) => {
                    let vec: Vec<f64> = arr.iter().map(|x| x.as_f64().clamp(0.02, 4.0)).collect();
                    (None, if vec.is_empty() { None } else { Some(vec) })
                }
                RuntimeValue::Bool(b) => (Some(if b { 1.05 } else { 0.45 }), None),
                _ => (Some(v.as_f64().clamp(0.02, 4.0)), None),
            }
        } else {
            (None, None)
        }
    }

    /// Extracts a cycling per-step velocity contour array from `vels:` / `velocities:` / `accents:`
    /// (or `vel:` when supplied as an array).
    pub(crate) fn resolve_step_velocities(
        &mut self,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<Vec<f64>> {
        let expr = named_args.and_then(|n| {
            n.get("vels")
                .or_else(|| n.get("velocities"))
                .or_else(|| n.get("accents"))
                .or_else(|| n.get("vel"))
                .or_else(|| n.get("velocity"))
        })?;
        let v = self.eval_expression(expr, env);
        match v {
            RuntimeValue::Array(arr) if !arr.is_empty() => {
                Some(arr.iter().map(|x| x.as_f64().clamp(0.01, 1.5)).collect())
            }
            _ => None,
        }
    }

    /// Extracts per-step filter cutoff frequency locks from `cutoff:` / `cutoffs:` / `lpf:` / `filter:`.
    pub(crate) fn resolve_step_cutoffs(
        &mut self,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<Vec<f64>> {
        let expr = named_args.and_then(|n| {
            n.get("cutoffs")
                .or_else(|| n.get("cutoff"))
                .or_else(|| n.get("lpf"))
                .or_else(|| n.get("filter"))
        })?;
        let v = self.eval_expression(expr, env);
        match v {
            RuntimeValue::Array(arr) if !arr.is_empty() => Some(
                arr.iter()
                    .map(|x| x.as_f64().clamp(20.0, 20000.0))
                    .collect(),
            ),
            RuntimeValue::Number(hz) if hz >= 20.0 => Some(alloc::vec![hz.clamp(20.0, 20000.0)]),
            _ => None,
        }
    }

    fn apply_named_humanize(
        &mut self,
        target_id: &str,
        events_start_idx: usize,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) {
        if named_args.is_some_and(|n| {
            n.contains_key("humanize") || n.contains_key("timing") || n.contains_key("jitter")
        }) {
            let (timing_beats, vel_spread) = self.parse_humanize_args(&[], named_args, env);
            if events_start_idx < self.events.len() {
                theory_melody::humanize_scheduled_events_with_floor(
                    target_id,
                    timing_beats,
                    vel_spread,
                    self.bpm,
                    self.current_loop_offset,
                    &mut self.events[events_start_idx..],
                );
            }
        }
    }

    pub(crate) fn eval_seq_chords(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        self.eval_seq_chords_with_mode(
            target_id,
            velocity,
            args,
            named_args,
            ChordCycleMode::FillWindow,
            env,
        )
    }

    fn eval_seq_chords_with_mode(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        cycle_mode: ChordCycleMode,
        env: &mut Environment,
    ) -> RuntimeValue {
        let mut repeat_override = named_args
            .and_then(|n| {
                n.get("repeat")
                    .or_else(|| n.get("rep"))
                    .or_else(|| n.get("count"))
                    .or_else(|| n.get("times"))
            })
            .map(|r| self.eval_expression(r, env).as_f64().max(1.0) as usize);

        let has_explicit_dur = named_args.is_some_and(|n| {
            n.contains_key("dur")
                || n.contains_key("duration")
                || n.contains_key("len")
                || n.contains_key("length")
        });
        if cycle_mode == ChordCycleMode::SingleCycleForTopLevelTiling
            && repeat_override.is_none()
            && !has_explicit_dur
            && self.current_section_duration.is_none()
        {
            repeat_override = Some(1);
        }

        let repeat_mult = repeat_override.unwrap_or(1) as f64;

        let mut chords_arr = if let Some(first) = args.first() {
            let v = self.eval_expression(first, env);
            match v {
                RuntimeValue::Array(arr) => arr,
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };

        let duration_beats = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64() * repeat_mult
        } else if let Some(sec_dur) = self.current_section_duration {
            sec_dur
        } else if cycle_mode == ChordCycleMode::SingleCycleForTopLevelTiling {
            let has_rest_step = chords_arr.iter().any(|it| match it {
                RuntimeValue::Number(n) => *n == 0.0 && n.is_sign_negative(),
                RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                    matches!(s.trim(), "_" | "." | "~" | "-")
                }
                _ => false,
            });
            let bar_beats = self.beats_per_bar.max(1.0);
            if has_rest_step {
                bar_beats
            } else {
                4.0 * bar_beats
            }
        } else {
            32.0 * repeat_mult
        };
        if let Some(strum_expr) =
            named_args.and_then(|n| n.get("strum").or_else(|| n.get("spread")))
        {
            let spread_beats = self.eval_timing_expr_to_beats(strum_expr, env).max(0.0);
            chords_arr = chords_arr
                .into_iter()
                .map(|item| match item {
                    RuntimeValue::ParamLocked { base, mut params } => {
                        params.insert("strum".to_string(), RuntimeValue::Number(spread_beats));
                        RuntimeValue::ParamLocked { base, params }
                    }
                    other => {
                        let mut p = HashMap::new();
                        p.insert("strum".to_string(), RuntimeValue::Number(spread_beats));
                        RuntimeValue::ParamLocked {
                            base: alloc::boxed::Box::new(other),
                            params: p,
                        }
                    }
                })
                .collect();
        }
        self.warn_if_glyphs_on_melodic(target_id, &chords_arr);

        let raw_step = named_args
            .and_then(|n| {
                n.get("step")
                    .or_else(|| n.get("rate"))
                    .or_else(|| n.get("div"))
            })
            .map(|s| self.eval_expression(s, env).as_f64())
            .or_else(|| args.get(1).map(|s| self.eval_expression(s, env).as_f64()));

        let (gate, gates_arr) = self.resolve_step_gates(named_args, env);
        let vels_arr = self.resolve_step_velocities(named_args, env);
        let groove = self.resolve_effective_groove(named_args, env);

        let swing = self.resolve_effective_swing_opt(named_args, env);

        let humanize = named_args
            .and_then(|n| n.get("humanize"))
            .map_or(0.0, |h| self.eval_expression(h, env).as_f64());

        let chords_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        self.check_melodic_velocities(
            PatternKind::Chords,
            &chords_arr,
            velocity,
            vels_arr.as_deref(),
        );
        let mut scheduled_end = self.current_loop_offset;
        theory_melody::schedule_chords(
            &chords_target,
            &chords_arr,
            &self.root,
            &self.scale,
            theory_melody::ChordParams {
                raw_step,
                gate,
                gates: gates_arr.as_deref(),
                vels: vels_arr.as_deref(),
                groove: groove.as_deref(),
                swing,
                humanize,
                duration_beats,
                velocity,
                repeat_override,
                loop_offset: self.current_loop_offset,
                time_scale: self.current_time_scale,
            },
            theory_melody::RenderSink {
                rng: &mut self.rng,
                events: &mut self.events,
                max_duration: &mut scheduled_end,
            },
        );
        self.current_loop_duration = self.current_loop_duration.max(scheduled_end);
        if cycle_mode == ChordCycleMode::SingleCycleForTopLevelTiling {
            let cycle_span = scheduled_end - self.current_loop_offset;
            if cycle_span > 1.0e-6 {
                self.last_top_level_chord_cycle_dur = Some(cycle_span);
            }
        }
        RuntimeValue::Bool(true)
    }

    pub(crate) fn eval_step_duration_beats(
        &mut self,
        s_expr: &Expression,
        env: &mut Environment,
    ) -> f64 {
        let val = self.eval_expression(s_expr, env).as_f64();
        let has_explicit_beat_unit = match s_expr {
            Expression::MemberAccess { property, .. } => {
                matches!(
                    property.to_ascii_lowercase().as_str(),
                    "beat" | "beats" | "bt"
                )
            }
            Expression::NumberLiteral {
                unit: Some(unit), ..
            } => matches!(unit.to_ascii_lowercase().as_str(), "beat" | "beats" | "bt"),
            _ => false,
        };
        if has_explicit_beat_unit {
            val.max(0.01)
        } else {
            parse_musical_division(val)
        }
    }

    pub(crate) fn eval_seq_melody(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        self.eval_seq_melody_with_origin(
            target_id,
            velocity,
            args,
            named_args,
            MelodyGridOrigin::LegacyMelodyMethod,
            env,
        )
    }

    fn eval_seq_melody_with_origin(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        origin: MelodyGridOrigin,
        env: &mut Environment,
    ) -> RuntimeValue {
        let step_dur = if let Some(s_expr) = named_args.and_then(|n| n.get("step")) {
            self.eval_step_duration_beats(s_expr, env)
        } else if let Some(second) = args.get(1) {
            self.eval_step_duration_beats(second, env)
        } else {
            origin.default_step_beats()
        };

        let raw_notes_arr = if let Some(first) = args.first() {
            let v = self.eval_seq_pattern_expr(first, env);
            match v {
                RuntimeValue::Array(arr) => arr,
                RuntimeValue::Pattern(rhythm) => rhythm
                    .into_iter()
                    .map(|hit| {
                        if hit {
                            RuntimeValue::Str("x".to_string())
                        } else {
                            RuntimeValue::Str("_".to_string())
                        }
                    })
                    .collect(),
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        self.warn_if_glyphs_on_melodic(target_id, &raw_notes_arr);

        let repeat_count = named_args
            .and_then(|n| {
                n.get("repeat")
                    .or_else(|| n.get("rep"))
                    .or_else(|| n.get("count"))
                    .or_else(|| n.get("times"))
            })
            .map_or(1.0, |e| self.eval_expression(e, env).as_f64().max(1.0));

        let explicit_dur = named_args
            .and_then(|n| {
                n.get("dur")
                    .or_else(|| n.get("duration"))
                    .or_else(|| n.get("len"))
                    .or_else(|| n.get("length"))
            })
            .map(|dur_expr| self.eval_expression(dur_expr, env).as_f64());

        let poly_step_dur = raw_notes_arr.first().and_then(|it| match it {
            RuntimeValue::ParamLocked { params, .. } => {
                params.get("step_dur").map(RuntimeValue::as_f64)
            }
            _ => None,
        });
        let eff_grid_step = poly_step_dur.unwrap_or(step_dur) / self.current_time_scale;
        let (_, natural_phrase_dur) = self.compute_step_durs(&raw_notes_arr, eff_grid_step);

        let duration_beats = if let Some(dur_value) = explicit_dur {
            dur_value * repeat_count
        } else if let Some(sec_dur) = self.current_section_duration {
            sec_dur
        } else {
            match origin {
                MelodyGridOrigin::PlayPattern => natural_phrase_dur * repeat_count,
                MelodyGridOrigin::LegacyMelodyMethod => {
                    (natural_phrase_dur * repeat_count).max(self.beats_per_bar)
                }
            }
        };

        // Cleanup (g): when a total `dur:` is supplied but no per-step size (`step:` or the
        // second positional argument), spread the notes evenly across `dur` using step units.
        let has_explicit_step =
            named_args.and_then(|n| n.get("step")).is_some() || args.get(1).is_some();
        let step_override = if has_explicit_step {
            Some(step_dur)
        } else {
            match explicit_dur {
                Some(dur_value) if !raw_notes_arr.is_empty() => {
                    let total_step_units: f64 = raw_notes_arr
                        .iter()
                        .map(|it| match runtime_step_length_spec(it) {
                            StepLengthSpec::Steps(s) => s,
                            StepLengthSpec::Beats(_) => 1.0,
                        })
                        .sum::<f64>()
                        .max(1.0);
                    Some(dur_value / total_step_units)
                }
                _ => Some(step_dur),
            }
        };

        let swing = self.resolve_effective_swing_opt(named_args, env);
        let groove = self.resolve_effective_groove(named_args, env);
        let (scalar_gate, gates_arr) = self.resolve_step_gates(named_args, env);
        let vels_arr = self.resolve_step_velocities(named_args, env);
        let cutoffs_arr = self.resolve_step_cutoffs(named_args, env);

        let notes_arr = if cutoffs_arr.is_some() {
            theory_melody::apply_step_articulation(
                &raw_notes_arr,
                None,
                None,
                cutoffs_arr.as_deref(),
            )
        } else {
            raw_notes_arr
        };

        let humanize = if let Some(h_expr) =
            named_args.and_then(|n| n.get("humanize").or_else(|| n.get("human")))
        {
            self.eval_expression(h_expr, env).as_f64()
        } else {
            0.0
        };

        let times_arr = if let Some(t_expr) = named_args.and_then(|n| n.get("times")) {
            let v = self.eval_expression(t_expr, env);
            match v {
                RuntimeValue::Array(arr) => {
                    Some(arr.iter().map(RuntimeValue::as_f64).collect::<Vec<f64>>())
                }
                _ => None,
            }
        } else {
            None
        };

        let root_gen =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let root = self.root.clone();
        let scale = self.scale.clone();
        self.check_melodic_velocities(
            PatternKind::Melody,
            &notes_arr,
            velocity,
            vels_arr.as_deref(),
        );
        theory_melody::schedule_melody(
            &root_gen,
            &notes_arr,
            theory_melody::MelodyParams {
                raw_step: step_dur,
                step_override,
                default_gate: scalar_gate.unwrap_or(crate::evaluator::constants::DEFAULT_NOTE_GATE),
                swing,
                humanize,
                duration_beats,
                velocity,
                velocity_explicit: self.call_velocity_explicit,
                loop_offset: self.current_loop_offset,
                time_scale: self.current_time_scale,
            },
            theory_melody::Feel {
                swing,
                humanize,
                times: times_arr.as_deref(),
                groove: groove.as_deref(),
                gates: gates_arr.as_deref(),
                vels: vels_arr.as_deref(),
            },
            &root,
            &scale,
            theory_melody::RenderSink {
                rng: &mut self.rng,
                events: &mut self.events,
                max_duration: &mut self.current_loop_duration,
            },
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_seq_degrees(
        &mut self,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let step_dur = if let Some(s_expr) = named_args.and_then(|n| n.get("step")) {
            self.eval_step_duration_beats(s_expr, env)
        } else if let Some(second) = args.get(1) {
            self.eval_step_duration_beats(second, env)
        } else {
            crate::evaluator::values::parse_musical_division(0.125)
        };

        let degrees_arr = if let Some(first) = args.first() {
            let v = self.eval_seq_pattern_expr(first, env);
            match v {
                RuntimeValue::Array(arr) => arr,
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        self.warn_if_glyphs_on_melodic(target_id, &degrees_arr);

        let repeat_count = named_args
            .and_then(|n| {
                n.get("repeat")
                    .or_else(|| n.get("rep"))
                    .or_else(|| n.get("count"))
                    .or_else(|| n.get("times"))
            })
            .map_or(1.0, |e| self.eval_expression(e, env).as_f64().max(1.0));

        let explicit_dur = named_args
            .and_then(|n| {
                n.get("dur")
                    .or_else(|| n.get("duration"))
                    .or_else(|| n.get("len"))
                    .or_else(|| n.get("length"))
            })
            .map(|dur_expr| self.eval_expression(dur_expr, env).as_f64());

        let raw_notes_arr: Vec<RuntimeValue> = degrees_arr
            .into_iter()
            .map(|item| self.resolve_degree_step_item(item))
            .collect();
        let poly_step_dur = raw_notes_arr.first().and_then(|it| match it {
            RuntimeValue::ParamLocked { params, .. } => {
                params.get("step_dur").map(RuntimeValue::as_f64)
            }
            _ => None,
        });
        let eff_grid_step = poly_step_dur.unwrap_or(step_dur) / self.current_time_scale;
        let (_, natural_phrase_dur) = self.compute_step_durs(&raw_notes_arr, eff_grid_step);

        let duration_beats = if let Some(dur_value) = explicit_dur {
            dur_value * repeat_count
        } else if let Some(sec_dur) = self.current_section_duration {
            sec_dur
        } else {
            (natural_phrase_dur * repeat_count).max(self.beats_per_bar)
        };

        // Cleanup (g): auto-spread degrees across a total `dur:` when no explicit per-step
        // size (`step:` or the second positional argument) is given.
        let has_explicit_step =
            named_args.and_then(|n| n.get("step")).is_some() || args.get(1).is_some();
        let step_override = if has_explicit_step {
            Some(step_dur)
        } else {
            match explicit_dur {
                Some(dur_value) if !raw_notes_arr.is_empty() => {
                    let total_step_units: f64 = raw_notes_arr
                        .iter()
                        .map(|it| match runtime_step_length_spec(it) {
                            StepLengthSpec::Steps(s) => s,
                            StepLengthSpec::Beats(_) => 1.0,
                        })
                        .sum::<f64>()
                        .max(1.0);
                    Some(dur_value / total_step_units)
                }
                _ => Some(step_dur),
            }
        };

        let swing = self.resolve_effective_swing_opt(named_args, env);
        let groove = self.resolve_effective_groove(named_args, env);
        let (scalar_gate, gates_arr) = self.resolve_step_gates(named_args, env);
        let vels_arr = self.resolve_step_velocities(named_args, env);
        let cutoffs_arr = self.resolve_step_cutoffs(named_args, env);

        let humanize = if let Some(h_expr) =
            named_args.and_then(|n| n.get("humanize").or_else(|| n.get("human")))
        {
            self.eval_expression(h_expr, env).as_f64()
        } else {
            0.0
        };

        let notes_arr = if cutoffs_arr.is_some() {
            theory_melody::apply_step_articulation(
                &raw_notes_arr,
                None,
                None,
                cutoffs_arr.as_deref(),
            )
        } else {
            raw_notes_arr
        };

        let root_gen =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let root = self.root.clone();
        let scale = self.scale.clone();

        self.check_melodic_velocities(
            PatternKind::Degrees,
            &notes_arr,
            velocity,
            vels_arr.as_deref(),
        );
        theory_melody::schedule_melody(
            &root_gen,
            &notes_arr,
            theory_melody::MelodyParams {
                raw_step: step_dur,
                step_override,
                default_gate: scalar_gate.unwrap_or(crate::evaluator::constants::DEFAULT_NOTE_GATE),
                swing,
                humanize,
                duration_beats,
                velocity,
                velocity_explicit: self.call_velocity_explicit,
                loop_offset: self.current_loop_offset,
                time_scale: self.current_time_scale,
            },
            theory_melody::Feel {
                swing,
                humanize,
                times: None,
                groove: groove.as_deref(),
                gates: gates_arr.as_deref(),
                vels: vels_arr.as_deref(),
            },
            &root,
            &scale,
            theory_melody::RenderSink {
                rng: &mut self.rng,
                events: &mut self.events,
                max_duration: &mut self.current_loop_duration,
            },
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_seq_play(
        &mut self,
        method_lower: &str,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        // Resolve chain tail to root generator (e.g. drum_0_tape_1 -> kick)
        let play_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let target_id = play_target.as_str();

        // Support two-argument `drums.pattern(#voice, pattern)` on drum targets.
        if args.len() >= 2
            && self.is_drum_target(target_id)
            && let RuntimeValue::Str(ref s) | RuntimeValue::NodeRef(ref s) =
                self.eval_expression(&args[0], env)
            && let Some(voice_note) = crate::theory::drum_voice_note(s)
        {
            let prev = self.current_drum_voice_midi.replace(f64::from(voice_note));
            let res = self.eval_seq_play(
                method_lower,
                target_id,
                velocity,
                &args[1..],
                named_args,
                env,
            );
            self.current_drum_voice_midi = prev;
            return res;
        }

        let duration_beats = if let Some(bars_expr) = named_args.and_then(|n| n.get("bars")) {
            self.eval_expression(bars_expr, env).as_f64().max(0.25) * self.beats_per_bar
        } else if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(16.0)
        };

        if target_id == "harmony" {
            return self.eval_harmony_timeline(args, env);
        }
        if self
            .nodes
            .get(target_id)
            .is_some_and(|n| n.module_type == "VideoOut")
        {
            if let Some(first) = args.first() {
                let scene_val = self.eval_expression(first, env).as_str();
                if let Some(node) = self.nodes.get_mut(target_id) {
                    node.params
                        .insert("scene".to_string(), serde_json::json!(scene_val));
                }
            }
            return RuntimeValue::NodeRef(target_id.to_string());
        }
        if let Some((lyric_expr, parser_deferred)) = named_args.and_then(|n| {
            n.get(crate::parser::harmony_and_lyrics::DEFERRED_LYRIC_ARG_KEY)
                .map(|e| (e, true))
                .or_else(|| {
                    n.get(crate::parser::harmony_and_lyrics::LYRIC_ARG_KEY)
                        .map(|e| (e, false))
                })
        }) {
            return self.eval_voice_pattern_with_lyric_line(
                target_id,
                velocity,
                args,
                (lyric_expr, parser_deferred),
                duration_beats,
                env,
            );
        }

        let events_before_play = self.events.len();
        if let Some(first) = args.first() {
            self.check_progression_loops_in_section(target_id, first, named_args, env);
            if matches!(first, Expression::Identifier { name, .. } if name.as_str() == "harmony") {
                return self.schedule_track_from_harmony(target_id, velocity, duration_beats);
            }
            let val = self.eval_seq_pattern_expr(first, env);
            match val {
                RuntimeValue::Str(str_val) => {
                    let trimmed = str_val.trim();
                    let is_step_pattern = !trimmed.is_empty()
                        && trimmed.chars().all(|c| {
                            matches!(
                                c,
                                'x' | 'X'
                                    | 'o'
                                    | 'O'
                                    | '.'
                                    | '_'
                                    | '-'
                                    | '~'
                                    | '1'
                                    | '0'
                                    | '^'
                                    | ' '
                                    | '*'
                                    | '?'
                            )
                        });
                    if self.try_eval_audio_clip_play(
                        target_id,
                        trimmed,
                        duration_beats,
                        velocity,
                        named_args,
                        env,
                    ) {
                        return RuntimeValue::Bool(true);
                    }
                    let is_chord_sym = !is_step_pattern
                        && !trimmed.is_empty()
                        && crate::theory::parse_note(trimmed).is_none()
                        && crate::theory::is_chord_symbol(trimmed);
                    if is_chord_sym {
                        return self.eval_seq_chords(target_id, velocity, args, named_args, env);
                    }
                    // SPEC §0.2 D3: the quoted step-string is deprecated in favor of a bracket
                    // glyph-run (`[x..x]`). Warn once at the call site (mirrors D1/D2 and the
                    // §0.6 glyph enforcement); the pattern is still scheduled so audio is unchanged.
                    let loc = self.current_call_loc.clone();
                    self.push_deprecation_warning(
                        "quoted step-string is deprecated (SPEC §0.2 D3): use a bracket glyph-run \
                         like `[x..x]` (or `[x . x .]`) instead of a \"…\" string",
                        &loc,
                    );
                    let default_root_midi = self.resolve_target_default_midi(target_id);
                    let repeat_override = named_args
                        .and_then(|n| n.get("repeat"))
                        .map(|rep| self.eval_expression(rep, env).as_f64().max(1.0) as usize);
                    let stretch_mode = named_args.and_then(|n| n.get("stretch")).is_some();
                    rhythm_macros::schedule_step_pattern_string(
                        target_id,
                        &str_val,
                        rhythm_macros::StepPatternSpec {
                            default_root_midi,
                            duration_beats,
                            velocity,
                            repeat_override,
                            stretch_mode,
                            loop_offset: self.current_loop_offset,
                        },
                        &mut self.events,
                        &mut self.current_loop_duration,
                    );
                }
                RuntimeValue::ParamLocked { .. } => {
                    let single = alloc::vec![val];
                    self.eval_seq_play_array_pattern(
                        target_id,
                        &single,
                        velocity,
                        duration_beats,
                        named_args,
                        env,
                    );
                }
                RuntimeValue::Array(arr) => {
                    // SPEC §0.6/§0.8: `.play` is the universal pattern setter, so a relative-walk
                    // pattern (`[C3 +2 -1]`) must walk scale steps exactly like `.notes`/`.melody`
                    // instead of silently dropping the relative steps as inactive. Route these to
                    // the melody scheduler, which already resolves running relative offsets.
                    if arr.iter().any(contains_relative_step) {
                        let origin =
                            if matches!(method_lower, "play" | "step" | "steps" | "pattern") {
                                MelodyGridOrigin::PlayPattern
                            } else {
                                MelodyGridOrigin::LegacyMelodyMethod
                            };
                        return self.eval_seq_melody_with_origin(
                            target_id, velocity, args, named_args, origin, env,
                        );
                    }
                    if Self::is_chord_progression_array(&arr) {
                        let cycle_mode =
                            if method_lower == "play" && self.current_section_duration.is_none() {
                                ChordCycleMode::SingleCycleForTopLevelTiling
                            } else {
                                ChordCycleMode::FillWindow
                            };
                        return self.eval_seq_chords_with_mode(
                            target_id, velocity, args, named_args, cycle_mode, env,
                        );
                    }
                    // Universal `track [steps]` scale-degree auto-detection on melodic voices:
                    // e.g. `bass [1 _ 1 b3  4 _ 5 b7]` or mixed note+degree `[C4 2 3 4]`.
                    let is_scale_degree_item = |it: &RuntimeValue| -> Option<bool> {
                        let inner = match it {
                            RuntimeValue::ParamLocked { base, .. } => base.as_ref(),
                            other => other,
                        };
                        match inner {
                            RuntimeValue::Number(n) if *n == 0.0 => Some(false),
                            RuntimeValue::Number(n)
                                if *n >= 1.0 && *n <= 11.0 && n.fract() == 0.0 =>
                            {
                                Some(true)
                            }
                            RuntimeValue::SliceTransform { index, .. }
                                if (1..=11).contains(index) =>
                            {
                                Some(true)
                            }
                            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                                let t = s.trim();
                                if matches!(t, "." | "_" | "-" | "~" | "" | "rest") {
                                    Some(false)
                                } else if (t.starts_with('b') || t.starts_with('#'))
                                    && t[1..].parse::<usize>().is_ok_and(|d| (1..=14).contains(&d))
                                {
                                    Some(true)
                                } else if t.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                                    && crate::theory::parse_note(t).is_some()
                                {
                                    Some(false)
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        }
                    };
                    let effective_arr: Vec<RuntimeValue> = if !self.is_drum_target(target_id)
                        && !self.is_sampler_target(target_id)
                        && !crate::evaluator::expressions::is_note_velocity_tuple(&arr)
                        && arr.iter().any(|it| is_scale_degree_item(it) == Some(true))
                        && arr.iter().all(|it| is_scale_degree_item(it).is_some())
                    {
                        arr.into_iter()
                            .map(|it| {
                                if is_scale_degree_item(&it) == Some(true) {
                                    self.resolve_degree_step_item(it)
                                } else {
                                    it
                                }
                            })
                            .collect()
                    } else {
                        arr
                    };
                    if matches!(method_lower, "step" | "steps" | "play" | "pattern") {
                        self.eval_seq_play_array_pattern(
                            target_id,
                            &effective_arr,
                            velocity,
                            duration_beats,
                            named_args,
                            env,
                        );
                    } else if effective_arr
                        .iter()
                        .all(|item| matches!(item, RuntimeValue::Str(_)))
                    {
                        let repeat_override = named_args
                            .and_then(|n| n.get("repeat").or_else(|| n.get("rep")))
                            .map(|r| self.eval_expression(r, env).as_f64().max(1.0) as usize);

                        let raw_step = named_args
                            .and_then(|n| {
                                n.get("step")
                                    .or_else(|| n.get("rate"))
                                    .or_else(|| n.get("div"))
                            })
                            .map(|s| self.eval_expression(s, env).as_f64());

                        let (gate, gates_arr) = self.resolve_step_gates(named_args, env);
                        let vels_arr = self.resolve_step_velocities(named_args, env);
                        let groove = self.resolve_effective_groove(named_args, env);

                        let swing = self.resolve_effective_swing_opt(named_args, env);

                        let humanize = named_args
                            .and_then(|n| n.get("humanize"))
                            .map_or(0.0, |h| self.eval_expression(h, env).as_f64());

                        let inner_chords_target = routing_graph::find_root_generator(
                            target_id,
                            &self.nodes,
                            &self.connections,
                        );
                        theory_melody::schedule_chords(
                            &inner_chords_target,
                            &effective_arr,
                            &self.root,
                            &self.scale,
                            theory_melody::ChordParams {
                                raw_step,
                                gate,
                                gates: gates_arr.as_deref(),
                                vels: vels_arr.as_deref(),
                                groove: groove.as_deref(),
                                swing,
                                humanize,
                                duration_beats,
                                velocity,
                                repeat_override,
                                loop_offset: self.current_loop_offset,
                                time_scale: self.current_time_scale,
                            },
                            theory_melody::RenderSink {
                                rng: &mut self.rng,
                                events: &mut self.events,
                                max_duration: &mut self.current_loop_duration,
                            },
                        );
                    } else {
                        let mut chord_notes = Vec::new();
                        for item in effective_arr {
                            match item {
                                RuntimeValue::Number(n) => chord_notes.push(n),
                                RuntimeValue::Str(s) => {
                                    let resolved = crate::theory::resolve_chord_notes(
                                        &s,
                                        &self.root,
                                        &self.scale,
                                    );
                                    chord_notes.extend(resolved);
                                }
                                _ => {}
                            }
                        }

                        let mut params = HashMap::new();
                        params.insert("notes".to_string(), serde_json::json!(chord_notes));
                        params.insert(
                            PARAM_DURATION_BEATS.to_string(),
                            serde_json::json!(duration_beats),
                        );
                        params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(velocity));

                        let event_time = self.current_loop_offset;
                        self.events.push(ScheduledEvent {
                            time_in_beats: event_time,
                            target_id: target_id.to_string(),
                            event_type: "play_chord".to_string(),
                            params,
                            source_spans: alloc::vec::Vec::new(),
                        });
                        self.current_loop_duration =
                            self.current_loop_duration.max(event_time + duration_beats);
                    }
                }
                RuntimeValue::Number(note_midi) => {
                    let mut params = HashMap::new();
                    params.insert(PARAM_NOTE.to_string(), serde_json::json!(note_midi));
                    params.insert(
                        PARAM_DURATION_BEATS.to_string(),
                        serde_json::json!(duration_beats),
                    );
                    params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(velocity));

                    let event_time = self.current_loop_offset;
                    self.events.push(ScheduledEvent {
                        time_in_beats: event_time,
                        target_id: target_id.to_string(),
                        event_type: EVENT_NOTE_ON.to_string(),
                        params,
                        source_spans: alloc::vec::Vec::new(),
                    });
                    self.current_loop_duration =
                        self.current_loop_duration.max(event_time + duration_beats);
                }
                RuntimeValue::Pattern(rhythm) => {
                    let arr: Vec<RuntimeValue> = rhythm
                        .into_iter()
                        .map(|hit| {
                            if hit {
                                RuntimeValue::Str("x".to_string())
                            } else {
                                RuntimeValue::Str("_".to_string())
                            }
                        })
                        .collect();
                    self.eval_seq_play_array_pattern(
                        target_id,
                        &arr,
                        velocity,
                        duration_beats,
                        named_args,
                        env,
                    );
                }
                _ => {}
            }
        }
        self.apply_named_humanize(target_id, events_before_play, named_args, env);
        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + duration_beats);
        RuntimeValue::NodeRef(target_id.to_string())
    }
}
