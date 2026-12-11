//! External plugin constructor resolution, sandbox-safe plugin diagnostics, and parameter normalization.

use alloc::string::{String, ToString};

use hashbrown::HashMap;

use crate::evaluator::{
    constants::{MODULE_POLY_SYNTH, PARAM_RES, PARAM_RESONANCE},
    values::RuntimeValue,
};

/// Constant diagnostic emitted whenever a script references a plugin inside the `tona-server`
/// sandbox (intentionally independent of `plugin_path` and disk state so no file-existence oracle exists).
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
const SERVER_SANDBOX_PLUGIN_ERROR: &str =
    "HostCapabilityUnavailable: Native plugin loading is disabled in server sandbox";

/// Resolves an external plugin constructor (`Plugin(...)`, `Vst3(...)`, `Clap(...)`, `AudioUnit(...)`)
/// to its canonical `audio_engine` module (`MODULE_VST3` or `MODULE_CLAP`) and clean path string.
#[must_use]
pub fn resolve_external_plugin_constructor(
    kind: &str,
    callee: &str,
    first_arg_str: Option<&str>,
) -> Option<(&'static str, String)> {
    use crate::types::constants::{MODULE_CLAP, MODULE_VST3};
    let callee_lower = callee.trim().to_ascii_lowercase();
    let kind_is_plugin = kind.eq_ignore_ascii_case("plugin");
    let clean_path = first_arg_str
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_string();
    if matches!(
        callee_lower.as_str(),
        "vst3"
            | "vst"
            | "sandboxedvst3"
            | "sandboxed_vst3"
            | "vst3_plugin"
            | "vst3plugin"
            | "audiounit"
            | "audio_unit"
            | "au_plugin"
            | "auplugin"
    ) {
        return Some((MODULE_VST3, clean_path));
    }

    if matches!(
        callee_lower.as_str(),
        "clap_plugin" | "clapplugin" | "clap_host"
    ) {
        return Some((MODULE_CLAP, clean_path));
    }

    let path_ext = clean_path
        .rsplit(['/', '\\'])
        .next()
        .and_then(|file_name| file_name.rsplit_once('.'))
        .map(|(_, ext)| ext);
    let is_clap_ext = path_ext.is_some_and(|ext| ext.eq_ignore_ascii_case("clap"));
    let is_known_plugin_ext = is_clap_ext
        || path_ext.is_some_and(|ext| {
            ext.eq_ignore_ascii_case("vst3")
                || ext.eq_ignore_ascii_case("component")
                || ext.eq_ignore_ascii_case("so")
                || ext.eq_ignore_ascii_case("dylib")
                || ext.eq_ignore_ascii_case("dll")
        });

    // Disambiguate external `Clap("...")` plugin constructor from drum `clap` voice:
    // - `plugin x = Clap(...)` or `let x = Clap("diva.clap")` / `Clap("/path/to/plugin")`
    let looks_like_plugin_path = !clean_path.is_empty()
        && !clean_path.starts_with('#')
        && !clean_path.starts_with(':')
        && (is_known_plugin_ext
            || clean_path.contains('/')
            || clean_path.contains('\\')
            || clean_path.contains('.'));

    if callee_lower == "clap" && (kind_is_plugin || callee == "Clap" && looks_like_plugin_path) {
        return Some((MODULE_CLAP, clean_path));
    }

    if callee_lower == "plugin"
        || callee_lower == "external_plugin"
        || callee_lower == "externalplugin"
    {
        let mod_type = if is_clap_ext {
            MODULE_CLAP
        } else {
            MODULE_VST3
        };
        return Some((mod_type, clean_path));
    }

    None
}

const PLUGIN_CAPABILITY_REMEDIATION_HELP: &str = "Install the native VST3/CLAP/AU plugin on this host, convert it to an embedded TonaRack patch, embed frozen stems (`--freeze`), or pass `--missing=ignore` or `--missing=replace`";
const EXTERNAL_IO_REMEDIATION_HELP: &str = "Run on a native host with hardware/socket I/O enabled (or pass `--enable-external-io` to `tona-render`), or remove the external sink for portable offline renders";

