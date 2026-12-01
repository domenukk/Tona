//! Validation for all 18 `#tag` enum domains, `song {}`/`live {}` section references,
//! `VideoOut` `#scene` tags, and `(param: v)` step parameter locks (`SPEC.md` §1, §5.2, §20, `F-03`).

use audio_engine::{data_model::LfoShape, modules::poly_synth::patch::PolySynthPatch};
use hashbrown::HashMap;

use super::{
    Environment, Evaluator, Expression, SEVERITY_ERROR, SourceLocation,
    param_bounds::{
        VALID_DRUM_VOICES, VALID_GROOVE_TAGS, VALID_SECTION_TRANSITIONS,
        VIDEO_OUT_SYMBOLIC_TAG_PARAMS,
    },
    tag_and_lock_helpers::{is_custom_validated_tag_param, positional_param_accepts_tag},
};

const VALID_NOISE_COLORS: &[&str] = &[
    "white", "pink", "kellet", "brown", "brownian", "red", "blue", "azure", "violet", "purple",
    "crackle", "vinyl", "dust",
];

const VALID_DISTORTION_MODES: &[&str] = &[
    "tube",
    "warm",
    "soft",
    "hard",
    "clip",
    "overdrive",
    "fuzz",
    "fold",
    "wavefolder",
    "bitcrush",
    "bitcrusher",
    "gritty_12bit",
    "12bit",
    "tape",
    "asymmetric",
    "rectify",
    "diode",
];

pub(super) const VALID_VOWELS: &[&str] = &[
    "a", "e", "i", "o", "u", "aa", "aah", "ae", "ah", "ee", "eeh", "eh", "ih", "iih", "oh", "oo",
    "ooh", "uh", "uuh",
];

pub(super) const VALID_PITCH_LOCK_MODES: &[&str] = &[
    "scale",
    "chromatic",
    "melody",
    "mono",
    "lead",
    "midi",
    "chord",
    "chords",
    "harmony",
    "poly",
    "choir",
    "harmonizer",
];

pub(super) const VALID_STEP_LOCK_KEYS: &[&str] = &[
    "cutoff",
    "res",
    "drive",
    "drv",
    "attack",
    "decay",
    "sustain",
    "release",
    "env_mod",
    "filter_env_amount",
    "pan",
    "gain",
    "pitch",
    "pitch_shift",
    "timbre",
    "pressure",
    "bend",
    "reverse",
    "glide",
    "tone",
    "punch",
    "snap",
    "snappy",
    "brightness",
    "velocity",
    "vel",
    "gate",
    "dur",
    "nudge",
    "offset",
    "step_dur",
    "ratchets",
    "prob",
    "sample_offset",
    "chord_cluster",
    "polyrhythm_layers",
    "formant",
    "vowel",
    "color",
];

#[must_use]
pub(super) fn extract_symbol_tag(expr: &Expression) -> Option<(&str, &SourceLocation)> {
    match expr {
        Expression::SymbolTag { tag, loc } => {
            Some((tag.trim().trim_start_matches(['#', ':']), loc))
        }
        _ => None,
    }
}

