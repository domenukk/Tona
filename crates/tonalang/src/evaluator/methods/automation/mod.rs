use alloc::{string::ToString, vec::Vec};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{
            CALLEE_AUTOMATE, EVENT_AUTOMATE, KW_FILTER, KW_SEQ, METHOD_ADSR, METHOD_ATTACK,
            METHOD_CLOSE, METHOD_CRESCENDO, METHOD_DECRESCENDO, METHOD_DIVE, METHOD_DJ,
            METHOD_DJ_FILTER, METHOD_FADE_VEL, METHOD_GAIN_VEL, METHOD_HPF, METHOD_LFO, METHOD_LPF,
            METHOD_OPEN, METHOD_RAMP, METHOD_RELEASE, METHOD_SEND, METHOD_SET, METHOD_STEP,
            METHOD_SUSTAIN, METHOD_SWEEP, METHOD_SWELL, METHOD_VEL, METHOD_VELOCITY,
            METHOD_VIBRATO, MODULE_AMPLIFIER, PARAM_AMOUNT, PARAM_ATTACK, PARAM_BRIGHTNESS,
            PARAM_CURVE, PARAM_CUT, PARAM_CUTOFF, PARAM_DECAY, PARAM_DEPTH, PARAM_DRIVE, PARAM_DUR,
            PARAM_DURATION, PARAM_FREQ, PARAM_FREQUENCY, PARAM_FROM, PARAM_GAIN, PARAM_HPF_CUTOFF,
            PARAM_LFO_DEPTH, PARAM_LFO_RATE, PARAM_MIX, PARAM_PARAMETER, PARAM_PITCH, PARAM_RATE,
            PARAM_RELEASE, PARAM_RESONANCE, PARAM_SPEED, PARAM_SUSTAIN, PARAM_TO, PARAM_TONE,
        },
        events_scheduling,
        values::{Environment, RuntimeValue},
    },
    types::{
        AudioConnection, AudioNodeConfig, Expression, ScheduledEvent,
        constants::{PARAM_END_BEAT, PARAM_START_BEAT},
    },
};

/// Positional arguments of a filter device call: the cutoff (`.lpf(1.2.khz)`). A second
/// positional value is the legacy `from, to` sweep form (`.lpf(400, 3800)`).
const FILTER_DEVICE_POSITIONAL_ARGS: usize = 1;
/// Named arguments that make `.lpf` / `.hpf` a cutoff sweep instead of a chain device.
const FILTER_SWEEP_ARG_KEYS: &[&str] = &[
    PARAM_FROM,
    PARAM_TO,
    PARAM_DUR,
    PARAM_DURATION,
    METHOD_SWEEP,
];
/// Named arguments that give an argument-less `.lpf(cutoff: 2.khz)` its device cutoff.
const FILTER_DEVICE_CUTOFF_ARG_KEYS: &[&str] = &[PARAM_CUTOFF, PARAM_FREQ, PARAM_FREQUENCY];
/// Utility stereo-imager chain method names (`SPEC.md` §9).
const METHOD_WIDTH: &str = "width";
const METHOD_WID: &str = "wid";
/// `Amplifier` pan parameter name (`SPEC.md` §8.2).
const PARAM_PAN: &str = "pan";
/// Top-level beat offset outside timed `#section` / loop evaluation.
const ZERO_LOOP_OFFSET: f64 = 0.0;

pub(crate) struct SweepSeg {
    pub(crate) from: Expression,
    pub(crate) to: Expression,
    pub(crate) dur: Option<Expression>,
    pub(crate) curve: Option<Expression>,
    pub(crate) loc: crate::types::SourceLocation,
}

pub(crate) fn collect_sweep_segs(expr: &Expression, segs: &mut Vec<SweepSeg>) {
    if let Expression::Sweep {
        from,
        to,
        dur,
        curve,
        loc,
    } = expr
    {
        let actual_from = if matches!(from.as_ref(), Expression::Sweep { .. }) {
            collect_sweep_segs(from, segs);
            segs.last()
                .map_or_else(|| (**from).clone(), |prev| prev.to.clone())
        } else {
            (**from).clone()
        };
        segs.push(SweepSeg {
            from: actual_from,
            to: (**to).clone(),
            dur: dur.as_deref().cloned(),
            curve: curve.as_deref().cloned(),
            loc: loc.clone(),
        });
    }
}

/// Units supported by parameter interpolation (SPEC.md §11, ML.13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamUnit {
    /// Frequency parameter: interpolated in log-Hz (per-octave) space.
    Hz,
    /// Gain, threshold, or dB parameter: interpolated linearly in dB space.
    Decibels,
    /// Pan, ratio, amount, or generic unitless parameter: interpolated linearly in value space.
    Unitless,
}

impl ParamUnit {
    /// Infers the parameter unit from its parameter name or dotted path.
    #[must_use]
    pub fn for_parameter(param_name: &str) -> Self {
        let p = param_name.trim().to_ascii_lowercase();
        let leaf = p.rsplit('.').next().unwrap_or(&p);
        match leaf {
            "cutoff" | "cut" | "hpf_cutoff" | "lpf_cutoff" | "freq" | "frequency" | "rate"
            | "center" => Self::Hz,
            "gain" | "gain_db" | "db" | "volume" | "vol" | "threshold" | "thresh" => Self::Decibels,
            _ => Self::Unitless,
        }
    }
}

