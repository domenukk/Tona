//! Reusable out-of-process plugin host transport ([`OutOfProcessPluginHost`]),
//! hung-host consecutive-timeout isolation, and non-blocking async 5-second reaper.

use core::{
    fmt,
    ptr::NonNull,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::Duration,
};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::Instant,
};

use serde::{Deserialize, Serialize};

use super::{
    PluginParamDescriptor,
    events::{
        DualKernelEvents, EventError, EventWaitError, plugin_wait_timeout, wait_block_response,
    },
    is_plugin_daemon_sandbox_active,
    protocol::{
        MAX_MOD_SLOTS, PluginControlRequest, PluginControlStatus, PluginFormat, PluginGuiMode,
        PluginGuiParentApi, PluginShmHeader, PluginShmHostView, PluginShmLayout, ProtocolError,
        ShmInitParams, ShmMidiEvent, ShmParamEcho, ShmParamEvent, ShmTransport, init_plugin_shm,
    },
    spawn_stderr_reader,
    watchdog::{ProcessWatchdog, WatchdogError, WatchdogGuard},
};
use crate::shm::ShmRingBuffer;

/// Poll interval while waiting for a freshly spawned plugin host to signal `header.ready`.
pub const HOST_READY_POLL_INTERVAL: Duration = Duration::from_millis(5);
/// Default startup timeout while waiting for a plugin host daemon to initialize.
pub const DEFAULT_READY_TIMEOUT: Duration = Duration::from_secs(10);
/// Default timeout for off-RT control RPCs.
pub const DEFAULT_CONTROL_RPC_TIMEOUT: Duration = Duration::from_secs(5);
/// Default graceful shutdown wait before the async reaper escalates to `kill()`.
pub const REAPER_GRACE_PERIOD: Duration = Duration::from_secs(5);
/// Poll interval used by the background async reaper while awaiting clean exit.
pub const REAPER_POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Consecutive audio-block timeouts after which a wedged host is isolated into bypass.
pub const MAX_CONSECUTIVE_BLOCK_TIMEOUTS: u32 = 3;

const REAPER_THREAD_NAME: &str = "tona-plugin-reaper";
const SHM_HINT_PREFIX: &str = "tona_oop_plugin";

pub const CLI_ARG_IPC_V2: &str = "--ipc-v2";
pub const CLI_ARG_FORMAT: &str = "--format";
pub const CLI_ARG_SHM: &str = "--shm";
pub const CLI_ARG_PLUGIN: &str = "--plugin";
pub const CLI_ARG_AUDIO_READ_FD: &str = "--audio-read-fd";
pub const CLI_ARG_AUDIO_WRITE_FD: &str = "--audio-write-fd";
pub const CLI_ARG_CTRL_READ_FD: &str = "--ctrl-read-fd";
pub const CLI_ARG_CTRL_WRITE_FD: &str = "--ctrl-write-fd";
pub const CLI_ARG_AUDIO_D2H_EVENT: &str = "--audio-d2h-event";
pub const CLI_ARG_AUDIO_H2D_EVENT: &str = "--audio-h2d-event";
pub const CLI_ARG_CTRL_D2H_EVENT: &str = "--ctrl-d2h-event";
pub const CLI_ARG_CTRL_H2D_EVENT: &str = "--ctrl-h2d-event";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Failure classification surfaced via [`OutOfProcessPluginHost::take_crash_or_hang_event`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluginFailureReason {
    ProcessCrashed { pid: u32 },
    HostHung { consecutive_timeouts: u32 },
    IpcDisconnected,
}

impl fmt::Display for PluginFailureReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProcessCrashed { pid } => write!(f, "plugin host (pid {pid}) crashed"),
            Self::HostHung {
                consecutive_timeouts,
            } => write!(
                f,
                "plugin host hung ({consecutive_timeouts} consecutive timeouts)"
            ),
            Self::IpcDisconnected => f.write_str("plugin host IPC channel disconnected"),
        }
    }
}

/// Errors returned by [`OutOfProcessPluginHost::spawn`] and off-RT control RPCs.
#[derive(Debug)]
pub enum PluginTransportError {
    SandboxBlocked,
    ShmCreationFailed(String),
    Protocol(ProtocolError),
    Event(EventError),
    SpawnFailed(std::io::Error),
    ExitedBeforeReady {
        status: Option<i32>,
    },
    ReadyTimeout {
        timeout: Duration,
    },
    HostBypassed(Option<PluginFailureReason>),
    ControlPayloadTooLarge {
        len: usize,
        max_len: usize,
    },
    ControlRpcTimeout {
        request: PluginControlRequest,
        timeout: Duration,
    },
    ControlRpcFailed {
        request: PluginControlRequest,
        status: PluginControlStatus,
        message: String,
    },
    ControlRpcDisconnected {
        request: PluginControlRequest,
    },
    ControlDecodeFailed {
        request: PluginControlRequest,
        message: String,
    },
    Watchdog(WatchdogError),
}

