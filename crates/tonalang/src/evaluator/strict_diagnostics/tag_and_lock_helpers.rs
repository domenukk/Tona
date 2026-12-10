//! Registry enum fallback, method `#tag` validation, and symbolic-only guard helpers.

use hashbrown::HashMap;

use super::{
    Evaluator, Expression, SEVERITY_ERROR, SourceLocation,
    param_bounds::VIDEO_OUT_SYMBOLIC_TAG_PARAMS,
    tag_and_lock_validation::{VALID_PITCH_LOCK_MODES, extract_symbol_tag},
};

impl Evaluator {
    pub(super) fn validate_named_registry_enum_fallback(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        p_low: &str,
        tag: &str,
        tloc: &SourceLocation,
    ) {
        let t_low = tag.to_ascii_lowercase();
        if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(canonical)
            && matches!(p_low, "type" | "filter_type" | "mode")
        {
            if crate::audio_engine_bridge::instrument_params::resolve_filter_topology_for_module(
                canonical, tag,
            )
            .is_none()
                && crate::audio_engine_bridge::instrument_params::encode_filter_type_id(tag)
                    .is_none()
            {
                self.emit_strict_diag(
                    format!("Unknown filter topology '#{tag}' for '{pn}' on '{callee}'."),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#ladder24".to_string()),
                    None,
                );
            }
            return;
        }
        if canonical == "ControlVoltageOut"
            && matches!(p_low, "mode" | "type")
            && matches!(t_low.as_str(), "bipolar" | "bipolar_5v")
        {
            return;
        }
        let mapped = resolve_enum_param_alias(canonical, p_low);
        self.validate_registry_enum_tag(callee, canonical, pn, mapped, tag, tloc);
    }

    pub(super) fn validate_registry_enum_tag(
        &mut self,
        callee: &str,
        canonical: &str,
        display_pn: &str,
        param_name: &str,
        tag: &str,
        tloc: &SourceLocation,
    ) {
        if canonical == "ControlVoltageOut"
            && param_name == "mode"
            && matches!(tag.to_ascii_lowercase().as_str(), "bipolar" | "bipolar_5v")
        {
            return;
        }
        let registry = crate::audio_engine_bridge::module_registry();
        let p_def_opt = if registry.is_registered(canonical) {
            let reg_key = match param_name {
                "res" => "resonance".to_string(),
                "damp" => "damping".to_string(),
                _ => registry.resolve_parameter_name(canonical, param_name),
            };
            registry
                .get_parameter_definition(canonical, param_name)
                .or_else(|| registry.get_parameter_definition(canonical, &reg_key))
        } else {
            None
        };
        if let Some(p_def) = p_def_opt.as_ref()
            && let Some(ref labels) = p_def.enum_labels
        {
            if p_def.resolve_enum_tag(tag).is_none() {
                let expected = labels
                    .iter()
                    .map(|l| format!("#{l}"))
                    .collect::<alloc::vec::Vec<_>>()
                    .join(", ");
                let sug = labels.first().map(|l| format!("#{l}"));
                self.emit_strict_diag(
                    format!(
                        "Unknown '{param_name}' tag '#{tag}' on '{callee}'; expected one of {expected}."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    sug,
                    None,
                );
            }
            return;
        }
        let is_known_numeric = p_def_opt.is_some()
            || (canonical == "DrumMachine"
                && crate::audio_engine_bridge::drum_params::is_valid_drum_subpad_param(param_name))
            || crate::audio_engine_bridge::instrument_params::is_valid_bridge_param_for_module(
                canonical, param_name,
            );
        if is_known_numeric && !is_bridge_symbolic_tag_param(param_name) {
            self.emit_strict_diag(
                format!(
                    "Parameter '{display_pn}' on '{callee}' expects a numeric value, got tag '#{tag}'."
                ),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        }
    }

    pub(crate) fn validate_method_tag_args(
        &mut self,
        method: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        call_loc: &SourceLocation,
    ) {
        let m_low = method.to_ascii_lowercase();
        if m_low == "arp" {
            let check_arp = |tag: &str, tloc: &SourceLocation, this: &mut Self| {
                let clean = tag.to_ascii_lowercase();
                let is_valid = crate::evaluator::constants::CANONICAL_ARP_MODES
                    .iter()
                    .any(|&(m, _)| m == clean)
                    || matches!(clean.as_str(), "up_down" | "chord" | "played" | "order");
                if !is_valid {
                    this.emit_strict_diag(
                        format!(
                            "Unknown arp mode '#{tag}'; expected #up, #down, #updown, #converge, #diverge, or #random."
                        ),
                        tloc.line,
                        tloc.column,
                        SEVERITY_ERROR,
                        Some("#up".to_string()),
                        None,
                    );
                }
            };
            if let Some(first) = args.first()
                && let Some((tag, tloc)) = extract_symbol_tag(first)
            {
                check_arp(tag, tloc, self);
            }
            if let Some(n_args) = named_args
                && let Some(me) = n_args.get("mode")
                && let Some((tag, tloc)) = extract_symbol_tag(me)
            {
                check_arp(tag, tloc, self);
            }
            return;
        }
        if m_low == "pitch_lock" {
            if let Some(first) = args.first()
                && let Some((tag, tloc)) = extract_symbol_tag(first)
                && !VALID_PITCH_LOCK_MODES.contains(&tag.to_ascii_lowercase().as_str())
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown pitch_lock mode '#{tag}'; expected #scale, #melody, or #chord."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#scale".to_string()),
                    None,
                );
            }
            if let Some(n_args) = named_args {
                for (pn, pe) in n_args {
                    self.validate_single_named_tag_arg(method, "PitchLock", pn, pe);
                }
            }
            return;
        }
        let is_sweep_call = args.iter().any(|a| matches!(a, Expression::Sweep { .. }))
            || named_args.is_some_and(|n| {
                n.contains_key("from")
                    || n.contains_key("to")
                    || n.contains_key("dur")
                    || n.contains_key("duration")
                    || n.contains_key("sweep")
            });
        if !is_sweep_call && crate::audio_engine_bridge::is_known_audio_module(&m_low) {
            self.validate_positional_and_named_tags(method, args, named_args, call_loc);
        }
    }