/// Emits a `HostCapabilityUnavailable` error for non-`TonaRack` native plugins in runtimes
/// without dynamic native plugin hosting (`wasm32` / `no_std`).
///
/// Callers pass this diagnostic through `capabilities::frozen_tracks` so a fresh frozen stem or
/// an active `--missing=ignore` / `--missing=replace` policy settles it to a `W011` warning.
#[must_use]
pub fn check_headless_plugin_warning(
    plugin_path: &str,
    line: usize,
    col: usize,
) -> Option<crate::types::Diagnostic> {
    if plugin_path.trim().is_empty()
        || tona_studio_protocol::params::is_tonarack_plugin_reference(plugin_path)
    {
        return None;
    }
    Some(
        crate::types::Diagnostic::new(
            alloc::format!(
                "HostCapabilityUnavailable: Native plugin '{plugin_path}' is unavailable in this host runtime"
            ),
            line,
            col,
            crate::types::constants::SEVERITY_ERROR,
        )
        .with_code(crate::types::DiagnosticCode::HostCapabilityUnavailable)
        .with_help(PLUGIN_CAPABILITY_REMEDIATION_HELP),
    )
}

/// Emits a `HostCapabilityUnavailable` error when a declared native plugin binary cannot be
/// found on disk (`TonaRack` patches run in-process and never trigger this error).
///
/// When `is_server_plugin_sandbox_active` is `true`, never probes the server filesystem
/// (preventing any file-existence oracle) and emits a uniform sandbox diagnostic instead.
/// Callers settle this diagnostic via `capabilities::frozen_tracks` against frozen stems and the
/// active `MissingPolicy`.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
#[must_use]
pub fn check_plugin_binary_warning(
    plugin_path: &str,
    line: usize,
    col: usize,
) -> Option<crate::types::Diagnostic> {
    if plugin_path.trim().is_empty()
        || tona_studio_protocol::params::is_tonarack_plugin_reference(plugin_path)
    {
        return None;
    }
    if crate::audio_engine_bridge::module_resolution::is_server_plugin_sandbox_active() {
        return Some(
            crate::types::Diagnostic::new(
                String::from(SERVER_SANDBOX_PLUGIN_ERROR),
                line,
                col,
                crate::types::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::HostCapabilityUnavailable)
            .with_help(PLUGIN_CAPABILITY_REMEDIATION_HELP),
        );
    }
    if audio_engine::modules::plugin_host_common::resolve_plugin_path(plugin_path).is_none() {
        return Some(
            crate::types::Diagnostic::new(
                alloc::format!(
                    "HostCapabilityUnavailable: Plugin binary not found at path '{plugin_path}'"
                ),
                line,
                col,
                crate::types::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::HostCapabilityUnavailable)
            .with_help(PLUGIN_CAPABILITY_REMEDIATION_HELP),
        );
    }
    None
}

/// Stamps [`crate::types::constants::PARAM_MISSING_POLICY`] on an unavailable plugin node when
/// `active_missing_policy()` is `Ignore` or `Replace` so runtime playback obeys the policy.
pub fn stamp_active_missing_policy(params: &mut HashMap<String, serde_json::Value>) {
    let policy = crate::capabilities::frozen_tracks::active_missing_policy();
    if policy != crate::capabilities::MissingPolicy::Error {
        params.insert(
            String::from(crate::types::constants::PARAM_MISSING_POLICY),
            serde_json::Value::from(policy.as_str()),
        );
    }
}

/// Emits a `W011` ([`crate::types::DiagnosticCode::HostCapabilityUnavailable`]) warning for external I/O sinks.
///
/// Fires when a script declares `OscOut`, `DmxOut`, `MidiOut`, `CvOut`, `Shm`, or `NetDsp` in a
/// runtime without direct device I/O (`wasm32`, `no_std`, or sandboxed server runtime; `SPEC.md` §15.2 and §21).
#[must_use]
pub fn check_headless_external_io_warning(
    module_type: &str,
    line: usize,
    col: usize,
) -> Option<crate::types::Diagnostic> {
    let io_kind = crate::capabilities::ExternalIoKind::from_module_type(module_type)?;
    Some(
        crate::types::Diagnostic::new(
            alloc::format!(
                "W011: {} is inactive on this host runtime (no hardware/socket I/O)",
                io_kind.as_str()
            ),
            line,
            col,
            crate::types::constants::SEVERITY_WARNING,
        )
        .with_code(crate::types::DiagnosticCode::HostCapabilityUnavailable)
        .with_help(EXTERNAL_IO_REMEDIATION_HELP),
    )
}

