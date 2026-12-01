//! Shared infrastructure for sandboxed plugin hosts (VST3, CLAP, AU, LV2).
//!
//! Includes both the Wave 3 typed binary SHM + dual kernel `EventPair` + global OS
//! `ProcessWatchdog` + unified `OutOfProcessPluginHost` + isolated scanner modules
//! and backwards-compatible helpers for legacy daemons during migration.

pub mod events;
mod path_resolution;
pub mod protocol;
pub mod scanner;
pub mod transport;
pub mod watchdog;

use core::fmt;
use std::{
    io::BufRead,
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio},
    sync::atomic::Ordering,
    thread,
};

pub use events::{
    DEFAULT_PLUGIN_WAIT_BOUND, DualKernelEvents, EventError, EventWaitError, KernelEventPair,
    plugin_wait_bound_for_period, plugin_wait_timeout, reset_plugin_wait_bound,
    set_plugin_wait_bound, wait_block_response,
};
pub use path_resolution::{
    is_plugin_daemon_sandbox_active, is_valid_plugin_binary_path, resolve_daemon_path,
    resolve_plugin_path, with_plugin_daemon_sandbox,
};
pub use protocol::{
    DEFAULT_AUDIO_RATE_MOD_STRIDE, MAX_MOD_SLOTS, MAX_PLANAR_CHANNELS, MAX_PLANAR_FRAMES,
    MIDI_IN_RING_CAPACITY, MIDI_OUT_RING_CAPACITY, PARAM_ECHO_FLAG_GESTURE_BEGIN,
    PARAM_ECHO_FLAG_GESTURE_END, PARAM_ECHO_RING_CAPACITY, PARAM_IN_RING_CAPACITY,
    PLUGIN_SHM_MAGIC, PLUGIN_SHM_TOTAL_SIZE, PLUGIN_SHM_VERSION, PluginControlRequest,
    PluginControlStatus, PluginFormat, PluginGuiMode, PluginGuiParentApi, PluginShmDaemonView,
    PluginShmHeader, PluginShmHostView, PluginShmLayout, PluginShmView, ProtocolError,
    SHM_CTRL_SCRATCH_SIZE, SHM_MIDI_STATUS_NOTE_EXPRESSION, ShmAtomicTransport, ShmInitParams,
    ShmMidiEvent, ShmParamEcho, ShmParamEvent, ShmSpscConsumer, ShmSpscProducer, ShmSpscRing,
    ShmTransport, init_plugin_shm,
};
pub use scanner::{
    DEFAULT_PLUGIN_SCAN_TIMEOUT, PluginScanDiagnostic, PluginScanEnvelope, PluginScanError,
    ScannedParamInfo, ScannedPluginMetadata, scan_plugin_out_of_process,
};
pub use transport::{
    AttachedHostParts, AudioBlockInput, AudioBlockOutput, AudioBlockResult,
    DEFAULT_CONTROL_RPC_TIMEOUT, DEFAULT_READY_TIMEOUT, HOST_READY_POLL_INTERVAL,
    MAX_CONSECUTIVE_BLOCK_TIMEOUTS, OutOfProcessPluginHost, PluginFailureReason,
    PluginHostSpawnConfig, PluginTransportError, REAPER_GRACE_PERIOD, ResizePortsParams,
    ShowGuiParams, bypass_copy_planar, reap_host_async,
};
pub use watchdog::{ProcessWatchdog, WatchdogError, WatchdogGuard};

/// Single Source of Truth for the reserved plugin state/control scratch slab size (`4 MiB`).
pub use crate::shm::SHM_STATE_RESERVED_SIZE;
use crate::{modules::shm::ShmHeader, shm::ShmRingBuffer};

// Error types

/// Structured error type for plugin host operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginHostError {
    /// Failed to create or initialize the shared memory ring buffer.
    ShmCreationFailed(String),
    /// An RPC command timed out waiting for a response.
    RpcTimeout,
    /// The RPC channel was disconnected (daemon exited or channel dropped).
    RpcDisconnected,

    /// Plugin state data was too large for the SHM region.
    StateTooLarge {
        /// Size of the state data in bytes.
        state_size: usize,
        /// Maximum allowed size in bytes.
        max_size: usize,
    },
}

