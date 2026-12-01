//! Sequencing, arpeggiation, melodies, and chord playback methods for `Tona`.

use alloc::{string::ToString, vec, vec::Vec};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{
            DEFAULT_STEP_GATE, DEFAULT_VELOCITY, EVENT_NOTE_ON, LEGATO_GATE, MODULE_DRUM_MACHINE,
            MODULE_SAMPLER, PARAM_DURATION_BEATS, PARAM_FROM, PARAM_NOTE, PARAM_TO, PARAM_TYPE,
            PARAM_VELOCITY, SHORT_GATE, SLIDE_HANDOFF_FRACTION, SLIDE_PRIMARY_FRACTION,
            SLIDE_TAIL_FRACTION, SLIDE_TAIL_VELOCITY_SCALE, glyph_velocity,
        },
        rhythm_macros, routing_graph, theory_melody,
        values::{Environment, RuntimeValue, parse_musical_division},
    },
    theory::parse_note,
    types::{Expression, ScheduledEvent},
};

/// Timing and velocity context for placing a single sequenced step.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StepTiming {
    pub velocity: f64,
    pub step_dur: f64,
    pub rep_offset: f64,
    pub base_offset: f64,
}

impl Evaluator {
    /// True when `target_id`'s module is a percussion voice (drum machine or sampler). Accent/
    /// ghost glyphs (`X`/`x`/`o`) are only meaningful on such voices (SPEC §0.6), so this drives
    /// the glyph-context deprecation warning for melodic voices.
    pub(crate) fn is_drum_target(&self, target_id: &str) -> bool {
        let root_id =
            routing_graph::find_root_generator_ref(target_id, &self.nodes, &self.connections);
        let Some(node) = self
            .nodes
            .get(root_id)
            .or_else(|| self.nodes.get(target_id))
        else {
            return false;
        };
        let module_type = node.module_type.as_str();
        let canonical = crate::audio_engine_bridge::resolve_canonical_module_cow(module_type);
        if canonical.as_ref() == MODULE_DRUM_MACHINE
            || canonical.as_ref() == MODULE_SAMPLER
            || canonical.as_ref() == audio_engine::modules::names::MODULE_LOOPER
            || canonical.as_ref().eq_ignore_ascii_case("Noise")
        {
            return true;
        }
        if let Some(members) = node
            .params
            .get("bus_members")
            .and_then(serde_json::Value::as_array)
            && members
                .iter()
                .filter_map(serde_json::Value::as_str)
                .any(|m| m != target_id && m != root_id && self.is_drum_target(m))
        {
            return true;
        }
        module_type.eq_ignore_ascii_case("drum")
            || module_type.eq_ignore_ascii_case("drummachine")
            || module_type.eq_ignore_ascii_case("drum_machine")
            || module_type.eq_ignore_ascii_case("sampler")
            || module_type.eq_ignore_ascii_case("percussion")
            || module_type.contains("drum")
            || module_type.contains("Drum")
            || module_type.contains("sampler")
            || module_type.contains("Sampler")
            || module_type.contains("percussion")
            || module_type.contains("Percussion")
    }

    /// Emits a `SEVERITY_ERROR` diagnostic when drum hit glyphs (`X`/`x`/`o`) appear in a pattern
    /// on a melodic track (`SPEC.md` §5.1: on a melodic track only notes, chords and degrees are valid).
    pub(crate) fn warn_if_glyphs_on_melodic(&mut self, target_id: &str, arr: &[RuntimeValue]) {
        let root_id = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let track_exists = self.nodes.contains_key(&root_id) || self.nodes.contains_key(target_id);
        if track_exists
            && !self.is_drum_target(target_id)
            && arr
                .iter()
                .any(|it| matches!(it, RuntimeValue::Str(s) if glyph_velocity(s.trim()).is_some()))
        {
            let loc = self.current_call_loc.clone();
            self.diagnostics.push(crate::types::Diagnostic::new(
                "accent/ghost glyphs `X`/`x`/`o` are drum-only (SPEC.md §5.1): on a melodic voice use note names, chord symbols, or scale degrees",
                loc.line.max(1),
                loc.column.max(1),
                crate::types::constants::SEVERITY_ERROR,
            ));
        }
    }