/// Checks whether an external hardware/IPC output module is available on the active host runtime.
#[cfg(any(not(feature = "std"), target_arch = "wasm32"))]
#[must_use]
pub fn check_external_io_host_warning(
    module_type: &str,
    line: usize,
    col: usize,
) -> Option<crate::types::Diagnostic> {
    check_headless_external_io_warning(module_type, line, col)
}

/// Native `std` hosts support external hardware/IPC sinks unless the server sandbox is active
/// (offline CLI `--strict` also gates external I/O on `--enable-external-io`).
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
#[must_use]
pub fn check_external_io_host_warning(
    module_type: &str,
    line: usize,
    col: usize,
) -> Option<crate::types::Diagnostic> {
    if crate::audio_engine_bridge::module_resolution::is_server_plugin_sandbox_active() {
        return check_headless_external_io_warning(module_type, line, col);
    }
    None
}

/// Headless / WASM implementation of `check_plugin_binary_warning`.
///
/// Embedded `TonaRack` patches run in-process without warning, while native `VST3`/`CLAP`/`AU`
/// binaries emit `W011` (`HostCapabilityUnavailable`) instead of silently passing through.
#[cfg(any(not(feature = "std"), target_arch = "wasm32"))]
#[must_use]
pub fn check_plugin_binary_warning(
    plugin_path: &str,
    line: usize,
    col: usize,
) -> Option<crate::types::Diagnostic> {
    check_headless_plugin_warning(plugin_path, line, col)
}

/// Returns `true` when `canonical_module` registers a canonical `"length"` parameter (and not
/// `"dur"`), so `Tona` `dur:` bridges to engine `"length"` via `ModuleRegistry` SSOT.
#[must_use]
pub fn module_aliases_dur_to_length(canonical_module: &str) -> bool {
    let reg = crate::audio_engine_bridge::module_registry();
    if !reg.is_registered(canonical_module) {
        return false;
    }
    let valid = reg.get_valid_parameters(canonical_module);
    valid.iter().any(|p| p.eq_ignore_ascii_case("length"))
        && !valid.iter().any(|p| p.eq_ignore_ascii_case("dur"))
}