impl fmt::Display for PluginHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ShmCreationFailed(msg) => write!(f, "SHM creation failed: {msg}"),
            Self::RpcTimeout => write!(f, "RPC timeout waiting for daemon response"),
            Self::RpcDisconnected => write!(f, "RPC channel disconnected"),

            Self::StateTooLarge {
                state_size,
                max_size,
            } => write!(
                f,
                "State too large for SHM: {state_size} bytes > {max_size} max"
            ),
        }
    }
}

/// Maximum number of auxiliary output buses supported for multi-output plugins.
pub const MAX_AUX_OUTPUTS: usize = 8;

/// Maximum spin iterations for real-time audio thread response waiting.
pub const MAX_SPINS: usize = 50_000_000;

/// Computes the effective state-blob reservation for a given `mmap_len`,
/// capping at half of the usable non-header region for small test buffers.
#[must_use]
pub const fn shm_state_reserved_size(mmap_len: usize) -> usize {
    let header_size = std::mem::size_of::<ShmHeader>();
    let usable = mmap_len.saturating_sub(header_size);
    let half = usable / 2;
    if half < SHM_STATE_RESERVED_SIZE {
        half
    } else {
        SHM_STATE_RESERVED_SIZE
    }
}

// Parameter reflection types & helpers

/// Descriptor for an external plugin parameter (VST3, CLAP).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PluginParamDescriptor {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default_value: f64,
}

impl PluginParamDescriptor {
    #[must_use]
    pub fn new(id: u32, name: impl Into<String>, min: f64, max: f64, default_value: f64) -> Self {
        Self {
            id,
            name: name.into(),
            min,
            max,
            default_value,
        }
    }

    #[must_use]
    pub fn normalized_name(&self) -> String {
        to_snake_case(&self.name)
    }
}

/// Converts an arbitrary parameter display name (e.g. "Cutoff Freq", "Master-Gain")
/// into a normalized, `snake_case` identifier (e.g. "`cutoff_freq`", "`master_gain`").
#[must_use]
pub fn to_snake_case(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut prev_is_sep = true;
    for c in s.trim().chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() {
                if !prev_is_sep && !result.ends_with('_') {
                    result.push('_');
                }
                result.push(c.to_ascii_lowercase());
            } else {
                result.push(c);
            }
            prev_is_sep = false;
        } else if !prev_is_sep && !result.ends_with('_') {
            result.push('_');
            prev_is_sep = true;
        }
    }
    result.trim_end_matches('_').to_string()
}

/// Standard default parameter descriptors used for mock, fallback, and dummy plugins.
#[must_use]
pub fn default_mock_plugin_descriptors() -> Vec<PluginParamDescriptor> {
    vec![
        PluginParamDescriptor::new(0, "gain", 0.0, 1.0, 1.0),
        PluginParamDescriptor::new(1, "cutoff", 20.0, 20000.0, 1000.0),
        PluginParamDescriptor::new(2, "resonance", 0.0, 1.0, 0.0),
        PluginParamDescriptor::new(3, "pan", -1.0, 1.0, 0.0),
        PluginParamDescriptor::new(4, "volume", 0.0, 1.0, 1.0),
        PluginParamDescriptor::new(5, "frequency", 20.0, 20000.0, 440.0),
        PluginParamDescriptor::new(12, "param_12", 0.0, 1.0, 0.5),
        PluginParamDescriptor::new(15, "param_15", 0.0, 1.0, 0.5),
    ]
}

/// Builds a case-insensitive, `snake_case` name-to-ID lookup map from parameter descriptors.
#[must_use]
pub fn build_param_name_map(
    descriptors: &[PluginParamDescriptor],
) -> hashbrown::HashMap<String, u32> {
    let mut map = hashbrown::HashMap::new();
    for desc in descriptors {
        map.insert(desc.name.to_ascii_lowercase(), desc.id);
        let snake = desc.normalized_name();
        if !snake.is_empty() {
            map.insert(snake, desc.id);
        }
        map.insert(format!("p{}", desc.id), desc.id);
        map.insert(format!("param_{}", desc.id), desc.id);
    }
    map
}

/// Maps a canonical plugin parameter index (`0..=10`) to its standard lower-case parameter name.
#[must_use]
pub const fn canonical_plugin_param_name_for_id(id: u32) -> Option<&'static str> {
    match id {
        0 => Some("gain"),
        1 => Some("cutoff"),
        2 => Some("resonance"),
        3 => Some("pan"),
        4 => Some("attack"),
        5 => Some("frequency"),
        6 => Some("volume"),
        7 => Some("release"),
        8 => Some("detune"),
        9 => Some("drive"),
        10 => Some("mix"),
        _ => None,
    }
}

