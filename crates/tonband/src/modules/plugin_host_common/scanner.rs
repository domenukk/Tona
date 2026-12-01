//! Isolated out-of-process plugin scanner.
//!
//! Invokes `<host_binary> --scan --format <fmt> <plugin_path>` inside a
//! disposable child subprocess with a hard wall-clock timeout and bounded
//! `stdout`/`stderr` capture threads (preventing pipe-buffer deadlocks on
//! large parameter catalogs). A crashing or hung third-party plugin binary can
//! never bring down the DAW process.

use core::{fmt, time::Duration};
use std::{
    io::Read,
    path::Path,
    process::{Child, Command, Stdio},
    thread::{self, JoinHandle},
    time::Instant,
};

use serde::{Deserialize, Serialize};

use super::{PluginParamDescriptor, is_plugin_daemon_sandbox_active, protocol::PluginFormat};

/// Default hard timeout for scanning a single plugin binary out-of-process.
pub const DEFAULT_PLUGIN_SCAN_TIMEOUT: Duration = Duration::from_secs(15);

/// Poll interval while awaiting completion of the scanner subprocess.
const SCAN_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Maximum bytes read from scanner `stdout` or `stderr` (`16 MiB` safety cap).
const MAX_SCAN_STREAM_BYTES: u64 = 16 * 1024 * 1024;

/// CLI flag invoking plugin metadata scan mode on the host daemon binary.
pub const CLI_ARG_SCAN: &str = "--scan";

/// CLI flag selecting the plugin format during out-of-process scanning.
pub const CLI_ARG_SCAN_FORMAT: &str = "--format";

/// Windows process creation flag suppressing console windows for background scanner runs.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Typed parameter descriptor emitted by an out-of-process plugin scan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScannedParamInfo {
    /// Plugin parameter identifier.
    pub id: u32,
    /// Human-readable parameter display name.
    pub name: String,
    /// Optional parameter module / group hierarchy (e.g. `"Filter/Osc"`).
    #[serde(default)]
    pub module: String,
    /// Minimum parameter value.
    pub min: f64,
    /// Maximum parameter value.
    pub max: f64,
    /// Default parameter value.
    pub default_value: f64,
    /// Discrete step count (`0` for continuous parameters).
    #[serde(default)]
    pub step_count: u32,
    /// Whether the parameter supports host automation.
    #[serde(default)]
    pub automatable: bool,
}

impl ScannedParamInfo {
    /// Converts this scanned parameter into a runtime [`PluginParamDescriptor`].
    #[must_use]
    pub fn to_descriptor(&self) -> PluginParamDescriptor {
        PluginParamDescriptor::new(
            self.id,
            self.name.clone(),
            self.min,
            self.max,
            self.default_value,
        )
    }
}

/// Structured error or warning diagnostic emitted by an out-of-process plugin scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginScanDiagnostic {
    /// Human-readable diagnostic message.
    pub message: String,
    /// Optional plugin identifier or URI associated with the diagnostic.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Optional plugin display name associated with the diagnostic.
    #[serde(default)]
    pub plugin_name: Option<String>,
    /// Optional plugin bundle path or URI associated with the diagnostic.
    #[serde(default)]
    pub bundle_path: Option<String>,
}