impl fmt::Display for PluginTransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SandboxBlocked => f.write_str("plugin host spawning blocked by sandbox"),
            Self::ShmCreationFailed(msg) => write!(f, "SHM creation failed: {msg}"),
            Self::Protocol(err) => write!(f, "SHM protocol error: {err}"),
            Self::Event(err) => write!(f, "kernel event error: {err}"),
            Self::SpawnFailed(err) => write!(f, "failed to spawn plugin host: {err}"),
            Self::ExitedBeforeReady { status } => {
                write!(f, "plugin host exited before ready (status={status:?})")
            }
            Self::ReadyTimeout { timeout } => write!(f, "plugin host ready timeout ({timeout:?})"),
            Self::HostBypassed(reason) => write!(f, "plugin host bypassed ({reason:?})"),
            Self::ControlPayloadTooLarge { len, max_len } => {
                write!(f, "control payload {len} > {max_len} bytes")
            }
            Self::ControlRpcTimeout { request, timeout } => {
                write!(f, "control RPC {request:?} timed out after {timeout:?}")
            }
            Self::ControlRpcFailed {
                request,
                status,
                message,
            } => write!(f, "control RPC {request:?} failed ({status:?}): {message}"),
            Self::ControlRpcDisconnected { request } => {
                write!(f, "control RPC {request:?} disconnected")
            }
            Self::ControlDecodeFailed { request, message } => {
                write!(f, "control RPC {request:?} decode failed: {message}")
            }
            Self::Watchdog(err) => write!(f, "watchdog error: {err}"),
        }
    }
}

impl std::error::Error for PluginTransportError {}

macro_rules! impl_from_transport_err {
    ($($src:ty => $variant:ident),+ $(,)?) => {
        $(
            impl From<$src> for PluginTransportError {
                fn from(value: $src) -> Self {
                    Self::$variant(value)
                }
            }
        )+
    };
}

impl_from_transport_err!(
    ProtocolError => Protocol,
    EventError => Event,
    WatchdogError => Watchdog,
);

/// Configuration for spawning an out-of-process plugin host daemon.
#[derive(Debug, Clone)]
pub struct PluginHostSpawnConfig {
    pub format: PluginFormat,
    pub host_binary: PathBuf,
    pub plugin_spec: String,
    pub sample_rate: f32,
    pub max_block_size: usize,
    pub num_in_channels: usize,
    pub num_out_channels: usize,
    pub aux_out_buses: usize,
    pub sidechain_in_channels: usize,
    pub ready_timeout: Duration,
    pub reaper_grace_period: Duration,
    pub extra_args: Vec<String>,
    pub stderr_label: &'static str,
}

impl PluginHostSpawnConfig {
    /// Builds a configuration with default 2-in/2-out geometry and standard timeouts.
    #[must_use]
    pub fn new(
        format: PluginFormat,
        host_binary: PathBuf,
        plugin_spec: impl Into<String>,
        sample_rate: f32,
        max_block_size: usize,
    ) -> Self {
        Self {
            format,
            host_binary,
            plugin_spec: plugin_spec.into(),
            sample_rate,
            max_block_size,
            num_in_channels: 2,
            num_out_channels: 2,
            aux_out_buses: 0,
            sidechain_in_channels: 0,
            ready_timeout: DEFAULT_READY_TIMEOUT,
            reaper_grace_period: REAPER_GRACE_PERIOD,
            extra_args: Vec::new(),
            stderr_label: "Plugin Daemon stderr",
        }
    }
}

/// Pre-allocated parts for attaching [`OutOfProcessPluginHost`] to an existing SHM + event pair.
#[derive(Debug)]
pub struct AttachedHostParts {
    pub format: PluginFormat,
    pub shm: ShmRingBuffer,
    pub layout: PluginShmLayout,
    pub events: DualKernelEvents,
    pub child: Option<Child>,
    pub reaper_grace_period: Duration,
    pub label: &'static str,
}

/// Zero-allocation inputs for one real-time audio block processed via SHM.
#[derive(Debug)]
pub struct AudioBlockInput<'a> {
    pub frames: usize,
    pub sample_rate: f32,
    pub inputs: &'a [&'a [f32]],
    pub param_events: &'a [ShmParamEvent],
    pub midi_events: &'a [ShmMidiEvent],
    pub mod_slots: &'a [(u32, &'a [f32])],
    pub mod_stride: u32,
    pub transport: ShmTransport,
}

/// Pre-allocated mutable output targets for one real-time audio block.
#[derive(Debug)]
pub struct AudioBlockOutput<'a> {
    pub outputs: &'a mut [&'a mut [f32]],
    pub param_echoes: &'a mut [ShmParamEcho],
    pub midi_out: &'a mut [ShmMidiEvent],
}

/// Summary returned by [`OutOfProcessPluginHost::process_audio_block`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioBlockResult {
    pub bypassed: bool,
    pub param_echo_count: usize,
    pub midi_out_count: usize,
    pub latency_samples: u32,
    pub tail_samples: u32,
    pub state_dirty: bool,
}

/// Typed GUI show request parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShowGuiParams {
    pub mode: PluginGuiMode,
    pub parent_api: PluginGuiParentApi,
    pub parent_window: u64,
    pub width: u32,
    pub height: u32,
}