/// Resolves a parameter name string (`"gain"`, `"cutoff"`, `"p12"`, `"param_15"`)
/// against `name_to_id` map or standard canonical parameter aliases.
#[must_use]
pub fn resolve_plugin_param_name(
    name_to_id: &hashbrown::HashMap<String, u32>,
    name: &str,
) -> Option<u32> {
    let trimmed = name.trim();
    let parsed_numeric_id = if let Some(digits) = trimmed
        .strip_prefix("param_")
        .or_else(|| trimmed.strip_prefix('p'))
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
    {
        match digits.parse::<u32>() {
            Ok(id) => Some(id),
            Err(err) => {
                crate::logging::debug!("Plugin param id overflow in '{trimmed}': {err}");
                None
            }
        }
    } else if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        match trimmed.parse::<u32>() {
            Ok(id) => Some(id),
            Err(err) => {
                crate::logging::debug!("Plugin param id overflow in '{trimmed}': {err}");
                None
            }
        }
    } else {
        None
    };
    if let Some(id) = parsed_numeric_id {
        if name_to_id.is_empty() || name_to_id.values().any(|&v| v == id) {
            return Some(id);
        }
        if let Some(canon_name) = canonical_plugin_param_name_for_id(id)
            && let Some(&mapped_id) = name_to_id.get(canon_name)
        {
            return Some(mapped_id);
        }
        return Some(id);
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(&id) = name_to_id.get(&lower) {
        return Some(id);
    }
    let snake = to_snake_case(trimmed);
    if let Some(&id) = name_to_id.get(&snake) {
        return Some(id);
    }
    match lower.as_str() {
        "gain" | "vol" | "volume" | "level" => name_to_id.get("gain").copied(),
        "cutoff" | "cut" | "frequency" | "freq" => name_to_id.get("cutoff").copied(),
        "resonance" | "res" | "q" => name_to_id.get("resonance").copied(),
        "pan" => name_to_id.get("pan").copied(),
        "attack" | "att" => name_to_id.get("attack").copied(),
        "decay" | "dec" => name_to_id.get("decay").copied(),
        "sustain" | "sus" => name_to_id.get("sustain").copied(),
        "release" | "rel" => name_to_id.get("release").copied(),
        "detune" | "spread" => name_to_id.get("detune").copied(),
        "drive" | "saturation" | "distortion" => name_to_id.get("drive").copied(),
        "mix" => name_to_id.get("mix").copied(),
        _ => None,
    }
}

/// Resolves a parameter name string against [`default_mock_plugin_descriptors`] for compile-time
/// script bindings before a live plugin instance is spawned.
#[must_use]
pub fn resolve_default_plugin_param_name(name: &str) -> Option<u32> {
    let default_map = build_param_name_map(&default_mock_plugin_descriptors());
    if let Some(id) = resolve_plugin_param_name(&default_map, name) {
        return Some(id);
    }
    match name.trim().to_ascii_lowercase().as_str() {
        "attack" | "att" => Some(4),
        "release" | "rel" => Some(7),
        "detune" | "spread" => Some(8),
        "drive" | "saturation" | "distortion" => Some(9),
        "mix" => Some(10),
        _ => None,
    }
}

