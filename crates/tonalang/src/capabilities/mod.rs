//! Structured host capability requirements derived from a [`CompileResult`].
//!
//! Single Source of Truth used by `tona-render` (`--capabilities`, `--strict`), Native FFI, and
//! `tona-studio-wasm` so every host can render one clear preflight banner (downloadable neural
//! vocal models, native `VST3`/`CLAP`/`AU` plugins, external hardware I/O, GPU video) without
//! re-parsing `.tona` source code.

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

pub mod frozen_tracks;

#[cfg(feature = "std")]
pub use frozen_tracks::FrozenTrackScope;
pub use frozen_tracks::{
    MISSING_POLICY_ERROR, MISSING_POLICY_IGNORE, MISSING_POLICY_REPLACE,
    MISSING_POLICY_VALUES_HINT, MissingPolicy,
};

use crate::{
    types::{
        CompileResult, CompiledGraph, Diagnostic, DiagnosticCode,
        constants::{MODULE_CLAP, MODULE_VST3, PARAM_PLUGIN_PATH, SEVERITY_WARNING},
    },
    workspace::{TONA_ENGINE_VERSION, TONA_VOCAL_DSP_PROFILE_VERSION},
};

/// External hardware or IPC signal output kind declared in a composition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalIoKind {
    OscOut,
    DmxOut,
    MidiOut,
    CvOut,
    Shm,
    NetDsp,
}

impl ExternalIoKind {
    /// Human-readable canonical Tona name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OscOut => "OscOut",
            Self::DmxOut => "DmxOut",
            Self::MidiOut => "MidiOut",
            Self::CvOut => "CvOut",
            Self::Shm => "Shm",
            Self::NetDsp => "NetDsp",
        }
    }

    /// Parses a canonical or alias engine module name into an [`ExternalIoKind`].
    #[must_use]
    pub fn from_module_type(module_type: &str) -> Option<Self> {
        let lower = module_type.trim().to_ascii_lowercase();
        match lower.as_str() {
            "oscout" | "osc_out" | "osc" => Some(Self::OscOut),
            "dmxout" | "dmx_out" | "dmx" => Some(Self::DmxOut),
            "midiout" | "midi_out" | "midioutput" => Some(Self::MidiOut),
            "cvout" | "cv_out" | "cvgate" => Some(Self::CvOut),
            "shm" | "shmout" | "shm_out" => Some(Self::Shm),
            "net_dsp" | "netdsp" => Some(Self::NetDsp),
            _ => None,
        }
    }
}

/// Neural vocal model dependency discovered in a compiled script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredVocalModel {
    /// Canonical downloadable model package ID (`pocket_tts` or `techsinger_svs`).
    pub kind_id: String,
    /// Primary `Voice(model: ...)` tag requested by the script (e.g. `#pocket_tts`).
    pub requested_tag: String,
    /// Active engine tag used for rendering (differs when explicit `fallback:` activated).
    pub active_tag: String,
    /// `true` when the primary model was missing and an author-approved `fallback:` was used.
    pub using_fallback: bool,
    /// `true` when the primary model is installed or registered in memory on this host.
    pub installed: bool,
    /// Approximate download size in bytes.
    pub approx_bytes: u64,
    /// Configured Hugging Face `<owner>/<repo>` identifier, if any.
    pub repo_id: Option<String>,
    /// Pinned revision (commit SHA for built-in default models, or configured branch/SHA).
    pub revision: String,
}

/// External native audio plugin (`Vst3` / `Clap` / `AudioUnit`) declared in a script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredPlugin {
    /// Graph node identifier.
    pub node_id: String,
    /// Canonical engine module type (`Vst3` or `Clap`).
    pub module_type: String,
    /// Declared plugin path or identifier string.
    pub path: String,
    /// `true` when this plugin reference is an embedded in-process `TonaRack` patch.
    pub is_embedded_tonarack: bool,
    /// `true` when the plugin resolved without a `HostCapabilityUnavailable` (`W011`) warning.
    pub available: bool,
}

/// External hardware or IPC output sink referenced by a script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredExternalIo {
    /// Graph node identifier.
    pub node_id: String,
    /// Output sink kind.
    pub kind: ExternalIoKind,
}

