//! Audio-clip target compatibility, juxtaposition clip kwargs, `#section` ramp/step-seq member
//! assignments, `song {}` automation point bounds, global setting checks, and Voice bounds
//! (`SPEC.md` §7, §8, §13.3, §13.4, §14.2, §14.4, §20).

use alloc::{
    format,
    string::{String, ToString},
};

use hashbrown::HashMap;

use super::{
    Environment, Evaluator, Expression, RuntimeValue, SEVERITY_ERROR, SourceLocation,
    param_bounds::{ExprUnitKind, LiteralQuantity, classify_unit_suffix},
};
use crate::{
    ast::SongAutomationPoint,
    evaluator::expressions::voice_and_resample::{
        VOICE_MAX_BREATHINESS, VOICE_MAX_FORMANT_SEMITONES, VOICE_MAX_GAIN_LINEAR,
        VOICE_MAX_VIBRATO_SEMITONES, VOICE_MIN_BREATHINESS, VOICE_MIN_FORMANT_SEMITONES,
        VOICE_MIN_GAIN_LINEAR, VOICE_MIN_VIBRATO_SEMITONES,
    },
};

const AUDIO_CLIP_CAPABLE_MODULES: &[&str] = &[
    "Sampler",
    "AudioClip",
    "Granular",
    "Wavetable",
    "LiveLooper",
    "Looper",
    "VideoOut",
];

const MAX_SONG_CLIP_GAIN_LINEAR: f64 = 4.0;
const SONG_CLIP_GAIN_EPSILON: f64 = 1.0e-5;
const PITCH_LOCK_MIN_FORMANT_ST: f64 = -12.0;
const PITCH_LOCK_MAX_FORMANT_ST: f64 = 12.0;
const PITCH_LOCK_MIN_TRANSPOSE_ST: f64 = -24.0;
const PITCH_LOCK_MAX_TRANSPOSE_ST: f64 = 24.0;

impl Evaluator {
    #[must_use]
    pub(crate) fn find_closest_param_suggestion(mod_type: &str, param: &str) -> String {
        const DRUM_SUBPAD_SUG: &str = "gain pan pitch tune decay snap punch snappy tone brightness noise comp fine choke model slice_start slice_len";
        let m_low = mod_type.to_ascii_lowercase();
        let lower = param.to_ascii_lowercase();
        if crate::audio_engine_bridge::resolve_canonical_module(mod_type)
            == crate::types::constants::MODULE_DRUM_MACHINE
            && let Some((voice, sub)) = param.split_once('.')
            && crate::audio_engine_bridge::drum_params::is_known_drum_voice(voice)
        {
            let sub_low = sub.to_ascii_lowercase();
            let best = DRUM_SUBPAD_SUG
                .split_whitespace()
                .min_by_key(|c| Self::levenshtein_dist(&sub_low, c))
                .unwrap_or("decay");
            return format!("{voice}.{best}");
        }
        if m_low == "masterbus" || m_low == "master" || m_low == "out" {
            const MB: &[&str] = &[
                "comp_ratio",
                "comp_thresh",
                "comp_attack",
                "comp_release",
                "comp_makeup",
                "comp_knee",
                "eq_low_gain",
                "eq_low_freq",
                "eq_peak1_gain",
                "eq_peak1_freq",
                "eq_peak1_q",
                "eq_peak2_gain",
                "eq_peak2_freq",
                "eq_peak2_q",
                "eq_high_gain",
                "eq_high_freq",
                "limiter_ceiling",
                "limiter_release",
                "limiter_oversample",
                "maximizer_drive",
                "maximizer_ceiling",
                "loudness_target",
                "loudness_range",
                "loudness_off",
                "balance_low_max",
                "balance_off",
                "exciter_off",
                "mono_off",
                "style",
                "preset",
            ];
            return MB
                .iter()
                .min_by_key(|c| Self::levenshtein_dist(&lower, c))
                .copied()
                .unwrap_or("comp_ratio")
                .to_string();
        }
        let valid = crate::audio_engine_bridge::get_valid_module_parameters(mod_type);
        if valid.is_empty() {
            const FALLBACK: &[&str] = &[
                "cutoff", "res", "gain", "pan", "attack", "decay", "sustain", "release",
                "waveform", "voices", "room", "damp", "mix", "time", "feedback",
            ];
            FALLBACK
                .iter()
                .min_by_key(|c| Self::levenshtein_dist(&lower, &c.to_ascii_lowercase()))
                .copied()
                .unwrap_or("cutoff")
                .to_string()
        } else {
            valid
                .iter()
                .min_by_key(|c| Self::levenshtein_dist(&lower, &c.to_ascii_lowercase()))
                .cloned()
                .unwrap_or_else(|| "cutoff".to_string())
        }
    }