/// Queries parameter descriptors from a freshly spawned daemon process before
/// the audio IPC loop takes ownership of stdin/stdout.
///
/// Sends `"PARAMS\n"` to `stdin`, flushes, and reads the response from `stdout`.
///
/// # Errors
///
/// Returns [`PluginHostError::RpcTimeout`] or [`PluginHostError::RpcDisconnected`] on I/O error.
pub fn query_daemon_parameters(
    stdin: &mut ChildStdin,
    stdout: &mut ChildStdout,
) -> Result<Vec<PluginParamDescriptor>, PluginHostError> {
    use std::io::{BufRead, BufReader, Write};

    if stdin.write_all(b"PARAMS\n").is_err() || stdin.flush().is_err() {
        return Err(PluginHostError::RpcDisconnected);
    }

    let mut reader = BufReader::new(stdout);
    let mut header_line = String::new();
    if reader.read_line(&mut header_line).is_err() {
        return Err(PluginHostError::RpcDisconnected);
    }

    let parts: Vec<&str> = header_line.split_whitespace().collect();
    if parts.is_empty() || parts[0] != "PARAMS" {
        return Ok(Vec::new());
    }

    let count: usize = match parts.get(1) {
        Some(raw) => match raw.parse::<usize>() {
            Ok(parsed) => parsed,
            Err(err) => {
                crate::logging::warn!("Invalid PARAMS count '{raw}' from daemon: {err}");
                0
            }
        },
        None => 0,
    };
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut descriptors = Vec::with_capacity(count);
    for _ in 0..count {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            break;
        }
        let p_parts: Vec<&str> = line.split_whitespace().collect();
        if p_parts.len() >= 5 {
            let id: u32 = match p_parts[0].parse() {
                Ok(parsed) => parsed,
                Err(err) => {
                    crate::logging::warn!("Invalid daemon param id '{}': {err}", p_parts[0]);
                    continue;
                }
            };
            let min: f64 = p_parts[1].parse().unwrap_or(0.0);
            let max: f64 = p_parts[2].parse().unwrap_or(1.0);
            let default_val: f64 = p_parts[3].parse().unwrap_or(0.0);
            let name = p_parts[4..].join(" ");
            descriptors.push(PluginParamDescriptor {
                id,
                name,
                min,
                max,
                default_value: default_val,
            });
        }
    }

    Ok(descriptors)
}

/// Deterministic in-memory fallback synthesizer for headless/mock plugin nodes
/// when no external plugin daemon is connected (`rpc_tx.is_none()`).
///
/// When MIDI `NoteOn` events arrive and no `audio_in` buffer is connected,
/// renders a clean sine tone at the note's equal-temperament frequency so
/// offline `Tona` tests and headless evaluation of `Vst3(...)` / `Clap(...)`
/// produce deterministic non-zero audio without requiring an external binary.
#[derive(Debug, Clone, Default)]
pub struct HeadlessPluginFallback {
    pub phase: f32,
    pub frequency: f32,
    pub amplitude: f32,
}

impl HeadlessPluginFallback {
    /// Updates fallback synth state from a slice of MIDI events.
    pub fn update_midi(&mut self, midi_events: &[crate::events::TimedMidiEvent]) {
        for ev in midi_events {
            self.apply_midi_event(&ev.event);
        }
    }

    /// Synthesizes a sine wave into `out_buf` if an instrument note is active
    /// and `out_buf` is completely silent.
    pub fn render_instrument_if_silent(
        &mut self,
        out_buf: &mut crate::graph::buffers::audio_buffer::AudioBuffer,
        sample_rate: f32,
    ) {
        if self.amplitude > 0.0
            && self.frequency > 0.0
            && out_buf.as_raw().iter().all(|&s| s == 0.0)
        {
            self.render_into(out_buf, sample_rate);
        }
    }

    /// Processes queued MIDI events and, if `has_audio_in` is false and a note is
    /// active, synthesizes a sine wave into `out_buf`.
    pub fn process_midi_and_render(
        &mut self,
        pending_midi: &mut Vec<crate::events::TimedMidiEvent>,
        port_midi: Option<&crate::events::MidiBuffer>,
        out_buf: &mut crate::graph::buffers::audio_buffer::AudioBuffer,
        has_audio_in: bool,
        sample_rate: f32,
    ) {
        for ev in pending_midi.drain(..) {
            self.apply_midi_event(&ev.event);
        }
        if let Some(m) = port_midi {
            for ev in m.as_vec() {
                self.apply_midi_event(&ev.event);
            }
        }
        if !has_audio_in && self.amplitude > 0.0 && self.frequency > 0.0 {
            self.render_into(out_buf, sample_rate);
        }
    }

    fn render_into(
        &mut self,
        out_buf: &mut crate::graph::buffers::audio_buffer::AudioBuffer,
        sample_rate: f32,
    ) {
        let sr = sample_rate.max(1.0);
        let phase_inc = self.frequency / sr;
        let channels = out_buf.channels().max(1);
        let frames = out_buf.frames();
        let raw = out_buf.as_raw_mut();
        for f in 0..frames {
            let sample = (self.phase * core::f32::consts::TAU).sin() * self.amplitude;
            self.phase = (self.phase + phase_inc).fract();
            for c in 0..channels {
                raw[f * channels + c] += sample;
            }
        }
    }