/// Complete capability preflight summary for a compiled Tona composition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredCapabilities {
    /// Running `tonalang` engine version.
    pub engine_version: String,
    /// Running built-in vocal DSP profile version.
    pub dsp_profile_version: String,
    /// Optional neural vocal model packages referenced by `Voice(model: ...)`.
    pub vocal_models: Vec<RequiredVocalModel>,
    /// External native plugins referenced by `Vst3(...)` / `Clap(...)` / `AudioUnit(...)`.
    pub plugins: Vec<RequiredPlugin>,
    /// External hardware / IPC outputs (`OscOut`, `DmxOut`, `MidiOut`, `CvOut`, etc.).
    pub external_io: Vec<RequiredExternalIo>,
    /// `true` when the script declares at least one `VideoOut` track.
    pub uses_video: bool,
    /// Count of primary neural vocal models not currently installed on this host.
    pub missing_model_count: usize,
    /// Count of native plugins unavailable on this host.
    pub unavailable_plugin_count: usize,
    /// Count of `Voice(...)` tracks currently running on an explicit `fallback:` model.
    pub fallback_voice_count: usize,
}

impl RequiredCapabilities {
    /// Returns `true` when the composition runs identically offline across desktop, mobile, and
    /// browser with zero downloads, native plugins, or external hardware sinks.
    #[must_use]
    pub fn is_fully_portable_offline(&self) -> bool {
        self.vocal_models.is_empty()
            && self.plugins.iter().all(|p| p.is_embedded_tonarack)
            && self.external_io.is_empty()
    }

    /// Returns `true` when `--strict` mode should fail compilation (any missing neural model,
    /// unavailable plugin, fallback-substituted voice, or external I/O sink when `external_io_enabled`
    /// is `false`).
    #[must_use]
    pub const fn has_strict_violations_with_io(&self, external_io_enabled: bool) -> bool {
        self.missing_model_count > 0
            || self.unavailable_plugin_count > 0
            || self.fallback_voice_count > 0
            || (!external_io_enabled && !self.external_io.is_empty())
    }

    /// Returns `true` when `--strict` mode should fail compilation assuming external I/O is disabled
    /// (default offline render / CI behavior).
    #[must_use]
    pub const fn has_strict_violations(&self) -> bool {
        self.has_strict_violations_with_io(false)
    }

    /// Returns deduplicated downloadable vocal model kinds required by this composition whose
    /// primary checkpoint is not yet installed (covers both `ModelNotInstalled` errors and tracks
    /// running on an explicit `Voice(fallback:)`).
    #[cfg(feature = "std")]
    #[must_use]
    pub fn missing_vocal_model_kinds(&self) -> Vec<crate::vocal_models::VocalModelKind> {
        let mut out = Vec::new();
        for req in &self.vocal_models {
            if req.installed {
                continue;
            }
            match crate::vocal_models::VocalModelKind::parse_id(&req.kind_id) {
                Ok(kind) => {
                    if !out.contains(&kind) {
                        out.push(kind);
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        kind_id = %req.kind_id,
                        error = %err,
                        "Ignoring unrecognized vocal model kind_id in RequiredCapabilities"
                    );
                }
            }
        }
        out
    }