/// Resolves symbolic enum tags (`#aah`, `#rms`, `#pink`, `#no_repeat`) to numeric engine IDs.
#[must_use]
pub fn resolve_symbolic_enum_param(mod_type: &str, k: &str, val: &RuntimeValue) -> Option<f64> {
    let RuntimeValue::Str(s) = val else {
        return None;
    };
    let clean = s
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':')
        .to_ascii_lowercase();
    let k_lower = k.trim().to_ascii_lowercase();
    let mod_lower = mod_type.trim().to_ascii_lowercase();
    match k_lower.as_str() {
        "vowel" => match clean.as_str() {
            "a" | "ah" | "aah" => Some(0.0),
            "e" | "eh" => Some(0.25),
            "i" | "ee" | "iy" => Some(0.50),
            "o" | "oh" => Some(0.75),
            "u" | "oo" | "ooh" | "uw" => Some(1.0),
            _ => None,
        },
        "detection_mode" | "det_mode" => match clean.as_str() {
            "peak" => Some(0.0),
            "rms" => Some(1.0),
            _ => None,
        },
        "color" | "colour" => match clean.as_str() {
            "brown" | "brownian" | "red" => Some(0.0),
            "pink" | "kellet" => Some(0.25),
            "white" => Some(0.50),
            "blue" | "azure" => Some(0.75),
            "violet" | "purple" => Some(1.0),
            "crackle" | "vinyl" | "dust" => Some(2.0),
            _ => None,
        },
        "type" | "mode" if mod_lower == "noise" => match clean.as_str() {
            "brown" | "brownian" | "red" => Some(0.0),
            "pink" | "kellet" => Some(0.25),
            "white" => Some(0.50),
            "blue" | "azure" => Some(0.75),
            "violet" | "purple" => Some(1.0),
            "crackle" | "vinyl" | "dust" => Some(2.0),
            _ => None,
        },
        "type" | "mode"
            if mod_lower == "pitchlock" || mod_lower == "pitch_lock" || mod_lower.is_empty() =>
        {
            match clean.as_str() {
                "scale" | "snap" | "quantize" => Some(0.0),
                "melody" | "mono" | "lead" | "midi" => Some(1.0),
                "chord" | "chords" | "harmony" | "poly" | "choir" | "harmonizer" => Some(2.0),
                _ => None,
            }
        }
        "root" | "key"
            if mod_lower == "pitchlock" || mod_lower == "pitch_lock" || mod_lower.is_empty() =>
        {
            crate::evaluator::Evaluator::parse_pitch_class(&clean).map(f64::from)
        }
        "scale"
            if mod_lower == "pitchlock" || mod_lower == "pitch_lock" || mod_lower.is_empty() =>
        {
            crate::evaluator::Evaluator::parse_pitch_lock_scale_index(&clean).map(f64::from)
        }
        "rr_mode" | "round_robin" => {
            crate::audio_engine_bridge::instrument_params::encode_round_robin_mode_id(&clean)
                .map(f64::from)
        }
        "warp" | "warp_mode" => {
            crate::audio_engine_bridge::instrument_params::encode_warp_mode_id(&clean)
                .map(f64::from)
        }
        "preset" | "style" if matches!(mod_lower.as_str(), "masterbus" | "master_bus") => {
            crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                "MasterBus",
                "preset",
                s,
            )
            .map(f64::from)
        }
        "mode" | "type" if mod_lower == "chorus" => {
            crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                "Chorus", "mode", s,
            )
            .map(f64::from)
        }
        "mode" | "type" if mod_lower == "reverb" => {
            crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                "Reverb", "mode", s,
            )
            .map(f64::from)
        }
        "mode" | "type" if matches!(mod_lower.as_str(), "hihatsynth" | "hi_hat_synth") => {
            match clean.as_str() {
                "closed" | "hat_closed" | "closed_hat" | "ch" => Some(0.0),
                "open" | "hat_open" | "open_hat" | "oh" => Some(1.0),
                _ => None,
            }
        }
        _ => None,
    }
}

#[must_use]
fn resolve_extended_symbolic_enum_param(
    mod_type: &str,
    mod_lower: &str,
    k_lower: &str,
    raw_s: &str,
    clean: &str,
) -> Option<f64> {
    match k_lower {
        "transient_loop_mode" => {
            crate::audio_engine_bridge::instrument_params::encode_transient_loop_mode_id(clean)
                .map(f64::from)
        }
        "oversample_mode" => {
            crate::audio_engine_bridge::instrument_params::encode_oversample_mode_id(raw_s)
                .map(f64::from)
        }
        "factor_param" => {
            crate::audio_engine_bridge::instrument_params::encode_oversample_factor_id(raw_s)
                .map(f64::from)
        }
        "sc_filter_mode" => {
            crate::audio_engine_bridge::instrument_params::encode_sc_filter_mode_id(clean)
                .map(f64::from)
        }
        "loop_mode" => {
            crate::audio_engine_bridge::instrument_params::encode_envelope_loop_mode_id(raw_s)
                .map(f64::from)
        }
        "window" => {
            crate::audio_engine_bridge::instrument_params::encode_wavetable_window_id(raw_s)
                .map(f64::from)
        }
        "filter_type" if mod_lower == "polysynth" => {
            crate::audio_engine_bridge::instrument_params::encode_filter_type_id(clean)
                .map(f64::from)
        }
        "type" | "filter_type" | "mode"
            if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(
                mod_type.trim(),
            ) =>
        {
            crate::audio_engine_bridge::instrument_params::resolve_filter_topology_for_module(
                mod_type.trim(),
                clean,
            )
            .map(|(_, id)| f64::from(id))
        }
        "mode" | "type" if mod_lower == "distortion" => {
            crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                "Distortion",
                "mode",
                raw_s,
            )
            .or_else(|| {
                crate::audio_engine_bridge::instrument_params::encode_distortion_mode_alias(clean)
            })
            .map(f64::from)
        }
        "shape" | "wave" | "waveform" if mod_lower == "lfo" => {
            audio_engine::data_model::LfoShape::from_name(clean).map(|sh| f64::from(sh.to_f32()))
        }
        _ => None,
    }
}