    /// Emits a `SEVERITY_ERROR` diagnostic when an unrecognized identifier step token appears on a
    /// drum track (`SPEC.md` §5.1).
    pub(crate) fn validate_drum_step_tokens(&mut self, target_id: &str, arr: &[RuntimeValue]) {
        let root_id = routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let track_exists = self.nodes.contains_key(&root_id) || self.nodes.contains_key(target_id);
        if !track_exists || !self.is_drum_target(target_id) {
            return;
        }
        let is_sampler = self.is_sampler_target(&root_id) || self.is_sampler_target(target_id);
        let has_slices = self
            .nodes
            .get(&root_id)
            .or_else(|| self.nodes.get(target_id))
            .is_some_and(|n| n.params.contains_key("slice_count"));
        let allow_chords = is_sampler && !has_slices;
        for item in arr {
            self.check_drum_step_item_recursive(target_id, item, allow_chords);
        }
    }

    fn check_drum_step_item_recursive(
        &mut self,
        target_id: &str,
        item: &RuntimeValue,
        allow_chords: bool,
    ) {
        match item {
            RuntimeValue::Array(sub) => {
                for el in sub {
                    self.check_drum_step_item_recursive(target_id, el, allow_chords);
                }
            }
            RuntimeValue::ParamLocked { base, .. } => {
                self.check_drum_step_item_recursive(target_id, base, allow_chords);
            }
            RuntimeValue::Stochastic { options, .. } => {
                for opt in options {
                    self.check_drum_step_item_recursive(target_id, opt, allow_chords);
                }
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                let raw = s.trim();
                if !Self::is_valid_drum_step_str(raw, allow_chords) {
                    let loc = self.current_call_loc.clone();
                    self.diagnostics.push(crate::types::Diagnostic::new(
                        alloc::format!(
                            "Invalid step token '{raw}' on drum track '{target_id}' (SPEC.md §5.1)"
                        ),
                        loc.line.max(1),
                        loc.column.max(1),
                        crate::types::constants::SEVERITY_ERROR,
                    ));
                }
            }
            _ => {}
        }
    }