    fn apply_midi_event(&mut self, event: &crate::events::MidiEvent) {
        match *event {
            crate::events::MidiEvent::NoteOn { note, velocity, .. } => {
                if velocity > 0.0 {
                    self.frequency = 440.0 * 2.0_f32.powf((f32::from(note) - 69.0) / 12.0);
                    let norm_vel = if velocity > 1.0 {
                        (velocity / 127.0).clamp(0.0, 1.0)
                    } else {
                        velocity.clamp(0.0, 1.0)
                    };
                    self.amplitude = norm_vel * 0.25;
                } else {
                    self.amplitude = 0.0;
                }
            }
            crate::events::MidiEvent::NoteOff { .. } => {
                self.amplitude = 0.0;
            }
            _ => {}
        }
    }
}

// SHM ring buffer creation & helpers

/// Creates and initialises an SHM ring buffer with zeroed head/tail.
///
/// # Errors
///
/// Returns [`PluginHostError::ShmCreationFailed`] if memory allocation fails.
///
/// # Panics
///
/// Panics if the SHM base pointer is not properly aligned.
pub fn create_shm_buffer(size: usize) -> Result<(ShmRingBuffer, String), PluginHostError> {
    let header_size = std::mem::size_of::<ShmHeader>();
    if size < header_size {
        return Err(PluginHostError::ShmCreationFailed(format!(
            "Requested SHM size {size} is smaller than ShmHeader ({header_size} bytes)"
        )));
    }
    let mmap =
        ShmRingBuffer::create("tona_shm", size).map_err(PluginHostError::ShmCreationFailed)?;
    let shm_name = mmap.name.clone();

    let ptr = mmap.as_ptr();
    assert!(
        ptr.align_offset(std::mem::align_of::<ShmHeader>()) == 0,
        "SHM base pointer is not aligned to ShmHeader"
    );
    let header_ptr: *const ShmHeader = ptr.cast::<()>().cast::<ShmHeader>();
    // SAFETY: Newly allocated OS-page-aligned SHM buffer of at least `size_of::<ShmHeader>()`
    // bytes; initialized through shared `&ShmHeader` atomic stores (zero `&mut ShmHeader` aliasing).
    unsafe {
        let header = &*header_ptr;
        header.head.store(0, Ordering::Relaxed);
        header.tail.store(0, Ordering::Relaxed);
    }

    Ok((mmap, shm_name))
}

/// Snapshot of the ring buffer header state used during `process()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShmState {
    pub head: usize,
    pub tail: usize,
    /// Byte offset where data begins (always 16 — size of `ShmHeader`).
    pub data_start: usize,
    /// Total data capacity in bytes (`mmap.len() - data_start`).
    pub data_capacity: usize,
}

/// Reads the SHM header atomically and computes derived ring-buffer metrics.
///
/// # Safety
///
/// `mmap` must point to a valid mapped `ShmRingBuffer` whose start is aligned to `ShmHeader`
/// and contains an initialized `ShmHeader`.
///
/// # Panics
///
/// Panics if the SHM base pointer is not properly aligned.
#[must_use]
pub unsafe fn read_shm_state(mmap: &ShmRingBuffer) -> ShmState {
    let data_start = std::mem::size_of::<ShmHeader>();
    assert!(
        mmap.len() >= data_start,
        "SHM buffer smaller than ShmHeader"
    );
    let ptr = mmap.as_ptr();
    assert!(
        ptr.align_offset(std::mem::align_of::<ShmHeader>()) == 0,
        "SHM base pointer is not aligned to ShmHeader"
    );
    let header_ptr: *const ShmHeader = ptr.cast::<()>().cast::<ShmHeader>();
    // SAFETY: Caller guarantees `mmap` is a valid shared memory mapping with an initialized
    // `ShmHeader`; alignment and size are checked above; only shared atomic loads are issued.
    let header = unsafe { &*header_ptr };
    let head = header.head.load(Ordering::Acquire);
    let tail = header.tail.load(Ordering::Acquire);
    let reserved = shm_state_reserved_size(mmap.len());
    let data_capacity = mmap.len().saturating_sub(data_start + reserved);
    ShmState {
        head,
        tail,
        data_start,
        data_capacity,
    }
}