/// Resolves any symbolic `#tag` assignment inside a `#section` block (`s.waveform = #square`,
/// `s.filter_type = #diode`, `dist.mode = #fold`, etc.) to its canonical engine float selector ID.
#[must_use]
pub fn resolve_section_symbolic_enum_param(
    canonical_mod: &str,
    param_name: &str,
    val: &RuntimeValue,
) -> Option<f64> {
    if let Some(id) = resolve_symbolic_enum_param(canonical_mod, param_name, val) {
        return Some(id);
    }
    let RuntimeValue::Str(s) = val else {
        return None;
    };
    let clean = s
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':')
        .to_ascii_lowercase();
    let mod_lower = canonical_mod.trim().to_ascii_lowercase();
    let p_low = param_name.trim().to_ascii_lowercase();
    if let Some(id) =
        resolve_extended_symbolic_enum_param(canonical_mod, &mod_lower, &p_low, s, &clean)
    {
        return Some(id);
    }
    if matches!(canonical_mod, "PolySynth" | "Oscillator" | "Synth")
        && matches!(
            p_low.as_str(),
            "waveform"
                | "wave"
                | "shape"
                | "osc"
                | "osc1"
                | "osc2"
                | "osc3"
                | "osc1_waveform"
                | "osc2_waveform"
                | "osc3_waveform"
        )
        && let Some(patch) =
            audio_engine::modules::poly_synth::patch::PolySynthPatch::from_name(&clean)
    {
        use audio_engine::modules::poly_synth::patch::PolySynthPatch;
        let id = match canonical_mod {
            "Oscillator" => match patch {
                PolySynthPatch::Sine => 0.0_f32,
                PolySynthPatch::Saw => 1.0_f32,
                PolySynthPatch::Pulse => 2.0_f32,
                PolySynthPatch::Triangle => 3.0_f32,
                _ => patch.to_f32(),
            },
            "Synth" => match patch {
                PolySynthPatch::Pulse => 1.0_f32,
                PolySynthPatch::Triangle => 2.0_f32,
                PolySynthPatch::Sine => 3.0_f32,
                _ => 0.0_f32,
            },
            _ => match clean.as_str() {
                "acid" | "stab" | "chord" | "lead" | "rave" | "reese" | "bass" => {
                    PolySynthPatch::Pulse.to_f32()
                }
                "synth_brass" => PolySynthPatch::Strings.to_f32(),
                _ => patch.to_f32(),
            },
        };
        return Some(f64::from(id));
    }
    crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
        canonical_mod,
        param_name,
        s,
    )
    .map(f64::from)
}

