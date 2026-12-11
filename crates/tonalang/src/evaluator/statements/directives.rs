//! Global setting directives (`bpm`, `root`, `scale`, `meter`, `kit`, `loop`, `arrange`, `limiter_ceiling`).

use super::{
    super::{DIRECTIVE_VALUE_RAW, Program},
    DIRECTIVE_VALUE_OFF, DIRECTIVE_VALUE_ON, Environment, Evaluator, Expression, KW_ACTIVE,
    KW_ARRANGE, KW_AUTOMIX, KW_BPM, KW_CUE, KW_FOCUS, KW_GROOVE, KW_KIT, KW_LOOP, KW_MASTERING,
    KW_METER, KW_PLAY, KW_ROOT, KW_SCALE, KW_SECTION, KW_SOLO_SECTION, KW_SWING, RuntimeValue,
    SchedulerAutomationCurve, Statement, String, ToString, Vec, format, kits, midi_to_note_name,
    schedule_automation,
};

const BOOL_FALSE_STR: &str = "false";
const BOOL_TRUE_STR: &str = "true";
const BOOL_ZERO_STR: &str = "0";
const BOOL_ONE_STR: &str = "1";
const BOOL_ONE_NUM: f64 = 1.0;
const BOOL_NUM_EPSILON: f64 = 1.0e-9;

const BPM_MIN: f64 = 1.0;
const BPM_MAX: f64 = 999.0;
const BPM_PCT_FLOOR: f64 = 0.05;
const BPM_PCT_DIVISOR: f64 = 100.0;
const DEFAULT_SWEEP_BEATS: f64 = 16.0;
const MIN_SWEEP_BEATS: f64 = 0.25;
const DEFAULT_RNG_SEED: u64 = 0x1337_cafe;
const TUNING_MIN_HZ: f64 = 220.0;
const TUNING_MAX_HZ: f64 = 880.0;
const TUNING_STANDARD_HZ: f64 = 440.0;
const TUNING_VERDI_HZ: f64 = 432.0;
const TUNING_BAROQUE_HZ: f64 = 415.0;
const CEILING_MIN_DB: f64 = -24.0;
const CEILING_MAX_DB: f64 = 0.0;
const CUSTOM_SCALE_CENTS_THRESHOLD: f64 = 24.0;
const CENTS_PER_SEMITONE: f64 = 100.0;

use crate::{
    analysis::DeliveryTarget,
    evaluator::routing_graph::{
        CUSTOM_SCALE_PREFIX, TUNING_A4_HZ_KEY, TUNING_SYSTEM_KEY, TuningSystem,
    },
};

/// `MasterBus` character preset implied by a `mastering:` directive value (numeric `preset`
/// parameter of the engine master bus).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MasterCharacterPreset {
    Auto,
    Club,
    Warm,
    Dynamic,
    Cinematic,
    Transparent,
}

impl MasterCharacterPreset {
    const fn as_param(self) -> f64 {
        match self {
            Self::Auto => 0.0,
            Self::Club => 1.0,
            Self::Warm => 2.0,
            Self::Dynamic => 3.0,
            Self::Cinematic => 4.0,
            Self::Transparent => 5.0,
        }
    }

    /// Character preset that best serves a genre/delivery gate target when the script does not
    /// declare its own `master = MasterBus(preset: ...)`.
    const fn for_target(target: DeliveryTarget) -> Self {
        match target {
            DeliveryTarget::Auto | DeliveryTarget::Streaming | DeliveryTarget::Mobile => Self::Auto,
            DeliveryTarget::Club => Self::Club,
            DeliveryTarget::DeepHouse
            | DeliveryTarget::DubTechno
            | DeliveryTarget::Lofi
            | DeliveryTarget::BoomBap => Self::Warm,
            DeliveryTarget::Ambient => Self::Cinematic,
        }
    }
}

/// Fully resolved `mastering:` directive: master processing mode plus the analysis gate target.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MasteringDirective {
    /// `mastering: #raw` bypasses master EQ/compression/auto-gain.
    raw: bool,
    /// Implied master character preset (ignored when the script declares its own preset).
    preset: Option<MasterCharacterPreset>,
    /// Genre/delivery profile used by `tona-render --analyze` tonal and translation gates.
    target: Option<DeliveryTarget>,
}

