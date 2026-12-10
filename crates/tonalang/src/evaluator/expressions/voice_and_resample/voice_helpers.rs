//! Parameter validation, brace-override cloning, and identity hashing helpers for `Voice(...)`.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::dsp::vocal_synth::{
    VocalSynthConfig, VoicePreset, VoiceSynthModel, synthesize_vocal_phrase_with_options,
};
use hashbrown::HashMap;

use super::{
    KEY_VOICE_VIBRATO_EXPLICIT, VOICE_MAX_GAIN_LINEAR, VOICE_MAX_VIBRATO_SEMITONES,
    VOICE_MIN_GAIN_LINEAR, VOICE_MIN_VIBRATO_SEMITONES,
};
use crate::{
    evaluator::{
        Environment, Evaluator,
        constants::{MODULE_AMPLIFIER, PARAM_DECAY, PARAM_GAIN, PARAM_SAMPLE, SEVERITY_ERROR},
    },
    types::{AudioNodeConfig, CompiledGraph, Diagnostic, Expression, constants::PARAM_SLICE_COUNT},
};

/// FNV-1a 64-bit offset basis for length-framed `Voice(...)` identity hashing.
const VOICE_HASH_FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime multiplier for length-framed `Voice(...)` identity hashing.
const VOICE_HASH_FNV_PRIME: u64 = 0x0100_0000_01b3;
/// Framing tag marking an absent optional `Voice(...)` identity parameter.
const HASH_OPT_NONE: u8 = 0;
/// Framing tag marking a present optional `Voice(...)` identity parameter.
const HASH_OPT_SOME: u8 = 1;
/// Sample URI namespace prefix for synthesized vocal buffers.
const VOICE_URI_PREFIX: &str = "@voice/";
/// Sample URI infix marking lyric-sung phrase buffers.
const SUNG_SAMPLE_INFIX: &str = "_sung_";
/// Seconds per minute for BPM-to-beat duration scaling.
const SECONDS_PER_MINUTE: f64 = 60.0;
/// Minimum safe sample rate denominator in Hz when converting sample frames to seconds.
const MIN_VOICE_SAMPLE_RATE_HZ: f32 = 8_000.0;
/// Node parameter storing whether a `Voice` buffer is sliced per lyric line.
const PARAM_VOICE_SLICE_BY_LINE: &str = "voice_slice_by_line";
/// Node parameter storing explicit per-line duration in seconds (`0.0` when unset).
const PARAM_VOICE_LINE_DUR_SECS: &str = "voice_line_dur_secs";
/// Node parameter storing whether per-note syllable slice stepping is enabled.
const PARAM_VOICE_SYLLABLES: &str = "voice_syllables";
/// Node parameter storing whether `Voice(phrase: ...)` mode was requested.
const PARAM_VOICE_PHRASE_MODE: &str = "voice_phrase_mode";
/// Node parameter storing rendered vocal buffer duration in seconds.
const PARAM_VOICE_DURATION_SECS: &str = "voice_duration_secs";
/// Node parameter storing rendered vocal buffer duration in beats.
const PARAM_SAMPLE_DURATION_BEATS: &str = "sample_duration_beats";
/// Node parameter storing the synthesized reference MIDI pitch.
const PARAM_VOICE_BASE_MIDI: &str = "voice_base_midi";
/// Downstream `PitchLock` parameter storing the source reference pitch in Hz.
const PARAM_REFERENCE_PITCH: &str = "reference_pitch";
/// Module type identifier for downstream `PitchLock` stages.
const MODULE_PITCH_LOCK: &str = "PitchLock";
/// Minimum positive per-line duration in seconds treated as an active override.
const MIN_LINE_DURATION_EPS_SECS: f64 = 1.0e-6;
/// Minimum slice count for explicit `Voice(phrase: ..., slice: N)` even slicing.
const MIN_EXPLICIT_PHRASE_SLICES: usize = 2;

#[inline]
fn fnv1a_mix(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(VOICE_HASH_FNV_PRIME);
    }
}

#[inline]
fn fnv1a_mix_framed_str(hash: &mut u64, value: &str) {
    fnv1a_mix(hash, &(value.len() as u64).to_le_bytes());
    fnv1a_mix(hash, value.as_bytes());
}

#[inline]
fn fnv1a_mix_f32(hash: &mut u64, value: f32) {
    let canonical = if value == 0.0 { 0.0_f32 } else { value };
    fnv1a_mix(hash, &canonical.to_bits().to_le_bytes());
}

#[inline]
fn fnv1a_mix_opt_f32(hash: &mut u64, value: Option<f32>) {
    match value {
        Some(v) => {
            fnv1a_mix(hash, &[HASH_OPT_SOME]);
            fnv1a_mix_f32(hash, v);
        }
        None => fnv1a_mix(hash, &[HASH_OPT_NONE]),
    }
}