/// Computes the write offset in the ring buffer.
///
/// Returns `Some(write_offset)` if there is room for `required_bytes`, or
/// `None` if the buffer is too full.
#[must_use]
pub const fn compute_write_offset(shm: &ShmState, required_bytes: usize) -> Option<usize> {
    let available = if shm.head >= shm.tail {
        shm.data_capacity - shm.head + shm.tail - 1
    } else {
        shm.tail - shm.head - 1
    };

    if available < required_bytes {
        return None;
    }

    let mut write_offset = shm.head;
    if write_offset + required_bytes > shm.data_capacity {
        // Need to wrap around.
        if required_bytes >= shm.tail {
            return None;
        }
        write_offset = 0;
    } else if shm.tail > shm.head && write_offset + required_bytes >= shm.tail {
        return None;
    }

    Some(write_offset)
}

/// Writes audio sample data to the SHM region, clamping to `data.len() * 4`
/// and zero-filling any trailing bytes up to `byte_len`.
///
/// # Safety
///
/// * `offset` is the absolute byte offset into the mmap (`data_start + write_offset`).
/// * `offset + byte_len` must not exceed `mmap.len()`.
pub unsafe fn write_audio_to_shm(
    mmap: &mut ShmRingBuffer,
    offset: usize,
    data: &[f32],
    byte_len: usize,
) {
    let max_data_bytes = data.len().saturating_mul(std::mem::size_of::<f32>());
    let max_mmap_bytes = mmap.len().saturating_sub(offset);
    let target_bytes = byte_len.min(max_mmap_bytes);
    let copy_bytes = target_bytes.min(max_data_bytes);
    // SAFETY: `copy_bytes` is clamped to both `data` byte length and remaining `mmap` capacity.
    unsafe {
        std::ptr::copy_nonoverlapping(
            data.as_ptr().cast::<u8>(),
            mmap.as_mut_ptr().add(offset),
            copy_bytes,
        );
        if target_bytes > copy_bytes {
            std::ptr::write_bytes(
                mmap.as_mut_ptr().add(offset + copy_bytes),
                0,
                target_bytes - copy_bytes,
            );
        }
    }
}

/// Zero-fills `byte_len` bytes in the SHM region starting at `offset`.
///
/// Used when an instrument plugin has no `audio_in` buffer connected so the
/// out-of-process daemon never reads stale ring-buffer bytes as audio input.
///
/// # Safety
///
/// * `offset` is the absolute byte offset into the mmap (`data_start + write_offset`).
/// * `offset + byte_len` must not exceed `mmap.len()`.
pub unsafe fn write_zeros_to_shm(mmap: &mut ShmRingBuffer, offset: usize, byte_len: usize) {
    let fill_bytes = byte_len.min(mmap.len().saturating_sub(offset));
    // SAFETY: `fill_bytes` is clamped to `mmap.len() - offset`.
    unsafe {
        std::ptr::write_bytes(mmap.as_mut_ptr().add(offset), 0, fill_bytes);
    }
}

/// Reads processed audio data from the SHM region back into `dest`, clamping
/// to `dest.len() * 4`.
///
/// # Safety
///
/// * `offset` is the absolute byte offset into the mmap.
/// * `offset + byte_len` must not exceed `mmap.len()`.
pub unsafe fn read_audio_from_shm(
    mmap: &ShmRingBuffer,
    offset: usize,
    dest: &mut [f32],
    byte_len: usize,
) {
    let max_dest_bytes = dest.len().saturating_mul(std::mem::size_of::<f32>());
    let max_mmap_bytes = mmap.len().saturating_sub(offset);
    let copy_bytes = byte_len.min(max_dest_bytes).min(max_mmap_bytes);
    // SAFETY: `copy_bytes` is clamped to both `dest` byte capacity and remaining `mmap` length.
    unsafe {
        std::ptr::copy_nonoverlapping(
            mmap.as_ptr().add(offset),
            dest.as_mut_ptr().cast::<u8>(),
            copy_bytes,
        );
    }
}