/// Typed port resize request parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResizePortsParams {
    pub num_in_channels: u32,
    pub num_out_channels: u32,
    pub aux_out_buses: u32,
    pub sidechain_in_channels: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct QueryParamsResponseDto {
    parameters: Vec<PluginParamDescriptor>,
}

struct AudioFlightGuard<'a> {
    flag: &'a AtomicBool,
}

impl Drop for AudioFlightGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

/// Unified out-of-process plugin host transport reusable across CLAP, VST3, AU, and LV2.
pub struct OutOfProcessPluginHost {
    format: PluginFormat,
    pid: u32,
    shm_name: String,
    layout: PluginShmLayout,
    shm: Option<ShmRingBuffer>,
    shm_base: NonNull<u8>,
    shm_len: usize,
    events: Option<DualKernelEvents>,
    child: Option<Child>,
    watchdog_guard: Option<WatchdogGuard>,
    bypassed: Arc<AtomicBool>,
    crashed: Arc<AtomicBool>,
    hung: AtomicBool,
    disconnected: AtomicBool,
    failure_reported: AtomicBool,
    consecutive_timeouts: AtomicU32,
    last_latency_samples: AtomicU32,
    last_tail_samples: AtomicU32,
    audio_in_flight: AtomicBool,
    ctrl_mutex: Mutex<()>,
    reaper_grace_period: Duration,
    label: &'static str,
}

// SAFETY: `shm_base` points into `self.shm`'s fixed-address OS mapping until `Drop`.
// Concurrent RT audio and off-RT control access disjoint SHM slabs guarded by
// `audio_in_flight` and `ctrl_mutex`, while header/ring state uses atomics.
unsafe impl Send for OutOfProcessPluginHost {}
// SAFETY: Same disjoint-region synchronization invariants as `Send`.
unsafe impl Sync for OutOfProcessPluginHost {}

impl fmt::Debug for OutOfProcessPluginHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutOfProcessPluginHost")
            .field("format", &self.format)
            .field("pid", &self.pid)
            .field("shm_name", &self.shm_name)
            .field("bypassed", &self.is_bypassed())
            .field("crashed", &self.is_crashed())
            .field("hung", &self.is_hung())
            .field("latency_samples", &self.latency_samples())
            .finish_non_exhaustive()
    }
}

impl OutOfProcessPluginHost {
    /// Spawns a plugin host child process using [`PluginShmLayout::DEFAULT`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] on sandbox block, SHM/event/spawn failure,
    /// early child exit, or ready timeout.
    pub fn spawn(config: PluginHostSpawnConfig) -> Result<Self, PluginTransportError> {
        Self::spawn_with_layout(config, PluginShmLayout::DEFAULT)
    }

    /// Spawns a plugin host child process using an explicit [`PluginShmLayout`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] on any setup, spawn, crash, or timeout failure.
    pub fn spawn_with_layout(
        config: PluginHostSpawnConfig,
        layout: PluginShmLayout,
    ) -> Result<Self, PluginTransportError> {
        if is_plugin_daemon_sandbox_active() {
            return Err(PluginTransportError::SandboxBlocked);
        }
        let mut shm = ShmRingBuffer::create(SHM_HINT_PREFIX, layout.total_size)
            .map_err(PluginTransportError::ShmCreationFailed)?;
        init_plugin_shm(
            &mut shm,
            layout,
            ShmInitParams {
                sample_rate: config.sample_rate,
                max_block_size: config.max_block_size,
                num_in_channels: config.num_in_channels,
                num_out_channels: config.num_out_channels,
                aux_out_buses: config.aux_out_buses,
                sidechain_in_channels: config.sidechain_in_channels,
            },
        )?;
        let events = DualKernelEvents::new()?;
        let mut cmd = base_host_command(&config, &shm.name);
        #[cfg(unix)]
        append_event_args(&mut cmd, &events)?;
        #[cfg(windows)]
        append_event_args(&mut cmd, &events);
        cmd.args(&config.extra_args);
        let mut child = cmd.spawn().map_err(PluginTransportError::SpawnFailed)?;
        if let Some(stderr) = child.stderr.take() {
            spawn_stderr_reader(stderr, config.stderr_label);
        }
        #[cfg(unix)]
        events.close_daemon_ends();

        let host_view = PluginShmHostView::attach(&shm, layout)?;
        if let Err(err) = wait_for_ready(host_view.header(), &mut child, config.ready_timeout) {
            terminate_and_reap_sync(&mut child, config.stderr_label);
            return Err(err);
        }

        Self::attach_with_watchdog(
            AttachedHostParts {
                format: config.format,
                shm,
                layout,
                events,
                child: Some(child),
                reaper_grace_period: config.reaper_grace_period,
                label: config.stderr_label,
            },
            ProcessWatchdog::global(),
        )
    }

    /// Attaches to pre-initialized SHM, dual events, and optional child using [`ProcessWatchdog::global`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError::Protocol`] if SHM validation fails.
    pub fn attach(parts: AttachedHostParts) -> Result<Self, PluginTransportError> {
        Self::attach_with_watchdog(parts, ProcessWatchdog::global())
    }