/// Curve easing function for parameter ramps (`SPEC.md` §11, `ML.13`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RampCurve {
    /// Half-cosine ease in and out (zero derivatives at endpoints). Default when omitted.
    Smooth,
    /// Linear slope in the parameter's perceptual space (constant octave slope for log-Hz).
    Lin,
    /// Cubic ease (`u(t) = t^3`).
    Exp,
    /// Instant step at the end (`u(t) = 0` for `t < 1.0`, `1.0` for `t >= 1.0`).
    Step,
}

impl RampCurve {
    /// Parses a curve tag written in tona (`#smooth`, `#lin`, `#exp`, `#step`).
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            "lin" | "linear" => Self::Lin,
            "exp" | "exponential" => Self::Exp,
            "step" | "hold" | "instant" => Self::Step,
            _ => Self::Smooth,
        }
    }

    /// Canonical curve name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Smooth => "smooth",
            Self::Lin => "lin",
            Self::Exp => "exp",
            Self::Step => "step",
        }
    }
}

/// Evaluates normalized curve easing progress for `t` in `[0.0, 1.0]` (`ML.13`).
#[must_use]
pub fn ramp_easing(t: f64, curve: RampCurve) -> f64 {
    let clamped_t = t.clamp(0.0, 1.0);
    match curve {
        RampCurve::Smooth => 0.5 * (1.0 - (core::f64::consts::PI * clamped_t).cos()),
        RampCurve::Lin => clamped_t,
        RampCurve::Exp => clamped_t * clamped_t * clamped_t,
        RampCurve::Step => {
            if clamped_t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
    }
}

/// Perceptual scale parameter interpolation (`SPEC.md` §11, `ML.13`).
///
/// - Frequency (`ParamUnit::Hz`): log-Hz (per-octave) interpolation.
/// - Gain / Threshold / Decibels (`ParamUnit::Decibels`): linear in dB.
/// - Unitless / Pan / Ratio / Amount: linear in value space.
#[must_use]
pub fn interpolate_param_value(
    from: f64,
    to: f64,
    t: f64,
    unit: ParamUnit,
    curve: RampCurve,
) -> f64 {
    let u = ramp_easing(t, curve);
    match unit {
        ParamUnit::Hz if from > 0.0 && to > 0.0 => from * (to / from).powf(u),
        _ => from + (to - from) * u,
    }
}

/// Extracts a decibel value (`-30db`, `0db`, `+6db`, `-12.db`, `-infdb`) from `expr`, or `None`
/// when `expr` does not carry a `db` / `dbfs` unit.
#[must_use]
pub(crate) fn decibel_literal_value(expr: &Expression) -> Option<f64> {
    crate::evaluator::decibels::decibel_literal(expr)
}

#[must_use]
pub(crate) fn linear_amplitude_to_db(lin: f64) -> f64 {
    if lin <= 0.0 {
        f64::from(crate::automation_shape::DB_SILENCE_FLOOR)
    } else {
        (20.0 * libm::log10(lin)).max(f64::from(crate::automation_shape::DB_SILENCE_FLOOR))
    }
}

/// The receiver of a method call routed through [`Evaluator::eval_automation_methods`].
pub(crate) struct AutomationReceiver<'call> {
    /// AST receiver expression (`keys` vs `keys.ladder`), used to distinguish bare track
    /// references from explicit stage selectors.
    pub binding: &'call Expression,
    /// Evaluated target node ID (`tail_id` or stage node ID).
    pub target_id: &'call str,
    /// Evaluated runtime receiver (`NodeRef` or `ParamTarget`).
    pub value: &'call RuntimeValue,
}

/// Bundled parameters for scheduling one or more chained `->` sweep segments (`ML.39`).
struct SweepScheduleRequest<'a> {
    target_id: &'a str,
    sweep_obj: &'a RuntimeValue,
    segments: Vec<SweepSeg>,
    omit_first_from: bool,
    fallback_dur_expr: Option<Expression>,
    named_args: Option<&'a HashMap<alloc::string::String, Expression>>,
}

/// Outcome of dispatching filter/envelope shortcut methods before the general automation table.
enum FilterOrEnvDispatch {
    Handled(Option<RuntimeValue>),
    Unhandled,
}

impl Evaluator {
    pub(crate) fn is_filter_or_synth_node(module_type: &str) -> bool {
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(module_type);
        if let Some(cat) = crate::audio_engine_bridge::module_registry().get_category(&canonical)
            && (cat.eq_ignore_ascii_case("filter") || cat.eq_ignore_ascii_case("synth"))
        {
            return true;
        }
        let lower = module_type.to_ascii_lowercase();
        lower.contains("filter")
            || lower.contains("synth")
            || lower.contains("ladder")
            || lower.contains("svf")
            || lower.contains("lpf")
            || lower.contains("hpf")
    }

    /// True when an `.lpf` / `.hpf` call is a chain DEVICE (SPEC §9: `.lpf(1.2.khz, res: 0.4)`)
    /// rather than a cutoff sweep. Sweep forms name `from:` / `to:` / `dur:` or pass the legacy
    /// `from, to` positional pair (`.lpf(400, 3800)`); arrow sweeps (`.lpf(400.hz -> 3.khz)`) are
    /// routed earlier by `try_eval_arrow_sweep`. A bare `.lpf()` keeps the legacy default sweep.
    pub(crate) fn is_filter_device_call(
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
    ) -> bool {
        let has_named =
            |keys: &[&str]| named_args.is_some_and(|n| keys.iter().any(|k| n.contains_key(*k)));
        if has_named(FILTER_SWEEP_ARG_KEYS) {
            return false;
        }
        match args.len() {
            0 => has_named(FILTER_DEVICE_CUTOFF_ARG_KEYS),
            FILTER_DEVICE_POSITIONAL_ARGS => true,
            _ => false,
        }
    }