    #[must_use]
    fn is_valid_drum_step_str(raw: &str, allow_chords: bool) -> bool {
        if raw.is_empty()
            || glyph_velocity(raw).is_some()
            || parse_note(raw).is_some()
            || crate::theory::drum_voice_note(raw).is_some()
            || raw.parse::<f64>().is_ok()
        {
            return true;
        }
        let lower = raw.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "_" | "." | "~" | "-" | "|" | "rest" | "0" | "1" | "hit" | "true" | "false"
        ) {
            return true;
        }
        if allow_chords {
            let base_sym = raw.split('^').next().unwrap_or(raw);
            if crate::theory::is_chord_symbol(raw) || crate::theory::is_chord_symbol(base_sym) {
                return true;
            }
        }
        false
    }

    pub(crate) fn resolve_target_default_midi(&self, target_id: &str) -> f64 {
        if let Some(voice_midi) = self.current_drum_voice_midi
            && self.is_drum_target(target_id)
        {
            return voice_midi;
        }
        let root_id =
            routing_graph::find_root_generator_ref(target_id, &self.nodes, &self.connections);
        let drum_type_str = if let Some(node) = self
            .nodes
            .get(root_id)
            .or_else(|| self.nodes.get(target_id))
        {
            if node.module_type == "DrumMachine" || node.module_type == MODULE_DRUM_MACHINE {
                node.params
                    .get(PARAM_TYPE)
                    .and_then(|v| v.as_str())
                    .unwrap_or(root_id)
            } else {
                ""
            }
        } else {
            target_id
        };

        if let Some(note) = crate::theory::drum_voice_note(drum_type_str) {
            f64::from(note)
        } else if self.is_sampler_target(root_id) || self.is_sampler_target(target_id) {
            let has_slices = self
                .nodes
                .get(root_id)
                .or_else(|| self.nodes.get(target_id))
                .is_some_and(|n| n.params.contains_key("slice_count"));
            if has_slices {
                36.0
            } else {
                self.nodes
                    .get(root_id)
                    .or_else(|| self.nodes.get(target_id))
                    .and_then(|n| n.params.get("root_note"))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(60.0)
            }
        } else if self.is_drum_target(target_id) {
            36.0
        } else {
            parse_note(&self.root).map_or(60.0, |n| n.midi)
        }
    }

    /// Dispatch sequencing method calls to per-method handlers.
    pub(crate) fn eval_sequencing_methods(
        &mut self,
        method_lower: &str,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        match method_lower {
            "arp" => Some(self.eval_seq_arp(target_id, velocity, args, named_args, env)),
            "euclid" => Some(self.eval_seq_euclid(target_id, velocity, args, named_args, env)),
            "roll" | "snare_roll" | "build" => {
                Some(self.eval_seq_roll(target_id, velocity, args, named_args, env))
            }
            "four" | "4" | "four_on_the_floor" | "four_on_floor" => {
                Some(self.eval_seq_four(target_id, velocity, args, named_args, env))
            }
            "offbeat" | "offbeats" | "off" => {
                Some(self.eval_seq_offbeat(target_id, velocity, args, named_args, env))
            }
            "follow" | "drone" => {
                Some(self.eval_seq_follow(target_id, velocity, args, named_args, env))
            }
            "walk" => Some(self.eval_seq_walk(target_id, velocity, args, named_args, env)),
            "on" | "hits" | "hit" | "backbeat" => Some(self.eval_seq_backbeat(
                method_lower,
                target_id,
                velocity,
                args,
                named_args,
                env,
            )),
            "note" | "trigger" => {
                self.eval_seq_single_note(method_lower, target_id, velocity, args, named_args, env)
            }
            "every" | "repeat" | "16ths" | "sixteenths" | "16" | "8ths" | "eighths" | "8" => {
                Some(self.eval_seq_every_division(
                    method_lower,
                    target_id,
                    velocity,
                    args,
                    named_args,
                    env,
                ))
            }
            "chord" | "chords" | "progression" | "play_chord" | "play_chords" => {
                Some(self.eval_seq_chords(target_id, velocity, args, named_args, env))
            }
            "melody" | "notes" | "line" => {
                Some(self.eval_seq_melody(target_id, velocity, args, named_args, env))
            }
            "degrees" | "degree_pattern" => {
                Some(self.eval_seq_degrees(target_id, velocity, args, named_args, env))
            }
            "play" | "step" | "steps" | "pattern" => {
                // "play" with a single note goes to single_note handler first
                if method_lower == "play"
                    && let Some(result) = self.eval_seq_single_note(
                        method_lower,
                        target_id,
                        velocity,
                        args,
                        named_args,
                        env,
                    )
                {
                    return Some(result);
                }
                Some(self.eval_seq_play(method_lower, target_id, velocity, args, named_args, env))
            }
            "bend" => Some(self.eval_seq_bend(target_id, velocity, args, named_args, env)),
            "grace" | "prenote" => {
                Some(self.eval_seq_grace(target_id, velocity, args, named_args, env))
            }
            "triplets" | "triplet" | "3t" => {
                self.eval_seq_triplets(target_id, velocity, args, named_args, env)
            }
            "trill" => Some(self.eval_seq_trill(target_id, velocity, args, named_args, env)),
            "phrase" | "expressive" | "slide" => {
                self.eval_seq_phrase(target_id, velocity, args, named_args, env)
            }
            "strum" => {
                Some(self.eval_seq_strum_extended(target_id, velocity, args, named_args, env))
            }
            "harp" => Some(self.eval_seq_harp(target_id, velocity, args, named_args, env)),
            "comp" => Some(self.eval_seq_comp(target_id, velocity, args, named_args, env)),
            "voicing" if !self.is_chordifier_node(target_id) => {
                Some(self.eval_seq_voicing(target_id, velocity, args, named_args, env))
            }
            "slop"
                if !self.is_chordifier_node(target_id)
                    && chord_performance::is_chord_slop_method_call(
                        method_lower,
                        args,
                        named_args,
                    ) =>
            {
                Some(self.eval_seq_slop(target_id, args, named_args, env))
            }
            _ => None,
        }
    }
    pub(crate) fn eval_seq_arp(
        &mut self,
        target_id: &str,
        _velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let notes_val = if let Some(first) = args.first() {
            self.eval_expression(first, env)
        } else if let Some(chord_arg) =
            named_args.and_then(|n| n.get("chord").or_else(|| n.get("notes")))
        {
            self.eval_expression(chord_arg, env)
        } else {
            RuntimeValue::Str("Fm".to_string())
        };

        let step = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else if let Some(step_arg) = named_args.and_then(|n| {
            n.get("step")
                .or_else(|| n.get("division"))
                .or_else(|| n.get("rate"))
                .or_else(|| n.get("speed"))
        }) {
            let v = self.eval_expression(step_arg, env);
            match v {
                RuntimeValue::Number(num) => num,
                RuntimeValue::Str(s) => s.parse::<f64>().unwrap_or(0.0625),
                _ => 0.0625,
            }
        } else {
            0.0625
        };

        let mode = named_args
            .and_then(|n| n.get("mode").or_else(|| n.get("pattern")))
            .map_or_else(
                || "up".to_string(),
                |e| self.eval_expression(e, env).as_str(),
            );

        let octaves = named_args
            .and_then(|n| n.get("octaves").or_else(|| n.get("oct")))
            .map_or(1, |e| self.eval_expression(e, env).as_f64() as usize);

        let (scalar_gate, gates_arr) = self.resolve_step_gates(named_args, env);
        let gate = scalar_gate.unwrap_or_else(|| {
            named_args
                .and_then(|n| n.get("length"))
                .map_or(DEFAULT_VELOCITY, |e| self.eval_expression(e, env).as_f64())
        });
        let vels_arr = self.resolve_step_velocities(named_args, env);
        let groove = self.resolve_effective_groove(named_args, env);

        let humanize = named_args
            .and_then(|n| n.get("humanize").or_else(|| n.get("human")))
            .map_or(0.0, |e| self.eval_expression(e, env).as_f64());

        let swing = self.resolve_effective_swing_opt(named_args, env);

        let chance = named_args
            .and_then(|n| {
                n.get("chance")
                    .or_else(|| n.get("probability"))
                    .or_else(|| n.get("prob"))
            })
            .map_or(1.0, |e| self.eval_expression(e, env).as_f64());

        let ratchet = named_args
            .and_then(|n| n.get("ratchet").or_else(|| n.get("roll")))
            .map_or(0.0, |e| self.eval_expression(e, env).as_f64());

        let repeat_count = named_args
            .and_then(|n| {
                n.get("repeat")
                    .or_else(|| n.get("rep"))
                    .or_else(|| n.get("count"))
                    .or_else(|| n.get("times"))
            })
            .map_or(1.0, |e| self.eval_expression(e, env).as_f64().max(1.0));

        let duration = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
        }) {
            self.eval_expression(dur_expr, env).as_f64() * repeat_count
        } else if let Some(sec_dur) = self.current_section_duration {
            sec_dur
        } else {
            16.0 * repeat_count
        };

        let velocity = named_args
            .and_then(|n| {
                n.get("vol")
                    .or_else(|| n.get("velocity"))
                    .or_else(|| n.get("gain"))
            })
            .map_or(0.80, |e| {
                let v = self.eval_expression(e, env);
                if matches!(v, RuntimeValue::Array(_)) {
                    0.80
                } else {
                    v.as_f64()
                }
            });

        let root_str = self.root.clone();
        let scale_str = self.scale.clone();

        let arp_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        if matches!(
            args.first(),
            Some(Expression::Identifier { name, .. }) if name.as_str() == "harmony"
        ) || matches!(&notes_val, RuntimeValue::Str(s) if s == "harmony")
        {
            return self.eval_arp_harmony(
                &arp_target,
                step,
                (&mode, octaves),
                (gate, velocity, duration),
            );
        }
        theory_melody::schedule_arpeggiation(
            &arp_target,
            &notes_val,
            &root_str,
            &scale_str,
            &mode,
            theory_melody::ArpParams {
                raw_step: step,
                octaves,
                gate,
                gates: gates_arr.as_deref(),
                vels: vels_arr.as_deref(),
                groove: groove.as_deref(),
                humanize,
                swing,
                chance,
                ratchet_prob: ratchet,
                duration_beats: duration,
                base_velocity: velocity,
                loop_offset: self.current_loop_offset,
                time_scale: self.current_time_scale,
            },
            theory_melody::RenderSink {
                rng: &mut self.rng,
                events: &mut self.events,
                max_duration: &mut self.current_loop_duration,
            },
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    pub(crate) fn eval_seq_euclid(
        &mut self,
        target_id: &str,
        _velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let hits = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64() as usize
        } else if let Some(h) = named_args.and_then(|n| n.get("hits").or_else(|| n.get("k"))) {
            self.eval_expression(h, env).as_f64() as usize
        } else {
            4
        };

        let steps = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64() as usize
        } else if let Some(s) = named_args.and_then(|n| n.get("steps").or_else(|| n.get("n"))) {
            self.eval_expression(s, env).as_f64() as usize
        } else {
            16
        };

        let rotation = args
            .get(2)
            .or_else(|| {
                named_args.and_then(|n| {
                    n.get("rotate")
                        .or_else(|| n.get("rotation"))
                        .or_else(|| n.get("offset"))
                })
            })
            .map_or(0, |e| {
                self.eval_expression(e, env).as_f64().max(0.0) as usize
            });

        let step = named_args
            .and_then(|n| {
                n.get("step")
                    .or_else(|| n.get("division"))
                    .or_else(|| n.get("rate"))
            })
            .map_or(0.0625, |e| self.eval_expression(e, env).as_f64());

        let note = named_args
            .and_then(|n| n.get("note").or_else(|| n.get("pitch")))
            .map_or(36.0, |e| {
                let v = self.eval_expression(e, env);
                match v {
                    RuntimeValue::Number(num) => num,
                    RuntimeValue::Str(s) => parse_note(&s).map_or(36.0, |p| p.midi),
                    _ => 36.0,
                }
            });

        let velocity = named_args
            .and_then(|n| {
                n.get("vol")
                    .or_else(|| n.get("velocity"))
                    .or_else(|| n.get("gain"))
            })
            .map_or(DEFAULT_VELOCITY, |e| self.eval_expression(e, env).as_f64());

        let repeat_count = named_args
            .and_then(|n| {
                n.get("repeat")
                    .or_else(|| n.get("rep"))
                    .or_else(|| n.get("count"))
                    .or_else(|| n.get("times"))
            })
            .map_or(1.0, |e| self.eval_expression(e, env).as_f64().max(1.0));

        let duration = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get("dur")
                .or_else(|| n.get("duration"))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64() * repeat_count
        } else if let Some(sec_dur) = self.current_section_duration {
            sec_dur
        } else {
            16.0 * repeat_count
        };

        let swing = self.resolve_effective_swing_opt(named_args, env);

        let groove = self.resolve_effective_groove(named_args, env);
        let euclid_target =
            routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
        let euclid_start_idx = self.events.len();
        theory_melody::schedule_euclidean(
            &euclid_target,
            theory_melody::EuclidParams {
                hits,
                steps,
                rotation,
                raw_step: step,
                groove: groove.as_deref(),
                swing,
                note,
                velocity,
                duration_beats: duration,
                loop_offset: self.current_loop_offset,
                time_scale: self.current_time_scale,
            },
            &mut self.events,
            &mut self.current_loop_duration,
        );
        if named_args.is_some_and(|n| {
            n.contains_key("humanize") || n.contains_key("timing") || n.contains_key("jitter")
        }) {
            let (timing_beats, vel_spread) = self.parse_humanize_args(&[], named_args, env);
            if euclid_start_idx < self.events.len() {
                theory_melody::humanize_scheduled_events_with_floor(
                    &euclid_target,
                    timing_beats,
                    vel_spread,
                    self.bpm,
                    self.current_loop_offset,
                    &mut self.events[euclid_start_idx..],
                );
            }
        }
        RuntimeValue::NodeRef(target_id.to_string())
    }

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

    /// Resolves `(has_explicit_dur, step_dur)` for `.play([pattern])` / `.step([pattern])`,
    /// supporting `bars: N`, `dur: N`, `step: ...`, and automatic slice-duration scaling for
    /// multi-bar resampled/vocal `Sampler` loops.
    pub(crate) fn resolve_array_pattern_step_dur(
        &mut self,
        target_id: &str,
        arr: &[RuntimeValue],
        duration_beats: f64,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> (bool, f64) {
        let has_polyrhythm_step_dur = arr
            .first()
            .and_then(|it| match it {
                RuntimeValue::ParamLocked { params, .. } => {
                    if params.contains_key(
                        theory_melody::pattern_transforms::PARAM_PARALLEL_EXACT,
                    ) {
                        None
                    } else {
                        params.get("step_dur").map(RuntimeValue::as_f64)
                    }
                }
                _ => None,
            })
            .filter(|&first_sd| {
                arr.iter().all(|it| {
                    matches!(
                        it,
                        RuntimeValue::ParamLocked { params, .. }
                            if !params.contains_key(theory_melody::pattern_transforms::PARAM_PARALLEL_EXACT)
                                && params.get("step_dur").is_some_and(|v| (v.as_f64() - first_sd).abs() < 1.0e-9)
                    )
                })
            });
        let has_explicit_dur = named_args.is_some_and(|n| {
            n.contains_key("dur")
                || n.contains_key("duration")
                || n.contains_key("bars")
                || n.contains_key("len")
                || n.contains_key("length")
        });
        let is_sampler = self.is_sampler_target(target_id);
        let step_dur = if let Some(sd) = has_polyrhythm_step_dur {
            sd / self.current_time_scale
        } else if let Some(s_expr) = named_args.and_then(|n| n.get("step")) {
            self.eval_step_duration_beats(s_expr, env) / self.current_time_scale
        } else if has_explicit_dur {
            let default_16th = 0.25 / self.current_time_scale;
            let natural_dur = (arr.len() as f64) * default_16th;
            if !is_sampler
                && matches!(arr.len(), 16 | 32)
                && duration_beats > natural_dur + 1e-6
                && ((duration_beats / natural_dur) - (duration_beats / natural_dur).round()).abs()
                    < 1e-4
            {
                default_16th
            } else {
                duration_beats / (arr.len().max(1) as f64)
            }
        } else if is_sampler {
            let root_id =
                routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
            let sampler_multi_bar_step = self
                .nodes
                .get(&root_id)
                .or_else(|| self.nodes.get(target_id))
                .and_then(|node| {
                    let sample_beats = node
                        .params
                        .get("sample_duration_beats")
                        .and_then(serde_json::Value::as_f64)?;
                    let slices = node
                        .params
                        .get(crate::types::constants::PARAM_SLICE_COUNT)
                        .and_then(|v| {
                            v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64))
                        })? as usize;
                    let is_numeric_slice_seq = arr.iter().all(|it| {
                        matches!(
                            it,
                            RuntimeValue::Number(_) | RuntimeValue::SliceTransform { .. }
                        )
                    });
                    if sample_beats > self.beats_per_bar + 0.1
                        && slices > 1
                        && is_numeric_slice_seq
                        && arr.len() == slices
                    {
                        Some((sample_beats / (slices as f64)) / self.current_time_scale)
                    } else {
                        None
                    }
                });
            sampler_multi_bar_step.unwrap_or(0.25 / self.current_time_scale)
        } else {
            0.25 / self.current_time_scale
        };
        (has_explicit_dur, step_dur)
    }
}

pub(crate) mod array_pattern_scheduler;
pub(crate) mod chord_performance;
pub(crate) mod melodic_and_step;
pub(crate) mod step_scheduler;
#[cfg(test)]
pub(crate) mod tests;