impl MasteringDirective {
    const CHARACTER_ONLY: &'static [(&'static [&'static str], MasterCharacterPreset)] = &[
        (
            &["warm", "analog", "vintage", "retro"],
            MasterCharacterPreset::Warm,
        ),
        (&["dynamic"], MasterCharacterPreset::Dynamic),
        (
            &["transparent", "flat", "clean", "reference", "neutral"],
            MasterCharacterPreset::Transparent,
        ),
    ];

    /// Parses a cleaned (lowercase, `#`-stripped) directive value; `None` when unrecognized.
    fn parse(clean: &str) -> Option<Self> {
        if clean == DIRECTIVE_VALUE_RAW {
            return Some(Self {
                raw: true,
                preset: None,
                target: None,
            });
        }
        if clean == DIRECTIVE_VALUE_ON || clean == "default" {
            return Some(Self {
                raw: false,
                preset: Some(MasterCharacterPreset::Auto),
                target: Some(DeliveryTarget::Auto),
            });
        }
        if let Some((_, preset)) = Self::CHARACTER_ONLY
            .iter()
            .find(|(aliases, _)| aliases.iter().any(|a| a.eq_ignore_ascii_case(clean)))
        {
            return Some(Self {
                raw: false,
                preset: Some(*preset),
                target: Some(DeliveryTarget::Auto),
            });
        }
        let target = DeliveryTarget::parse_label(clean)?;
        Some(Self {
            raw: false,
            preset: Some(MasterCharacterPreset::for_target(target)),
            target: Some(target),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ParsedTuningDirective {
    Hz(f64),
    System(TuningSystem),
}

#[must_use]
fn parse_automix_directive_str(raw: &str) -> Option<bool> {
    let clean = raw
        .trim()
        .trim_start_matches(['#', ':'])
        .to_ascii_lowercase();
    match clean.as_str() {
        DIRECTIVE_VALUE_OFF | BOOL_FALSE_STR | BOOL_ZERO_STR => Some(true),
        DIRECTIVE_VALUE_ON | BOOL_TRUE_STR | BOOL_ONE_STR => Some(false),
        _ => None,
    }
}

#[must_use]
fn parse_automix_runtime_value(val: &RuntimeValue) -> Option<bool> {
    match val {
        RuntimeValue::Bool(enabled) => Some(!enabled),
        RuntimeValue::Number(n) if n.abs() < BOOL_NUM_EPSILON => Some(true),
        RuntimeValue::Number(n) if (*n - BOOL_ONE_NUM).abs() < BOOL_NUM_EPSILON => Some(false),
        _ => parse_automix_directive_str(&val.as_str()),
    }
}

#[must_use]
fn extract_static_directive_str(value: &Expression) -> Option<String> {
    match value {
        Expression::Identifier { name, .. } => Some(name.to_ascii_lowercase()),
        Expression::StringLiteral { value, .. } => Some(value.to_ascii_lowercase()),
        Expression::SymbolTag { tag, .. } => Some(tag.to_ascii_lowercase()),
        Expression::NumberLiteral {
            value: n,
            unit: None,
            ..
        } if n.abs() < BOOL_NUM_EPSILON => Some(BOOL_FALSE_STR.to_string()),
        Expression::NumberLiteral {
            value: n,
            unit: None,
            ..
        } if (*n - BOOL_ONE_NUM).abs() < BOOL_NUM_EPSILON => Some(BOOL_TRUE_STR.to_string()),
        _ => None,
    }
}

impl Evaluator {
    pub(crate) fn eval_stmt_global_setting(
        &mut self,
        setting: &str,
        value: &Expression,
        env: &mut Environment,
    ) {
        let val = self.eval_expression(value, env);
        match setting {
            KW_BPM => self.eval_stmt_bpm_setting(value, &val, env),
            KW_ROOT => {
                self.root = match value {
                    Expression::NoteLiteral { note, .. } => note.clone(),
                    Expression::Identifier { name, .. } => name.to_string(),
                    Expression::StringLiteral { value, .. } => value.clone(),
                    _ => {
                        if let RuntimeValue::Number(n) = val {
                            midi_to_note_name(n)
                        } else {
                            val.as_str()
                        }
                    }
                };
            }
            KW_SCALE => {
                if let RuntimeValue::Array(ref items) = val {
                    self.eval_custom_scale_array(items, value.location());
                } else {
                    let raw_scale = val.as_str();
                    self.scale = env
                        .resolve_symbol(&raw_scale)
                        .trim_start_matches(['#', ':'])
                        .to_string();
                }
            }
            KW_METER | "time_sig" | "time_signature" => {
                if let Some((num, den, bpb)) =
                    super::super::values::eval_time_signature_parts(self, value, env)
                {
                    self.beats_per_bar = bpb;
                    self.section_time_scales
                        .insert("__beats_per_bar".to_string(), bpb);
                    self.section_time_scales.insert(
                        crate::types::graph::METER_NUM_KEY.to_string(),
                        f64::from(num),
                    );
                    self.section_time_scales.insert(
                        crate::types::graph::METER_DEN_KEY.to_string(),
                        f64::from(den),
                    );
                }
            }
            KW_KIT | "genre" | "template" | "preset" => {
                let kit_name = val.as_str();
                if !self.try_expand_kit_macro(&kit_name, env) {
                    let resolved = env.resolve_symbol(&kit_name);
                    kits::apply_kit_preset(resolved, &mut self.nodes, &mut self.connections);
                }
            }
            KW_AUTOMIX => {
                if let Some(automix_off) = parse_automix_runtime_value(&val) {
                    if !self.opt_out_prescanned {
                        self.automix_off = automix_off;
                    }
                } else {
                    self.push_directive_warning(KW_AUTOMIX, &val.as_str(), value.location());
                }
            }
            KW_MASTERING => {
                let s = val.as_str().to_ascii_lowercase();
                let clean = s.trim_start_matches('#').trim_start_matches(':');
                if !self.apply_mastering_directive(clean) {
                    self.push_directive_warning(KW_MASTERING, &s, value.location());
                }
            }
            "entry" => self.eval_stmt_entry_setting(value, &val),
            KW_FOCUS | KW_PLAY | KW_LOOP | KW_ACTIVE | KW_SECTION | KW_SOLO_SECTION => {
                self.eval_stmt_focus_or_loop_setting(setting, value, &val, env);
            }
            KW_ARRANGE | "timeline" | "arrangement" => {
                self.eval_stmt_arrange_setting(value, &val, env);
            }
            KW_CUE => {
                self.cue_section = Some(
                    val.as_str()
                        .trim_start_matches('#')
                        .trim_start_matches(':')
                        .to_string(),
                );
            }
            KW_GROOVE => {
                self.global_groove = Some(
                    val.as_str()
                        .trim_start_matches('#')
                        .trim_start_matches(':')
                        .to_string(),
                );
            }
            KW_SWING => self.global_swing = Some(val.as_f64()),
            crate::audio_engine_bridge::drum_params::PARAM_SEED => {
                let s = val.as_f64();
                let resolved_seed = if s > 0.0 {
                    s.round() as u64
                } else {
                    DEFAULT_RNG_SEED
                };
                self.song_seed = Some(if s >= 0.0 { s.round() as u64 } else { 0 });
                self.rng = super::super::Rng::new(resolved_seed);
            }
            "tuning" | "a4_hz" => self.eval_stmt_tuning_setting(value, &val),
            "limiter_ceiling" => {
                let ceiling_db = val.as_f64().clamp(CEILING_MIN_DB, CEILING_MAX_DB);
                env.set(
                    "__limiter_ceiling_db".to_string(),
                    RuntimeValue::Number(ceiling_db),
                );
                self.apply_limiter_ceiling_to_master_nodes(ceiling_db, true);
            }
            _ => {}
        }
    }

    fn eval_stmt_bpm_setting(
        &mut self,
        value: &Expression,
        val: &RuntimeValue,
        env: &mut Environment,
    ) {
        match value {
            Expression::UnaryExpression {
                operator, argument, ..
            } => {
                if let Expression::NumberLiteral {
                    value: pct,
                    unit: Some(u),
                    ..
                } = argument.as_ref()
                    && u == "%"
                {
                    let factor = if operator == "-" {
                        (BOOL_ONE_NUM - pct / BPM_PCT_DIVISOR).max(BPM_PCT_FLOOR)
                    } else {
                        BOOL_ONE_NUM + pct / BPM_PCT_DIVISOR
                    };
                    self.bpm = (self.bpm * factor).clamp(BPM_MIN, BPM_MAX);
                } else {
                    let arg_val = self.eval_expression(argument, env).as_f64();
                    match operator.as_str() {
                        "*" if arg_val > 0.0 => {
                            self.bpm = (self.bpm * arg_val).clamp(BPM_MIN, BPM_MAX);
                        }
                        "/" if arg_val > 0.0 => {
                            self.bpm = (self.bpm / arg_val).clamp(BPM_MIN, BPM_MAX);
                        }
                        "+" => self.bpm = (self.bpm + arg_val).clamp(BPM_MIN, BPM_MAX),
                        "-" => self.bpm = (self.bpm - arg_val).clamp(BPM_MIN, BPM_MAX),
                        "*" | "/" => {}
                        _ => self.bpm = val.as_f64(),
                    }
                }
            }
            Expression::Sweep {
                from,
                to,
                dur,
                curve,
                ..
            } => {
                let raw_from = self.eval_expression(from, env).as_f64();
                let from_bpm = if raw_from > 0.0 { raw_from } else { self.bpm }.max(BPM_MIN);
                let to_bpm = self.eval_expression(to, env).as_f64().max(BPM_MIN);
                let default_dur = self.current_section_duration.unwrap_or(DEFAULT_SWEEP_BEATS);
                let dur_beats = match dur.as_ref() {
                    Some(d) => self.eval_expression(d, env).as_f64().max(MIN_SWEEP_BEATS),
                    None => default_dur,
                };
                let curve_str = curve.as_ref().map_or_else(
                    || "lin".to_string(),
                    |c| self.eval_expression(c, env).as_str(),
                );
                schedule_automation(
                    "master",
                    "bpm",
                    SchedulerAutomationCurve {
                        from: from_bpm,
                        to: to_bpm,
                        duration_beats: dur_beats,
                        curve: &curve_str,
                    },
                    self.current_loop_offset,
                    &mut self.events,
                    &mut self.current_loop_duration,
                );
                self.bpm = to_bpm;
                return;
            }
            _ => self.bpm = val.as_f64().clamp(BPM_MIN, BPM_MAX),
        }
        if let Some(sec_dur) = self.current_section_duration {
            let offset = self.current_loop_offset;
            self.events.retain(|ev| {
                !(ev.event_type == crate::types::constants::EVENT_AUTOMATE
                    && ev.params.get("parameter").and_then(|v| v.as_str()) == Some(KW_BPM)
                    && (ev.time_in_beats - offset).abs() < 1.0e-6
                    && ev
                        .params
                        .get("end_beat")
                        .and_then(serde_json::Value::as_f64)
                        .is_some_and(|eb| (eb - offset).abs() < 1.0e-6))
            });
            schedule_automation(
                "master",
                KW_BPM,
                SchedulerAutomationCurve {
                    from: self.bpm,
                    to: self.bpm,
                    duration_beats: sec_dur,
                    curve: crate::types::constants::CURVE_STEP,
                },
                offset,
                &mut self.events,
                &mut self.current_loop_duration,
            );
        }
    }

    fn eval_stmt_entry_setting(&mut self, value: &Expression, val: &RuntimeValue) {
        if let RuntimeValue::Number(n) = val {
            let bpb = self.beats_per_bar.max(BOOL_ONE_NUM);
            self.entry_beat = if matches!(value, Expression::NumberLiteral { .. }) {
                (*n - BOOL_ONE_NUM).max(0.0) * bpb
            } else {
                n.max(0.0)
            };
        } else {
            let sec = val
                .as_str()
                .trim_start_matches('#')
                .trim_start_matches(':')
                .to_string();
            if !sec.is_empty() {
                self.entry_section = Some(sec);
            }
        }
    }

    fn eval_stmt_focus_or_loop_setting(
        &mut self,
        setting: &str,
        value: &Expression,
        val: &RuntimeValue,
        env: &mut Environment,
    ) {
        if setting.eq_ignore_ascii_case(KW_LOOP) {
            if let Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } = value
                && operator == ".."
            {
                let bpb = self.beats_per_bar.max(BOOL_ONE_NUM);
                let s_bar = self.eval_expression(left, env).as_f64().max(BOOL_ONE_NUM);
                let e_bar = self
                    .eval_expression(right, env)
                    .as_f64()
                    .max(s_bar + BOOL_ONE_NUM);
                self.loop_region_beats =
                    Some(((s_bar - BOOL_ONE_NUM) * bpb, (e_bar - BOOL_ONE_NUM) * bpb));
                self.loop_enabled = true;
                return;
            }
            if val.as_str().eq_ignore_ascii_case(DIRECTIVE_VALUE_OFF) {
                self.loop_enabled = false;
                return;
            }
        }
        let mut names = Vec::new();
        if let Expression::ArrayLiteral { elements, .. } = value {
            for el in elements {
                let name = match el {
                    Expression::Identifier { name, .. } => name.to_string(),
                    Expression::StringLiteral { value: s, .. } => s.clone(),
                    Expression::SymbolTag { tag, .. } => tag.clone(),
                    _ => self.eval_expression(el, env).as_str(),
                };
                let clean = name
                    .trim_start_matches('#')
                    .trim_start_matches(':')
                    .to_string();
                if !clean.is_empty() {
                    names.push(clean);
                }
            }
        } else {
            let sec_name = val
                .as_str()
                .trim_start_matches('#')
                .trim_start_matches(':')
                .to_string();
            if !sec_name.is_empty() {
                names.push(sec_name);
            }
        }
        self.focused_sections.clone_from(&names);
        self.focused_section = names.first().cloned();
    }

    fn eval_stmt_arrange_setting(
        &mut self,
        value: &Expression,
        val: &RuntimeValue,
        env: &mut Environment,
    ) {
        let mut order = Vec::new();
        if let Expression::ArrayLiteral { elements, .. } = value {
            for el in elements {
                if let Expression::BinaryExpression {
                    operator,
                    left,
                    right,
                    ..
                } = el
                    && operator == "*"
                {
                    let name = match &**left {
                        Expression::Identifier { name, .. } => name.to_string(),
                        Expression::StringLiteral { value: s, .. } => s.clone(),
                        Expression::SymbolTag { tag, .. } => tag.clone(),
                        _ => self.eval_expression(left, env).as_str(),
                    };
                    let count = match &**right {
                        Expression::NumberLiteral { value, .. } => *value as usize,
                        _ => self.eval_expression(right, env).as_f64() as usize,
                    }
                    .max(1);
                    order.push((name, count));
                    continue;
                }
                let name = match el {
                    Expression::Identifier { name, .. } => name.to_string(),
                    Expression::StringLiteral { value: s, .. } => s.clone(),
                    Expression::SymbolTag { tag, .. } => tag.clone(),
                    _ => self.eval_expression(el, env).as_str(),
                };
                order.push((name, 1));
            }
        } else {
            order.push((val.as_str(), 1));
        }
        self.arrangement_order = order;
    }

    fn eval_custom_scale_array(
        &mut self,
        items: &[RuntimeValue],
        loc: &crate::types::SourceLocation,
    ) {
        if items.is_empty() {
            self.diagnostics.push(crate::types::Diagnostic::new(
                "Custom 'scale:' array must contain at least one numeric interval.",
                loc.line.max(1),
                loc.column.max(1),
                crate::types::constants::SEVERITY_ERROR,
            ));
            return;
        }
        let mut raw_nums = Vec::with_capacity(items.len());
        for item in items {
            match item {
                RuntimeValue::Number(n) if n.is_finite() => raw_nums.push(*n),
                _ => {
                    self.diagnostics.push(crate::types::Diagnostic::new(
                        "Custom 'scale:' array elements must be finite numbers (semitones or cents).",
                        loc.line.max(1),
                        loc.column.max(1),
                        crate::types::constants::SEVERITY_ERROR,
                    ));
                    return;
                }
            }
        }
        let max_abs = raw_nums.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
        let scale_divisor = if max_abs > CUSTOM_SCALE_CENTS_THRESHOLD {
            CENTS_PER_SEMITONE
        } else {
            1.0
        };
        let encoded: Vec<String> = raw_nums
            .iter()
            .map(|&n| {
                let st = n / scale_divisor;
                if (st - st.round()).abs() < BOOL_NUM_EPSILON {
                    format!("{}", st.round() as i64)
                } else {
                    format!("{st:.6}")
                }
            })
            .collect();
        self.scale = format!("{CUSTOM_SCALE_PREFIX}{}", encoded.join(","));
    }

    fn eval_stmt_tuning_setting(&mut self, expr: &Expression, val: &RuntimeValue) {
        match Self::parse_tuning_directive(val) {
            Ok(ParsedTuningDirective::Hz(hz)) => {
                self.tuning_a4_hz = hz;
                self.section_time_scales
                    .insert(TUNING_A4_HZ_KEY.to_string(), hz);
            }
            Ok(ParsedTuningDirective::System(sys)) => {
                self.section_time_scales
                    .insert(TUNING_SYSTEM_KEY.to_string(), sys.to_code());
                self.section_time_scales
                    .entry(TUNING_A4_HZ_KEY.to_string())
                    .or_insert(self.tuning_a4_hz);
            }
            Err(msg) => {
                let loc = expr.location();
                self.diagnostics.push(crate::types::Diagnostic::new(
                    msg,
                    loc.line.max(1),
                    loc.column.max(1),
                    crate::types::constants::SEVERITY_ERROR,
                ));
            }
        }
    }

    fn parse_tuning_directive(val: &RuntimeValue) -> Result<ParsedTuningDirective, String> {
        if let RuntimeValue::Number(n) = val {
            if n.is_finite() && (TUNING_MIN_HZ..=TUNING_MAX_HZ).contains(n) {
                return Ok(ParsedTuningDirective::Hz(*n));
            }
            return Err(format!(
                "Invalid tuning frequency {n}hz; expected {TUNING_MIN_HZ:.0}hz..={TUNING_MAX_HZ:.0}hz or #12edo, #19edo, #24edo, #31edo, #just."
            ));
        }
        let raw = val.as_str();
        let s = raw
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        match s.as_str() {
            "verdi" | "432" | "432hz" | "432.hz" => Ok(ParsedTuningDirective::Hz(TUNING_VERDI_HZ)),
            "baroque" | "415" | "415hz" | "415.hz" => {
                Ok(ParsedTuningDirective::Hz(TUNING_BAROQUE_HZ))
            }
            "equal" | "standard" | "440" | "440hz" | "440.hz" => {
                Ok(ParsedTuningDirective::Hz(TUNING_STANDARD_HZ))
            }
            "12edo" | "12tet" | "12_edo" | "12_tet" => {
                Ok(ParsedTuningDirective::System(TuningSystem::Edo12))
            }
            "19edo" | "19tet" | "19_edo" | "19_tet" => {
                Ok(ParsedTuningDirective::System(TuningSystem::Edo19))
            }
            "24edo" | "24tet" | "24_edo" | "24_tet" => {
                Ok(ParsedTuningDirective::System(TuningSystem::Edo24))
            }
            "31edo" | "31tet" | "31_edo" | "31_tet" => {
                Ok(ParsedTuningDirective::System(TuningSystem::Edo31))
            }
            "just" | "ji" | "just_intonation" => {
                Ok(ParsedTuningDirective::System(TuningSystem::Just))
            }
            other => {
                let numeric_part = other.trim_end_matches("hz").trim_end_matches('.').trim();
                match numeric_part.parse::<f64>() {
                    Ok(n) if n.is_finite() && (TUNING_MIN_HZ..=TUNING_MAX_HZ).contains(&n) => {
                        Ok(ParsedTuningDirective::Hz(n))
                    }
                    Ok(n) => Err(format!(
                        "Invalid tuning frequency {n}hz; expected {TUNING_MIN_HZ:.0}hz..={TUNING_MAX_HZ:.0}hz or #12edo, #19edo, #24edo, #31edo, #just."
                    )),
                    Err(parse_err) => Err(format!(
                        "Unknown tuning '{raw}' ({parse_err}); expected {TUNING_MIN_HZ:.0}hz..={TUNING_MAX_HZ:.0}hz or #12edo, #19edo, #24edo, #31edo, #just."
                    )),
                }
            }
        }
    }

    /// Pre-scans `ast` (and any file-backed `use "..."` imports) for `automix:` and `mastering:`
    /// directives BEFORE evaluation so role-gain injection sees authoritative flags regardless
    /// of where directives appear in the file.
    pub(crate) fn scan_opt_out_directives(&mut self, ast: &Program) {
        self.opt_out_prescanned = false;
        self.emitted_directive_diags.clear();
        let mut visited_virtual = hashbrown::HashSet::new();
        #[cfg(feature = "std")]
        let mut visited = hashbrown::HashSet::new();
        self.scan_opt_out_statement_list(
            &ast.body,
            true,
            &mut visited_virtual,
            #[cfg(feature = "std")]
            &mut visited,
        );
        self.opt_out_prescanned = true;
    }

    fn scan_opt_out_statement_list(
        &mut self,
        stmts: &[Statement],
        emit_diagnostics: bool,
        visited_virtual: &mut hashbrown::HashSet<String>,
        #[cfg(feature = "std")] visited: &mut hashbrown::HashSet<std::path::PathBuf>,
    ) {
        for stmt in stmts {
            match stmt {
                Statement::GlobalSetting { setting, value, .. } => {
                    let setting_lc = setting.to_ascii_lowercase();
                    if setting_lc != KW_AUTOMIX && setting_lc != KW_MASTERING {
                        continue;
                    }
                    let Some(value_str) = extract_static_directive_str(value) else {
                        if emit_diagnostics {
                            self.push_directive_warning(
                                &setting_lc,
                                "<non-identifier value>",
                                value.location(),
                            );
                        }
                        continue;
                    };
                    if setting_lc == KW_AUTOMIX {
                        if let Some(automix_off) = parse_automix_directive_str(&value_str) {
                            self.automix_off = automix_off;
                        } else if emit_diagnostics {
                            self.push_directive_warning(&setting_lc, &value_str, value.location());
                        }
                    } else {
                        let clean = value_str.trim_start_matches('#').trim_start_matches(':');
                        if !self.apply_mastering_directive(clean) && emit_diagnostics {
                            self.push_directive_warning(&setting_lc, &value_str, value.location());
                        }
                    }
                }
                Statement::ModuleDef { body, .. } => {
                    self.scan_opt_out_statement_list(
                        body,
                        emit_diagnostics,
                        visited_virtual,
                        #[cfg(feature = "std")]
                        visited,
                    );
                }
                Statement::Use {
                    source:
                        Expression::StringLiteral {
                            value: raw_path, ..
                        },
                    ..
                } if !raw_path.starts_with("stdlib/") => {
                    #[cfg(feature = "std")]
                    {
                        let handled_virtual = self.scan_virtual_imported_file_directives(
                            raw_path,
                            visited_virtual,
                            visited,
                        );
                        if !handled_virtual {
                            self.scan_imported_file_directives(raw_path, visited_virtual, visited);
                        }
                    }
                    #[cfg(not(feature = "std"))]
                    {
                        self.scan_virtual_imported_file_directives(raw_path, visited_virtual);
                    }
                }
                _ => {}
            }
        }
    }

    fn scan_virtual_imported_file_directives(
        &mut self,
        raw_path: &str,
        visited_virtual: &mut hashbrown::HashSet<String>,
        #[cfg(feature = "std")] visited: &mut hashbrown::HashSet<std::path::PathBuf>,
    ) -> bool {
        let Some(key) = self.resolve_virtual_import_path(raw_path) else {
            return false;
        };
        if !visited_virtual.insert(key.clone()) {
            return true;
        }
        let Some(code) = self.virtual_files.get(&key).cloned() else {
            return false;
        };
        let tokens = match crate::lexer::Lexer::new(&code).tokenize() {
            Ok(t) => t,
            Err(err) => {
                tracing::debug!(path = %key, error = %err, "Skipping unlexable virtual import during directive pre-scan");
                return true;
            }
        };
        let prog = crate::parser::Parser::new(tokens).parse();
        let parent_dir = crate::evaluator::modules::virtual_files::virtual_parent_dir(&key);
        self.virtual_dir_stack.push(parent_dir);
        self.scan_opt_out_statement_list(
            &prog.body,
            false,
            visited_virtual,
            #[cfg(feature = "std")]
            visited,
        );
        self.virtual_dir_stack.pop();
        true
    }

    #[cfg(feature = "std")]
    fn scan_imported_file_directives(
        &mut self,
        raw_path: &str,
        visited_virtual: &mut hashbrown::HashSet<String>,
        visited: &mut hashbrown::HashSet<std::path::PathBuf>,
    ) {
        let resolved = self.resolve_import_path(raw_path);
        if !self.is_import_within_project_root(raw_path, &resolved) {
            tracing::warn!(
                path = raw_path,
                "Blocked out-of-root import during directive pre-scan"
            );
            return;
        }
        let canon = std::fs::canonicalize(&resolved).unwrap_or_else(|err| {
            tracing::debug!(
                path = %resolved.display(),
                error = %err,
                "Failed canonicalizing pre-scanned import path"
            );
            resolved
        });
        if !visited.insert(canon.clone()) {
            return;
        }
        let code = match std::fs::read_to_string(&canon) {
            Ok(c) => c,
            Err(err) => {
                tracing::debug!(path = %canon.display(), error = %err, "Skipping unreadable import during directive pre-scan");
                return;
            }
        };
        let tokens = match crate::lexer::Lexer::new(&code).tokenize() {
            Ok(t) => t,
            Err(err) => {
                tracing::debug!(path = %canon.display(), error = %err, "Skipping unlexable import during directive pre-scan");
                return;
            }
        };
        let prog = crate::parser::Parser::new(tokens).parse();
        let pushed_dir = canon.parent().map(std::path::Path::to_path_buf);
        if let Some(ref dir) = pushed_dir {
            self.source_dir_stack.push(dir.clone());
        }
        self.scan_opt_out_statement_list(&prog.body, false, visited_virtual, visited);
        if pushed_dir.is_some() {
            self.source_dir_stack.pop();
        }
    }

    pub(crate) fn apply_mastering_directive(&mut self, clean: &str) -> bool {
        let Some(resolved) = MasteringDirective::parse(clean) else {
            return false;
        };
        if !self.opt_out_prescanned {
            self.mastering_raw = resolved.raw;
            self.mastering_preset = resolved.preset.map(MasterCharacterPreset::as_param);
            self.mastering_target = resolved.target.map(|t| t.as_str().to_string());
        }
        true
    }

    /// Emit an error diagnostic for an unrecognized directive value (`SPEC.md` §1, §20),
    /// deduplicating per `(file_scope, line, column, setting)` across pre-scan and evaluation.
    pub(crate) fn push_directive_warning(
        &mut self,
        setting: &str,
        value: &str,
        loc: &crate::types::SourceLocation,
    ) {
        #[cfg(feature = "std")]
        let file_scope = self
            .loading_file_stack
            .last()
            .map_or_else(String::new, |p| p.to_string_lossy().into_owned());
        #[cfg(not(feature = "std"))]
        let file_scope = String::new();
        let dedup_key = (
            file_scope,
            loc.line,
            loc.column,
            setting.to_ascii_lowercase(),
        );
        if !self.emitted_directive_diags.insert(dedup_key) {
            return;
        }
        let expected = match setting {
            KW_AUTOMIX => "`true` or `false`",
            KW_MASTERING => {
                "`#auto`, `#raw`, `#club`, `#deep_house`, `#dub_techno`, `#lofi`, `#boom_bap`, `#ambient`, or `#mobile`"
            }
            _ => "a valid value",
        };
        self.diagnostics.push(crate::types::Diagnostic::new(
            format!("Unknown value `{value}` for `{setting}:` directive; expected {expected}."),
            loc.line,
            loc.column,
            crate::types::constants::SEVERITY_ERROR,
        ));
    }
}