    #[must_use]
    pub(crate) fn find_closest_scale_suggestion(raw: &str) -> String {
        let lower = raw.to_ascii_lowercase();
        crate::lens::values::SUPPORTED_SCALES
            .iter()
            .min_by_key(|c| Self::levenshtein_dist(&lower, c))
            .copied()
            .unwrap_or("minor")
            .to_string()
    }

    pub(super) fn validate_global_setting_diag(
        &mut self,
        setting: &str,
        value: &Expression,
        loc: &SourceLocation,
        env: &Environment,
    ) {
        let s = setting.to_ascii_lowercase();
        if s == "tempo" || s == crate::lexer::constants::KW_TEMPO {
            self.emit_removed_spelling_diag(
                "RemovedSpelling: 'tempo:' is removed per SPEC.md Appendix B; use 'bpm:' instead."
                    .into(),
                loc.line,
                loc.column,
                "bpm:".into(),
                "use 'bpm:'".into(),
            );
            if let Expression::NumberLiteral { value: num, .. } = value
                && *num > 0.0
            {
                self.bpm = *num;
            }
        } else if s == "key" || s == crate::lexer::constants::KW_KEY {
            self.emit_removed_spelling_diag(
                "RemovedSpelling: 'key:' is removed per SPEC.md Appendix B; use 'root:' and 'scale:' instead.".into(),
                loc.line,
                loc.column,
                "root: and scale:".into(),
                "use 'root:' and 'scale:'".into(),
            );
        } else if matches!(s.as_str(), "play" | "loop" | "solo_section") {
            self.emit_strict_diag(
                format!(
                    "Live command '{setting}' cannot appear in a file (SPEC.md §16.2, §20); use 'song {{ }}' or 'live {{ }}' instead."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some("song".to_string()),
                None,
            );
        } else if s == "groove" || s == crate::lexer::constants::KW_GROOVE {
            self.validate_groove_tag(value);
        } else if s == "kit" || s == crate::lexer::constants::KW_KIT {
            self.validate_kit_tag(value, env);
        } else if s == "scale" || s == crate::lexer::constants::KW_SCALE {
            let raw = match value {
                Expression::SymbolTag { tag, .. } => tag.as_str(),
                Expression::Identifier { name, .. } => name.as_str(),
                Expression::StringLiteral { value, .. } => value.as_str(),
                _ => "",
            };
            let clean = raw.trim_start_matches(['#', ':']).to_ascii_lowercase();
            let clean_scale = clean.split_whitespace().last().unwrap_or(&clean);
            let resolved = env.resolve_symbol(clean_scale);
            let effective = resolved.trim_start_matches(['#', ':']).to_ascii_lowercase();
            let effective_scale = effective.split_whitespace().last().unwrap_or(&effective);
            let is_alias = env
                .aliases()
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case(clean_scale));
            if !is_alias
                && !effective_scale.is_empty()
                && !crate::lens::values::SUPPORTED_SCALES.contains(&effective_scale)
                && effective_scale != "aeolian"
                && effective_scale != "ionian"
            {
                let sug = Self::find_closest_scale_suggestion(clean_scale);
                self.emit_strict_diag(
                    format!("Unknown scale '{raw}'; did you mean '#{sug}'?"),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some(format!("#{sug}")),
                    None,
                );
            }
        }
    }

