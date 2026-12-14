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
pub(crate) mod rhythm_and_division;
pub(crate) mod step_scheduler;
#[cfg(test)]
pub(crate) mod tests;