impl Evaluator {
    pub(crate) fn validate_groove_tag(&mut self, expr: &Expression) {
        let raw = match expr {
            Expression::SymbolTag { tag, .. } => Some(tag.as_str()),
            Expression::Identifier { name, .. } => Some(name.as_str()),
            Expression::StringLiteral { value, .. } => Some(value.as_str()),
            _ => None,
        };
        let Some(tag_raw) = raw else {
            return;
        };
        let clean = tag_raw
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        if clean.is_empty() {
            return;
        }
        let loc = expr.location();
        if self.check_removed_brand_tag(&clean, loc) {
            return;
        }
        if !VALID_GROOVE_TAGS.contains(&clean.as_str()) {
            self.emit_strict_diag(
                format!(
                    "Unknown groove '#{clean}'; expected one of #straight, #vintage_swing, #swing62, #shuffle, #funk, #dilla, #laidback, #cumbia, #outrun, #french_touch, #arp16."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some("#vintage_swing".to_string()),
                None,
            );
        }
    }

    pub(crate) fn validate_kit_tag(&mut self, expr: &Expression, env: &Environment) {
        let raw = match expr {
            Expression::SymbolTag { tag, .. } => Some(tag.as_str()),
            Expression::Identifier { name, .. } => Some(name.as_str()),
            Expression::StringLiteral { value, .. } => Some(value.as_str()),
            _ => None,
        };
        let Some(tag_raw) = raw else {
            return;
        };
        let resolved = env.resolve_symbol(tag_raw);
        let clean = resolved
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        if clean.is_empty() {
            return;
        }
        let loc = expr.location();
        if self.check_removed_brand_tag(&clean, loc) {
            return;
        }
        let in_env_macro = env.get_case_insensitive(&clean).is_some()
            || env
                .get_case_insensitive(tag_raw.trim_start_matches(['#', ':']))
                .is_some();
        let in_rust_kits = crate::evaluator::kits::presets::KIT_ALIASES
            .iter()
            .any(|(aliases, _)| aliases.contains(&clean.as_str()))
            || matches!(
                clean.as_str(),
                "default" | "punchy_dance" | "sub_boom" | "acoustic" | "boom_bap"
            );
        if !in_env_macro && !in_rust_kits {
            self.emit_strict_diag(
                format!("Unknown drum kit '#{clean}' in 'kit:' directive."),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some("#punchy_dance".to_string()),
                None,
            );
        }
    }

    pub(crate) fn validate_section_transition_tag(&mut self, expr: &Expression) {
        let raw = match expr {
            Expression::SymbolTag { tag, .. } => Some(tag.as_str()),
            Expression::Identifier { name, .. } => Some(name.as_str()),
            Expression::StringLiteral { value, .. } => Some(value.as_str()),
            _ => None,
        };
        let Some(tag_raw) = raw else {
            return;
        };
        let clean = tag_raw
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        if !clean.is_empty() && !VALID_SECTION_TRANSITIONS.contains(&clean.as_str()) {
            let loc = expr.location();
            self.emit_strict_diag(
                format!(
                    "Unknown section transition '#{clean}'; expected one of #riser, #wash_out, #tape_stop, #filter_drop, #glitch, #impact."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some("#riser".to_string()),
                None,
            );
        }
    }

    pub(crate) fn validate_positional_and_named_tags(
        &mut self,
        callee: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        _call_loc: &SourceLocation,
    ) {
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(callee);
        let c_low = callee.to_ascii_lowercase();

        let mut leading_tag_consumed = false;
        if let Some(Expression::StringLiteral { value, loc }) = args.first()
            && matches!(
                canonical.as_str(),
                "Bitcrusher"
                    | "Distortion"
                    | "Groove"
                    | "LowPass"
                    | "HighPass"
                    | "BandPass"
                    | "LadderFilter"
                    | "ZdfFilter"
                    | "FilterSelection"
                    | "SallenKey"
            )
            && self.check_removed_brand_tag(value, loc)
        {
            leading_tag_consumed = true;
        } else if let Some(first) = args.first()
            && let Some((tag, tloc)) = extract_symbol_tag(first)
        {
            let t_low = tag.to_ascii_lowercase();
            if crate::evaluator::constants::removed_brand_tag_replacement(&t_low).is_some() {
                leading_tag_consumed = true;
            } else if canonical == "Bitcrusher" {
                leading_tag_consumed = true;
                if !matches!(t_low.as_str(), "gritty_12bit" | "12bit") {
                    self.emit_strict_diag(
                        format!(
                            "Unknown Bitcrusher mode '#{tag}'; expected '#gritty_12bit' or a numeric bit depth."
                        ),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        Some("#gritty_12bit".to_string()),
                        None,
                    );
                }
            } else if canonical == "DrumMachine" || c_low == "drum" {
                leading_tag_consumed = true;
                if !VALID_DRUM_VOICES.contains(&t_low.as_str()) {
                    self.emit_strict_diag(
                        format!("Unknown Drum voice '#{tag}'."),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        Some("#kick".to_string()),
                        None,
                    );
                }
            } else if canonical == "Noise" || c_low == "noise" {
                leading_tag_consumed = true;
                if !VALID_NOISE_COLORS.contains(&t_low.as_str()) {
                    self.emit_strict_diag(
                        format!(
                            "Unknown Noise color '#{tag}'; expected #white, #pink, #brown, #blue, #violet, or #crackle."
                        ),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        Some("#pink".to_string()),
                        None,
                    );
                }
            } else if canonical == "Distortion" || c_low == "distortion" {
                leading_tag_consumed = true;
                if !VALID_DISTORTION_MODES.contains(&t_low.as_str())
                    && crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                        "Distortion",
                        "mode",
                        tag,
                    )
                    .is_none()
                {
                    self.emit_strict_diag(
                        format!("Unknown Distortion mode '#{tag}'."),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        Some("#tube".to_string()),
                        None,
                    );
                }
            } else if canonical == "Lfo" || c_low == "lfo" {
                leading_tag_consumed = true;
                if LfoShape::from_name(&t_low).is_none() {
                    self.emit_strict_diag(
                        format!("Unknown Lfo shape '#{tag}'."),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        Some("#sine".to_string()),
                        None,
                    );
                }
            } else if matches!(canonical.as_str(), "PolySynth" | "Oscillator" | "Synth") {
                leading_tag_consumed = true;
                if PolySynthPatch::from_name(&t_low).is_none() {
                    self.emit_strict_diag(
                        format!("Unknown oscillator waveform '#{tag}' on '{callee}'."),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        Some("#saw".to_string()),
                        None,
                    );
                }
            } else if let Some(enum_param) =
                crate::evaluator::positional_args::leading_enum_param_for_module(&canonical)
            {
                leading_tag_consumed = true;
                self.validate_registry_enum_tag(
                    callee, &canonical, enum_param, enum_param, tag, tloc,
                );
            }
        }

        let is_special_dsl_ctor =
            crate::evaluator::methods::sequencing::chord_performance::is_chord_comp_method_call(
                &c_low, args, named_args,
            ) || matches!(
                c_low.as_str(),
                "voice"
                    | "sample"
                    | "audio"
                    | "videoout"
                    | "video_out"
                    | "bus"
                    | "layer"
                    | "plugin"
                    | "looper"
            );
        if crate::audio_engine_bridge::is_known_audio_module(callee) && !is_special_dsl_ctor {
            let has_leading_str_variant = matches!(
                canonical.as_str(),
                "DrumMachine" | "Noise" | "Lfo" | "PolySynth" | "Oscillator" | "Synth"
            ) && matches!(
                args.first(),
                Some(Expression::StringLiteral { .. } | Expression::Identifier { .. })
            );
            let leading_offset = usize::from(leading_tag_consumed || has_leading_str_variant);
            let order = crate::audio_engine_bridge::module_registry()
                .get_call_positional_parameters(&canonical, callee);
            for (pos_idx, arg) in args.iter().skip(leading_offset).enumerate() {
                let Some((tag, tloc)) = extract_symbol_tag(arg) else {
                    continue;
                };
                let Some(param_name) = order.get(pos_idx) else {
                    continue;
                };
                if positional_param_accepts_tag(&canonical, &c_low, param_name) {
                    self.validate_single_named_tag_arg(callee, &canonical, param_name, arg);
                } else {
                    self.emit_strict_diag(
                        format!(
                            "Positional parameter '{param_name}' on '{callee}' expects a numeric value, got tag '#{tag}'."
                        ),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
        }

        if (canonical == "VideoOut" || c_low == "videoout")
            && let Some(first) = args.first()
        {
            if let Some((tag, tloc)) = extract_symbol_tag(first) {
                if crate::audio_engine_bridge::wiring_and_params::resolve_video_scene_tag_id(
                    &tag.to_ascii_lowercase(),
                )
                .is_none()
                {
                    self.emit_strict_diag(
                        format!("Unknown VideoOut 'scene' tag '#{tag}'."),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        Some("#cyberpunk".to_string()),
                        None,
                    );
                }
            } else if super::param_bounds::extract_literal_quantity(first, self.beats_per_bar)
                .is_some()
            {
                let loc = first.location();
                self.emit_strict_diag(
                    "Positional 'scene' argument on 'VideoOut' expects a symbolic #tag (e.g. #cyberpunk), not a numeric index.".to_string(),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("#cyberpunk".to_string()),
                    None,
                );
            }
        }

        if let Some(n_args) = named_args {
            for (pn, pe) in n_args {
                self.validate_single_named_tag_or_symbolic_arg(
                    callee,
                    &canonical,
                    pn,
                    pe,
                    Some(n_args),
                );
            }
        }
    }

    pub(crate) fn validate_member_assignment_tag_value(
        &mut self,
        dotted: &str,
        value: &Expression,
        env: &super::Environment,
    ) {
        let Some((root, rest)) = dotted.trim().split_once('.') else {
            return;
        };
        let leaf = rest.rsplit('.').next().unwrap_or(rest);
        if let Some((stage_sel, _)) = rest.split_once('.') {
            let stage_base = stage_sel.split('#').next().unwrap_or(stage_sel);
            let resolved_root = self.resolve_node_key(root, env);
            let is_drum_subpad =
                crate::audio_engine_bridge::drum_params::is_known_drum_voice(stage_base)
                    && (crate::audio_engine_bridge::drum_params::is_known_drum_voice(root)
                        || self.nodes.get(resolved_root.as_ref()).is_some_and(|cfg| {
                            Self::resolve_canonical_module_in_env(&cfg.module_type, env)
                                == crate::types::constants::MODULE_DRUM_MACHINE
                        }));
            if is_drum_subpad {
                self.validate_single_named_tag_arg(
                    root,
                    crate::types::constants::MODULE_DRUM_MACHINE,
                    leaf,
                    value,
                );
            } else {
                let canonical = crate::audio_engine_bridge::resolve_canonical_module(stage_base);
                self.validate_single_named_tag_arg(stage_base, &canonical, leaf, value);
            }
            return;
        }
        if self.voice_configs.contains_key(root) {
            self.validate_single_named_tag_arg("Voice", "Voice", leaf, value);
            return;
        }
        let prefix = format!("{root}_");
        let matched_mod = self
            .nodes
            .get(root)
            .filter(|cfg| Self::is_valid_param_in_env(&cfg.module_type, leaf, env))
            .map(|cfg| cfg.module_type.clone())
            .or_else(|| {
                self.nodes
                    .iter()
                    .find(|(id, cfg)| {
                        cfg.module_type != "MacroTarget"
                            && (*id == root || id.starts_with(&prefix))
                            && Self::is_valid_param_in_env(&cfg.module_type, leaf, env)
                    })
                    .map(|(_, cfg)| cfg.module_type.clone())
            })
            .or_else(|| {
                if let Some(super::RuntimeValue::NodeRef(id)) = env.get(root) {
                    self.nodes
                        .get(id.as_str())
                        .filter(|cfg| Self::is_valid_param_in_env(&cfg.module_type, leaf, env))
                        .map(|cfg| cfg.module_type.clone())
                } else {
                    None
                }
            });
        if let Some(mod_type) = matched_mod {
            let canonical = Self::resolve_canonical_module_in_env(&mod_type, env);
            self.validate_single_named_tag_arg(&mod_type, &canonical, leaf, value);
        }
    }

    pub(crate) fn validate_single_named_tag_arg(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
    ) {
        self.validate_single_named_tag_or_symbolic_arg(callee, canonical, pn, pe, None);
    }

    pub(crate) fn validate_single_named_tag_or_symbolic_arg(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        named_args: Option<&HashMap<String, Expression>>,
    ) {
        self.validate_single_named_tag_or_symbolic_arg_in_env(
            callee, canonical, pn, pe, named_args, None,
        );
    }

    pub(crate) fn validate_single_named_tag_or_symbolic_arg_in_env(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        named_args: Option<&HashMap<String, Expression>>,
        env: Option<&super::Environment>,
    ) {
        if let Expression::Choose {
            choices, weights, ..
        } = pe
        {
            let candidates = Self::resolve_choose_candidate_exprs(choices, weights.as_deref(), env);
            for choice in &candidates {
                self.validate_single_named_tag_or_symbolic_arg_in_env(
                    callee, canonical, pn, choice, named_args, env,
                );
            }
            return;
        }
        let Some((tag, tloc)) = extract_symbol_tag(pe) else {
            let raw_symbolic = match pe {
                Expression::StringLiteral { value, loc } => Some((value.as_str(), loc)),
                Expression::Identifier { name, loc }
                    if env.and_then(|e| e.get_case_insensitive(name)).is_none() =>
                {
                    Some((name.as_str(), loc))
                }
                _ => None,
            };
            if let Some((raw, loc)) = raw_symbolic
                && super::tag_and_lock_helpers::is_bridge_symbolic_tag_param(
                    &pn.to_ascii_lowercase(),
                )
                && self.check_removed_brand_tag(raw, loc)
            {
                return;
            }
            self.validate_symbolic_only_arg_not_numeric(callee, canonical, pn, pe, named_args);
            return;
        };
        let c_low = callee.to_ascii_lowercase();
        let leaf_pn = if (canonical == "DrumMachine" || c_low == "drum")
            && let Some((voice, sub)) = pn.split_once('.')
            && crate::audio_engine_bridge::drum_params::is_known_drum_voice(voice)
        {
            sub
        } else {
            pn
        };
        let p_low = leaf_pn.to_ascii_lowercase();
        let t_low = tag.to_ascii_lowercase();
        if crate::evaluator::constants::removed_brand_tag_replacement(&t_low).is_some() {
            return;
        }
        if canonical == "Bitcrusher" && matches!(p_low.as_str(), "mode" | "type" | "bits") {
            if !matches!(t_low.as_str(), "gritty_12bit" | "12bit") {
                self.emit_strict_diag(
                    format!("Unknown Bitcrusher mode '#{tag}'; expected '#gritty_12bit'."),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#gritty_12bit".to_string()),
                    None,
                );
            }
            return;
        }

        if p_low == "groove" {
            self.validate_groove_tag(pe);
            return;
        }
        if matches!(canonical, "PolySynth" | "Synth" | "Oscillator") {
            if matches!(
                p_low.as_str(),
                "waveform"
                    | "waveform_secondary"
                    | "patch"
                    | "patch_b"
                    | "osc"
                    | "osc1"
                    | "osc2"
                    | "osc3"
                    | "osc1_waveform"
                    | "osc2_waveform"
                    | "osc3_waveform"
                    | "osc1_type"
                    | "osc2_type"
                    | "osc3_type"
                    | "wave"
            ) && PolySynthPatch::from_name(&t_low).is_none()
            {
                self.emit_strict_diag(
                    format!("Unknown waveform '#{tag}' for '{pn}' on '{callee}'."),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#saw".to_string()),
                    None,
                );
            } else if p_low == "filter_type"
                && crate::audio_engine_bridge::instrument_params::encode_filter_type_id(&t_low)
                    .is_none()
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown filter_type '#{tag}' on '{callee}'; expected one of #svf, #ladder, #ladder12, #ladder18, #ladder24, #diode, #sallen_key, #sallen_key_hp, #morph."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#ladder24".to_string()),
                    None,
                );
            } else if matches!(p_low.as_str(), "mode" | "voice_mode")
                && !matches!(
                    t_low.as_str(),
                    "poly" | "polyphonic" | "mono" | "monophonic" | "legato"
                )
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown voice mode '#{tag}' on '{callee}'; expected #poly, #mono, or #legato."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#mono".to_string()),
                    None,
                );
            }
        } else if matches!(canonical, "Fm" | "Wavetable")
            && matches!(p_low.as_str(), "mode" | "voice_mode")
            && !matches!(
                t_low.as_str(),
                "poly" | "polyphonic" | "mono" | "monophonic" | "legato"
            )
        {
            self.emit_strict_diag(
                format!(
                    "Unknown voice mode '#{tag}' on '{callee}'; expected #poly, #mono, or #legato."
                ),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#mono".to_string()),
                None,
            );
        } else if canonical == "DrumMachine" || c_low == "drum" {
            if matches!(p_low.as_str(), "voice" | "type")
                && !VALID_DRUM_VOICES.contains(&t_low.as_str())
            {
                self.emit_strict_diag(
                    format!("Unknown Drum voice '#{tag}'."),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#kick".to_string()),
                    None,
                );
            } else if matches!(p_low.as_str(), "rr_mode" | "round_robin")
                && crate::audio_engine_bridge::instrument_params::encode_round_robin_mode_id(&t_low)
                    .is_none()
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown round-robin mode '#{tag}'; expected #cycle, #random, or #no_repeat."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#cycle".to_string()),
                    None,
                );
            }
        } else if (canonical == "Noise" || c_low == "noise")
            && matches!(p_low.as_str(), "color" | "type" | "mode")
            && !VALID_NOISE_COLORS.contains(&t_low.as_str())
        {
            self.emit_strict_diag(
                format!("Unknown Noise color '#{tag}'."),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#pink".to_string()),
                None,
            );
        } else if (canonical == "Distortion" || c_low == "distortion")
            && matches!(p_low.as_str(), "mode" | "type")
            && !VALID_DISTORTION_MODES.contains(&t_low.as_str())
            && crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                "Distortion",
                "mode",
                tag,
            )
            .is_none()
        {
            self.emit_strict_diag(
                format!("Unknown Distortion mode '#{tag}'."),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#tube".to_string()),
                None,
            );
        } else if (canonical == "Lfo" || c_low == "lfo")
            && matches!(p_low.as_str(), "shape" | "wave" | "waveform" | "type")
            && LfoShape::from_name(&t_low).is_none()
        {
            self.emit_strict_diag(
                format!("Unknown Lfo shape '#{tag}'."),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#sine".to_string()),
                None,
            );
        } else if c_low == "voice" || canonical == "Voice" {
            self.validate_voice_symbolic_tag(&p_low, tag, &t_low, tloc);
        } else if canonical == "Formant"
            && p_low == "vowel"
            && !VALID_VOWELS.contains(&t_low.as_str())
        {
            self.emit_strict_diag(
                format!("Unknown Formant vowel '#{tag}'."),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#a".to_string()),
                None,
            );
        } else if matches!(canonical, "Sampler" | "AudioClip" | "Warp" | "Granular")
            || matches!(c_low.as_str(), "sample" | "audio")
        {
            if matches!(p_low.as_str(), "warp" | "warp_mode")
                && !matches!(t_low.as_str(), "off" | "none" | "repitch")
                && crate::audio_engine_bridge::instrument_params::encode_warp_mode_id(&t_low)
                    .is_none()
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown warp mode '#{tag}'; expected #beats, #tones, #texture, or #complex."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#beats".to_string()),
                    None,
                );
            } else if matches!(p_low.as_str(), "rr_mode" | "round_robin")
                && crate::audio_engine_bridge::instrument_params::encode_round_robin_mode_id(&t_low)
                    .is_none()
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown round-robin mode '#{tag}'; expected #cycle, #random, or #no_repeat."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#cycle".to_string()),
                    None,
                );
            } else if p_low == "voice_mode"
                && !matches!(
                    t_low.as_str(),
                    "poly" | "polyphonic" | "mono" | "monophonic" | "legato"
                )
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown voice mode '#{tag}' on '{callee}'; expected #poly, #mono, or #legato."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#mono".to_string()),
                    None,
                );
            } else if p_low == "mode"
                && !matches!(
                    t_low.as_str(),
                    "poly"
                        | "polyphonic"
                        | "mono"
                        | "monophonic"
                        | "legato"
                        | "oneshot"
                        | "one_shot"
                        | "loop"
                        | "forward"
                        | "reverse"
                        | "pingpong"
                        | "ping_pong"
                )
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown mode '#{tag}' on '{callee}'; expected #poly, #mono, or #legato."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#mono".to_string()),
                    None,
                );
            }
        } else if canonical == "VideoOut" || c_low == "videoout" {
            if VIDEO_OUT_SYMBOLIC_TAG_PARAMS.contains(&p_low.as_str())
                && crate::audio_engine_bridge::wiring_and_params::resolve_video_out_tag_value(
                    &p_low, &t_low,
                )
                .is_none()
            {
                self.emit_strict_diag(
                    format!("Unknown VideoOut '{pn}' tag '#{tag}'."),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
            }
        } else if canonical == "PitchLock"
            && matches!(p_low.as_str(), "mode" | "type")
            && !VALID_PITCH_LOCK_MODES.contains(&t_low.as_str())
        {
            self.emit_strict_diag(
                format!("Unknown pitch_lock mode '#{tag}'."),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#scale".to_string()),
                None,
            );
        }

        if !is_custom_validated_tag_param(canonical, &c_low, &p_low) {
            self.validate_named_registry_enum_fallback(callee, canonical, pn, &p_low, tag, tloc);
        }
    }
}