/// Normalizes and inserts an evaluated parameter key-value pair into `params` for `mod_type`.
pub fn insert_normalized_node_param(
    mod_type: &str,
    k: &str,
    mut val: RuntimeValue,
    is_note_literal: bool,
    params: &mut HashMap<String, serde_json::Value>,
) {
    if matches!(k, "adsr" | "env") {
        match &val {
            RuntimeValue::Array(arr) if arr.len() >= 4 => {
                for (idx, sub_k) in ["attack", "decay", "sustain", "release"].iter().enumerate() {
                    insert_normalized_node_param(mod_type, sub_k, arr[idx].clone(), false, params);
                }
            }
            RuntimeValue::Object(map) => {
                for sub_k in ["attack", "hold", "decay", "sustain", "release"] {
                    if let Some(sub_v) = map.get(sub_k) {
                        insert_normalized_node_param(mod_type, sub_k, sub_v.clone(), false, params);
                    }
                }
            }
            _ => {}
        }
        return;
    }
    if k == "filter_adsr"
        || (k == "filter_env" && matches!(val, RuntimeValue::Array(_) | RuntimeValue::Object(_)))
    {
        match &val {
            RuntimeValue::Array(arr) if arr.len() >= 4 => {
                for (idx, sub_k) in [
                    "filter_attack",
                    "filter_decay",
                    "filter_sustain",
                    "filter_release",
                ]
                .iter()
                .enumerate()
                {
                    insert_normalized_node_param(mod_type, sub_k, arr[idx].clone(), false, params);
                }
            }
            RuntimeValue::Object(map) => {
                for (src_k, dst_k) in [
                    ("attack", "filter_attack"),
                    ("hold", "filter_hold"),
                    ("decay", "filter_decay"),
                    ("sustain", "filter_sustain"),
                    ("release", "filter_release"),
                ] {
                    if let Some(sub_v) = map.get(src_k).or_else(|| map.get(dst_k)) {
                        insert_normalized_node_param(mod_type, dst_k, sub_v.clone(), false, params);
                    }
                }
            }
            _ => {}
        }
        return;
    }
    if matches!(
        k,
        "cutoff" | "cut" | "freq" | "frequency" | "brightness" | "tone" | "pitch" | "lpf"
    ) {
        if is_note_literal {
            val = RuntimeValue::Number(crate::theory::midi_to_freq(val.as_f64()));
        } else if let RuntimeValue::Str(ref s) = val
            && let Some(n) = crate::theory::parse_note(s)
        {
            val = RuntimeValue::Number(n.freq);
        }
    }
    let mut resolved_k = crate::audio_engine_bridge::resolve_parameter_name(mod_type, k);
    if resolved_k.eq_ignore_ascii_case("drv") {
        resolved_k = crate::audio_engine_bridge::resolve_parameter_name(
            mod_type,
            crate::evaluator::constants::PARAM_DRIVE,
        );
        if resolved_k.eq_ignore_ascii_case("drv") {
            resolved_k = crate::evaluator::constants::PARAM_DRIVE.to_string();
        }
    } else if resolved_k.eq_ignore_ascii_case("q") {
        if mod_type == crate::types::constants::MODULE_LADDER_FILTER {
            resolved_k = PARAM_RES.to_string();
        } else if matches!(
            mod_type,
            "ZdfFilter"
                | crate::types::constants::MODULE_LOW_PASS
                | crate::types::constants::MODULE_HIGH_PASS
        ) {
            resolved_k = PARAM_RESONANCE.to_string();
        }
    }
    if let Some(num) = resolve_symbolic_enum_param(mod_type, &resolved_k, &val)
        .or_else(|| resolve_symbolic_enum_param(mod_type, k, &val))
    {
        val = RuntimeValue::Number(num);
    }
    if let RuntimeValue::Number(n) = val {
        if mod_type == MODULE_POLY_SYNTH && matches!(k, "drive" | "drv") {
            params.insert(
                crate::evaluator::constants::PARAM_DRIVE.to_string(),
                serde_json::Value::from(n),
            );
        }
        let scaled = if mod_type == MODULE_POLY_SYNTH && matches!(k, "drive" | "drv") {
            crate::audio_engine_bridge::scale_polysynth_drive_to_timbre(n)
        } else if mod_type == MODULE_POLY_SYNTH && k == "saturation" {
            n.clamp(0.0, 1.0)
        } else {
            crate::audio_engine_bridge::normalize_parameter_value(mod_type, &resolved_k, n)
        };
        val = RuntimeValue::Number(scaled);
    }
    if mod_type == audio_engine::modules::names::MODULE_FORMANT
        && matches!(k, "mix" | "wet" | "res" | "resonance" | "emphasis")
    {
        params.insert(k.to_string(), val.to_json_val());
        return;
    }
    if resolved_k != k
        && let Some(existing) = params.get(&resolved_k).and_then(serde_json::Value::as_f64)
    {
        if resolved_k == "timbre"
            && matches!(k, "drive" | "drv" | "saturation")
            && let RuntimeValue::Number(n) = val
        {
            params.insert(resolved_k, serde_json::Value::from(existing.max(n)));
        }
        return;
    }
    params.insert(resolved_k, val.to_json_val());
}