    #[must_use]
    fn is_cutoff_or_video_shortcut_method(method_lower: &str) -> bool {
        const SHORTCUT_METHODS: &str = "cutoff res resonance decay timbre mix drive drv gain gain_db db vol volume pan room damp feedback fb frequency freq width wid pitch depth thresh threshold wave waveform vowel palette scene preset spectrum_mode spectrum scope_mode scope color_theme theme hue_shift hue mirror_mode mirror bloom glow kaleidoscope kaleido reactivity camera_shake shake zoom rotation aberration vignette speed contrast strobe morph shape_morph geometry_morph target_scene scene_b morph_target next_scene blend_scene scene_mix crossfade scene_blend morph_mix transition_mode transition morph_style blend_mode";
        SHORTCUT_METHODS
            .split_whitespace()
            .any(|w| w == method_lower)
    }

    fn try_eval_filter_or_env_automation_method(
        &mut self,
        method_lower: &str,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> FilterOrEnvDispatch {
        let res = match method_lower {
            METHOD_LPF | "lowpass" | METHOD_HPF | "highpass"
                if Self::is_filter_device_call(args, named_args) =>
            {
                self.eval_auto_dsp_chain(method_lower, target_id, obj, args, named_args, env)
            }
            METHOD_LPF | "lowpass" => {
                Some(self.eval_auto_lpf(target_id, obj, args, named_args, env))
            }
            METHOD_HPF | "highpass" => {
                Some(self.eval_auto_hpf(target_id, obj, args, named_args, env))
            }
            METHOD_DIVE => Some(self.eval_auto_dive(target_id, obj, args, named_args, env)),
            METHOD_OPEN => Some(self.eval_auto_open(target_id, obj, args, named_args, env)),
            METHOD_CLOSE => Some(self.eval_auto_close(target_id, obj, args, named_args, env)),
            METHOD_ADSR | "envelope" => {
                Some(self.eval_auto_adsr(target_id, obj, args, named_args, env))
            }
            METHOD_ATTACK | METHOD_SUSTAIN | METHOD_RELEASE => Some(self.eval_auto_envelope_param(
                method_lower,
                target_id,
                obj,
                args,
                named_args,
                env,
            )),
            METHOD_VIBRATO => Some(self.eval_auto_vibrato(target_id, obj, args, named_args, env)),
            _ => return FilterOrEnvDispatch::Unhandled,
        };
        FilterOrEnvDispatch::Handled(res)
    }

    /// Dispatch automation method calls to per-method handlers.
    pub(crate) fn eval_automation_methods(
        &mut self,
        receiver: &AutomationReceiver<'_>,
        method_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let (object, target_id, obj) = (receiver.binding, receiver.target_id, receiver.value);
        if let Some(res) =
            self.try_eval_arrow_sweep(object, method_lower, target_id, args, named_args, env)
        {
            return Some(res);
        }
        if let FilterOrEnvDispatch::Handled(res) = self.try_eval_filter_or_env_automation_method(
            method_lower,
            target_id,
            obj,
            args,
            named_args,
            env,
        ) {
            return res;
        }
        match method_lower {
            CALLEE_AUTOMATE | METHOD_RAMP | METHOD_SWEEP => {
                Some(self.eval_auto_ramp(target_id, obj, args, named_args, env))
            }
            KW_FILTER => Some(self.eval_auto_filter(target_id, obj, args, named_args, env)),
            METHOD_LFO => Some(self.eval_auto_lfo_module(target_id, obj, args, named_args, env)),
            KW_SEQ | "sequence" => {
                self.eval_auto_seq(method_lower, target_id, obj, args, named_args, env)
            }
            METHOD_SET => {
                Some(self.eval_auto_set(method_lower, target_id, obj, args, named_args, env))
            }
            "shader" | "pixel_shader" | "sdf" | "sdf_shader" => {
                Some(self.eval_auto_video_shader(method_lower, target_id, obj, args, env))
            }
            PARAM_GAIN | METHOD_WIDTH | METHOD_WID
                if self.is_utility_device_chain_call(
                    object,
                    method_lower,
                    target_id,
                    args,
                    named_args,
                    env,
                ) =>
            {
                let callee = if method_lower == METHOD_WID {
                    METHOD_WIDTH
                } else {
                    method_lower
                };
                self.eval_auto_dsp_chain(callee, target_id, obj, args, named_args, env)
            }
            _ if Self::is_cutoff_or_video_shortcut_method(method_lower) => self
                .eval_auto_cutoff_shortcuts(object, method_lower, target_id, args, named_args, env),
            "band1" | "band2" | "band3" | "band4" => {
                Some(self.eval_auto_eq_band(method_lower, target_id, args, named_args, env))
            }
            "osc" => Some(self.eval_auto_osc(target_id, args, named_args, env)),
            "morph_xy" => Some(self.eval_auto_morph_xy(target_id, args, named_args, env)),
            "tempo_ramp" | "bpm_ramp" => {
                self.eval_builtin_tempo_ramp(args, named_args, env);
                Some(RuntimeValue::NodeRef(target_id.to_string()))
            }
            METHOD_SEND => Some(self.eval_auto_send(target_id, obj, args, named_args, env)),
            "chop" | "slice" if !self.is_sampler_target(target_id) => {
                Some(RuntimeValue::NodeRef(target_id.to_string()))
            }
            _ if self.is_declared_param_setter_call(
                object,
                target_id,
                method_lower,
                args,
                named_args,
            ) =>
            {
                self.eval_auto_cutoff_shortcuts(
                    object,
                    method_lower,
                    target_id,
                    args,
                    named_args,
                    env,
                )
            }
            _ => self.eval_auto_dsp_chain(method_lower, target_id, obj, args, named_args, env),
        }
    }
    /// Detects a canonical arrow-sweep (`a -> b`) argument and routes it through the shared ramp
    /// scheduler as a ramp on `method_lower`'s parameter (SPEC §0.4). Returns `None` when no
    /// `Sweep` argument is present, so the normal method table handles the call.
    /// Resolves the active parameter value of `target_id.param_name` at `at_beat` (`ML.39`).
    #[must_use]
    pub(crate) fn current_param_value_at(
        &self,
        target_id: &str,
        param_name: &str,
        at_beat: f64,
        fallback: f64,
    ) -> f64 {
        let min_start = self.enclosing_section_min_beat(at_beat);
        Self::lookup_param_value_in_events(&self.events, target_id, param_name, at_beat, min_start)
            .unwrap_or_else(|| self.lookup_node_param_fallback(target_id, param_name, fallback))
    }

    #[must_use]
    pub(crate) fn enclosing_section_min_beat(&self, at_beat: f64) -> Option<f64> {
        if self.current_section_duration.is_none()
            || matches!(
                self.opening_song_section,
                crate::evaluator::statements::OpeningSongSection::Sequential
            )
        {
            return None;
        }
        self.recorded_sections
            .values()
            .map(|&(s, _)| s)
            .filter(|&s| s <= at_beat + 1.0e-6)
            .fold(None, |acc: Option<f64>, s| {
                Some(acc.map_or(s, |a| a.max(s)))
            })
    }

    #[must_use]
    pub(crate) fn lookup_param_value_in_events(
        events: &[ScheduledEvent],
        target_id: &str,
        param_name: &str,
        at_beat: f64,
        min_start_beat: Option<f64>,
    ) -> Option<f64> {
        let mut best: Option<(f64, f64, usize, &ScheduledEvent)> = None;
        for (idx, ev) in events.iter().enumerate() {
            if ev.event_type != EVENT_AUTOMATE
                || ev.target_id != target_id
                || ev
                    .params
                    .get(PARAM_PARAMETER)
                    .and_then(serde_json::Value::as_str)
                    != Some(param_name)
            {
                continue;
            }
            let sb = ev
                .params
                .get(PARAM_START_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ev.time_in_beats);
            if sb > at_beat + 1.0e-6 || min_start_beat.is_some_and(|m| sb < m - 1.0e-6) {
                continue;
            }
            if ev
                .params
                .get(PARAM_FROM)
                .and_then(serde_json::Value::as_f64)
                .is_none()
                || ev
                    .params
                    .get(PARAM_TO)
                    .and_then(serde_json::Value::as_f64)
                    .is_none()
            {
                continue;
            }
            let eb = ev
                .params
                .get(PARAM_END_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(sb);
            if best.is_none_or(|(b_eb, b_sb, b_idx, _)| {
                eb > b_eb + 1.0e-9
                    || ((eb - b_eb).abs() <= 1.0e-9
                        && (sb > b_sb + 1.0e-9 || ((sb - b_sb).abs() <= 1.0e-9 && idx > b_idx)))
            }) {
                best = Some((eb, sb, idx, ev));
            }
        }
        let (end_beat, start_beat, _, ev) = best?;
        let from = ev
            .params
            .get(PARAM_FROM)
            .and_then(serde_json::Value::as_f64)?;
        let to = ev
            .params
            .get(PARAM_TO)
            .and_then(serde_json::Value::as_f64)?;
        let curve = ev
            .params
            .get(PARAM_CURVE)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("smooth");
        let unit_str = ev.params.get("unit").and_then(serde_json::Value::as_str);
        let shape = crate::automation_shape::AutomationShape::from_curve_name(curve);
        let progress = if at_beat >= end_beat - 1.0e-6 || end_beat <= start_beat + 1.0e-6 {
            1.0
        } else {
            crate::automation_shape::span_progress(start_beat, end_beat, at_beat)
        };
        if unit_str == Some("db") {
            Some(f64::from(shape.value_at_db_linear_gain(
                from as f32,
                to as f32,
                progress,
            )))
        } else {
            Some(f64::from(shape.value_at_with_log_hz(
                from as f32,
                to as f32,
                progress,
                param_name,
                unit_str == Some("hz"),
            )))
        }
    }

    #[must_use]
    pub(crate) fn lookup_node_param_fallback(
        &self,
        target_id: &str,
        param_name: &str,
        fallback: f64,
    ) -> f64 {
        let Some(n) = self.nodes.get(target_id) else {
            return fallback;
        };
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&n.module_type);
        let alias_resolved =
            crate::audio_engine_bridge::resolve_parameter_name(&canonical, param_name);
        if let Some(explicit) = n
            .params
            .get(param_name)
            .or_else(|| n.params.get(&alias_resolved))
            .or_else(|| {
                (param_name == PARAM_HPF_CUTOFF)
                    .then(|| n.params.get(PARAM_CUTOFF))
                    .flatten()
            })
            .and_then(serde_json::Value::as_f64)
        {
            return explicit;
        }
        if canonical == crate::types::constants::MODULE_DRUM_MACHINE
            && let Some(pad_default) = Self::drum_subpad_default_fallback(&n.params, param_name)
        {
            return pad_default;
        }
        let resolved_param =
            crate::audio_engine_bridge::resolve_automatable_parameter(&canonical, param_name)
                .unwrap_or(alias_resolved);
        if let Some(spawn_default) = crate::audio_engine_bridge::default_spawned_node_param_si(
            &n.module_type,
            &n.params,
            &resolved_param,
        ) {
            return spawn_default;
        }
        if let Some(def) = crate::audio_engine_bridge::module_registry()
            .get_parameter_definition(&canonical, &resolved_param)
        {
            return match def.unit_kind() {
                audio_engine::graph::ParamUnit::Milliseconds => {
                    f64::from(def.default)
                        / f64::from(audio_engine::graph::ParamUnit::MILLISECONDS_PER_SECOND)
                }
                _ => f64::from(def.default),
            };
        }
        fallback
    }

    #[must_use]
    pub(crate) fn is_drum_machine_node(&self, node_id: &str) -> bool {
        self.nodes.get(node_id).is_some_and(|n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                == crate::types::constants::MODULE_DRUM_MACHINE
        })
    }