    /// Attaches to pre-initialized parts using an explicit [`ProcessWatchdog`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError::Protocol`] if SHM validation fails.
    pub fn attach_with_watchdog(
        parts: AttachedHostParts,
        watchdog: &ProcessWatchdog,
    ) -> Result<Self, PluginTransportError> {
        let view = PluginShmHostView::attach(&parts.shm, parts.layout)?;
        let initial_latency = view.header().latency_samples();
        let initial_tail = view.header().tail_samples();
        let Some(shm_base) = NonNull::new(parts.shm.as_ptr().cast_mut()) else {
            return Err(PluginTransportError::Protocol(
                ProtocolError::BufferTooSmall {
                    actual: 0,
                    required: parts.layout.total_size,
                },
            ));
        };
        let shm_len = parts.shm.len();
        let shm_name = parts.shm.name.clone();
        let bypassed = Arc::new(AtomicBool::new(false));
        let crashed = Arc::new(AtomicBool::new(false));
        let (pid, watchdog_guard) = match parts.child.as_ref() {
            Some(child) => {
                let child_pid = child.id();
                let guard =
                    watchdog.register(child_pid, Arc::clone(&bypassed), Arc::clone(&crashed));
                (child_pid, Some(guard))
            }
            None => (0, None),
        };
        Ok(Self {
            format: parts.format,
            pid,
            shm_name,
            layout: parts.layout,
            shm: Some(parts.shm),
            shm_base,
            shm_len,
            events: Some(parts.events),
            child: parts.child,
            watchdog_guard,
            bypassed,
            crashed,
            hung: AtomicBool::new(false),
            disconnected: AtomicBool::new(false),
            failure_reported: AtomicBool::new(false),
            consecutive_timeouts: AtomicU32::new(0),
            last_latency_samples: AtomicU32::new(initial_latency),
            last_tail_samples: AtomicU32::new(initial_tail),
            audio_in_flight: AtomicBool::new(false),
            ctrl_mutex: Mutex::new(()),
            reaper_grace_period: parts.reaper_grace_period,
            label: parts.label,
        })
    }

    #[must_use]
    pub const fn format(&self) -> PluginFormat {
        self.format
    }

    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    #[must_use]
    pub fn shm_name(&self) -> &str {
        &self.shm_name
    }

    #[must_use]
    pub const fn layout(&self) -> PluginShmLayout {
        self.layout
    }