/// Strongly typed metadata returned by [`scan_plugin_out_of_process`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScannedPluginMetadata {
    /// Plugin format (`clap`, `vst3`, `au`, `lv2`).
    pub format: PluginFormat,
    /// Format-specific unique plugin identifier / class ID / URI.
    #[serde(default)]
    pub id: String,
    /// Human-readable plugin display name.
    pub name: String,
    /// Plugin vendor / manufacturer name.
    #[serde(default)]
    pub vendor: String,
    /// Plugin version string.
    #[serde(default)]
    pub version: String,
    /// Plugin category (e.g. `"Instrument|Synth"`, `"Fx|Reverb"`).
    #[serde(default)]
    pub category: String,
    /// Resolved plugin binary or bundle path.
    pub path: String,
    /// Main + sidechain audio input channel count.
    #[serde(default)]
    pub audio_inputs: usize,
    /// Main + auxiliary audio output channel count.
    #[serde(default)]
    pub audio_outputs: usize,
    /// Number of auxiliary output buses exposed by the plugin.
    #[serde(default)]
    pub aux_out_buses: usize,
    /// Number of sidechain input channels exposed by the plugin.
    #[serde(default)]
    pub sidechain_inputs: usize,
    /// Whether the plugin accepts MIDI / MPE input.
    #[serde(default)]
    pub has_midi_input: bool,
    /// Whether the plugin emits MIDI / MPE output.
    #[serde(default)]
    pub has_midi_output: bool,
    /// Whether the plugin provides a native editor GUI.
    #[serde(default)]
    pub has_gui: bool,
    /// Reported processing latency in samples at default sample rate.
    #[serde(default)]
    pub latency_samples: u32,
    /// Enumerated plugin parameters.
    #[serde(default)]
    pub parameters: Vec<ScannedParamInfo>,
    /// Structured non-fatal scan errors reported by the host scanner.
    #[serde(default)]
    pub errors: Vec<PluginScanDiagnostic>,
    /// Structured warnings reported by the host scanner.
    #[serde(default)]
    pub warnings: Vec<PluginScanDiagnostic>,
}

/// Wire JSON envelope wrapping scanned metadata alongside top-level diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginScanEnvelope {
    /// Scanned plugin metadata payload.
    pub data: ScannedPluginMetadata,
    /// Top-level scanner errors merged into [`ScannedPluginMetadata::errors`].
    #[serde(default)]
    pub errors: Vec<PluginScanDiagnostic>,
    /// Top-level scanner warnings merged into [`ScannedPluginMetadata::warnings`].
    #[serde(default)]
    pub warnings: Vec<PluginScanDiagnostic>,
}

/// Accepts either an envelope (`{ data, errors, warnings }`) or direct metadata JSON.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum PluginScanWirePayload {
    Envelope(PluginScanEnvelope),
    Direct(ScannedPluginMetadata),
}

/// Errors returned by [`scan_plugin_out_of_process`].
#[derive(Debug)]
pub enum PluginScanError {
    /// Thread-local server plugin daemon sandbox refused spawning.
    SandboxBlocked,
    /// Spawning the host scanner binary failed.
    SpawnFailed(std::io::Error),
    /// Scanner subprocess exceeded `timeout` and was forcibly killed & reaped.
    TimedOut {
        /// Hard timeout duration that elapsed.
        timeout: Duration,
    },
    /// Scanner subprocess exited with a non-zero status or signal.
    ProcessFailed {
        /// Process exit code (`None` if killed by a signal, e.g. `SIGSEGV`).
        exit_code: Option<i32>,
        /// Captured `stderr` output from the scanner process.
        stderr: String,
    },
    /// Failed while waiting on child process or reading its pipes.
    IoFailed(std::io::Error),
    /// Scanner exited cleanly (`0`) but `stdout` was not valid typed scan JSON.
    InvalidJson {
        /// Serde JSON parse diagnostic.
        message: String,
        /// Captured `stdout` snippet.
        raw_stdout: String,
    },
}

impl fmt::Display for PluginScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SandboxBlocked => f.write_str("plugin scanning blocked by active sandbox"),
            Self::SpawnFailed(err) => write!(f, "failed to spawn plugin scanner: {err}"),
            Self::TimedOut { timeout } => {
                write!(f, "plugin scanner timed out after {timeout:?}")
            }
            Self::ProcessFailed { exit_code, stderr } => write!(
                f,
                "plugin scanner failed (exit_code={exit_code:?}): {stderr}"
            ),
            Self::IoFailed(err) => write!(f, "plugin scanner I/O error: {err}"),
            Self::InvalidJson { message, .. } => {
                write!(f, "plugin scanner returned invalid JSON: {message}")
            }
        }
    }
}

impl std::error::Error for PluginScanError {}