    /// Formats concise, human-readable preflight lines for CLI output.
    #[must_use]
    pub fn format_summary_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(format!(
            "Engine: {} (vocal DSP: {})",
            self.engine_version, self.dsp_profile_version
        ));
        if self.is_fully_portable_offline() && !self.uses_video {
            lines.push(String::from(
                "Portability: 100% self-contained DSP (works offline on desktop, mobile, web, and MCU)",
            ));
            return lines;
        }
        if self.vocal_models.is_empty() {
            lines.push(String::from("Vocal models: built-in #formant only (0 B)"));
        } else {
            for m in &self.vocal_models {
                let state = if m.installed {
                    String::from("installed")
                } else if m.using_fallback {
                    format!("missing -> explicit fallback {}", m.active_tag)
                } else {
                    #[cfg(target_arch = "wasm32")]
                    let missing_hint = "MISSING (cache in browser OPFS or add fallback: #formant)";
                    #[cfg(not(target_arch = "wasm32"))]
                    let missing_hint = "MISSING (pass --pull-models)";
                    String::from(missing_hint)
                };
                let repo = m.repo_id.as_deref().unwrap_or("<unset repo>");
                lines.push(format!(
                    "Vocal model: {} ({}) [{}] repo={}@{}",
                    m.kind_id, m.requested_tag, state, repo, m.revision
                ));
            }
        }
        for p in &self.plugins {
            let state = if p.is_embedded_tonarack {
                "embedded in-process"
            } else if p.available {
                "available"
            } else {
                "UNAVAILABLE (pass --missing=ignore|replace or --freeze)"
            };
            lines.push(format!(
                "Plugin: {} '{}' [{}]",
                p.module_type, p.path, state
            ));
        }
        for io in &self.external_io {
            lines.push(format!(
                "External I/O: {} ({})",
                io.kind.as_str(),
                io.node_id
            ));
        }
        if self.uses_video {
            lines.push(String::from("Video: VideoOut track declared"));
        }
        lines
    }
}

/// Returns `true` when `diags` contains any [`DiagnosticCode::HostCapabilityUnavailable`] warning.
#[must_use]
pub fn has_host_capability_warnings(diags: &[Diagnostic]) -> bool {
    diags.iter().any(|d| {
        d.severity == SEVERITY_WARNING && d.code == Some(DiagnosticCode::HostCapabilityUnavailable)
    })
}

#[cfg(feature = "std")]
use crate::vocal_models::{
    MODEL_ID_POCKET_TTS as CAP_MODEL_ID_POCKET_TTS,
    MODEL_ID_TECHSINGER_SVS as CAP_MODEL_ID_TECHSINGER_SVS,
};
#[cfg(not(feature = "std"))]
const CAP_MODEL_ID_POCKET_TTS: &str = "pocket_tts";
#[cfg(not(feature = "std"))]
const CAP_MODEL_ID_TECHSINGER_SVS: &str = "techsinger_svs";
const DEFAULT_CAP_REVISION: &str = "main";

#[cfg(feature = "std")]
#[must_use]
fn flm_prefers_svs_kind() -> bool {
    match std::env::var(audio_engine::dsp::vocal_synth::ENV_FLM_VOICE_MODEL) {
        Ok(vm) if !vm.trim().is_empty() => {
            match audio_engine::dsp::vocal_synth::VoiceSynthModel::from_name(&vm) {
                audio_engine::dsp::vocal_synth::VoiceSynthModel::FerrisLmRvq => return true,
                audio_engine::dsp::vocal_synth::VoiceSynthModel::PocketTts => return false,
                _ => {}
            }
        }
        Ok(_) | Err(std::env::VarError::NotPresent) => {}
        Err(err) => {
            tracing::debug!(error = %err, "Ignoring non-UTF-8 FLM_VOICE_MODEL");
        }
    }
    audio_engine::dsp::vocal_synth::is_ferrislm_rvq_available()
}

#[cfg(not(feature = "std"))]
#[must_use]
const fn flm_prefers_svs_kind() -> bool {
    false
}

/// Maps a `Voice(model: ...)` selector tag to its downloadable model package ID and canonical tag.
#[must_use]
pub fn classify_voice_tag(raw_tag: &str) -> Option<(&'static str, String)> {
    let clean = raw_tag.trim().trim_start_matches('#').to_ascii_lowercase();
    match clean.as_str() {
        "pocket_tts" | "pocket-tts" | "pockettts" => {
            Some((CAP_MODEL_ID_POCKET_TTS, String::from("#pocket_tts")))
        }
        "flm" => {
            let kind_id = if flm_prefers_svs_kind() {
                CAP_MODEL_ID_TECHSINGER_SVS
            } else {
                CAP_MODEL_ID_POCKET_TTS
            };
            Some((kind_id, String::from("#flm")))
        }
        "flm_rvq" | "flm-rvq" | "edge0" | "svs" | "techsinger" | "rvq" => {
            Some((CAP_MODEL_ID_TECHSINGER_SVS, format!("#{clean}")))
        }
        _ => None,
    }
}