    #[must_use]
    pub fn is_bypassed(&self) -> bool {
        self.bypassed.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn is_crashed(&self) -> bool {
        self.crashed.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn is_hung(&self) -> bool {
        self.hung.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn latency_samples(&self) -> u32 {
        self.last_latency_samples.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn tail_samples(&self) -> u32 {
        self.last_tail_samples.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn failure_reason(&self) -> Option<PluginFailureReason> {
        if self.crashed.load(Ordering::Acquire) {
            return Some(PluginFailureReason::ProcessCrashed { pid: self.pid });
        }
        if self.hung.load(Ordering::Acquire) {
            return Some(PluginFailureReason::HostHung {
                consecutive_timeouts: self.consecutive_timeouts.load(Ordering::Acquire),
            });
        }
        if self.disconnected.load(Ordering::Acquire) {
            return Some(PluginFailureReason::IpcDisconnected);
        }
        None
    }

    /// Consumes a one-shot crash, hang, or disconnect event for emitting a `StatusUpdate`.
    #[must_use]
    pub fn take_crash_or_hang_event(&self) -> Option<PluginFailureReason> {
        let reason = self.failure_reason()?;
        if self.failure_reported.swap(true, Ordering::AcqRel) {
            None
        } else {
            Some(reason)
        }
    }

    /// Processes one audio block via SHM + dedicated RT `audio` event pair (zero RT allocs,
    /// zero syscalls once bypassed, consecutive-timeout hung-host isolation).
    #[must_use]
    pub fn process_audio_block(
        &self,
        input: &AudioBlockInput<'_>,
        output: &mut AudioBlockOutput<'_>,
    ) -> AudioBlockResult {
        let frames = input.frames.min(self.layout.max_frames);
        if let Some(res) = self.try_process_audio_block(input, output, frames) {
            return res;
        }
        bypass_copy_planar(input.inputs, output.outputs, frames);
        self.bypassed_result()
    }

    fn try_process_audio_block(
        &self,
        input: &AudioBlockInput<'_>,
        output: &mut AudioBlockOutput<'_>,
        frames: usize,
    ) -> Option<AudioBlockResult> {
        if self.is_bypassed() {
            return None;
        }
        let acquired = self.audio_in_flight.compare_exchange(
            false,
            true,
            Ordering::Acquire,
            Ordering::Relaxed,
        );
        if acquired.is_err() {
            return None;
        }
        let _flight_guard = AudioFlightGuard {
            flag: &self.audio_in_flight,
        };
        let events = self.events.as_ref()?;
        let mut host_view =
            match PluginShmHostView::from_raw_parts(self.shm_base, self.shm_len, self.layout) {
                Ok(view) => view,
                Err(err) => {
                    crate::logging::error!("{}: SHM view invalid: {err}", self.label);
                    self.bypassed.store(true, Ordering::Release);
                    return None;
                }
            };

        let num_in = input.inputs.len().min(self.layout.max_channels);
        let num_out = output.outputs.len().min(self.layout.max_channels);
        let mod_count = stage_audio_and_mod(&mut host_view, input, frames, num_in, self.layout);
        push_block_events(&host_view, input.param_events, input.midi_events);

        let ord = Ordering::Relaxed;
        let h = host_view.header();
        h.set_sample_rate(input.sample_rate);
        h.block_size.store(frames as u32, ord);
        h.num_in_channels.store(num_in as u32, ord);
        h.num_out_channels.store(num_out as u32, ord);
        h.mod_slot_count.store(mod_count as u32, ord);
        h.mod_stride.store(input.mod_stride.max(1), ord);
        h.write_transport(input.transport);

        let expected = h.block_response_counter.load(Ordering::Acquire);
        h.block_request_counter.fetch_add(1, Ordering::Release);

        if let Err(err) = events.audio.signal_host() {
            crate::logging::warn!("{}: audio signal failed: {err}", self.label);
            self.disconnected.store(true, Ordering::Release);
            self.bypassed.store(true, Ordering::Release);
            return None;
        }

        match wait_block_response(
            &h.block_response_counter,
            expected,
            &events.audio,
            plugin_wait_timeout(),
        ) {
            Ok(()) => Some(self.complete_audio_block(&host_view, output, frames, num_out)),
            Err(EventWaitError::TimedOut) => {
                let streak = self.consecutive_timeouts.fetch_add(1, Ordering::AcqRel) + 1;
                if streak >= MAX_CONSECUTIVE_BLOCK_TIMEOUTS {
                    self.hung.store(true, Ordering::Release);
                    self.bypassed.store(true, Ordering::Release);
                }
                None
            }
            Err(err) => {
                crate::logging::warn!("{}: audio IPC wait failed ({err}); bypassing", self.label);
                self.disconnected.store(true, Ordering::Release);
                self.bypassed.store(true, Ordering::Release);
                None
            }
        }
    }

    fn complete_audio_block(
        &self,
        host_view: &PluginShmHostView<'_>,
        output: &mut AudioBlockOutput<'_>,
        frames: usize,
        num_out: usize,
    ) -> AudioBlockResult {
        self.consecutive_timeouts.store(0, Ordering::Relaxed);
        for (ch, dst) in output.outputs.iter_mut().take(num_out).enumerate() {
            let copy_len = frames.min(dst.len());
            if let Some(src) = host_view.audio_out_channel(ch, copy_len) {
                copy_padded(src, dst, copy_len);
            } else {
                dst.fill(0.0);
            }
        }
        for dst in output.outputs.iter_mut().skip(num_out) {
            dst.fill(0.0);
        }
        let param_echo_count = host_view
            .param_echo_consumer()
            .drain_into(output.param_echoes);
        let midi_out_count = host_view.midi_out_consumer().drain_into(output.midi_out);
        let h = host_view.header();
        let (latency_samples, tail_samples) = (h.latency_samples(), h.tail_samples());
        self.last_latency_samples
            .store(latency_samples, Ordering::Release);
        self.last_tail_samples
            .store(tail_samples, Ordering::Release);
        AudioBlockResult {
            bypassed: false,
            param_echo_count,
            midi_out_count,
            latency_samples,
            tail_samples,
            state_dirty: h.take_state_dirty(),
        }
    }

    /// Executes an off-RT control RPC serialized behind `ctrl_mutex` on `events.control`.
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] if bypassed, payload too large, timed out, failed, or disconnected.
    pub fn control_rpc(
        &self,
        request: PluginControlRequest,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, PluginTransportError> {
        self.control_rpc_with_header_setup(request, payload, timeout, |_header| {})
    }

    /// Queries plugin parameter descriptors via [`PluginControlRequest::QueryParams`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] on RPC failure or invalid JSON payload.
    pub fn query_params(
        &self,
        timeout: Duration,
    ) -> Result<Vec<PluginParamDescriptor>, PluginTransportError> {
        let bytes = self.control_rpc(PluginControlRequest::QueryParams, &[], timeout)?;
        if bytes.is_empty() {
            return Ok(Vec::new());
        }
        let dto: QueryParamsResponseDto = serde_json::from_slice(&bytes).map_err(|err| {
            PluginTransportError::ControlDecodeFailed {
                request: PluginControlRequest::QueryParams,
                message: err.to_string(),
            }
        })?;
        Ok(dto.parameters)
    }

    /// Serializes plugin state via [`PluginControlRequest::SaveState`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] on RPC failure or timeout.
    pub fn save_state(&self, timeout: Duration) -> Result<Vec<u8>, PluginTransportError> {
        self.control_rpc(PluginControlRequest::SaveState, &[], timeout)
    }

    /// Restores plugin state bytes via [`PluginControlRequest::LoadState`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] if `state` exceeds 4 MiB or the RPC fails.
    pub fn load_state(&self, state: &[u8], timeout: Duration) -> Result<(), PluginTransportError> {
        let _resp = self.control_rpc(PluginControlRequest::LoadState, state, timeout)?;
        Ok(())
    }

    /// Opens or embeds the plugin GUI via [`PluginControlRequest::ShowGui`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] on RPC failure or timeout.
    pub fn show_gui(
        &self,
        params: ShowGuiParams,
        timeout: Duration,
    ) -> Result<(u32, u32), PluginTransportError> {
        let _resp =
            self.control_rpc_with_header_setup(PluginControlRequest::ShowGui, &[], timeout, |h| {
                let ord = Ordering::Relaxed;
                h.gui_mode.store(params.mode.as_u32(), ord);
                h.gui_parent_api.store(params.parent_api.as_u32(), ord);
                h.gui_parent_window.store(params.parent_window, ord);
                h.gui_width.store(params.width, ord);
                h.gui_height.store(params.height, ord);
            })?;
        let view = PluginShmHostView::from_raw_parts(self.shm_base, self.shm_len, self.layout)?;
        let header = view.header();
        Ok((
            header.gui_width.load(Ordering::Acquire),
            header.gui_height.load(Ordering::Acquire),
        ))
    }

    /// Hides the plugin GUI via [`PluginControlRequest::HideGui`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] on RPC failure or timeout.
    pub fn hide_gui(&self, timeout: Duration) -> Result<(), PluginTransportError> {
        let _resp = self.control_rpc(PluginControlRequest::HideGui, &[], timeout)?;
        Ok(())
    }

    /// Negotiates updated channel/aux/sidechain geometry via [`PluginControlRequest::ResizePorts`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] on RPC failure or timeout.
    pub fn resize_ports(
        &self,
        params: ResizePortsParams,
        timeout: Duration,
    ) -> Result<(), PluginTransportError> {
        let _resp = self.control_rpc_with_header_setup(
            PluginControlRequest::ResizePorts,
            &[],
            timeout,
            |h| {
                let ord = Ordering::Relaxed;
                h.num_in_channels.store(params.num_in_channels, ord);
                h.num_out_channels.store(params.num_out_channels, ord);
                h.aux_out_buses.store(params.aux_out_buses, ord);
                h.sidechain_in_channels
                    .store(params.sidechain_in_channels, ord);
            },
        )?;
        Ok(())
    }

    /// Queries plugin latency explicitly via [`PluginControlRequest::QueryLatency`].
    ///
    /// # Errors
    /// Returns [`PluginTransportError`] on RPC failure or timeout.
    pub fn query_latency(&self, timeout: Duration) -> Result<u32, PluginTransportError> {
        let _resp = self.control_rpc(PluginControlRequest::QueryLatency, &[], timeout)?;
        let view = PluginShmHostView::from_raw_parts(self.shm_base, self.shm_len, self.layout)?;
        let latency = view.header().latency_samples();
        let tail = view.header().tail_samples();
        self.last_latency_samples.store(latency, Ordering::Release);
        self.last_tail_samples.store(tail, Ordering::Release);
        Ok(latency)
    }

    fn control_rpc_with_header_setup(
        &self,
        request: PluginControlRequest,
        payload: &[u8],
        timeout: Duration,
        setup_header: impl FnOnce(&PluginShmHeader),
    ) -> Result<Vec<u8>, PluginTransportError> {
        if self.is_bypassed() {
            return Err(PluginTransportError::HostBypassed(self.failure_reason()));
        }
        if payload.len() > self.layout.ctrl_scratch_size {
            return Err(PluginTransportError::ControlPayloadTooLarge {
                len: payload.len(),
                max_len: self.layout.ctrl_scratch_size,
            });
        }
        let Some(events) = self.events.as_ref() else {
            return Err(PluginTransportError::ControlRpcDisconnected { request });
        };
        let _guard = lock_or_recover(&self.ctrl_mutex, "plugin control RPC");
        if self.is_bypassed() {
            return Err(PluginTransportError::HostBypassed(self.failure_reason()));
        }

        let mut host_view =
            PluginShmHostView::from_raw_parts(self.shm_base, self.shm_len, self.layout)?;
        if !payload.is_empty() {
            let Some(scratch) = host_view.ctrl_scratch_mut(payload.len()) else {
                return Err(PluginTransportError::ControlPayloadTooLarge {
                    len: payload.len(),
                    max_len: self.layout.ctrl_scratch_size,
                });
            };
            scratch.copy_from_slice(payload);
        }

        let h = host_view.header();
        let ord = Ordering::Relaxed;
        setup_header(h);
        h.ctrl_payload_len.store(payload.len() as u32, ord);
        h.ctrl_status.store(PluginControlStatus::Idle.as_u32(), ord);
        h.ctrl_request_type.store(request.as_u32(), ord);
        let expected = h.ctrl_response_counter.load(Ordering::Acquire);
        h.ctrl_request_counter.fetch_add(1, Ordering::Release);
        events.control.signal_host()?;

        match wait_block_response(&h.ctrl_response_counter, expected, &events.control, timeout) {
            Ok(()) => decode_control_response(&host_view, request),
            Err(EventWaitError::TimedOut) => {
                Err(PluginTransportError::ControlRpcTimeout { request, timeout })
            }
            Err(err) => {
                crate::logging::warn!("{}: control RPC {request:?} failed: {err}", self.label);
                Err(PluginTransportError::ControlRpcDisconnected { request })
            }
        }
    }

    #[must_use]
    fn bypassed_result(&self) -> AudioBlockResult {
        AudioBlockResult {
            bypassed: true,
            param_echo_count: 0,
            midi_out_count: 0,
            latency_samples: self.last_latency_samples.load(Ordering::Relaxed),
            tail_samples: self.last_tail_samples.load(Ordering::Relaxed),
            state_dirty: false,
        }
    }
}

impl Drop for OutOfProcessPluginHost {
    fn drop(&mut self) {
        if let Some(mut guard) = self.watchdog_guard.take() {
            guard.disarm();
        }
        reap_host_async(
            self.shm.take(),
            self.layout,
            self.events.take(),
            self.child.take(),
            self.reaper_grace_period,
            self.label,
        );
    }
}

fn copy_padded(src: &[f32], dst: &mut [f32], frames: usize) {
    let copy_len = frames.min(src.len()).min(dst.len());
    dst[..copy_len].copy_from_slice(&src[..copy_len]);
    if copy_len < dst.len() {
        dst[copy_len..].fill(0.0);
    }
}

fn stage_audio_and_mod(
    host_view: &mut PluginShmHostView<'_>,
    input: &AudioBlockInput<'_>,
    frames: usize,
    num_in: usize,
    layout: PluginShmLayout,
) -> usize {
    for (ch, src) in input.inputs.iter().take(num_in).enumerate() {
        if let Some(dst) = host_view.audio_in_channel_mut(ch, frames) {
            copy_padded(src, dst, frames);
        }
    }
    let mod_count = input
        .mod_slots
        .len()
        .min(layout.max_mod_slots)
        .min(MAX_MOD_SLOTS);
    for (slot_idx, &(param_id, samples)) in input.mod_slots.iter().take(mod_count).enumerate() {
        host_view.header().mod_slot_param_ids[slot_idx].store(param_id, Ordering::Relaxed);
        if let Some(dst) = host_view.mod_slot_mut(slot_idx, frames) {
            copy_padded(samples, dst, frames);
        }
    }
    mod_count
}

fn decode_control_response(
    host_view: &PluginShmHostView<'_>,
    request: PluginControlRequest,
) -> Result<Vec<u8>, PluginTransportError> {
    let header = host_view.header();
    let status = PluginControlStatus::from_u32(header.ctrl_status.load(Ordering::Acquire))
        .unwrap_or(PluginControlStatus::Err);
    let resp_len = (header.ctrl_payload_len.load(Ordering::Acquire) as usize)
        .min(host_view.layout().ctrl_scratch_size);
    let resp_bytes = if resp_len == 0 {
        Vec::new()
    } else {
        host_view
            .ctrl_scratch(resp_len)
            .map_or_else(Vec::new, <[u8]>::to_vec)
    };
    match status {
        PluginControlStatus::Ok => Ok(resp_bytes),
        other => Err(PluginTransportError::ControlRpcFailed {
            request,
            status: other,
            message: String::from_utf8_lossy(&resp_bytes).into_owned(),
        }),
    }
}

fn push_block_events(
    host_view: &PluginShmHostView<'_>,
    param_events: &[ShmParamEvent],
    midi_events: &[ShmMidiEvent],
) {
    let mut param_tx = host_view.param_in_producer();
    for &ev in param_events {
        if param_tx.try_push(ev).is_err() {
            break;
        }
    }
    let mut midi_tx = host_view.midi_in_producer();
    for &ev in midi_events {
        if midi_tx.try_push(ev).is_err() {
            break;
        }
    }
}

/// Non-blocking async host reaper: sets `shutdown_request = 1`, wakes BOTH audio and control
/// event pairs, and reaps `(child, shm, events)` on a background thread with `grace_period`.
pub fn reap_host_async(
    shm: Option<ShmRingBuffer>,
    layout: PluginShmLayout,
    events: Option<DualKernelEvents>,
    child: Option<Child>,
    grace_period: Duration,
    label: &'static str,
) {
    if let Some(ref mapping) = shm {
        match PluginShmHostView::attach(mapping, layout) {
            Ok(view) => view.header().shutdown_request.store(1, Ordering::Release),
            Err(err) => crate::logging::debug!("{label}: SHM invalid during shutdown: {err}"),
        }
    }
    if let Some(ref ev) = events {
        ev.signal_all_host();
    }
    let Some(child) = child else {
        return;
    };

    let payload = Arc::new(Mutex::new(Some((child, events, shm))));
    let thread_payload = Arc::clone(&payload);
    let spawn_res = thread::Builder::new()
        .name(REAPER_THREAD_NAME.to_string())
        .spawn(move || {
            let taken = lock_or_recover(&thread_payload, "plugin reaper payload").take();
            if let Some((proc_child, proc_events, proc_shm)) = taken {
                reap_child_with_grace(proc_child, grace_period, label);
                drop(proc_events);
                drop(proc_shm);
            }
        });

    if let Err(err) = spawn_res {
        crate::logging::warn!("{label}: reaper thread spawn failed ({err}); reaping sync");
        let taken = lock_or_recover(&payload, "plugin reaper payload").take();
        if let Some((mut proc_child, proc_events, proc_shm)) = taken {
            terminate_and_reap_sync(&mut proc_child, label);
            drop(proc_events);
            drop(proc_shm);
        }
    }
}

fn lock_or_recover<'a, T>(mutex: &'a Mutex<T>, label: &'static str) -> MutexGuard<'a, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            crate::logging::warn!("Recovering poisoned mutex ({label})");
            poisoned.into_inner()
        }
    }
}

fn reap_child_with_grace(mut child: Child, grace_period: Duration, label: &'static str) {
    let start = Instant::now();
    while start.elapsed() < grace_period {
        match child.try_wait() {
            Ok(Some(_status)) => return,
            Ok(None) => thread::sleep(REAPER_POLL_INTERVAL),
            Err(err) => {
                crate::logging::warn!("{label}: reaper try_wait failed: {err}");
                break;
            }
        }
    }
    match child.try_wait() {
        Ok(Some(_status)) => {}
        other => {
            if let Err(err) = other {
                crate::logging::warn!(
                    "{label}: final try_wait failed ({err}); killing pid {}",
                    child.id()
                );
            } else {
                crate::logging::warn!(
                    "{label}: host timed out after {grace_period:?}; killing pid {}",
                    child.id()
                );
            }
            terminate_and_reap_sync(&mut child, label);
        }
    }
}

fn terminate_and_reap_sync(child: &mut Child, label: &'static str) {
    if let Err(err) = child.kill()
        && err.kind() != std::io::ErrorKind::InvalidInput
    {
        crate::logging::warn!("{label}: kill(pid {}) failed: {err}", child.id());
    }
    if let Err(err) = child.wait() {
        crate::logging::warn!("{label}: wait(pid {}) failed: {err}", child.id());
    }
}

/// Copies planar `inputs` straight through to `outputs` (zero-filling extra channels/tails).
pub fn bypass_copy_planar(inputs: &[&[f32]], outputs: &mut [&mut [f32]], frames: usize) {
    for (src, dst) in inputs.iter().zip(outputs.iter_mut()) {
        copy_padded(src, dst, frames);
    }
    for dst in outputs.iter_mut().skip(inputs.len()) {
        dst.fill(0.0);
    }
}

fn wait_for_ready(
    header: &PluginShmHeader,
    child: &mut Child,
    timeout: Duration,
) -> Result<(), PluginTransportError> {
    let start = Instant::now();
    loop {
        if header.is_ready() {
            return Ok(());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                return if header.is_ready() {
                    Ok(())
                } else {
                    Err(PluginTransportError::ExitedBeforeReady {
                        status: status.code(),
                    })
                };
            }
            Ok(None) => {}
            Err(err) => crate::logging::warn!("wait_for_ready: try_wait failed: {err}"),
        }
        if start.elapsed() >= timeout {
            return Err(PluginTransportError::ReadyTimeout { timeout });
        }
        let remaining = timeout.saturating_sub(start.elapsed());
        thread::sleep(HOST_READY_POLL_INTERVAL.min(remaining));
    }
}

/// Builds the daemon command line shared by every OS; wake endpoints are appended per platform.
fn base_host_command(config: &PluginHostSpawnConfig, shm_name: &str) -> Command {
    let mut cmd = Command::new(&config.host_binary);
    cmd.args([
        CLI_ARG_IPC_V2,
        CLI_ARG_FORMAT,
        config.format.as_cli_str(),
        CLI_ARG_SHM,
        shm_name,
        CLI_ARG_PLUGIN,
        &config.plugin_spec,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    cmd
}

/// Passes the inherited wake-pipe file descriptors to the daemon (Unix).
#[cfg(unix)]
fn append_event_args(
    cmd: &mut Command,
    events: &DualKernelEvents,
) -> Result<(), PluginTransportError> {
    let (Some(a_r), Some(a_w), Some(c_r), Some(c_w)) = (
        events.audio.daemon_read_fd(),
        events.audio.daemon_write_fd(),
        events.control.daemon_read_fd(),
        events.control.daemon_write_fd(),
    ) else {
        return Err(PluginTransportError::Event(EventError::InvalidEndpoint));
    };
    cmd.args([
        CLI_ARG_AUDIO_READ_FD,
        &a_r.to_string(),
        CLI_ARG_AUDIO_WRITE_FD,
        &a_w.to_string(),
        CLI_ARG_CTRL_READ_FD,
        &c_r.to_string(),
        CLI_ARG_CTRL_WRITE_FD,
        &c_w.to_string(),
    ]);
    Ok(())
}

/// Passes the named Win32 wake events to the daemon (Windows; opening them cannot fail here).
#[cfg(windows)]
fn append_event_args(cmd: &mut Command, events: &DualKernelEvents) {
    use std::os::windows::process::CommandExt;
    cmd.args([
        CLI_ARG_AUDIO_D2H_EVENT,
        events.audio.daw_to_host_name(),
        CLI_ARG_AUDIO_H2D_EVENT,
        events.audio.host_to_daw_name(),
        CLI_ARG_CTRL_D2H_EVENT,
        events.control.daw_to_host_name(),
        CLI_ARG_CTRL_H2D_EVENT,
        events.control.host_to_daw_name(),
    ])
    .creation_flags(CREATE_NO_WINDOW);
}
