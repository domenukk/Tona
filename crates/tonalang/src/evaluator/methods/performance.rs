//! Punch-in performance FX and fill generators for `Tona`.

use alloc::{string::ToString, vec::Vec};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{
            CURVE_EXPONENTIAL, DEFAULT_VELOCITY, METHOD_ACCENT, METHOD_CRESCENDO,
            METHOD_DECRESCENDO, METHOD_DYNAMICS, METHOD_EVERY, METHOD_FADE_VEL, METHOD_GAIN_VEL,
            METHOD_SWELL, METHOD_VEL, METHOD_VELOCITY, OP_MINUS, OP_PLUS, PARAM_AMOUNT, PARAM_AMT,
            PARAM_BITS, PARAM_BOOST, PARAM_CURVE, PARAM_DEC, PARAM_DECAY, PARAM_DOWNSAMPLE,
            PARAM_DUR, PARAM_DURATION, PARAM_FROM, PARAM_MAX, PARAM_MIN, PARAM_RATE, PARAM_SHAPE,
            PARAM_TO,
        },
        fill_generators, preset_filters, punch_in_fx, routing_graph, theory_melody,
        values::{Environment, RuntimeValue},
    },
    theory::parse_note,
    types::Expression,
};

impl Evaluator {
    pub(crate) fn eval_performance_methods(
        &mut self,
        method_lower: &str,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        if method_lower == "fill_snap" {
            let effect_raw = named_args
                .and_then(|n| {
                    n.get("effect")
                        .or_else(|| n.get("fx"))
                        .or_else(|| n.get("mode"))
                })
                .or_else(|| args.first())
                .map_or_else(
                    || alloc::string::String::from("stutter"),
                    |e| self.eval_expression(e, env).as_str(),
                );
            let start_delta = named_args
                .and_then(|n| n.get("start").or_else(|| n.get("at")))
                .map_or(0.0, |e| self.eval_expression(e, env).as_f64().max(0.0));
            let effect_lower = effect_raw
                .trim()
                .trim_start_matches('#')
                .to_ascii_lowercase();
            let (fx_method, default_rate_opt) = if effect_lower.starts_with("stutter") {
                let rate = if effect_lower.contains("32") {
                    Some(0.125)
                } else if effect_lower.contains("16") {
                    Some(0.25)
                } else if effect_lower.contains('8') {
                    Some(0.5)
                } else {
                    None
                };
                ("stutter", rate)
            } else if effect_lower.contains("tape") || effect_lower.contains("stop") {
                ("tape_stop", None)
            } else if effect_lower.contains("filter") || effect_lower.contains("dj") {
                ("dj_filter", None)
            } else if effect_lower.contains("rev") {
                ("reverse", None)
            } else {
                ("stutter", None)
            };
            let mut synth_named = named_args.map_or_else(HashMap::new, Clone::clone);
            if let Some(rate) = default_rate_opt
                && !synth_named.contains_key(PARAM_RATE)
            {
                synth_named.insert(
                    PARAM_RATE.to_string(),
                    Expression::NumberLiteral {
                        value: rate,
                        unit: None,
                        loc: self.current_call_loc.clone(),
                    },
                );
            }
            let prev_offset = self.current_loop_offset;
            self.current_loop_offset += start_delta;
            let res = self
                .eval_punch_in_fx(fx_method, target_id, args, Some(&synth_named), env)
                .unwrap_or_else(|| RuntimeValue::NodeRef(target_id.to_string()));
            self.current_loop_offset = prev_offset;
            return Some(res);
        }

        // Punch-in FX methods (stutter, tape_stop, spin_down, dj_filter, etc.)
        if let Some(result) = self.eval_punch_in_fx(method_lower, target_id, args, named_args, env)
        {
            return Some(result);
        }

        // Velocity & Dynamics methods: .vel(...) / .velocity(...), .crescendo(...), .dynamics(...), .accent(...)
        // Resolve the root generator through the routing graph so tracks whose binding references
        // a post-generator stage (e.g. `Voice(..., gain: 2)` or FX-chained synths) target the
        // node that actually owns the scheduled musical events.
        if method_lower == METHOD_VEL
            || method_lower == METHOD_VELOCITY
            || method_lower == METHOD_GAIN_VEL
        {
            const EVENT_SLICE_START: usize = 0;
            let event_target_id =
                routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
            let scope_start = self
                .events
                .iter()
                .position(|e| {
                    e.target_id == event_target_id
                        && e.time_in_beats >= self.current_loop_offset - 1e-6
                })
                .unwrap_or(EVENT_SLICE_START);
            if let Some(first) = args.first() {
                match first {
                    Expression::Sweep {
                        from, to, curve, ..
                    } => {
                        let from_val = self.eval_expression(from, env).as_f64();
                        let to_val = self.eval_expression(to, env).as_f64();
                        let curve_str = curve
                            .as_ref()
                            .map(|c| self.eval_expression(c, env).as_str());
                        theory_melody::ramp_velocity_scheduled_events(
                            &event_target_id,
                            from_val,
                            to_val,
                            curve_str.as_deref(),
                            &mut self.events[scope_start..],
                        );
                    }
                    Expression::UnaryExpression {
                        operator, argument, ..
                    } if operator == OP_PLUS || operator == OP_MINUS => {
                        let inner = self.eval_expression(argument, env).as_f64();
                        let offset = if operator == OP_MINUS { -inner } else { inner };
                        theory_melody::scale_velocity_scheduled_events(
                            &event_target_id,
                            1.0,
                            offset,
                            &mut self.events[scope_start..],
                        );
                    }
                    _ => {
                        if let Some(n) = named_args {
                            if let (Some(f_e), Some(t_e)) = (n.get(PARAM_FROM), n.get(PARAM_TO)) {
                                let f_v = self.eval_expression(f_e, env).as_f64();
                                let t_v = self.eval_expression(t_e, env).as_f64();
                                let c_tag = n
                                    .get(PARAM_CURVE)
                                    .map(|c| self.eval_expression(c, env).as_str());
                                theory_melody::ramp_velocity_scheduled_events(
                                    &event_target_id,
                                    f_v,
                                    t_v,
                                    c_tag.as_deref(),
                                    &mut self.events[scope_start..],
                                );
                                return Some(RuntimeValue::NodeRef(target_id.to_string()));
                            }
                            if let (Some(min_e), Some(max_e)) = (n.get(PARAM_MIN), n.get(PARAM_MAX))
                            {
                                let min_v = self.eval_expression(min_e, env).as_f64();
                                let max_v = self.eval_expression(max_e, env).as_f64();
                                theory_melody::compress_dynamics_scheduled_events(
                                    &event_target_id,
                                    min_v,
                                    max_v,
                                    &mut self.events[scope_start..],
                                );
                                return Some(RuntimeValue::NodeRef(target_id.to_string()));
                            }
                        }
                        let scale = self.eval_expression(first, env).as_f64();
                        theory_melody::scale_velocity_scheduled_events(
                            &event_target_id,
                            scale,
                            0.0,
                            &mut self.events[scope_start..],
                        );
                    }
                }
            } else if let Some(n) = named_args {
                if let (Some(f_e), Some(t_e)) = (n.get(PARAM_FROM), n.get(PARAM_TO)) {
                    let f_v = self.eval_expression(f_e, env).as_f64();
                    let t_v = self.eval_expression(t_e, env).as_f64();
                    let c_tag = n
                        .get(PARAM_CURVE)
                        .map(|c| self.eval_expression(c, env).as_str());
                    theory_melody::ramp_velocity_scheduled_events(
                        &event_target_id,
                        f_v,
                        t_v,
                        c_tag.as_deref(),
                        &mut self.events[scope_start..],
                    );
                } else if let (Some(min_e), Some(max_e)) = (n.get(PARAM_MIN), n.get(PARAM_MAX)) {
                    let min_v = self.eval_expression(min_e, env).as_f64();
                    let max_v = self.eval_expression(max_e, env).as_f64();
                    theory_melody::compress_dynamics_scheduled_events(
                        &event_target_id,
                        min_v,
                        max_v,
                        &mut self.events[scope_start..],
                    );
                }
            }
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if method_lower == METHOD_CRESCENDO || method_lower == METHOD_SWELL {
            let event_target_id =
                routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
            let from_val = args
                .first()
                .map_or(0.2, |e| self.eval_expression(e, env).as_f64());
            let to_val = args
                .get(1)
                .map_or(1.0, |e| self.eval_expression(e, env).as_f64());
            let curve_tag = named_args
                .and_then(|n| n.get(PARAM_CURVE))
                .map(|e| self.eval_expression(e, env).as_str());
            theory_melody::ramp_velocity_scheduled_events(
                &event_target_id,
                from_val,
                to_val,
                curve_tag.as_deref(),
                &mut self.events,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if method_lower == METHOD_DECRESCENDO || method_lower == METHOD_FADE_VEL {
            let event_target_id =
                routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
            let from_val = args
                .first()
                .map_or(1.0, |e| self.eval_expression(e, env).as_f64());
            let to_val = args
                .get(1)
                .map_or(0.2, |e| self.eval_expression(e, env).as_f64());
            let curve_tag = named_args
                .and_then(|n| n.get(PARAM_CURVE))
                .map(|e| self.eval_expression(e, env).as_str());
            theory_melody::ramp_velocity_scheduled_events(
                &event_target_id,
                from_val,
                to_val,
                curve_tag.as_deref(),
                &mut self.events,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if method_lower == METHOD_DYNAMICS {
            let event_target_id =
                routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
            let min_v = args
                .first()
                .map_or(0.4, |e| self.eval_expression(e, env).as_f64());
            let max_v = args
                .get(1)
                .map_or(0.9, |e| self.eval_expression(e, env).as_f64());
            theory_melody::compress_dynamics_scheduled_events(
                &event_target_id,
                min_v,
                max_v,
                &mut self.events,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if method_lower == METHOD_ACCENT {
            let event_target_id =
                routing_graph::find_root_generator(target_id, &self.nodes, &self.connections);
            let every_n = if let Some(e) = named_args
                .and_then(|n| n.get(METHOD_EVERY))
                .or_else(|| args.first())
            {
                self.eval_expression(e, env).as_f64().max(1.0) as usize
            } else {
                4
            };
            let boost = if let Some(e) = named_args
                .and_then(|n| {
                    n.get(PARAM_BOOST)
                        .or_else(|| n.get(PARAM_AMT))
                        .or_else(|| n.get(PARAM_AMOUNT))
                })
                .or_else(|| args.get(1))
            {
                self.eval_expression(e, env).as_f64()
            } else {
                1.3
            };
            theory_melody::accent_scheduled_events(
                &event_target_id,
                every_n,
                boost,
                &mut self.events,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        // Sub drop
        if method_lower == "sub_drop" {
            let start_note = if let Some(first) = args.first() {
                let v = self.eval_expression(first, env);
                match v {
                    RuntimeValue::Number(m) => m,
                    RuntimeValue::Str(s) => parse_note(&s).map_or(36.0, |n| n.midi),
                    _ => 36.0,
                }
            } else {
                36.0
            };
            let duration_beats = self.eval_named_duration(named_args, args.get(1), 2.0, env);
            punch_in_fx::schedule_sub_drop(
                target_id,
                start_note,
                duration_beats,
                self.current_loop_offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        // Fill methods (fill, fill_roll, snare_fill, kick_fill, hihat_fill, pickup, break)
        if let Some(result) =
            self.eval_fill_methods(method_lower, target_id, velocity, args, named_args, env)
        {
            return Some(result);
        }

        // Preset filter methods
        if matches!(
            method_lower,
            "preset_filter"
                | "underwater"
                | "radio"
                | "acid_squelch"
                | "sub_boost"
                | "air"
                | "dub"
                | "vhs"
                | "cassette"
                | "vinyl"
                | "lofi_crunch"
                | "warm_tube"
                | "fuzz_face"
                | "overdrive"
                | "muff"
                | "hard_clip"
                | "soft_clip"
                | "asym_clip"
                | "foldback"
                | "dj_highpass"
                | "dj_lowpass"
                | "band_pass"
                | "notch"
                | "peaking"
                | "high_shelf"
                | "low_shelf"
                | "ladder_lp"
                | "ladder_hp"
                | "ladder_bp"
                | "comb"
                | "allpass"
                | "formant_a"
                | "formant_e"
                | "formant_i"
                | "formant_o"
                | "formant_u"
                | "space_verb"
                | "hall_verb"
                | "plate_verb"
                | "spring_verb"
                | "shimmer_verb"
                | "ping_pong"
                | "tape_delay"
                | "dub_delay"
                | "slapback"
                | "chorus_thick"
                | "flanger_jet"
                | "phaser_space"
                | "rotary_speaker"
                | "vibrato_subtle"
                | "tremolo_fast"
                | "auto_pan"
                | "ring_mod"
                | "bitcrush_8bit"
                | "decimate_4k"
                | "clean_compressor"
                | "punch_compressor"
                | "limit_brickwall"
                | "gate_tight"
                | "exciter"
                | "stereo_widener"
                | "sub_harmonic"
                | "transient_punch"
                | "transient_smooth"
                | "sidechain_duck"
                | "pitch_shifter"
                | "octaver"
                | "harmonizer_5th"
                | "harmonizer_oct"
                | "dimension_d"
                | "chorus_80s"
                | "flanger_classic"
                | "phaser_vintage"
                | "wah_wah"
                | "talkbox"
                | "envelope_follower"
                | "amp_british"
                | "amp_california"
                | "amp_bass"
                | "cab_4x12"
                | "cab_1x12"
                | "ir_reverb"
                | "looper"
                | "granular_cloud"
                | "spectral_freeze"
                | "multiband_dist"
                | "reese_filter"
                | "acid_screamer"
                | "type1"
                | "type2"
                | "type3"
                | "type4"
                | "12bit"
                | "gritty_12bit"
                | "warmth"
                | "saturation"
        ) {
            let preset_name = if method_lower == "preset_filter" {
                if let Some(first) = args.first() {
                    self.eval_expression(first, env).as_str()
                } else {
                    "underwater".to_string()
                }
            } else {
                method_lower.to_string()
            };

            let default_dur = self.current_section_duration.unwrap_or(32.0);
            let duration_beats = self.eval_named_duration(named_args, None, default_dur, env);

            preset_filters::apply_preset_filter(
                target_id,
                &preset_name,
                &mut self.events,
                self.current_loop_offset,
                duration_beats,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        None
    }

    /// Handles punch-in FX methods: stutter, `tape_stop`, `spin_down/up`, `dj_filter`,
    /// wash, freeze, crush, gate, and scratch.
    fn eval_punch_in_fx(
        &mut self,
        method_lower: &str,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        if matches!(method_lower, "stutter" | "repeat" | "micro_loop") {
            let rate_div = if let Some(named) = named_args.and_then(|n| {
                n.get(PARAM_RATE)
                    .or_else(|| n.get("div"))
                    .or_else(|| n.get("step"))
            }) {
                self.eval_expression(named, env).as_f64()
            } else if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64()
            } else {
                0.0625
            };
            let default_dur = self.current_section_duration.map_or(2.0, |d| d.min(4.0));
            let duration_beats =
                self.eval_named_duration(named_args, args.get(1), default_dur, env);
            let decay = named_args
                .and_then(|n| {
                    n.get(PARAM_DECAY)
                        .or_else(|| n.get(PARAM_DEC))
                        .or_else(|| n.get("fade"))
                })
                .map_or(0.2, |e| self.eval_expression(e, env).as_f64());

            punch_in_fx::schedule_stutter(
                target_id,
                rate_div,
                duration_beats,
                decay,
                self.current_loop_offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        let baseline_cutoff = self
            .nodes
            .get(target_id)
            .and_then(|n| n.params.get(crate::evaluator::constants::PARAM_CUTOFF))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(18000.0);
        let baseline_gain = self
            .nodes
            .get(target_id)
            .and_then(|n| n.params.get(crate::evaluator::constants::PARAM_GAIN))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);

        if matches!(method_lower, "tape_stop" | "stop") {
            let duration_beats = self.eval_named_duration(named_args, args.first(), 1.0, env);
            let curve = named_args
                .and_then(|n| n.get(PARAM_CURVE).or_else(|| n.get(PARAM_SHAPE)))
                .map_or_else(
                    || CURVE_EXPONENTIAL.to_string(),
                    |e| self.eval_expression(e, env).as_str(),
                );

            punch_in_fx::schedule_tape_stop_with_baseline(
                target_id,
                duration_beats,
                &curve,
                self.current_loop_offset,
                (baseline_cutoff, baseline_gain, true),
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if method_lower == "spin_down" {
            let duration_beats = self.eval_named_duration(named_args, args.first(), 1.5, env);
            punch_in_fx::schedule_tape_stop_with_baseline(
                target_id,
                duration_beats,
                CURVE_EXPONENTIAL,
                self.current_loop_offset,
                (baseline_cutoff, baseline_gain, true),
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if method_lower == "spin_up" {
            let duration_beats = self.eval_named_duration(named_args, args.first(), 1.0, env);
            punch_in_fx::schedule_spin_up_with_baseline(
                target_id,
                duration_beats,
                self.current_loop_offset,
                (baseline_cutoff, baseline_gain),
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if matches!(method_lower, "dj" | "dj_filter" | "dj_sweep") {
            return Some(self.eval_dj_filter(target_id, args, named_args, env));
        }

        if matches!(method_lower, "wash" | "space_wash" | "wash_out") {
            let duration_beats = if let Some(dur_expr) =
                named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
            {
                self.eval_expression(dur_expr, env).as_f64()
            } else if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64()
            } else if let Some(sec_dur) = self.current_section_duration {
                sec_dur.min(8.0)
            } else {
                4.0
            };
            punch_in_fx::schedule_wash_with_baseline(
                target_id,
                duration_beats,
                self.current_loop_offset,
                baseline_cutoff,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if matches!(method_lower, "freeze" | "reverb_freeze" | "tail_hold") {
            let duration_beats = if let Some(dur_expr) =
                named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
            {
                self.eval_expression(dur_expr, env).as_f64()
            } else if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64()
            } else if let Some(sec_dur) = self.current_section_duration {
                sec_dur.min(4.0)
            } else {
                2.0
            };
            punch_in_fx::schedule_freeze(
                target_id,
                duration_beats,
                self.current_loop_offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if matches!(method_lower, "crush" | "lofi" | "bitcrush") {
            return Some(self.eval_crush(target_id, args, named_args, env));
        }

        if matches!(method_lower, "gate" | "tremolo" | "pumper") {
            return Some(self.eval_gate(target_id, args, named_args, env));
        }

        if method_lower == "scratch" {
            let style = if let Some(first) = args.first() {
                self.eval_expression(first, env).as_str()
            } else if let Some(s) = named_args.and_then(|n| n.get("style")) {
                self.eval_expression(s, env).as_str()
            } else {
                "fast".to_string()
            };
            let duration_beats = if let Some(dur_expr) =
                named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
            {
                self.eval_expression(dur_expr, env).as_f64()
            } else if let Some(second) = args.get(1) {
                self.eval_expression(second, env).as_f64()
            } else {
                1.0
            };
            punch_in_fx::schedule_scratch(
                target_id,
                &style,
                duration_beats,
                self.current_loop_offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        None
    }

    /// Handles DJ filter sweep with from/to/duration parameters.
    fn eval_dj_filter(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let amount_from = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else if let Some(pos) = named_args.and_then(|n| n.get("from").or_else(|| n.get("pos"))) {
            self.eval_expression(pos, env).as_f64()
        } else {
            -0.8
        };
        let amount_to = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else if let Some(to) = named_args.and_then(|n| n.get("to")) {
            self.eval_expression(to, env).as_f64()
        } else {
            0.8
        };
        let duration_beats = if let Some(dur_expr) =
            named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
        {
            self.eval_expression(dur_expr, env).as_f64()
        } else if let Some(third) = args.get(2) {
            self.eval_expression(third, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(16.0)
        };
        punch_in_fx::schedule_dj_filter(
            target_id,
            amount_from,
            amount_to,
            duration_beats,
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    /// Handles bitcrush/lofi effect with bits/rate/duration parameters.
    fn eval_crush(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let bits = if let Some(named) = named_args.and_then(|n| n.get(PARAM_BITS)) {
            self.eval_expression(named, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            8.0
        };
        let rate = named_args
            .and_then(|n| n.get(PARAM_RATE).or_else(|| n.get(PARAM_DOWNSAMPLE)))
            .map_or(4000.0, |e| self.eval_expression(e, env).as_f64());
        let duration_beats = if let Some(dur_expr) =
            named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
        {
            self.eval_expression(dur_expr, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(8.0)
        };
        punch_in_fx::schedule_crush(
            target_id,
            bits,
            rate,
            duration_beats,
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    /// Handles gate/tremolo/pumper effect with rate/depth/duration parameters.
    fn eval_gate(
        &mut self,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let rate_div = if let Some(named) = named_args.and_then(|n| {
            n.get(PARAM_RATE)
                .or_else(|| n.get("div"))
                .or_else(|| n.get("speed"))
        }) {
            self.eval_expression(named, env).as_f64()
        } else if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            0.25
        };
        let depth = named_args
            .and_then(|n| n.get("depth").or_else(|| n.get("amount")))
            .map_or(DEFAULT_VELOCITY, |e| self.eval_expression(e, env).as_f64());
        let duration_beats = if let Some(dur_expr) =
            named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
        {
            self.eval_expression(dur_expr, env).as_f64()
        } else if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(8.0)
        };
        punch_in_fx::schedule_gate(
            target_id,
            rate_div,
            depth,
            duration_beats,
            self.current_loop_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::NodeRef(target_id.to_string())
    }

    /// Handles fill-related methods: fill, `fill_roll`, `snare_fill`, `kick_fill`,
    /// `hihat_fill`, pickup, and break.
    fn eval_fill_methods(
        &mut self,
        method_lower: &str,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        if method_lower == "fill" {
            let every_bars = if let Some(e) =
                named_args.and_then(|n| n.get("every").or_else(|| n.get("bars")))
            {
                self.eval_expression(e, env).as_f64()
            } else if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64()
            } else {
                4.0
            };
            let pattern = named_args
                .and_then(|n| n.get("pattern"))
                .map(|e| self.eval_expression(e, env).as_str());
            let fill_dur = self.eval_named_duration(named_args, None, 2.0, env);
            let total_dur = self.current_section_duration.unwrap_or(32.0);

            fill_generators::schedule_turnaround_fill(
                target_id,
                pattern.as_deref(),
                fill_generators::FillSpec {
                    every_bars,
                    fill_dur_beats: fill_dur,
                    velocity,
                    loop_offset: self.current_loop_offset,
                    total_section_dur: total_dur,
                },
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if method_lower == "fill_roll" {
            let every_bars = if let Some(e) =
                named_args.and_then(|n| n.get("every").or_else(|| n.get("bars")))
            {
                self.eval_expression(e, env).as_f64()
            } else if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64()
            } else {
                4.0
            };
            let hits = named_args
                .and_then(|n| n.get("hits").or_else(|| n.get("count")))
                .map_or(16, |e| self.eval_expression(e, env).as_f64() as usize);
            let roll_dur = self.eval_named_duration(named_args, None, 2.0, env);
            let accel = named_args
                .and_then(|n| n.get("accel"))
                .is_none_or(|e| self.eval_expression(e, env).as_bool());
            let total_dur = self.current_section_duration.unwrap_or(32.0);

            fill_generators::schedule_accelerating_fill_roll(
                target_id,
                fill_generators::RollFillSpec {
                    every_bars,
                    hits,
                    roll_dur_beats: roll_dur,
                    accel,
                    velocity,
                    loop_offset: self.current_loop_offset,
                    total_section_dur: total_dur,
                },
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if let Some(result) =
            self.eval_drum_fill(method_lower, target_id, velocity, args, named_args, env)
        {
            return Some(result);
        }

        if method_lower == "pickup" {
            let mut notes = Vec::new();
            if let Some(first) = args.first() {
                let v = self.eval_expression(first, env);
                match v {
                    RuntimeValue::Array(arr) => {
                        for item in arr {
                            notes.push(item.to_midi(60.0));
                        }
                    }
                    other => notes.push(other.to_midi(60.0)),
                }
            }
            let raw_step = named_args
                .and_then(|n| n.get("step").or_else(|| n.get(PARAM_RATE)))
                .map_or(0.0625, |e| self.eval_expression(e, env).as_f64());

            fill_generators::schedule_pickup(
                target_id,
                &notes,
                raw_step,
                velocity,
                self.current_loop_offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        if method_lower == "break" {
            let every_bars = if let Some(e) =
                named_args.and_then(|n| n.get("every").or_else(|| n.get("bars")))
            {
                self.eval_expression(e, env).as_f64()
            } else if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64()
            } else {
                8.0
            };
            let break_dur = self.eval_named_duration(named_args, None, 4.0, env);
            let total_dur = self.current_section_duration.unwrap_or(32.0);

            fill_generators::schedule_break(
                target_id,
                every_bars,
                break_dur,
                self.current_loop_offset,
                total_dur,
                &mut self.events,
                &mut self.current_loop_duration,
            );
            return Some(RuntimeValue::NodeRef(target_id.to_string()));
        }

        None
    }

    /// Handles `snare_fill`, `kick_fill`, and `hihat_fill` methods.
    fn eval_drum_fill(
        &mut self,
        method_lower: &str,
        target_id: &str,
        velocity: f64,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let every_default = if method_lower == "hihat_fill" {
            2.0
        } else {
            4.0
        };
        let schedule_fn = match method_lower {
            "snare_fill" => fill_generators::schedule_snare_fill,
            "kick_fill" => fill_generators::schedule_kick_fill,
            "hihat_fill" => fill_generators::schedule_hihat_fill,
            _ => return None,
        };
        let every_bars = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else if let Some(e) = named_args.and_then(|n| n.get("every")) {
            self.eval_expression(e, env).as_f64()
        } else {
            every_default
        };
        let total_dur = self.current_section_duration.unwrap_or(32.0);
        schedule_fn(
            target_id,
            every_bars,
            velocity,
            self.current_loop_offset,
            total_dur,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        Some(RuntimeValue::NodeRef(target_id.to_string()))
    }

    pub(crate) fn eval_named_duration(
        &mut self,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        fallback: Option<&Expression>,
        default_dur: f64,
        env: &mut Environment,
    ) -> f64 {
        if let Some(dur_expr) = named_args.and_then(|n| {
            n.get(PARAM_DUR)
                .or_else(|| n.get(PARAM_DURATION))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else if let Some(expr) = fallback {
            self.eval_expression(expr, env).as_f64()
        } else {
            default_dur
        }
    }
}