    /// Evaluates a target-only parameter or macro ramp (`lead.cutoff -> 4khz`, `energy -> 1.0`, `SPEC.md` §11).
    pub(crate) fn try_eval_member_arrow_sweep(
        &mut self,
        expr: &Expression,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        if !matches!(expr, Expression::Sweep { .. }) {
            return None;
        }
        let mut segments = Vec::new();
        collect_sweep_segs(expr, &mut segments);
        match &segments.first()?.from {
            Expression::Identifier { name, .. } => {
                let macro_def = Self::find_macro_def(name, env)?;
                Some(self.eval_macro_sweep(&macro_def, expr, true, env))
            }
            Expression::MemberAccess {
                object, property, ..
            } => {
                let obj = match self.resolve_device_path(object, env) {
                    Some(device_id) => RuntimeValue::NodeRef(device_id),
                    None => self.eval_expression(object, env),
                };
                let base_prop = Self::canonical_automation_param_alias(property);
                let (target_id, param_name) = match obj {
                    RuntimeValue::NodeRef(id) => (id, base_prop),
                    RuntimeValue::ParamTarget {
                        node_id,
                        param_name: sub_name,
                    } => {
                        let full = if self.is_drum_machine_node(&node_id)
                            && crate::audio_engine_bridge::drum_params::is_known_drum_voice(
                                &sub_name,
                            ) {
                            alloc::format!("{}.{base_prop}", sub_name.trim().to_ascii_lowercase())
                        } else {
                            base_prop
                        };
                        (node_id, full)
                    }
                    other => (other.as_str(), base_prop),
                };
                let resolved_tgt = self.resolve_member_param_node(object, &target_id, &param_name);
                if param_name == "voicing" && !self.is_chordifier_node(&resolved_tgt) {
                    return Some(self.eval_voicing_sweep_segments(
                        &target_id,
                        &segments,
                        Some(0.0),
                        None,
                        env,
                    ));
                }
                let sweep_obj = RuntimeValue::ParamTarget {
                    node_id: resolved_tgt,
                    param_name,
                };
                Some(self.schedule_sweep_segments(
                    SweepScheduleRequest {
                        target_id: &target_id,
                        sweep_obj: &sweep_obj,
                        segments,
                        omit_first_from: true,
                        fallback_dur_expr: None,
                        named_args: None,
                    },
                    env,
                ))
            }
            _ => None,
        }
    }