/// Scans `plugin_path` in an isolated subprocess:
/// `<host_binary> --scan --format <format> <plugin_path>`.
///
/// Captures `stdout` and `stderr` concurrently on bounded reader threads to
/// prevent pipe deadlocks and enforces a hard `timeout`, killing and reaping
/// any hung scanner subprocess deterministically.
///
/// # Errors
///
/// Returns [`PluginScanError`] on sandbox refusal, spawn failure, timeout,
/// non-zero exit / crash, I/O error, or malformed JSON output.
pub fn scan_plugin_out_of_process(
    host_binary: &Path,
    format: PluginFormat,
    plugin_path: &Path,
    timeout: Duration,
) -> Result<ScannedPluginMetadata, PluginScanError> {
    if is_plugin_daemon_sandbox_active() {
        return Err(PluginScanError::SandboxBlocked);
    }

    let mut cmd = Command::new(host_binary);
    cmd.arg(CLI_ARG_SCAN)
        .arg(CLI_ARG_SCAN_FORMAT)
        .arg(format.as_cli_str())
        .arg(plugin_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(PluginScanError::SpawnFailed)?;
    let stdout_handle = child.stdout.take().map(spawn_bounded_reader);
    let stderr_handle = child.stderr.take().map(spawn_bounded_reader);

    let status = wait_child_with_timeout(&mut child, timeout)?;
    let stdout_bytes = join_reader(stdout_handle)?;
    let stderr_bytes = join_reader(stderr_handle)?;

    if !status.success() {
        return Err(PluginScanError::ProcessFailed {
            exit_code: status.code(),
            stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        });
    }

    let raw_stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let parsed: PluginScanWirePayload =
        serde_json::from_str(&raw_stdout).map_err(|err| PluginScanError::InvalidJson {
            message: err.to_string(),
            raw_stdout,
        })?;

    let mut metadata = match parsed {
        PluginScanWirePayload::Envelope(mut env) => {
            env.data.errors.extend(env.errors);
            env.data.warnings.extend(env.warnings);
            env.data
        }
        PluginScanWirePayload::Direct(meta) => meta,
    };

    for err in &metadata.errors {
        crate::logging::warn!(
            "plugin scan error ({}): {} [plugin={:?}, id={:?}]",
            metadata.path,
            err.message,
            err.plugin_name,
            err.plugin_id
        );
    }
    for warn in &metadata.warnings {
        crate::logging::debug!(
            "plugin scan warning ({}): {} [plugin={:?}, id={:?}]",
            metadata.path,
            warn.message,
            warn.plugin_name,
            warn.plugin_id
        );
    }
    if metadata.path.is_empty() {
        metadata.path = plugin_path.to_string_lossy().into_owned();
    }

    Ok(metadata)
}

fn spawn_bounded_reader<R: Read + Send + 'static>(
    reader: R,
) -> JoinHandle<std::io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let mut limited = reader.take(MAX_SCAN_STREAM_BYTES);
        let bytes_read = limited.read_to_end(&mut buf)?;
        crate::logging::trace!("plugin scanner read {bytes_read} stream bytes");
        Ok(buf)
    })
}

fn join_reader(
    handle: Option<JoinHandle<std::io::Result<Vec<u8>>>>,
) -> Result<Vec<u8>, PluginScanError> {
    let Some(join_handle) = handle else {
        return Ok(Vec::new());
    };
    match join_handle.join() {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(err)) => Err(PluginScanError::IoFailed(err)),
        Err(panic_payload) => Err(PluginScanError::IoFailed(std::io::Error::other(format!(
            "scanner reader thread panicked: {panic_payload:?}"
        )))),
    }
}

fn wait_child_with_timeout(
    child: &mut Child,
    timeout: Duration,
) -> Result<std::process::ExitStatus, PluginScanError> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    if let Err(err) = child.kill()
                        && err.kind() != std::io::ErrorKind::InvalidInput
                    {
                        crate::logging::warn!("scanner: failed to kill timed-out child: {err}");
                    }
                    if let Err(err) = child.wait() {
                        crate::logging::warn!("scanner: failed to reap timed-out child: {err}");
                    }
                    return Err(PluginScanError::TimedOut { timeout });
                }
                let remaining = timeout.saturating_sub(start.elapsed());
                thread::sleep(SCAN_POLL_INTERVAL.min(remaining));
            }
            Err(err) => return Err(PluginScanError::IoFailed(err)),
        }
    }
}