    fn validate_audio_clip_curve_expr(&mut self, expr: &Expression) {
        let (raw, loc) = match expr {
            Expression::SymbolTag { tag, loc } => (tag.as_str(), loc),
            Expression::Identifier { name, loc } => (name.as_str(), loc),
            Expression::StringLiteral { value, loc } => (value.as_str(), loc),
            _ => return,
        };
        let clean = raw
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        if clean.is_empty() {
            return;
        }
        if !matches!(
            clean.as_str(),
            "smooth"
                | "lin"
                | "linear"
                | "exp"
                | "exponential"
                | "log"
                | "logarithmic"
                | "step"
                | "hold"
                | "instant"
                | "s_curve"
                | "scurve"
                | "ease"
                | "ease_in"
                | "easein"
                | "ease_out"
                | "easeout"
                | "cosine"
                | "sin"
                | "sine"
                | "equal_power"
                | "equalpower"
                | "xfade"
                | "crossfade"
        ) {
            self.emit_strict_diag(
                format!(
                    "Unknown automation curve '#{clean}' on audio clip; expected #smooth, #lin, #exp, #step, or #equal_power."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some("#smooth".to_string()),
                None,
            );
        }
    }

    pub(super) fn validate_audio_clip_play_kwargs(
        &mut self,
        n_args: &HashMap<String, Expression>,
        env: &Environment,
    ) {
        let mut sampler_args = HashMap::new();
        for (pn, pe) in n_args {
            let p_low = pn.to_ascii_lowercase();
            if p_low == "curve" {
                self.validate_audio_clip_curve_expr(pe);
                continue;
            }
            if p_low == "warp" {
                self.validate_single_named_tag_arg(
                    crate::types::constants::MODULE_SAMPLER,
                    crate::types::constants::MODULE_SAMPLER,
                    pn,
                    pe,
                );
                continue;
            }
            if matches!(
                p_low.as_str(),
                "from"
                    | "offset"
                    | "fade_in"
                    | "fade_out"
                    | "bpm"
                    | "reverse"
                    | "loop"
                    | "dur"
                    | "name"
                    | "mute"
            ) {
                continue;
            }
            sampler_args.insert(pn.clone(), pe.clone());
        }
        if !sampler_args.is_empty() {
            self.validate_module_named_args(
                crate::types::constants::MODULE_SAMPLER,
                &sampler_args,
                env,
            );
            for (pn, pe) in &sampler_args {
                self.validate_single_named_tag_arg(
                    crate::types::constants::MODULE_SAMPLER,
                    crate::types::constants::MODULE_SAMPLER,
                    pn,
                    pe,
                );
            }
        }
    }

    pub(super) fn validate_audio_file_clip_target(
        &mut self,
        track_name: &str,
        file_str: &str,
        loc: &SourceLocation,
        env: &Environment,
    ) {
        if !crate::evaluator::audio_tracks::is_audio_file_path(file_str) {
            return;
        }
        let resolved_key = self.resolve_node_key(track_name, env);
        let imported_song_key = self.resolve_imported_song_track(track_name, env);
        if self.voice_configs.contains_key(resolved_key.as_ref())
            || self.voice_configs.contains_key(track_name)
            || self.voice_configs.contains_key(&imported_song_key)
        {
            self.emit_strict_diag(
                format!(
                    "Track '{track_name}' (Voice) cannot play audio file clip '{file_str}'; declare '{track_name} = Audio()' or 'Sample(\"{file_str}\")' instead (SPEC.md §14.2)."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
            return;
        }

        let is_bound_node = matches!(env.get(track_name), Some(RuntimeValue::NodeRef(_)))
            || self.nodes.contains_key(resolved_key.as_ref())
            || self.nodes.contains_key(&imported_song_key);
        if !is_bound_node {
            return;
        }

        let root_cfg = self
            .nodes
            .get(resolved_key.as_ref())
            .or_else(|| self.nodes.get(&imported_song_key))
            .or_else(|| {
                let r = crate::evaluator::routing_graph::find_root_generator(
                    resolved_key.as_ref(),
                    &self.nodes,
                    &self.connections,
                );
                self.nodes.get(&r)
            });
        let Some(cfg) = root_cfg else {
            return;
        };

        let canon = Self::resolve_canonical_module_in_env(&cfg.module_type, env);
        let is_bus = cfg.params.contains_key("bus_members")
            || matches!(
                canon.as_str(),
                "Amplifier" | "Gain" | "Submix" | "Mixer" | "Bus"
            );
        if is_bus || !AUDIO_CLIP_CAPABLE_MODULES.contains(&canon.as_str()) {
            let label = if is_bus { "Bus" } else { canon.as_str() };
            self.emit_strict_diag(
                format!(
                    "Track '{track_name}' ({label}) cannot play audio file clip '{file_str}'; declare '{track_name} = Audio()' or 'Sample(\"{file_str}\")' instead (SPEC.md §14.2)."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        }
    }

    fn validate_assignment_sweep_endpoints(
        &mut self,
        dotted: &str,
        expr: &Expression,
        env: &Environment,
    ) {
        if let Expression::Sweep { from, to, .. } = expr {
            self.validate_assignment_sweep_endpoints(dotted, from, env);
            self.validate_assignment_sweep_endpoints(dotted, to, env);
        } else if Self::member_access_dotted_path(expr).as_deref() != Some(dotted) {
            self.validate_member_assignment_tag_value(dotted, expr, env);
            self.validate_member_assignment_unit_and_range(dotted, expr, env);
        }
    }

    pub(super) fn validate_section_member_assignment_value(
        &mut self,
        dotted: &str,
        value: &Expression,
        env: &Environment,
    ) {
        if matches!(value, Expression::Sweep { .. }) {
            self.validate_assignment_sweep_endpoints(dotted, value, env);
            return;
        }
        if let Some(elements) = Self::extract_step_seq_elements(value, env) {
            for el in &elements {
                self.validate_param_step_seq_element(dotted, el, env);
            }
            return;
        }
        self.validate_member_assignment_tag_value(dotted, value, env);
        self.validate_member_assignment_unit_and_range(dotted, value, env);
    }

    pub(super) fn validate_song_clip_gain_db(&mut self, db_val: f64, loc: &SourceLocation) {
        let lin = f64::from(audio_engine::fast_math::db_to_linear(db_val as f32));
        if !db_val.is_finite()
            || !lin.is_finite()
            || lin > MAX_SONG_CLIP_GAIN_LINEAR + SONG_CLIP_GAIN_EPSILON
        {
            self.emit_strict_diag(
                format!(
                    "Clip 'gain:' value {db_val:+.2} dB ({lin:.3}x) in 'song {{ }}' is out of range (0.0..={MAX_SONG_CLIP_GAIN_LINEAR:.1} linear, up to +12.0 dB)."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        }
    }

    pub(super) fn validate_song_automation_point(
        &mut self,
        target: &str,
        pt: &SongAutomationPoint,
        pt_idx: usize,
        lane_loc: &SourceLocation,
        env: &Environment,
    ) {
        if pt.value.fraction.is_some() {
            return;
        }
        let pt_loc = SourceLocation {
            line: lane_loc.line,
            column: lane_loc.column.saturating_add(pt_idx),
            offset: lane_loc.offset,
        };
        if let Some(num) = pt.value.num {
            let is_inf = pt
                .value
                .raw
                .trim()
                .trim_start_matches(['+', '-'])
                .eq_ignore_ascii_case("inf");
            let synth_unit = if is_inf && num < 0.0 {
                Some("db".to_string())
            } else if pt
                .value
                .unit
                .as_deref()
                .is_some_and(|u| u.eq_ignore_ascii_case("khz"))
            {
                Some("hz".to_string())
            } else {
                pt.value.unit.clone()
            };
            let pt_expr = Expression::NumberLiteral {
                value: num,
                unit: synth_unit,
                loc: pt_loc,
            };
            self.validate_member_assignment_unit_and_range_opts(target, &pt_expr, env, true);
        } else if let Some(tag) = pt.value.raw.trim().strip_prefix('#')
            && !tag.is_empty()
        {
            let tag_expr = Expression::SymbolTag {
                tag: tag.to_string(),
                loc: pt_loc,
            };
            self.validate_member_assignment_tag_value(target, &tag_expr, env);
        }
    }

    pub(super) fn validate_voice_literal_unit_and_range(
        &mut self,
        pn: &str,
        loc: &SourceLocation,
        qty: LiteralQuantity<'_>,
    ) {
        let p_low = pn.trim().to_ascii_lowercase();
        let unit_kind = qty
            .unit
            .map(|u| (u, classify_unit_suffix(u).unwrap_or(ExprUnitKind::Other)));
        match p_low.as_str() {
            "vibrato" | "vibrato_depth" => {
                if let Some((raw_u, kind)) = unit_kind
                    && kind != ExprUnitKind::PitchInterval
                {
                    self.emit_strict_diag(
                        format!(
                            "Voice '{pn}' expects semitones ({VOICE_MIN_VIBRATO_SEMITONES:.1}..={VOICE_MAX_VIBRATO_SEMITONES:.1} st), got unit '{raw_u}'."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                    return;
                }
                if !self.has_error_diag_at(loc)
                    && (!qty.si_value.is_finite()
                        || !(VOICE_MIN_VIBRATO_SEMITONES..=VOICE_MAX_VIBRATO_SEMITONES)
                            .contains(&qty.si_value))
                {
                    self.emit_strict_diag(
                        format!(
                            "Voice '{pn}' depth {} is out of range ({VOICE_MIN_VIBRATO_SEMITONES:.1}..={VOICE_MAX_VIBRATO_SEMITONES:.1} semitones).",
                            qty.si_value
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
            "breath" | "breathiness" | "air" => {
                if let Some((raw_u, _)) = unit_kind {
                    self.emit_strict_diag(
                        format!(
                            "Voice '{pn}' expects a unitless value ({VOICE_MIN_BREATHINESS:.1}..={VOICE_MAX_BREATHINESS:.1}), got unit '{raw_u}'."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                    return;
                }
                if !self.has_error_diag_at(loc)
                    && (!qty.si_value.is_finite()
                        || !(VOICE_MIN_BREATHINESS..=VOICE_MAX_BREATHINESS).contains(&qty.si_value))
                {
                    self.emit_strict_diag(
                        format!(
                            "Voice '{pn}' value {} is out of range ({VOICE_MIN_BREATHINESS:.1}..={VOICE_MAX_BREATHINESS:.1}).",
                            qty.si_value
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
            "formant" | "formant_shift" => {
                if let Some((raw_u, kind)) = unit_kind
                    && kind != ExprUnitKind::PitchInterval
                {
                    self.emit_strict_diag(
                        format!(
                            "Voice '{pn}' expects semitones ({VOICE_MIN_FORMANT_SEMITONES:.1}..={VOICE_MAX_FORMANT_SEMITONES:.1} st), got unit '{raw_u}'."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                    return;
                }
                if !self.has_error_diag_at(loc)
                    && (!qty.si_value.is_finite()
                        || !(VOICE_MIN_FORMANT_SEMITONES..=VOICE_MAX_FORMANT_SEMITONES)
                            .contains(&qty.si_value))
                {
                    self.emit_strict_diag(
                        format!(
                            "Voice '{pn}' shift {} is out of range ({VOICE_MIN_FORMANT_SEMITONES:.1}..={VOICE_MAX_FORMANT_SEMITONES:.1} semitones).",
                            qty.si_value
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
            "gain" => {
                if let Some((raw_u, kind)) = unit_kind
                    && kind != ExprUnitKind::Decibels
                {
                    self.emit_strict_diag(
                        format!(
                            "Voice '{pn}' expects linear gain ({VOICE_MIN_GAIN_LINEAR:.1}..={VOICE_MAX_GAIN_LINEAR:.1}) or dB, got unit '{raw_u}'."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                    return;
                }
                let lin = if unit_kind.is_some_and(|(_, k)| k == ExprUnitKind::Decibels) {
                    f64::from(audio_engine::fast_math::db_to_linear(qty.si_value as f32))
                } else {
                    qty.si_value
                };
                if !self.has_error_diag_at(loc)
                    && (!lin.is_finite()
                        || !(VOICE_MIN_GAIN_LINEAR..=VOICE_MAX_GAIN_LINEAR).contains(&lin))
                {
                    self.emit_strict_diag(
                        format!(
                            "Voice '{pn}' value {lin:.3} is out of range ({VOICE_MIN_GAIN_LINEAR:.1}..={VOICE_MAX_GAIN_LINEAR:.1} linear, up to +12.0 dB)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
            _ => {}
        }
    }

    pub(super) fn validate_pitch_lock_literal_unit_and_range(
        &mut self,
        pn: &str,
        loc: &SourceLocation,
        qty: LiteralQuantity<'_>,
    ) -> bool {
        let p_low = pn.trim().to_ascii_lowercase();
        let bounds = match p_low.as_str() {
            "formant" | "formant_shift" => {
                Some((PITCH_LOCK_MIN_FORMANT_ST, PITCH_LOCK_MAX_FORMANT_ST))
            }
            "transpose" | "pitch_shift" | "semitones" => {
                Some((PITCH_LOCK_MIN_TRANSPOSE_ST, PITCH_LOCK_MAX_TRANSPOSE_ST))
            }
            _ => None,
        };
        let Some((min_st, max_st)) = bounds else {
            return false;
        };
        if let Some(raw_u) = qty.unit
            && classify_unit_suffix(raw_u).unwrap_or(ExprUnitKind::Other)
                != ExprUnitKind::PitchInterval
        {
            self.emit_strict_diag(
                format!(
                    "'.pitch_lock' parameter '{pn}' expects semitones ({min_st:.1}..={max_st:.1} semitones), got unit '{raw_u}' (SPEC.md §14.4)."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
            return true;
        }
        if !self.has_error_diag_at(loc)
            && (!qty.si_value.is_finite()
                || qty.si_value < min_st - super::param_bounds::RANGE_EPSILON
                || qty.si_value > max_st + super::param_bounds::RANGE_EPSILON)
        {
            self.emit_strict_diag(
                format!(
                    "'.pitch_lock' parameter '{pn}' value {} is out of range ({min_st:.1}..={max_st:.1} semitones, SPEC.md §14.4).",
                    qty.si_value
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        }
        true
    }
}