/// Advances the ring buffer head after a successful process round-trip.
///
/// # Panics
///
/// Panics if the SHM base pointer is not properly aligned to `ShmHeader`.
///
/// # Safety
///
/// `mmap` must point to a valid `ShmRingBuffer` with an initialized `ShmHeader`.
pub unsafe fn advance_shm_head(
    mmap: &ShmRingBuffer,
    write_offset: usize,
    consumed_bytes: usize,
    data_capacity: usize,
) {
    if data_capacity == 0 {
        return;
    }
    assert!(
        mmap.len() >= std::mem::size_of::<ShmHeader>(),
        "SHM buffer smaller than ShmHeader"
    );
    let ptr = mmap.as_ptr();
    assert!(
        ptr.align_offset(std::mem::align_of::<ShmHeader>()) == 0,
        "SHM base pointer is not aligned to ShmHeader"
    );
    let header_ptr: *const ShmHeader = ptr.cast::<()>().cast::<ShmHeader>();
    // SAFETY: Caller guarantees `mmap` maps a valid initialized `ShmHeader`. Accessed strictly via
    // shared `&ShmHeader` with `Ordering::Release` atomic store (never `&mut ShmHeader` over concurrent SHM).
    let header = unsafe { &*header_ptr };
    let new_head = write_offset.saturating_add(consumed_bytes) % data_capacity;
    header.head.store(new_head, Ordering::Release);
}

// Spin-poll

/// Spin-polls a crossbeam receiver until an accepted message arrives or times out.
///
/// Non-accepted results are discarded. Returns `None` on timeout or disconnect.
pub fn spin_poll_recv<T>(
    rx: &crossbeam_channel::Receiver<T>,
    accept: impl Fn(&T) -> bool,
) -> Option<T> {
    match spin_poll_recv_result(rx, accept) {
        Ok(val) => Some(val),
        Err(err) => {
            crate::logging::debug!("spin_poll_recv failed: {err}");
            None
        }
    }
}

/// Spin-polls a crossbeam receiver with typed error reporting.
///
/// # Errors
///
/// Returns [`PluginHostError::RpcTimeout`] on timeout or [`PluginHostError::RpcDisconnected`] on disconnect.
pub fn spin_poll_recv_result<T>(
    rx: &crossbeam_channel::Receiver<T>,
    accept: impl Fn(&T) -> bool,
) -> Result<T, PluginHostError> {
    let mut spin_iters: usize = 0;
    loop {
        match rx.try_recv() {
            Ok(val) => {
                if accept(&val) {
                    return Ok(val);
                }
                // Discard non-matching results (e.g. Latency/Tail/State replies
                // that slipped through between frames).
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {
                spin_iters += 1;
                if spin_iters >= MAX_SPINS {
                    return Err(PluginHostError::RpcTimeout);
                }
                if spin_iters.is_multiple_of(1024) {
                    std::thread::yield_now();
                    continue;
                }
                core::hint::spin_loop();
            }
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                return Err(PluginHostError::RpcDisconnected);
            }
        }
    }
}

// Daemon spawn helpers

/// Spawns a thread that reads stderr from a child process line-by-line and
/// forwards each line to `eprintln!` with `label` as a prefix.
pub fn spawn_stderr_reader(stderr: ChildStderr, label: &'static str) {
    thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stderr);
        let mut line = String::new();
        loop {
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    eprintln!("{label}: {}", line.trim());
                    line.clear();
                }
                Err(e) => {
                    crate::logging::warn!("{label}: error reading daemon stderr: {e}");
                    break;
                }
            }
        }
    });
}

/// Configuration for [`spawn_daemon`].
#[derive(Debug, Clone, Copy)]
pub struct DaemonConfig<'a> {
    /// Name of the daemon binary (e.g. `"tonband-plugin-host"`).
    pub daemon_name: &'a str,
    /// Requested SHM ring buffer size in bytes.
    pub shm_size: usize,
    /// Optional plugin path to pass as the second CLI argument.
    pub plugin_path: Option<&'a str>,
    /// Label for stderr logging (e.g. `"VST3 Daemon stderr"`).
    pub stderr_label: &'static str,
}

/// Handle returned by [`spawn_daemon`] on success.
#[derive(Debug)]
pub struct DaemonHandle {
    pub pid: u32,
    pub shm_name: String,
    pub mmap: ShmRingBuffer,
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub child: Child,
}