impl Evaluator {
    pub(super) fn eval_voice_vibrato_override(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<f32> {
        let vib_expr =
            named_args.and_then(|n| n.get("vibrato").or_else(|| n.get("vibrato_depth")))?;
        let loc = vib_expr.location().clone();
        let raw_vib = self.eval_expression(vib_expr, env).as_f64();
        if !raw_vib.is_finite()
            || !(VOICE_MIN_VIBRATO_SEMITONES..=VOICE_MAX_VIBRATO_SEMITONES).contains(&raw_vib)
        {
            self.diagnostics.push(Diagnostic::new(
                format!(
                    "Voice 'vibrato' depth {raw_vib} is out of range ({VOICE_MIN_VIBRATO_SEMITONES:.1}..={VOICE_MAX_VIBRATO_SEMITONES:.1} semitones)"
                ),
                loc.line.max(1),
                loc.column.max(1),
                SEVERITY_ERROR,
            ));
        }
        Some(raw_vib.clamp(VOICE_MIN_VIBRATO_SEMITONES, VOICE_MAX_VIBRATO_SEMITONES) as f32)
    }

    pub(super) fn eval_voice_gain_linear(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<f64> {
        let g_expr = named_args.and_then(|n| {
            n.get(PARAM_GAIN)
                .or_else(|| n.get("vol"))
                .or_else(|| n.get("volume"))
                .or_else(|| n.get("level"))
        })?;
        let loc = g_expr.location().clone();
        let lin = super::super::super::decibels::linear_gain_literal_in_env(
            MODULE_AMPLIFIER,
            PARAM_GAIN,
            g_expr,
            env,
        )
        .unwrap_or_else(|| self.eval_expression(g_expr, env))
        .as_f64();
        if !lin.is_finite() || !(VOICE_MIN_GAIN_LINEAR..=VOICE_MAX_GAIN_LINEAR).contains(&lin) {
            self.diagnostics.push(Diagnostic::new(
                format!(
                    "Voice 'gain' value {lin:.3} is out of range ({VOICE_MIN_GAIN_LINEAR:.1}..={VOICE_MAX_GAIN_LINEAR:.1} linear, up to +12.0 dB)"
                ),
                loc.line.max(1),
                loc.column.max(1),
                SEVERITY_ERROR,
            ));
        }
        Some(lin.clamp(VOICE_MIN_GAIN_LINEAR, VOICE_MAX_GAIN_LINEAR))
    }

    /// True when `key` is a `Voice`-specific synthesis or post-gain override handled by
    /// [`Self::apply_voice_clone_overrides`] rather than downstream filter/FX stage routing.
    #[must_use]
    pub(crate) fn is_voice_handled_override_key(key: &str) -> bool {
        matches!(
            key.trim().to_ascii_lowercase().as_str(),
            "voice"
                | "preset"
                | "speaker"
                | "timbre"
                | "model"
                | "fallback"
                | "formant"
                | "formant_shift"
                | "formant_scale"
                | "vibrato"
                | "vibrato_depth"
                | "breath"
                | "breathiness"
                | "air"
                | "vowel"
                | PARAM_GAIN
                | "vol"
                | "volume"
                | "level"
        )
    }

    #[must_use]
    fn has_voice_resynth_override(cfg_map: &HashMap<String, Expression>) -> bool {
        cfg_map.keys().any(|k| {
            matches!(
                k.trim().to_ascii_lowercase().as_str(),
                "voice"
                    | "preset"
                    | "speaker"
                    | "timbre"
                    | "model"
                    | "fallback"
                    | "formant"
                    | "formant_shift"
                    | "formant_scale"
                    | "vibrato"
                    | "vibrato_depth"
                    | "breath"
                    | "breathiness"
                    | "air"
                    | "vowel"
            )
        })
    }

    fn apply_voice_synth_config_overrides(
        &mut self,
        vcfg: &mut audio_engine::dsp::vocal_synth::VoiceSynthConfig,
        cfg_map: &HashMap<String, Expression>,
        env: &mut Environment,
    ) -> (Option<f32>, Option<VoiceSynthModel>, bool) {
        if let Some(v_expr) = cfg_map
            .get("voice")
            .or_else(|| cfg_map.get("preset"))
            .or_else(|| cfg_map.get("speaker"))
            .or_else(|| cfg_map.get("timbre"))
        {
            let s = self.eval_expression(v_expr, env).as_str();
            vcfg.voice = VoicePreset::from_name(&s);
        }
        let mut fallback_requested_model: Option<VoiceSynthModel> = None;
        let mut model_installed = true;
        if let Some(m_expr) = cfg_map.get("model") {
            let requested = self.parse_voice_model_expr(m_expr, "model", env);
            let fallback = cfg_map
                .get("fallback")
                .map(|fb_expr| self.parse_voice_model_expr(fb_expr, "fallback", env));
            let (resolved, installed) =
                self.resolve_voice_model_with_fallback(requested, fallback, Some(cfg_map), &[]);
            if resolved != requested {
                fallback_requested_model = Some(requested);
            }
            vcfg.model = resolved;
            model_installed = installed;
        } else if let Some(fb_expr) = cfg_map.get("fallback") {
            let requested = vcfg.model;
            let fallback = Some(self.parse_voice_model_expr(fb_expr, "fallback", env));
            let (resolved, installed) =
                self.resolve_voice_model_with_fallback(requested, fallback, Some(cfg_map), &[]);
            if resolved != requested {
                fallback_requested_model = Some(requested);
            }
            vcfg.model = resolved;
            model_installed = installed;
        }
        if let Some(f_expr) = cfg_map
            .get("formant_shift")
            .or_else(|| cfg_map.get("formant"))
        {
            let fs = self
                .eval_expression(f_expr, env)
                .as_f64()
                .clamp(-12.0, 12.0) as f32;
            vcfg.formant_shift = fs;
            vcfg.formant_shift_semitones = fs;
        } else if let Some(fs_expr) = cfg_map.get("formant_scale") {
            let scale = self.eval_expression(fs_expr, env).as_f64().clamp(0.5, 2.0) as f32;
            let fs = (12.0 * libm::log2f(scale)).clamp(-12.0, 12.0);
            vcfg.formant_shift = fs;
            vcfg.formant_shift_semitones = fs;
        }
        let vib_override = self.eval_voice_vibrato_override(Some(cfg_map), env);
        if let Some(vib) = vib_override {
            vcfg.vibrato_depth = vib;
        }
        if let Some(b_expr) = cfg_map
            .get("breath")
            .or_else(|| cfg_map.get("breathiness"))
            .or_else(|| cfg_map.get("air"))
        {
            let br = self.eval_expression(b_expr, env).as_f64().clamp(0.0, 1.0) as f32;
            vcfg.breathiness = br;
            vcfg.breathiness_override = Some(br);
        }
        if let Some(vw_expr) = cfg_map.get("vowel") {
            let clean = self
                .eval_expression(vw_expr, env)
                .as_str()
                .trim()
                .trim_start_matches(['#', ':'])
                .to_string();
            if !clean.is_empty() {
                vcfg.vowel = Some(clean.clone());
                if !vcfg.text.contains(' ') {
                    vcfg.text = clean;
                }
            }
        }
        (vib_override, fallback_requested_model, model_installed)
    }

    /// Applies `{ ... }` or `Preset(...)` parameter overrides (`voice:`, `model:`, `formant:`,
    /// `vibrato:`, `breath:`, `vowel:`, `gain:`) on a `Voice` track, updating deferred `@voice/`
    /// synthesis metadata only when vocal-synthesis parameters change, and returning any overridden
    /// linear post-gain value for the `_voice_gain_` `Amplifier` stage.
    pub(crate) fn apply_voice_clone_overrides(
        &mut self,
        dst_name: &str,
        config: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<serde_json::Value> {
        let cfg_map = config?;
        let mut vcfg = self.voice_configs.get(dst_name).cloned()?;
        if Self::has_voice_resynth_override(cfg_map) {
            let (vib_override, fallback_requested_model, model_installed) =
                self.apply_voice_synth_config_overrides(&mut vcfg, cfg_map, env);
            crate::capabilities::frozen_tracks::attach_held_error_to_node(dst_name);
            if let Some(diag) =
                crate::capabilities::frozen_tracks::settle_held_error_for_track(dst_name, dst_name)
            {
                self.diagnostics.push(diag);
            }
            let mut vocal_cfg = VocalSynthConfig::from(&vcfg);
            vocal_cfg.breathiness_override = vcfg.breathiness_override;
            let (slice_by_line, line_duration_secs) =
                self.nodes.get(dst_name).map_or((false, None), |node| {
                    Self::read_node_voice_line_options(&node.params)
                });
            let text_hash = Self::hash_voice_identity(
                &vocal_cfg,
                (vcfg.base_midi, slice_by_line),
                (line_duration_secs, vcfg.vibrato_depth),
                vcfg.vowel.as_deref(),
            );
            let sample_name = format!("@voice/{dst_name}_{text_hash:016x}");
            if let Some(node) = self.nodes.get_mut(dst_name) {
                node.params
                    .retain(|k, _| !Self::is_voice_handled_override_key(k));
                node.params.insert(
                    PARAM_SAMPLE.to_string(),
                    serde_json::Value::from(sample_name),
                );
                node.params.insert(
                    "voice_preset".to_string(),
                    serde_json::Value::from(vcfg.voice.as_str()),
                );
                node.params.insert(
                    "voice_model".to_string(),
                    serde_json::Value::from(vcfg.model.as_str()),
                );
                if let Some(req_model) = fallback_requested_model {
                    node.params.insert(
                        "voice_requested_model".to_string(),
                        serde_json::Value::from(req_model.as_str()),
                    );
                } else if cfg_map.contains_key("model") {
                    node.params.remove("voice_requested_model");
                }
                if !model_installed
                    && crate::capabilities::frozen_tracks::active_missing_policy()
                        == crate::capabilities::MissingPolicy::Ignore
                {
                    node.params.remove(PARAM_SAMPLE);
                    node.params.insert(
                        String::from(crate::types::constants::PARAM_MISSING_POLICY),
                        serde_json::Value::from(crate::capabilities::MISSING_POLICY_IGNORE),
                    );
                    node.params.insert(
                        String::from(crate::types::constants::PARAM_MUTED),
                        serde_json::Value::Bool(true),
                    );
                    node.params
                        .insert(String::from(PARAM_GAIN), serde_json::Value::from(0.0));
                }
                node.params.insert(
                    "vibrato_depth".to_string(),
                    serde_json::Value::from(f64::from(vcfg.vibrato_depth)),
                );
                if vib_override.is_some() {
                    node.params.insert(
                        KEY_VOICE_VIBRATO_EXPLICIT.to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                node.params.insert(
                    "voice_formant_shift".to_string(),
                    serde_json::Value::from(f64::from(vcfg.formant_shift)),
                );
                node.params.insert(
                    "voice_text".to_string(),
                    serde_json::Value::from(vcfg.text.as_str()),
                );
                if let Some(br) = vcfg.breathiness_override {
                    node.params.insert(
                        "voice_breathiness".to_string(),
                        serde_json::Value::from(f64::from(br)),
                    );
                }
                if let Some(ref vw) = vcfg.vowel {
                    node.params.insert(
                        "voice_vowel".to_string(),
                        serde_json::Value::from(vw.as_str()),
                    );
                }
            }
            self.voice_configs.insert(dst_name.to_string(), vcfg);
        } else if let Some(node) = self.nodes.get_mut(dst_name) {
            for gk in [PARAM_GAIN, "vol", "volume", "level"] {
                node.params.remove(gk);
            }
        }
        self.eval_voice_gain_linear(Some(cfg_map), env)
            .map(serde_json::Value::from)
    }

    #[must_use]
    pub(super) fn has_explicit_voice_text_arg(
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
    ) -> bool {
        !args.is_empty()
            || named_args.is_some_and(|n| {
                n.contains_key("text")
                    || n.contains_key("lyrics")
                    || n.contains_key("lines")
                    || n.contains_key("phrase")
                    || n.contains_key("prompt")
            })
    }

    #[must_use]
    pub(super) fn build_initial_voice_slices(
        raw_slices: &[(f32, f32)],
        total_frames: f32,
        auto_slice: bool,
        explicit_phrase_slices: Option<usize>,
    ) -> Vec<(f32, f32)> {
        if let Some(req_slices) =
            explicit_phrase_slices.filter(|&n| auto_slice && total_frames >= n as f32)
        {
            (0..req_slices)
                .map(|idx| {
                    let s = libm::roundf((idx as f32) * total_frames / (req_slices as f32));
                    let e = libm::roundf(((idx + 1) as f32) * total_frames / (req_slices as f32));
                    (s, e)
                })
                .collect()
        } else if auto_slice {
            raw_slices
                .iter()
                .map(|&(s, e)| {
                    if e <= 1.0 && total_frames > 1.0 {
                        (
                            libm::roundf(s * total_frames),
                            libm::roundf(e * total_frames),
                        )
                    } else {
                        (s, e)
                    }
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    pub(super) fn parse_voice_model_expr(
        &mut self,
        expr: &Expression,
        arg_name: &str,
        env: &mut Environment,
    ) -> VoiceSynthModel {
        let s = self.eval_expression(expr, env).as_str();
        let clean_m = s
            .trim()
            .trim_start_matches('#')
            .trim_start_matches(':')
            .to_ascii_lowercase();
        if matches!(
            clean_m.as_str(),
            "tts" | "neural" | "neural_tts" | "gemini_tts"
        ) {
            let m_loc = expr.location().clone();
            self.push_named_error_diag(
                "RemovedSpelling",
                &format!(
                    "{arg_name}: #tts is removed; use {arg_name}: #flm or {arg_name}: #formant"
                ),
                &m_loc,
            );
            VoiceSynthModel::Formant
        } else if clean_m == "ferrislm" {
            let m_loc = expr.location().clone();
            self.push_named_error_diag(
                "RemovedSpelling",
                &format!(
                    "Voice model '#ferrislm' was removed (SPEC.md §14.4, Appendix B); use '{arg_name}: #flm' or '{arg_name}: #formant'"
                ),
                &m_loc,
            );
            VoiceSynthModel::Formant
        } else {
            VoiceSynthModel::from_name(&s)
        }
    }

    #[must_use]
    const fn voice_model_remediation_help() -> &'static str {
        #[cfg(target_arch = "wasm32")]
        {
            "Cache the verified neural model in browser OPFS via the studio worker, embed frozen stems (`frozen/<track>.flac`), add `fallback: #formant`, or choose ignore/replace for missing capabilities"
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            "Download the model via `tona-render --pull-models` (or set `$FLM_MODEL_DIR` / `$FLM_VOICE_MODEL`), embed frozen stems (`--freeze`), add `fallback: #formant`, or pass `--missing=ignore` or `--missing=replace`"
        }
    }

    pub(super) fn resolve_voice_model_with_fallback(
        &mut self,
        requested: VoiceSynthModel,
        fallback: Option<VoiceSynthModel>,
        named_args: Option<&HashMap<String, Expression>>,
        args: &[Expression],
    ) -> (VoiceSynthModel, bool) {
        if Self::is_voice_model_installed(requested) {
            return (requested, true);
        }
        if let Some(fb) = fallback
            && Self::is_voice_model_installed(fb)
        {
            let loc = named_args
                .and_then(|n| n.get("fallback").or_else(|| n.get("model")))
                .map(|e| e.location().clone())
                .or_else(|| args.first().map(|e| e.location().clone()))
                .unwrap_or(crate::types::SourceLocation {
                    line: 1,
                    column: 1,
                    offset: 0,
                });
            let msg = format!(
                "W011: Voice(model: #{}) is not installed; using a fresh frozen stem if the project has one, else explicit fallback: #{}",
                requested.as_str(),
                fb.as_str(),
            );
            let diag = crate::types::Diagnostic::new(
                msg,
                loc.line,
                loc.column,
                crate::types::constants::SEVERITY_WARNING,
            )
            .with_code(crate::types::DiagnosticCode::HostCapabilityUnavailable)
            .with_help(Self::voice_model_remediation_help());
            self.diagnostics.push(diag);
            return (fb, true);
        }
        if let Some(fb) = fallback
            && fb != requested
            && let Some(primary_msg) = Self::missing_voice_model_message(requested)
        {
            let loc = named_args
                .and_then(|n| n.get("fallback").or_else(|| n.get("model")))
                .map(|e| e.location().clone())
                .or_else(|| args.first().map(|e| e.location().clone()))
                .unwrap_or(crate::types::SourceLocation {
                    line: 1,
                    column: 1,
                    offset: 0,
                });
            let msg = format!(
                "{primary_msg}; explicit fallback: #{} is also not installed",
                fb.as_str()
            );
            let diag = crate::types::Diagnostic::new(
                msg,
                loc.line,
                loc.column,
                crate::evaluator::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::ModelNotInstalled)
            .with_help(Self::voice_model_remediation_help());
            if let crate::capabilities::frozen_tracks::MissingErrorDisposition::EmitNow(diag) =
                crate::capabilities::frozen_tracks::hold_missing_error(
                    diag,
                    crate::capabilities::frozen_tracks::MissingCapabilityKind::NeuralVoice,
                )
            {
                self.diagnostics.push(diag);
            }
            if crate::capabilities::frozen_tracks::active_missing_policy()
                == crate::capabilities::MissingPolicy::Replace
            {
                return (VoiceSynthModel::Formant, true);
            }
            return (requested, false);
        }
        let ok = self.check_voice_model_installed(requested, named_args, args);
        if !ok
            && crate::capabilities::frozen_tracks::active_missing_policy()
                == crate::capabilities::MissingPolicy::Replace
        {
            return (VoiceSynthModel::Formant, true);
        }
        (requested, ok)
    }

    #[must_use]
    pub(crate) fn is_voice_model_installed(model: VoiceSynthModel) -> bool {
        Self::missing_voice_model_message(model).is_none()
    }

    #[must_use]
    fn missing_voice_model_message(model: VoiceSynthModel) -> Option<&'static str> {
        match model {
            VoiceSynthModel::Formant | VoiceSynthModel::NeuralTts => None,
            VoiceSynthModel::FerrisLm => {
                #[cfg(feature = "std")]
                let ok = audio_engine::dsp::vocal_synth::is_ferrislm_available();
                #[cfg(not(feature = "std"))]
                let ok = false;
                #[cfg(target_arch = "wasm32")]
                let msg = "ModelNotInstalled: Voice(model: #flm) used but ferrisLM vocal weights are not loaded in browser OPFS (pull/cache the model in the web studio, play frozen stems, or pass fallback: #formant)";
                #[cfg(not(target_arch = "wasm32"))]
                let msg = "ModelNotInstalled: Voice(model: #flm) used but ferrisLM model is not installed in $FLM_MODEL_DIR, $FLM_VOICE_MODEL, or $FLM_SERVE_URL (pass --pull-models to download via flm-get)";
                (!ok).then_some(msg)
            }
            VoiceSynthModel::PocketTts => {
                #[cfg(feature = "std")]
                let ok = audio_engine::dsp::vocal_synth::is_ferrislm_pocket_tts_available();
                #[cfg(not(feature = "std"))]
                let ok = false;
                #[cfg(target_arch = "wasm32")]
                let msg = "ModelNotInstalled: Voice(model: #pocket_tts) used but PocketTTS weights are not loaded in browser OPFS (pull/cache PocketTTS in the web studio, play frozen stems, or pass fallback: #formant)";
                #[cfg(not(target_arch = "wasm32"))]
                let msg = "ModelNotInstalled: Voice(model: #pocket_tts) used but PocketTTS checkpoint is not installed in $FLM_MODEL_DIR (pass --pull-models to download via flm-get)";
                (!ok).then_some(msg)
            }
            VoiceSynthModel::FerrisLmRvq => {
                #[cfg(feature = "std")]
                let ok = audio_engine::dsp::vocal_synth::is_ferrislm_rvq_available();
                #[cfg(not(feature = "std"))]
                let ok = false;
                #[cfg(target_arch = "wasm32")]
                let msg = "ModelNotInstalled: Voice(model: #flm_rvq / #edge0) used but TechSinger/RVQ weights are not loaded in browser OPFS (pull/cache TechSinger in the web studio, play frozen stems, or pass fallback: #formant)";
                #[cfg(not(target_arch = "wasm32"))]
                let msg = "ModelNotInstalled: Voice(model: #flm_rvq / #edge0) used but no ferrisLM multimodal RVQ/TechSinger checkpoint ($FLM_VOICE_MODEL / $FLM_MODEL_DIR) or live $FLM_SERVE_URL is installed (set TONA_TECHSINGER_REPO and pass --pull-models to download via flm-get)";
                (!ok).then_some(msg)
            }
        }
    }

    pub(super) fn check_voice_model_installed(
        &mut self,
        model: VoiceSynthModel,
        named_args: Option<&HashMap<String, Expression>>,
        args: &[Expression],
    ) -> bool {
        let Some(msg) = Self::missing_voice_model_message(model) else {
            return true;
        };
        let loc = named_args
            .and_then(|n| n.get("model"))
            .map(|e| e.location().clone())
            .or_else(|| args.first().map(|e| e.location().clone()))
            .unwrap_or(crate::types::SourceLocation {
                line: 1,
                column: 1,
                offset: 0,
            });
        let diag = crate::types::Diagnostic::new(
            msg,
            loc.line,
            loc.column,
            crate::evaluator::constants::SEVERITY_ERROR,
        )
        .with_code(crate::types::DiagnosticCode::ModelNotInstalled)
        .with_help(Self::voice_model_remediation_help());
        // A fresh frozen stem can still resolve this track (`SPEC.md` §21.2); that is only
        // known once the declaration is bound, so the error may be held until then.
        if let crate::capabilities::frozen_tracks::MissingErrorDisposition::EmitNow(diag) =
            crate::capabilities::frozen_tracks::hold_missing_error(
                diag,
                crate::capabilities::frozen_tracks::MissingCapabilityKind::NeuralVoice,
            )
        {
            self.diagnostics.push(diag);
        }
        false
    }

    #[must_use]
    fn read_node_voice_line_options(
        params: &HashMap<String, serde_json::Value>,
    ) -> (bool, Option<f32>) {
        let slice_by_line = params
            .get(PARAM_VOICE_SLICE_BY_LINE)
            .and_then(serde_json::Value::as_bool)
            .is_some_and(|flag| flag);
        let line_duration_secs = params
            .get(PARAM_VOICE_LINE_DUR_SECS)
            .and_then(serde_json::Value::as_f64)
            .filter(|&d| d > MIN_LINE_DURATION_EPS_SECS)
            .map(|d| d as f32);
        (slice_by_line, line_duration_secs)
    }

    #[must_use]
    fn find_downstream_pitch_lock_in_graph(
        graph: &CompiledGraph,
        start_id: &str,
    ) -> Option<String> {
        let mut cur = start_id.to_string();
        let mut visited = hashbrown::HashSet::new();
        while visited.insert(cur.clone()) {
            if cur != start_id
                && graph
                    .nodes
                    .get(&cur)
                    .is_some_and(|n| n.module_type == MODULE_PITCH_LOCK)
            {
                return Some(cur);
            }
            let next = graph
                .connections
                .iter()
                .find(|c| c.source_id == cur && !c.is_modulation && c.target_param.is_none())
                .map(|c| c.target_id.clone());
            cur = next?;
        }
        None
    }

    fn render_deferred_node_voice_sample(
        node: &mut AudioNodeConfig,
        vcfg: &audio_engine::dsp::vocal_synth::VoiceSynthConfig,
        bpm: f64,
        fallback_explicit_vib: bool,
    ) -> Option<(String, crate::runtime::SampleBuffer, u8)> {
        let sample_name = node
            .params
            .get(PARAM_SAMPLE)
            .and_then(serde_json::Value::as_str)
            .filter(|s| s.starts_with(VOICE_URI_PREFIX) && !s.contains(SUNG_SAMPLE_INFIX))
            .map(ToString::to_string)?;
        if !Self::is_voice_model_installed(vcfg.model) {
            return None;
        }
        let mut vocal_cfg = VocalSynthConfig::from(vcfg);
        vocal_cfg.breathiness_override = vcfg.breathiness_override;
        let has_explicit_vib = fallback_explicit_vib
            || node
                .params
                .get(KEY_VOICE_VIBRATO_EXPLICIT)
                .and_then(serde_json::Value::as_bool)
                .is_some_and(|flag| flag);
        let vibrato_override = has_explicit_vib.then_some(vcfg.vibrato_depth);
        let (slice_by_line, line_duration_secs) = Self::read_node_voice_line_options(&node.params);
        let auto_slice = node
            .params
            .get(PARAM_VOICE_SYLLABLES)
            .and_then(serde_json::Value::as_bool)
            .is_some_and(|flag| flag);
        let param_slice_count = node
            .params
            .get(PARAM_SLICE_COUNT)
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_f64().map(|f| libm::round(f).max(1.0) as u64))
            })
            .map_or(1, |n| (n as usize).max(1));
        let explicit_phrase_slices = (!slice_by_line
            && node
                .params
                .get(PARAM_VOICE_PHRASE_MODE)
                .and_then(serde_json::Value::as_bool)
                .is_some_and(|flag| flag))
        .then_some(param_slice_count)
        .filter(|&n| n >= MIN_EXPLICIT_PHRASE_SLICES);

        let vocal = Self::synthesize_initial_vocal_sample(
            &vocal_cfg,
            vcfg,
            vibrato_override,
            line_duration_secs,
            slice_by_line,
        );
        let syllable_count = vocal.syllables.len().max(1);
        let total_frames = (vocal.pcm.len() / vocal.channels.max(1)) as f32;
        let dur_secs =
            f64::from(total_frames) / f64::from(vocal.sample_rate.max(MIN_VOICE_SAMPLE_RATE_HZ));
        let dur_beats = dur_secs * (bpm.max(1.0) / SECONDS_PER_MINUTE);
        let slices = Self::build_initial_voice_slices(
            &vocal.slices,
            total_frames,
            auto_slice,
            explicit_phrase_slices,
        );

        node.params.insert(
            PARAM_VOICE_DURATION_SECS.to_string(),
            serde_json::Value::from(dur_secs),
        );
        node.params.insert(
            PARAM_SAMPLE_DURATION_BEATS.to_string(),
            serde_json::Value::from(dur_beats),
        );
        node.params.insert(
            PARAM_DECAY.to_string(),
            serde_json::Value::from((dur_secs + 2.0).max(6.0)),
        );
        node.params.insert(
            PARAM_VOICE_BASE_MIDI.to_string(),
            serde_json::Value::from(f64::from(vocal.base_midi)),
        );
        if auto_slice && explicit_phrase_slices.is_none() {
            node.params.insert(
                PARAM_SLICE_COUNT.to_string(),
                serde_json::Value::from(syllable_count),
            );
        }
        let sample_buf = crate::runtime::SampleBuffer {
            data: vocal.pcm,
            sample_rate: vocal.sample_rate,
            channels: vocal.channels,
            slices,
        };
        Some((sample_name, sample_buf, vocal.base_midi))
    }

    /// Materializes deferred default `Voice(...)` samples only for nodes whose initial `@voice/`
    /// sample was not superseded by a lyric-sung `_sung_` phrase buffer.
    pub(crate) fn materialize_deferred_initial_voice_samples(&mut self) {
        let pending_ids: Vec<String> = self
            .nodes
            .iter()
            .filter_map(|(id, node)| {
                let sample = node
                    .params
                    .get(PARAM_SAMPLE)
                    .and_then(serde_json::Value::as_str)?;
                (sample.starts_with(VOICE_URI_PREFIX)
                    && !sample.contains(SUNG_SAMPLE_INFIX)
                    && !self.sample_buffers.contains_key(sample))
                .then(|| id.clone())
            })
            .collect();
        if pending_ids.is_empty() {
            return;
        }
        let bpm = self.bpm;
        for node_id in pending_ids {
            let vcfg = self
                .voice_configs
                .get(&node_id)
                .cloned()
                .unwrap_or_else(|| self.reconstruct_voice_synth_config(&node_id));
            let is_clone_template = self
                .nodes
                .get(&node_id)
                .and_then(|n| n.params.get(Self::INTERNAL_CLONE_TEMPLATE_MARKER))
                .and_then(serde_json::Value::as_bool)
                .is_some_and(|flag| flag);
            if vcfg.model != VoiceSynthModel::Formant
                && is_clone_template
                && !self.events.iter().any(|ev| ev.target_id == node_id)
            {
                continue;
            }
            let rendered = self
                .nodes
                .get_mut(&node_id)
                .and_then(|node| Self::render_deferred_node_voice_sample(node, &vcfg, bpm, false));
            if let Some((sample_name, sample_buf, actual_base_midi)) = rendered {
                self.sample_buffers.insert(sample_name, sample_buf);
                if actual_base_midi != vcfg.base_midi
                    && let Some(pl_id) = self.find_downstream_pitch_lock(&node_id)
                    && let Some(pl_node) = self.nodes.get_mut(&pl_id)
                {
                    let ref_hz = audio_engine::theory::midi_to_freq(f64::from(actual_base_midi));
                    pl_node.params.insert(
                        PARAM_REFERENCE_PITCH.to_string(),
                        serde_json::Value::from(ref_hz),
                    );
                }
            }
        }
    }

    /// Materializes every pending non-sung `@voice/` sample across `graph.nodes` (covering
    /// primary `Voice` roots, idle `Vocoder` aux inputs, and `Layer`/`Mix` sub-voices).
    pub(super) fn ensure_graph_voice_samples_materialized(&self, graph: &mut CompiledGraph) {
        let pending_ids: Vec<String> = graph
            .nodes
            .iter()
            .filter_map(|(id, node)| {
                let sample = node
                    .params
                    .get(PARAM_SAMPLE)
                    .and_then(serde_json::Value::as_str)?;
                (sample.starts_with(VOICE_URI_PREFIX)
                    && !sample.contains(SUNG_SAMPLE_INFIX)
                    && !graph.sample_buffers.contains_key(sample))
                .then(|| id.clone())
            })
            .collect();
        for node_id in pending_ids {
            self.ensure_graph_voice_sample_materialized(graph, &node_id);
        }
        for node in graph.nodes.values_mut() {
            node.params.remove(KEY_VOICE_VIBRATO_EXPLICIT);
        }
    }

    /// Ensures `root_id`'s deferred initial `@voice/` buffer is rendered into `graph` when an
    /// explicit `resample(...)` bounces an unmaterialized `Voice` node or aux input.
    pub(super) fn ensure_graph_voice_sample_materialized(
        &self,
        graph: &mut CompiledGraph,
        root_id: &str,
    ) {
        let needs_render = graph
            .nodes
            .get(root_id)
            .and_then(|n| n.params.get(PARAM_SAMPLE))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|s| {
                s.starts_with(VOICE_URI_PREFIX)
                    && !s.contains(SUNG_SAMPLE_INFIX)
                    && !graph.sample_buffers.contains_key(s)
            });
        if !needs_render {
            if let Some(node) = graph.nodes.get_mut(root_id) {
                node.params.remove(KEY_VOICE_VIBRATO_EXPLICIT);
            }
            return;
        }
        let vcfg = self
            .voice_configs
            .get(root_id)
            .cloned()
            .unwrap_or_else(|| self.reconstruct_voice_synth_config(root_id));
        let fallback_explicit_vib = self
            .nodes
            .get(root_id)
            .and_then(|n| n.params.get(KEY_VOICE_VIBRATO_EXPLICIT))
            .and_then(serde_json::Value::as_bool)
            .is_some_and(|flag| flag);
        let bpm = graph.bpm;
        let rendered = graph.nodes.get_mut(root_id).and_then(|node| {
            let out =
                Self::render_deferred_node_voice_sample(node, &vcfg, bpm, fallback_explicit_vib);
            node.params.remove(KEY_VOICE_VIBRATO_EXPLICIT);
            out
        });
        if let Some((sample_name, sample_buf, actual_base_midi)) = rendered {
            graph.sample_buffers.insert(sample_name, sample_buf);
            if actual_base_midi != vcfg.base_midi
                && let Some(pl_id) = Self::find_downstream_pitch_lock_in_graph(graph, root_id)
                && let Some(pl_node) = graph.nodes.get_mut(&pl_id)
            {
                let ref_hz = audio_engine::theory::midi_to_freq(f64::from(actual_base_midi));
                pl_node.params.insert(
                    PARAM_REFERENCE_PITCH.to_string(),
                    serde_json::Value::from(ref_hz),
                );
            }
        }
    }

    #[must_use]
    pub(super) fn synthesize_initial_vocal_sample(
        cfg: &VocalSynthConfig,
        voice_synth_cfg: &audio_engine::dsp::vocal_synth::VoiceSynthConfig,
        vibrato_override: Option<f32>,
        line_duration_secs: Option<f32>,
        slice_by_line: bool,
    ) -> audio_engine::dsp::vocal_synth::SynthesizedVocal {
        if vibrato_override.is_some() && line_duration_secs.is_none() && !slice_by_line {
            let syls = audio_engine::dsp::vocal_synth::parse_lyric_syllables(&cfg.text);
            let tokens: Vec<String> = if syls.is_empty() {
                alloc::vec![
                    voice_synth_cfg
                        .vowel
                        .clone()
                        .unwrap_or_else(|| "aah".to_string())
                ]
            } else {
                syls
            };
            let step_dur = cfg.syllable_duration_secs.max(0.06);
            let notes: Vec<audio_engine::dsp::vocal_synth::SungSyllableNote> = tokens
                .into_iter()
                .enumerate()
                .map(
                    |(i, text)| audio_engine::dsp::vocal_synth::SungSyllableNote {
                        text,
                        midi_note: cfg.base_midi,
                        start_sec: (i as f32) * step_dur,
                        duration_sec: step_dur,
                        velocity: 0.9,
                    },
                )
                .collect();
            let total_dur = (notes.len() as f32) * step_dur;
            return audio_engine::dsp::vocal_synth::synthesize_sung_phrase(
                voice_synth_cfg,
                &notes,
                total_dur,
                cfg.sample_rate,
            )
            .into();
        }
        synthesize_vocal_phrase_with_options(cfg, line_duration_secs, slice_by_line)
    }

    /// Computes a collision-resistant length-framed FNV-1a identity digest over every acoustic
    /// `Voice(...)` parameter (`text`, `voice`, `model`, `vowel`, `pitch`, `slice_by_line`,
    /// `line_duration_secs`, `formant`, `syllable_duration_secs`, `vibrato`, `breath`, and rate).
    #[must_use]
    pub(super) fn hash_voice_identity(
        cfg: &VocalSynthConfig,
        (base_midi, slice_by_line): (u8, bool),
        (line_duration_secs, vibrato_depth): (Option<f32>, f32),
        vowel: Option<&str>,
    ) -> u64 {
        let mut h = VOICE_HASH_FNV_OFFSET;
        fnv1a_mix_framed_str(&mut h, &cfg.text);
        fnv1a_mix_framed_str(&mut h, cfg.voice.as_str());
        fnv1a_mix_framed_str(&mut h, cfg.model.as_str());
        match vowel {
            Some(vw) => {
                fnv1a_mix(&mut h, &[HASH_OPT_SOME]);
                fnv1a_mix_framed_str(&mut h, vw);
            }
            None => fnv1a_mix(&mut h, &[HASH_OPT_NONE]),
        }
        fnv1a_mix(&mut h, &[base_midi, u8::from(slice_by_line)]);
        fnv1a_mix_opt_f32(&mut h, line_duration_secs);
        fnv1a_mix_f32(&mut h, cfg.formant_shift_semitones);
        fnv1a_mix_f32(&mut h, cfg.syllable_duration_secs);
        fnv1a_mix_f32(&mut h, vibrato_depth);
        fnv1a_mix_opt_f32(&mut h, cfg.breathiness_override);
        fnv1a_mix_f32(&mut h, cfg.sample_rate);
        h
    }
}