    pub(super) fn validate_symbolic_only_arg_not_numeric(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        named_args: Option<&HashMap<String, Expression>>,
    ) {
        const MIN_SPEECH_PHRASE_SLICES: f64 = 1.0;
        let Some(qty) = super::param_bounds::extract_literal_quantity(pe, self.beats_per_bar)
        else {
            return;
        };
        let loc = pe.location();
        let c_low = callee.to_ascii_lowercase();
        let p_low = pn.to_ascii_lowercase();

        if (canonical == "VideoOut" || c_low == "videoout")
            && VIDEO_OUT_SYMBOLIC_TAG_PARAMS.contains(&p_low.as_str())
        {
            self.emit_strict_diag(
                format!("VideoOut parameter '{pn}' expects a symbolic #tag, not a numeric index."),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
            return;
        }

        if c_low == "voice" || canonical == "Voice" {
            if matches!(
                p_low.as_str(),
                "voice" | "model" | "fallback" | "vowel" | "preset" | "style" | "type"
            ) {
                self.emit_strict_diag(
                    format!("Voice parameter '{pn}' expects a symbolic #tag, not a numeric index."),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
                return;
            }
            if matches!(p_low.as_str(), "slice" | "slices") {
                let has_phrase = named_args.is_some_and(|n| n.contains_key("phrase"));
                if !has_phrase || qty.unit.is_some() || qty.si_value < MIN_SPEECH_PHRASE_SLICES {
                    self.emit_strict_diag(
                        format!(
                            "Voice parameter '{pn}' expects a symbolic #tag (e.g. #even, #line), not '{0}'.",
                            qty.si_value
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("#even".to_string()),
                        None,
                    );
                }
                return;
            }
        }

        if (canonical == "DrumMachine"
            || c_low == "drum"
            || matches!(canonical, "Sampler" | "AudioClip" | "Warp" | "Granular")
            || matches!(c_low.as_str(), "sample" | "audio"))
            && matches!(p_low.as_str(), "rr_mode" | "round_robin")
        {
            self.emit_strict_diag(
                format!(
                    "Parameter '{pn}' on '{callee}' expects a symbolic #tag (#cycle, #random, or #no_repeat), not a numeric index."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some("#cycle".to_string()),
                None,
            );
        }
    }
}

#[must_use]
pub(super) fn is_bridge_symbolic_tag_param(p_low: &str) -> bool {
    const BRIDGE_TAG_KEYS: &str = "type filter_type mode voice_mode warp warp_mode shape wave waveform waveform_secondary patch patch_b osc osc1 osc2 osc3 algo algorithm color color_theme theme vowel kit voice model preset style curve morph_curve crossfader_curve detection_mode det_mode oversample_mode factor_param rr_mode round_robin loop_mode transient_loop_mode sc_filter_mode window morph spectral_morph legato sc_listen auto_release lfo_shape lfo_dest lfo_sync material mat scheme chord_type slice slices scene target_scene scene_b morph_target transition transition_mode spectrum spectrum_mode scope scope_mode mirror mirror_mode scale root key groove";
    BRIDGE_TAG_KEYS.split_whitespace().any(|k| k == p_low)
}

#[must_use]
pub(super) fn is_custom_validated_tag_param(canonical: &str, c_low: &str, p_low: &str) -> bool {
    if p_low == "groove" {
        return true;
    }
    if (canonical == "VideoOut" || c_low == "videoout")
        && VIDEO_OUT_SYMBOLIC_TAG_PARAMS.contains(&p_low)
    {
        return true;
    }
    if (c_low == "voice" || canonical == "Voice")
        && matches!(
            p_low,
            "voice"
                | "model"
                | "fallback"
                | "vowel"
                | "slice"
                | "slices"
                | "type"
                | "preset"
                | "style"
        )
    {
        return true;
    }
    if matches!(canonical, "PolySynth" | "Synth" | "Oscillator")
        && matches!(
            p_low,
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
                | "filter_type"
                | "mode"
                | "voice_mode"
        )
    {
        return true;
    }
    if matches!(canonical, "Fm" | "Wavetable") && matches!(p_low, "mode" | "voice_mode") {
        return true;
    }
    if (canonical == "DrumMachine" || c_low == "drum")
        && matches!(
            p_low,
            "voice" | "type" | "kit" | "sample" | "sound" | "rr_mode" | "round_robin"
        )
    {
        return true;
    }
    if (canonical == "Noise" || c_low == "noise") && matches!(p_low, "color" | "type" | "mode") {
        return true;
    }
    if (canonical == "Distortion" || c_low == "distortion") && matches!(p_low, "mode" | "type") {
        return true;
    }
    if canonical == "Bitcrusher" && matches!(p_low, "mode" | "type" | "bits") {
        return true;
    }
    if (canonical == "Lfo" || c_low == "lfo")
        && matches!(p_low, "shape" | "wave" | "waveform" | "type")
    {
        return true;
    }
    if canonical == "Formant" && p_low == "vowel" {
        return true;
    }
    if (matches!(canonical, "Sampler" | "AudioClip" | "Warp" | "Granular")
        || matches!(c_low, "sample" | "audio"))
        && matches!(
            p_low,
            "warp" | "warp_mode" | "rr_mode" | "round_robin" | "mode" | "voice_mode"
        )
    {
        return true;
    }
    canonical == "PitchLock" && matches!(p_low, "mode" | "type" | "scale" | "root" | "key")
}

#[must_use]
fn resolve_enum_param_alias<'a>(canonical: &str, p_low: &'a str) -> &'a str {
    match (canonical, p_low) {
        ("Fm", "algorithm") => "algo",
        ("ModalSynth", "mat") => "material",
        ("Saturation", "mode" | "type") => "model",
        ("Chordifier", "chord_type" | "type") => "scheme",
        ("DjMixer", "crossfader_curve" | "type") => "curve",
        ("Reverb" | "Delay" | "MultibandComp" | "ControlVoltageOut" | "Distortion", "type") => {
            "mode"
        }
        (_, other) => other,
    }
}

#[must_use]
pub(super) fn positional_param_accepts_tag(canonical: &str, c_low: &str, param_name: &str) -> bool {
    let p_low = param_name.to_ascii_lowercase();
    if is_custom_validated_tag_param(canonical, c_low, &p_low) {
        return true;
    }
    if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(canonical)
        && matches!(p_low.as_str(), "type" | "filter_type" | "mode")
    {
        return true;
    }
    let mapped = resolve_enum_param_alias(canonical, &p_low);
    if crate::audio_engine_bridge::module_registry()
        .get_parameter_definition(canonical, mapped)
        .is_some_and(|d| d.enum_labels.is_some())
    {
        return true;
    }
    is_bridge_symbolic_tag_param(&p_low)
}