/// Spawns a daemon process with SHM and pipe setup.
///
/// 1. Resolves the daemon binary path.
/// 2. Creates an SHM ring buffer of `config.shm_size` bytes.
/// 3. Launches the daemon with `shm_name` (and optionally `plugin_path`) args.
/// 4. Grabs stdin/stdout/stderr pipes and spawns a stderr reader thread.
///
/// Returns `None` if any step fails (errors are logged).
#[must_use]
pub fn spawn_daemon(config: DaemonConfig<'_>) -> Option<DaemonHandle> {
    if is_plugin_daemon_sandbox_active() {
        crate::logging::warn!(
            "Refusing to spawn plugin daemon '{}' inside server plugin sandbox",
            config.daemon_name
        );
        return None;
    }
    // Destructure the (Copy) config into its component fields for local use.
    let DaemonConfig {
        daemon_name,
        shm_size,
        plugin_path,
        stderr_label,
    } = config;
    let daemon_path = resolve_daemon_path(daemon_name);

    let (mmap, shm_name) = match create_shm_buffer(shm_size) {
        Ok(pair) => pair,
        Err(e) => {
            crate::logging::error!("Failed to create SHM Ring Buffer: {e:?}");
            return None;
        }
    };

    let mut cmd = Command::new(&daemon_path);
    if std::env::var_os("TONARACK_HEADLESS").is_none() {
        cmd.env("TONARACK_HEADLESS", "1");
    }
    cmd.arg(&shm_name);
    if let Some(path) = plugin_path
        && !path.is_empty()
    {
        cmd.arg(path);
    }

    let mut child_process = match cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                crate::logging::debug!(
                    "Optional plugin daemon {} not found: {e:?}",
                    daemon_path.display()
                );
            } else {
                crate::logging::error!("Failed to spawn daemon {}: {e:?}", daemon_path.display());
            }
            return None;
        }
    };

    let pid = child_process.id();

    let stdin = child_process.stdin.take().or_else(|| {
        crate::logging::error!("{stderr_label}: failed to take stdin");
        None
    })?;
    let stdout = child_process.stdout.take().or_else(|| {
        crate::logging::error!("{stderr_label}: failed to take stdout");
        None
    })?;
    let stderr = child_process.stderr.take().or_else(|| {
        crate::logging::error!("{stderr_label}: failed to take stderr");
        None
    })?;

    spawn_stderr_reader(stderr, stderr_label);

    Some(DaemonHandle {
        pid,
        shm_name,
        mmap,
        stdin,
        stdout,
        child: child_process,
    })
}

// Parameter validation

// State load helper

/// Copies plugin state bytes into the reserved state region at the tail of the SHM mapping.
///
/// # Errors
///
/// Returns an error string if `state` exceeds the reserved state capacity.
pub fn prepare_state_in_shm(
    mmap: &mut ShmRingBuffer,
    state: &[u8],
) -> Result<(usize, usize), String> {
    let len = state.len();
    let header_size = std::mem::size_of::<ShmHeader>();
    let max_size = shm_state_reserved_size(mmap.len()).min(mmap.len().saturating_sub(header_size));
    if len > max_size {
        return Err(PluginHostError::StateTooLarge {
            state_size: len,
            max_size,
        }
        .to_string());
    }
    let Some(offset) = mmap
        .len()
        .checked_sub(len)
        .filter(|&off| off >= header_size)
    else {
        return Err(PluginHostError::StateTooLarge {
            state_size: len,
            max_size,
        }
        .to_string());
    };
    if len > 0 {
        // SAFETY: `offset >= header_size` and `offset + len == mmap.len()` verified above.
        unsafe {
            std::ptr::copy_nonoverlapping(state.as_ptr(), mmap.as_mut_ptr().add(offset), len);
        }
    }
    Ok((offset, len))
}

// Aux bus helper

/// Reads a single auxiliary output bus from the SHM region into a new audio
/// buffer obtained from `pool`.
///
/// * `mmap` — the shared memory region.
/// * `aux_base` — absolute byte offset where aux bus data starts.
/// * `bus_index` — zero-based index of the aux bus to read.
/// * `aux_byte_len` — byte size of each individual aux bus region.
/// * `pool` — buffer pool for allocation.
/// * `frames` / `channels` — audio dimensions.
pub fn read_aux_bus_from_shm(
    mmap: &ShmRingBuffer,
    aux_base: usize,
    bus_index: usize,
    aux_byte_len: usize,
    pool: &mut crate::buffer_pool::AudioBufferPool,
    frames: usize,
    channels: usize,
) -> crate::AudioBuffer {
    let mut aux = pool.get_audio_buffer(frames, channels);
    let aux_data = aux.as_raw_mut();
    let offset = aux_base + bus_index * aux_byte_len;
    // SAFETY: `read_audio_from_shm` clamps the copy length to both `aux_data` and `mmap` bounds.
    unsafe {
        read_audio_from_shm(mmap, offset, aux_data, aux_byte_len);
    }
    aux
}

#[cfg(test)]
mod tests;