    pub(crate) fn try_eval_arrow_sweep(
        &mut self,
        object: &Expression,
        method_lower: &str,
        target_id: &str,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        if matches!(
            method_lower,
            METHOD_VEL
                | METHOD_VELOCITY
                | METHOD_GAIN_VEL
                | METHOD_CRESCENDO
                | METHOD_SWELL
                | METHOD_DECRESCENDO
                | METHOD_FADE_VEL
        ) || (method_lower == "voicing" && !self.is_chordifier_node(target_id))
        {
            return None;
        }
        let sweep_idx = args
            .iter()
            .position(|a| matches!(a, Expression::Sweep { .. }))?;
        let mut segments = Vec::new();
        collect_sweep_segs(&args[sweep_idx], &mut segments);
        if segments.is_empty() {
            return None;
        }
        let effective_param = if !method_lower.contains('.')
            && self.is_drum_machine_node(target_id)
            && let Expression::MemberAccess {
                property: sub_voice,
                ..
            } = object
            && crate::audio_engine_bridge::drum_params::is_known_drum_voice(sub_voice)
        {
            alloc::format!("{}.{method_lower}", sub_voice.trim().to_ascii_lowercase())
        } else {
            method_lower.to_string()
        };
        let resolved_target = self.resolve_member_param_node(object, target_id, &effective_param);
        let sweep_obj = RuntimeValue::ParamTarget {
            node_id: resolved_target,
            param_name: effective_param,
        };
        Some(self.schedule_sweep_segments(
            SweepScheduleRequest {
                target_id,
                sweep_obj: &sweep_obj,
                segments,
                omit_first_from: false,
                fallback_dur_expr: args.get(sweep_idx + 1).cloned(),
                named_args,
            },
            env,
        ))
    }