#[cfg(test)]
mod tests {
    use crate::compile;

    #[test]
    fn test_ml29_hand_drums_and_noise_crackle_compile() {
        let code = r"
            bpm: 132
            cg = Drum(type: #conga, pitch: 205hz)
            bg = Drum(type: #bongo, pitch: 380hz)
            cr = Noise(color: #crackle, gain: -28db)
            cr > out
            #drop 2bars {
                cg [_ o _ _]
                bg [_ _ x _]
            }
        ";
        let res = compile(code);
        assert!(
            res.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("compiled graph");
        let cr_node = graph.nodes.get("cr").expect("cr node");
        assert_eq!(
            cr_node
                .params
                .get("color")
                .and_then(serde_json::Value::as_f64),
            Some(2.0)
        );
    }

    #[test]
    fn test_ml30_mastering_target_statement_records_genre() {
        let code = r"
            bpm: 132
            mastering: #deep_house
            k = Drum(#kick)
            #drop 2bars { k [X _ X _] }
        ";
        let res = compile(code);
        let graph = res.graph.expect("compiled graph");
        assert_eq!(graph.mastering_target(), Some("deep_house"));
    }

    /// `mastering:` genre aliases resolve through the shared `DeliveryTarget` synonym table, and
    /// an explicit `master = MasterBus(preset: ...)` keeps its own character preset while the
    /// directive still records the analysis gate target.
    #[test]
    fn mastering_genre_alias_sets_gate_target_without_overriding_explicit_master_preset() {
        const TRANSPARENT_PRESET: f64 = 5.0;
        const WARM_PRESET: f64 = 2.0;
        let code = r"
            bpm: 84
            mastering: #vaporwave
            k = Drum(#kick)
            master = MasterBus(preset: #transparent)
            #drop 2bars { k [X _ X _] }
        ";
        let res = compile(code);
        assert!(
            res.diagnostics.iter().all(|d| d.severity != "error"),
            "{:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("compiled graph");
        assert_eq!(graph.mastering_target(), Some("lofi"));
        let master = graph
            .nodes
            .get(crate::types::constants::NODE_MASTER)
            .expect("master node");
        assert_eq!(
            master
                .params
                .get("preset")
                .and_then(serde_json::Value::as_f64),
            Some(TRANSPARENT_PRESET),
            "explicit MasterBus preset must not be overridden by `mastering:`: {:?}",
            master.params
        );

        let implied = compile(
            r"
            bpm: 84
            mastering: #vaporwave
            k = Drum(#kick)
            #drop 2bars { k [X _ X _] }
        ",
        )
        .graph
        .expect("compiled graph");
        assert_eq!(
            implied
                .nodes
                .get(crate::types::constants::NODE_MASTER)
                .and_then(|n| n.params.get("preset"))
                .and_then(serde_json::Value::as_f64),
            Some(WARM_PRESET),
            "without an explicit master the lo-fi family implies the warm character preset"
        );
    }

    #[test]
    fn test_ml31_hold_bar_repetition_and_every_at_subwindow() {
        let code = r"
            bpm: 132
            b_bar = [F1:4 _:4 F1:4 _:4]
            b_two = b_bar * 2
            c_two = [<F3 Ab3 C4>@0.80:2bars] * 4
            s_hold = [Ab4@0.70:4]
            sub = PolySynth()
            ch = PolySynth()
            sn = Drum(#snare)
            #drop 8bars {
                sub b_two
                ch c_two
                ch s_hold
                sn [_:4 x:4 _:4 x:4]
                every(4bars, at: 3bars) {
                    sn [x:4 x:4 x:4 x:4]
                }
            }
        ";
        let res = compile(code);
        assert!(
            res.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("compiled graph");
        let sub_notes = graph
            .events
            .iter()
            .filter(|e| e.target_id == "sub" && e.event_type == "note_on")
            .count();
        assert_eq!(sub_notes, 16);
        let sn_notes = graph
            .events
            .iter()
            .filter(|e| e.target_id == "sn" && e.event_type == "note_on")
            .count();
        assert_eq!(sn_notes, 20);
    }
}