fn plugin_warned_in_diagnostics(path: &str, diags: &[Diagnostic]) -> bool {
    diags.iter().any(|d| {
        d.code == Some(DiagnosticCode::HostCapabilityUnavailable)
            && (d.message.contains("server sandbox")
                || (!path.is_empty() && d.message.contains(path)))
    })
}

#[cfg(feature = "std")]
fn model_metadata_for_id(kind_id: &str) -> (bool, u64, Option<String>, String) {
    match crate::vocal_models::VocalModelKind::parse_id(kind_id) {
        Ok(kind) => {
            let spec = crate::vocal_models::vocal_model_spec(kind);
            let status = crate::vocal_models::vocal_model_status(kind);
            (
                status.installed,
                spec.approx_bytes,
                spec.repo_id,
                spec.revision,
            )
        }
        Err(err) => {
            tracing::warn!(
                kind_id,
                error = %err,
                "Unknown vocal model id while building RequiredCapabilities"
            );
            (false, 0, None, String::from(DEFAULT_CAP_REVISION))
        }
    }
}

#[cfg(not(feature = "std"))]
fn model_metadata_for_id(_kind_id: &str) -> (bool, u64, Option<String>, String) {
    (false, 0, None, String::from(DEFAULT_CAP_REVISION))
}

fn collect_graph_capabilities(
    graph: &CompiledGraph,
    diags: &[Diagnostic],
    seen_models: &mut BTreeSet<(String, String)>,
    out: &mut RequiredCapabilities,
) {
    let mut node_ids: Vec<&String> = graph.nodes.keys().collect();
    node_ids.sort();
    for node_id in node_ids {
        let Some(node) = graph.nodes.get(node_id) else {
            continue;
        };
        let mod_type = node.module_type.as_str();
        if mod_type.eq_ignore_ascii_case("VideoOut") || mod_type.eq_ignore_ascii_case("video_out") {
            out.uses_video = true;
        }
        if let Some(io_kind) = ExternalIoKind::from_module_type(mod_type) {
            out.external_io.push(RequiredExternalIo {
                node_id: node_id.clone(),
                kind: io_kind,
            });
        }
        if mod_type == MODULE_VST3 || mod_type == MODULE_CLAP {
            let path = node
                .params
                .get(PARAM_PLUGIN_PATH)
                .or_else(|| node.params.get("path"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim();
            let is_embedded = tona_studio_protocol::params::is_tonarack_plugin_reference(path);
            let available = is_embedded || !plugin_warned_in_diagnostics(path, diags);
            if !available {
                out.unavailable_plugin_count += 1;
            }
            out.plugins.push(RequiredPlugin {
                node_id: node_id.clone(),
                module_type: String::from(mod_type),
                path: String::from(path),
                is_embedded_tonarack: is_embedded,
                available,
            });
        }

        let active_raw = node
            .params
            .get("voice_model")
            .and_then(serde_json::Value::as_str);
        let requested_raw = node
            .params
            .get("voice_requested_model")
            .and_then(serde_json::Value::as_str)
            .or(active_raw);
        if let Some(req) = requested_raw
            && let Some((kind_id, req_tag)) = classify_voice_tag(req)
        {
            let active_tag = active_raw.map_or_else(
                || req_tag.clone(),
                |a| format!("#{}", a.trim().trim_start_matches('#')),
            );
            let using_fallback = node.params.contains_key("voice_requested_model");
            if using_fallback {
                out.fallback_voice_count += 1;
            }
            let dedup_key = (String::from(kind_id), req_tag.clone());
            if seen_models.insert(dedup_key) {
                let (installed_flag, approx_bytes, repo_id, revision) =
                    model_metadata_for_id(kind_id);
                let installed = installed_flag && !using_fallback;
                if !installed {
                    out.missing_model_count += 1;
                }
                out.vocal_models.push(RequiredVocalModel {
                    kind_id: String::from(kind_id),
                    requested_tag: req_tag,
                    active_tag,
                    using_fallback,
                    installed,
                    approx_bytes,
                    repo_id,
                    revision,
                });
            }
        }
    }
}

/// Computes [`RequiredCapabilities`] from a [`CompileResult`].
#[must_use]
pub fn extract_required_capabilities(result: &CompileResult) -> RequiredCapabilities {
    let mut out = RequiredCapabilities {
        engine_version: String::from(TONA_ENGINE_VERSION),
        dsp_profile_version: String::from(TONA_VOCAL_DSP_PROFILE_VERSION),
        vocal_models: Vec::new(),
        plugins: Vec::new(),
        external_io: Vec::new(),
        uses_video: false,
        missing_model_count: 0,
        unavailable_plugin_count: 0,
        fallback_voice_count: 0,
    };
    let mut seen_models: BTreeSet<(String, String)> = BTreeSet::new();

    if let Some(ref graph) = result.graph {
        collect_graph_capabilities(graph, &result.diagnostics, &mut seen_models, &mut out);
    }

    // Also inspect diagnostics in case graph production aborted early on missing capabilities.
    let mut seen_plugins: BTreeSet<String> = out.plugins.iter().map(|p| p.path.clone()).collect();
    for diag in &result.diagnostics {
        if diag.code == Some(DiagnosticCode::HostCapabilityUnavailable)
            && result.graph.is_none()
            && let Some(path) = extract_missing_plugin_path_from_message(&diag.message)
            && seen_plugins.insert(path.clone())
        {
            let module_type = if path.to_ascii_lowercase().ends_with(".clap") {
                String::from(MODULE_CLAP)
            } else {
                String::from(MODULE_VST3)
            };
            out.unavailable_plugin_count += 1;
            out.plugins.push(RequiredPlugin {
                node_id: format!("line_{}", diag.line),
                module_type,
                path,
                is_embedded_tonarack: false,
                available: false,
            });
        }
        if diag.code != Some(DiagnosticCode::ModelNotInstalled) {
            continue;
        }
        let (kind_id, req_tag) =
            if diag.message.contains("#flm_rvq") || diag.message.contains("#edge0") {
                (CAP_MODEL_ID_TECHSINGER_SVS, String::from("#flm_rvq"))
            } else if diag.message.contains("#pocket_tts") {
                (CAP_MODEL_ID_POCKET_TTS, String::from("#pocket_tts"))
            } else if flm_prefers_svs_kind() {
                (CAP_MODEL_ID_TECHSINGER_SVS, String::from("#flm"))
            } else {
                (CAP_MODEL_ID_POCKET_TTS, String::from("#flm"))
            };
        let key = (String::from(kind_id), req_tag.clone());
        if seen_models.insert(key) {
            let (_installed, approx_bytes, repo_id, revision) = model_metadata_for_id(kind_id);
            out.missing_model_count += 1;
            out.vocal_models.push(RequiredVocalModel {
                kind_id: String::from(kind_id),
                requested_tag: req_tag.clone(),
                active_tag: req_tag,
                using_fallback: false,
                installed: false,
                approx_bytes,
                repo_id,
                revision,
            });
        }
    }

    out
}

fn extract_missing_plugin_path_from_message(message: &str) -> Option<String> {
    if let Some(rest) = message.split("Plugin binary not found at path '").nth(1)
        && let Some(end) = rest.find('\'')
    {
        return Some(String::from(&rest[..end]));
    }
    if let Some(rest) = message.split("Native plugin '").nth(1)
        && let Some(end) = rest.find('\'')
    {
        return Some(String::from(&rest[..end]));
    }
    if message.contains("server sandbox") {
        return Some(String::from("<sandboxed-plugin>"));
    }
    None
}

impl CompileResult {
    /// Derives the structured [`RequiredCapabilities`] summary for this compilation result.
    #[must_use]
    pub fn required_capabilities(&self) -> RequiredCapabilities {
        extract_required_capabilities(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile, evaluator::routing_graph::check_headless_plugin_warning};

    #[test]
    fn pure_formant_script_is_fully_portable_offline() {
        let res = compile(
            r#"
bpm: 120
vox = Voice(voice: #nova, model: #formant)
#intro 1bar {
    vox [C4 _ E4 _] "la la"
}
"#,
        );
        let caps = res.required_capabilities();
        assert!(caps.is_fully_portable_offline());
        assert!(!caps.has_strict_violations());
        assert_eq!(caps.vocal_models.len(), 0);
        assert_eq!(caps.plugins.len(), 0);
        assert_eq!(caps.external_io.len(), 0);
    }

    #[test]
    fn explicit_voice_fallback_emits_warning_and_records_requested_model() {
        let res = compile(
            r#"
bpm: 120
vox = Voice(voice: #fable, model: #flm_rvq, fallback: #formant)
#intro 1bar {
    vox [D3 _ F3 _] "la la"
}
"#,
        );
        assert!(
            res.diagnostics
                .iter()
                .all(|d| d.severity != crate::types::constants::SEVERITY_ERROR),
            "explicit fallback to installed #formant should compile without error: {:?}",
            res.diagnostics
        );
        if !audio_engine::dsp::vocal_synth::is_ferrislm_rvq_available() {
            assert!(
                has_host_capability_warnings(&res.diagnostics),
                "expected HostCapabilityUnavailable warning, got: {:?}",
                res.diagnostics
            );
            let caps = res.required_capabilities();
            assert_eq!(caps.fallback_voice_count, 1);
            assert!(caps.has_strict_violations());
            assert_eq!(caps.vocal_models.len(), 1);
            assert_eq!(caps.vocal_models[0].kind_id, "techsinger_svs");
            assert!(caps.vocal_models[0].using_fallback);
            assert_eq!(caps.vocal_models[0].active_tag, "#formant");
        }
    }

    #[test]
    fn headless_plugin_warning_flags_native_vst_but_allows_embedded_tonarack() {
        assert!(check_headless_plugin_warning("TonaRack.clap", 1, 1).is_none());
        assert!(check_headless_plugin_warning("/opt/plugins/TonaRack.vst3", 1, 1).is_none());
        let diag = check_headless_plugin_warning("ExternalSynth.vst3", 4, 7)
            .expect("non-TonaRack plugin must fail in headless/WASM runtime by default");
        assert_eq!(diag.code, Some(DiagnosticCode::HostCapabilityUnavailable));
        assert_eq!(diag.severity, crate::types::constants::SEVERITY_ERROR);
        assert!(diag.message.starts_with("HostCapabilityUnavailable:"));
    }

    #[test]
    fn missing_vst3_errors_by_default_and_warns_under_ignore_or_replace() {
        let src = r#"
bpm: 120
lead = Vst3("/nonexistent/path/DoesNotExist.vst3")
#intro 1bar {
    lead [C4 _ _ _]
}
"#;
        let err_res = compile(src);
        assert!(
            err_res.graph.is_none(),
            "default policy must reject missing plugin"
        );
        assert!(
            err_res.diagnostics.iter().any(|d| {
                d.severity == crate::types::constants::SEVERITY_ERROR
                    && d.code == Some(DiagnosticCode::HostCapabilityUnavailable)
            }),
            "expected HostCapabilityUnavailable error on missing VST3: {:?}",
            err_res.diagnostics
        );
        let err_caps = err_res.required_capabilities();
        assert_eq!(err_caps.unavailable_plugin_count, 1);
        assert!(err_caps.has_strict_violations());
        assert!(!err_caps.is_fully_portable_offline());

        for policy in [MissingPolicy::Ignore, MissingPolicy::Replace] {
            let res = crate::compile_with_missing_policy(src, policy);
            assert!(
                res.graph.is_some(),
                "expected graph under --missing={policy}"
            );
            assert!(
                has_host_capability_warnings(&res.diagnostics),
                "expected W011 warning under --missing={policy}: {:?}",
                res.diagnostics
            );
            let caps = res.required_capabilities();
            assert_eq!(caps.unavailable_plugin_count, 1);
            assert!(caps.has_strict_violations());
        }
    }

    #[test]
    fn headless_external_io_warning_flags_device_sinks_and_ignores_dsp() {
        use crate::evaluator::routing_graph::check_headless_external_io_warning;

        for sink in [
            "OscOut",
            "DmxOut",
            "MidiOutput",
            "CvOut",
            "ShmOut",
            "NetDsp",
        ] {
            let diag = check_headless_external_io_warning(sink, 2, 3)
                .unwrap_or_else(|| panic!("expected warning for {sink}"));
            assert_eq!(diag.code, Some(DiagnosticCode::HostCapabilityUnavailable));
            assert!(
                diag.message.starts_with("W011:"),
                "expected W011: prefix, got: {}",
                diag.message
            );
            assert!(
                diag.help
                    .as_deref()
                    .is_some_and(|h| h.contains("--enable-external-io")),
                "expected actionable help, got: {:?}",
                diag.help
            );
        }
        assert!(check_headless_external_io_warning("PolySynth", 1, 1).is_none());
    }

    #[test]
    fn both_missing_voice_models_report_fallback_and_removed_engine_alias_errors() {
        if !audio_engine::dsp::vocal_synth::is_ferrislm_rvq_available()
            && !audio_engine::dsp::vocal_synth::is_ferrislm_pocket_tts_available()
        {
            let res = compile("bpm: 120\nvox = Voice(model: #flm_rvq, fallback: #pocket_tts)\n");
            let diag = res
                .diagnostics
                .iter()
                .find(|d| d.code == Some(DiagnosticCode::ModelNotInstalled))
                .expect("expected ModelNotInstalled when both primary and fallback are absent");
            assert!(
                diag.message.contains("#flm_rvq") && diag.message.contains("fallback: #pocket_tts"),
                "expected both primary and fallback models in message: {}",
                diag.message
            );
            assert!(
                diag.help.as_deref() != Some("ModelNotInstalled"),
                "expected actionable remediation help, got: {:?}",
                diag.help
            );
        }

        let legacy = compile("bpm: 120\nvox = Voice(engine: #formant)\n");
        assert!(
            legacy
                .diagnostics
                .iter()
                .any(|d| d.code == Some(DiagnosticCode::RemovedSpelling)),
            "expected RemovedSpelling for engine: alias, got: {:?}",
            legacy.diagnostics
        );
    }

    #[cfg(feature = "std")]
    #[test]
    fn inline_external_io_pipe_sets_strict_violation_and_emits_w011_in_sandbox() {
        let res = audio_engine::modules::plugin_host_common::with_plugin_daemon_sandbox(|| {
            compile(
                "bpm: 120\nkick = Drum(#kick)\nkick -> OscOut(target: \"127.0.0.1:9000\", path: \"/k\")\n",
            )
        });
        assert!(
            res.diagnostics.iter().any(|d| {
                d.code == Some(DiagnosticCode::HostCapabilityUnavailable)
                    && d.message.starts_with("W011:")
            }),
            "expected inline OscOut W011 warning in sandbox, got: {:?}",
            res.diagnostics
        );
        let caps = res.required_capabilities();
        assert_eq!(caps.external_io.len(), 1);
        assert!(caps.has_strict_violations_with_io(false));
        assert!(!caps.has_strict_violations_with_io(true));
    }

    #[test]
    fn voice_clone_override_honors_explicit_fallback_and_reports_missing_kind() {
        let res = compile(
            r#"
bpm: 120
base = Voice(voice: #fable, model: #formant)
alt = base(model: #flm_rvq, fallback: #formant)
#intro 1bar {
    alt [D3 _ F3 _] "la la"
}
"#,
        );
        assert!(
            res.diagnostics
                .iter()
                .all(|d| d.severity != crate::types::constants::SEVERITY_ERROR),
            "cloned Voice with explicit fallback must compile without error: {:?}",
            res.diagnostics
        );
        if !audio_engine::dsp::vocal_synth::is_ferrislm_rvq_available() {
            let caps = res.required_capabilities();
            assert_eq!(caps.fallback_voice_count, 1);
            #[cfg(feature = "std")]
            assert_eq!(
                caps.missing_vocal_model_kinds(),
                vec![crate::vocal_models::VocalModelKind::TechSingerSvs]
            );
        }
    }
}