    fn schedule_sweep_segments(
        &mut self,
        req: SweepScheduleRequest<'_>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let SweepScheduleRequest {
            target_id,
            sweep_obj,
            segments,
            omit_first_from,
            fallback_dur_expr,
            named_args,
        } = req;
        let initial_start = named_args
            .and_then(|n| n.get("start").or_else(|| n.get("start_beat")))
            .map_or(0.0, |e| self.eval_expression(e, env).as_f64());
        let mut accumulated_dur = 0.0;
        let mut last_res = RuntimeValue::NodeRef(target_id.to_string());
        let chain_curve = segments.iter().rev().find_map(|s| s.curve.clone());
        let seg_count = segments.len();
        let split_seg_beats =
            if seg_count > 1 && segments[..seg_count - 1].iter().all(|s| s.dur.is_none()) {
                if let Some(total_expr) = segments
                    .last()
                    .and_then(|s| s.dur.as_ref())
                    .or(fallback_dur_expr.as_ref())
                {
                    Some(self.eval_expression(total_expr, env).as_f64() / (seg_count as f64))
                } else {
                    Some(self.current_section_duration.unwrap_or(16.0) / (seg_count as f64))
                }
            } else {
                None
            };
        for (idx, seg) in segments.into_iter().enumerate() {
            let mut synth_named: HashMap<alloc::string::String, Expression> =
                named_args.map_or_else(HashMap::new, Clone::clone);
            if !omit_first_from || idx > 0 {
                synth_named.insert(PARAM_FROM.to_string(), seg.from);
            } else {
                synth_named.remove(PARAM_FROM);
            }
            synth_named.insert(PARAM_TO.to_string(), seg.to);
            let seg_dur_beats = if let Some(each_beats) = split_seg_beats {
                synth_named.insert(
                    PARAM_DUR.to_string(),
                    Expression::NumberLiteral {
                        value: each_beats,
                        unit: None,
                        loc: seg.loc.clone(),
                    },
                );
                each_beats
            } else {
                let seg_dur_expr = seg.dur.or_else(|| fallback_dur_expr.clone());
                let beats = if let Some(d) = seg_dur_expr.as_ref() {
                    self.eval_expression(d, env).as_f64()
                } else {
                    let sec_dur = self.current_section_duration.unwrap_or(16.0);
                    if accumulated_dur < sec_dur - 1e-6 {
                        sec_dur - accumulated_dur
                    } else {
                        sec_dur
                    }
                };
                let dur_node = seg_dur_expr.unwrap_or_else(|| Expression::NumberLiteral {
                    value: beats,
                    unit: None,
                    loc: seg.loc.clone(),
                });
                synth_named.insert(PARAM_DUR.to_string(), dur_node);
                beats
            };
            if let Some(c) = seg.curve.or_else(|| chain_curve.clone()) {
                synth_named.insert(PARAM_CURVE.to_string(), c);
            }
            synth_named.insert(
                "start_beat".to_string(),
                Expression::NumberLiteral {
                    value: initial_start + accumulated_dur,
                    unit: None,
                    loc: seg.loc,
                },
            );
            last_res = self.eval_auto_ramp(target_id, sweep_obj, &[], Some(&synth_named), env);
            accumulated_dur += seg_dur_beats;
        }
        last_res
    }

    fn resolve_auto_ramp_target_and_param(
        &mut self,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> (alloc::string::String, alloc::string::String) {
        let is_resolved_param_target = matches!(obj, RuntimeValue::ParamTarget { .. });
        let (raw_tgt, raw_param) = match obj {
            RuntimeValue::ParamTarget {
                node_id,
                param_name,
            } => (node_id.clone(), param_name.clone()),
            RuntimeValue::NodeRef(id) => {
                let p_name = if let Some(first_expr) = args.first() {
                    self.eval_expression(first_expr, env).as_str()
                } else if let Some(named_param) =
                    named_args.and_then(|n| n.get("param").or_else(|| n.get(PARAM_PARAMETER)))
                {
                    self.eval_expression(named_param, env).as_str()
                } else {
                    PARAM_MIX.to_string()
                };
                (id.clone(), p_name)
            }
            _ => (target_id.to_string(), PARAM_CUTOFF.to_string()),
        };
        let mut param_name = Self::canonical_automation_param_alias(&raw_param);
        let tgt = if is_resolved_param_target {
            raw_tgt
        } else {
            self.resolve_chain_param_node(&raw_tgt, &param_name)
        };
        if let Some(node) = self.nodes.get(&tgt) {
            let from_e = named_args.and_then(|n| n.get(PARAM_FROM));
            let to_e = named_args
                .and_then(|n| {
                    n.get(PARAM_TO)
                        .or_else(|| n.get("y"))
                        .or_else(|| n.get("value"))
                })
                .or_else(|| args.first().or_else(|| args.get(1)));
            if from_e.is_some_and(|e| {
                crate::evaluator::positional_args::resolve_reverb_time_decay_key(
                    &node.module_type,
                    &param_name,
                    e,
                ) == "rt60"
            }) || to_e.is_some_and(|e| {
                crate::evaluator::positional_args::resolve_reverb_time_decay_key(
                    &node.module_type,
                    &param_name,
                    e,
                ) == "rt60"
            }) {
                param_name = alloc::string::String::from("rt60");
            }
        }
        (tgt, param_name)
    }

    fn eval_auto_ramp_duration_and_curve(
        &mut self,
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        start_offset: f64,
        env: &mut Environment,
    ) -> (f64, alloc::string::String) {
        let duration_beats = if let Some(dur_expr) = named_args.and_then(|n| {
            n.get(PARAM_DUR)
                .or_else(|| n.get(PARAM_DURATION))
                .or_else(|| n.get("len"))
                .or_else(|| n.get("length"))
        }) {
            self.eval_expression(dur_expr, env).as_f64()
        } else if let Some(end_expr) =
            named_args.and_then(|n| n.get("end").or_else(|| n.get("end_beat")))
        {
            (self.eval_expression(end_expr, env).as_f64() + self.current_loop_offset - start_offset)
                .max(0.0001)
        } else if let Some(x_expr) = named_args.and_then(|n| n.get("x")) {
            let x_norm = self.eval_expression(x_expr, env).as_f64().clamp(0.0, 1.0);
            (x_norm * self.current_section_duration.unwrap_or(4.0)).max(0.25)
        } else {
            self.current_section_duration.unwrap_or(16.0)
        };
        let curve = if let Some(c_expr) = named_args.and_then(|n| n.get(PARAM_CURVE)) {
            self.eval_expression(c_expr, env)
                .as_str()
                .trim_start_matches('#')
                .to_string()
        } else {
            "smooth".to_string()
        };
        (duration_beats, curve)
    }

    fn emit_section_auto_ramp_event(
        &mut self,
        tgt: &str,
        param_name: &str,
        curve: crate::evaluator::events_scheduling::AutomationCurve<'_>,
        start_offset: f64,
        unit_tag: Option<&str>,
        implicit_fallback: Option<f64>,
    ) {
        events_scheduling::schedule_automation(
            tgt,
            param_name,
            curve,
            start_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        if let Some(last_evt) = self.events.last_mut() {
            last_evt
                .params
                .insert("source".to_string(), serde_json::Value::from("section"));
            if let Some(u) = unit_tag {
                last_evt
                    .params
                    .insert("unit".to_string(), serde_json::Value::from(u));
            }
            if let Some(fb) = implicit_fallback {
                last_evt
                    .params
                    .insert("implicit_from".to_string(), serde_json::Value::from(true));
                last_evt
                    .params
                    .insert("implicit_fallback".to_string(), serde_json::Value::from(fb));
            }
        }
    }

    fn eval_auto_ramp_from_and_to(
        &mut self,
        (tgt, canonical_tgt_mod, param_name): (&str, &str, &str),
        (is_freq_param, is_linear_gain): (bool, bool),
        (default_fallback, start_offset): (f64, f64),
        (from_expr_opt, to_expr_opt): (Option<&Expression>, Option<&Expression>),
        env: &mut Environment,
    ) -> (f64, f64, bool, bool) {
        let decibel_opt = |opt: Option<&Expression>, e: &Environment| {
            opt.and_then(|ex| {
                decibel_literal_value(ex)
                    .or_else(|| crate::evaluator::decibels::decibel_expr_in_env(ex, e))
            })
        };
        let (from_db_lit, to_db_lit) = if is_linear_gain {
            (
                decibel_opt(from_expr_opt, env),
                decibel_opt(to_expr_opt, env),
            )
        } else {
            (None, None)
        };
        let is_db_ramp = is_linear_gain && (from_db_lit.is_some() || to_db_lit.is_some());
        let mut resolved_scene_tag = false;
        let target_meta = (canonical_tgt_mod, param_name);
        let from_val = if is_db_ramp {
            if let Some(lit_db) = from_db_lit {
                lit_db
            } else {
                let lin = if let Some(fe) = from_expr_opt {
                    self.eval_auto_val_item(
                        fe,
                        target_meta,
                        is_freq_param,
                        &mut resolved_scene_tag,
                        env,
                    )
                } else {
                    self.current_param_value_at(tgt, param_name, start_offset, default_fallback)
                };
                linear_amplitude_to_db(lin)
            }
        } else if let Some(fe) = from_expr_opt {
            let raw = self.eval_auto_val_item(
                fe,
                target_meta,
                is_freq_param,
                &mut resolved_scene_tag,
                env,
            );
            self.normalize_drum_ramp_endpoint(tgt, canonical_tgt_mod, param_name, fe, raw)
        } else {
            self.current_param_value_at(tgt, param_name, start_offset, default_fallback)
        };
        let to_val = if is_db_ramp {
            to_db_lit.unwrap_or_else(|| {
                to_expr_opt.map_or(0.0, |te| {
                    let lin = self.eval_auto_val_item(
                        te,
                        target_meta,
                        is_freq_param,
                        &mut resolved_scene_tag,
                        env,
                    );
                    linear_amplitude_to_db(lin)
                })
            })
        } else if let Some(te) = to_expr_opt {
            let raw = self.eval_auto_val_item(
                te,
                target_meta,
                is_freq_param,
                &mut resolved_scene_tag,
                env,
            );
            self.normalize_drum_ramp_endpoint(tgt, canonical_tgt_mod, param_name, te, raw)
        } else {
            1.0
        };
        (from_val, to_val, is_db_ramp, resolved_scene_tag)
    }

    #[must_use]
    fn classify_auto_ramp_param(
        &self,
        tgt: &str,
        param_name: &str,
    ) -> (alloc::string::String, bool, bool, bool, f64) {
        let leaf_param = param_name.rsplit('.').next().unwrap_or(param_name);
        let is_freq = matches!(
            leaf_param,
            PARAM_CUTOFF
                | PARAM_CUT
                | PARAM_FREQ
                | PARAM_FREQUENCY
                | PARAM_BRIGHTNESS
                | PARAM_TONE
                | PARAM_PITCH
        );
        let tgt_mod = self
            .nodes
            .get(tgt)
            .map_or_else(alloc::string::String::new, |n| n.module_type.clone());
        let canon_mod = crate::audio_engine_bridge::resolve_canonical_module(&tgt_mod);
        let is_pitch_leaf = matches!(
            leaf_param,
            PARAM_PITCH | crate::types::constants::PARAM_TUNE
        );
        let is_poly_pitch =
            canon_mod == crate::types::constants::MODULE_POLY_SYNTH && is_pitch_leaf;
        let is_lin_gain =
            crate::audio_engine_bridge::is_linear_amplitude_param(&tgt_mod, param_name);
        let fallback = if is_lin_gain || is_poly_pitch {
            1.0
        } else if canon_mod == crate::types::constants::MODULE_DRUM_MACHINE && is_pitch_leaf {
            0.5
        } else {
            0.0
        };
        (canon_mod, is_freq, is_poly_pitch, is_lin_gain, fallback)
    }

    pub(crate) fn eval_auto_ramp(
        &mut self,
        target_id: &str,
        obj: &RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<alloc::string::String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let (tgt, param_name) =
            self.resolve_auto_ramp_target_and_param(target_id, obj, args, named_args, env);
        if let Some(cfg) = self.nodes.get(&tgt)
            && let Some(d) = crate::audio_engine_bridge::validate_automation_parameter(
                &cfg.module_type,
                &param_name,
                1,
                1,
            )
        {
            self.diagnostics.push(d);
        }
        let start_offset = named_args
            .and_then(|n| n.get("start").or_else(|| n.get("start_beat")))
            .map_or(self.current_loop_offset, |e| {
                self.eval_expression(e, env).as_f64() + self.current_loop_offset
            });
        let (canon_mod, is_freq, is_poly_pitch, is_lin_gain, fallback) =
            self.classify_auto_ramp_param(&tgt, &param_name);
        let from_e = named_args.and_then(|n| n.get(PARAM_FROM));
        let to_e = named_args
            .and_then(|n| {
                n.get(PARAM_TO)
                    .or_else(|| n.get("y"))
                    .or_else(|| n.get("value"))
            })
            .or_else(|| args.first().or_else(|| args.get(1)));
        let implicit_fb = (from_e.is_none()
            && self
                .enclosing_section_min_beat(start_offset)
                .is_some_and(|m| {
                    Self::lookup_param_value_in_events(
                        &self.events,
                        &tgt,
                        &param_name,
                        start_offset,
                        Some(m),
                    )
                    .is_none()
                }))
        .then_some(fallback);
        let (from_val, to_val, is_db_ramp, resolved_scene_tag) = self.eval_auto_ramp_from_and_to(
            (&tgt, &canon_mod, &param_name),
            (is_freq, is_lin_gain),
            (fallback, start_offset),
            (from_e, to_e),
            env,
        );
        let (duration_beats, curve) =
            self.eval_auto_ramp_duration_and_curve(named_args, start_offset, env);
        let ramp_curve = crate::evaluator::events_scheduling::AutomationCurve {
            from: from_val,
            to: to_val,
            duration_beats,
            curve: &curve,
        };
        if canon_mod == audio_engine::modules::names::MODULE_VIDEO_OUT
            && (param_name == "palette" || resolved_scene_tag)
        {
            return self.schedule_video_scene_morph_ramp(
                &tgt,
                ramp_curve,
                start_offset,
                named_args,
                env,
            );
        }
        let is_st = |e: &Expression| {
            crate::evaluator::positional_args::classify_drum_pitch_expr_unit(e)
                == crate::evaluator::positional_args::DrumPitchExprUnit::Semitones
        };
        let unit_tag = if is_db_ramp {
            Some("db")
        } else if is_poly_pitch
            && from_val > 0.0
            && to_val > 0.0
            && (from_e.is_some_and(is_st) || to_e.is_some_and(is_st))
        {
            Some("hz")
        } else {
            None
        };
        self.emit_section_auto_ramp_event(
            &tgt,
            &param_name,
            ramp_curve,
            start_offset,
            unit_tag,
            implicit_fb,
        );
        RuntimeValue::NodeRef(tgt)
    }
}

pub(crate) mod chain_stages;
pub(crate) mod filter_and_lfo;
pub(crate) mod step_sequences;
pub(crate) mod sweeps_and_fades;

#[cfg(test)]
mod tests;
