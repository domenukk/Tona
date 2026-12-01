//! Bidirectional native hardware MIDI (`midir`) manager and C-ABI FFI bridge (`M40.6`).
//!
//! Provides real-time lock-free MIDI input enumeration, subscription, and packet draining
//! alongside cached MIDI output connections for controller LED and motorized-fader feedback.
//! Gracefully handles headless systems with zero ALSA/CoreMIDI/WinMM sequencer devices.

use alloc::{
    collections::{BTreeMap, VecDeque},
    format,
    string::{String, ToString},
    sync::Arc,
    vec::Vec,
};
use core::{
    fmt,
    sync::atomic::{AtomicU64, Ordering},
};

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};

/// Client name advertised to the host OS MIDI subsystem (ALSA / `CoreMIDI` / `WinMM`).
pub const MIDI_CLIENT_NAME: &str = "Tona Studio MIDI";

/// Per-port lock-free SPSC ring capacity in MIDI packets.
pub const DEFAULT_MIDI_RING_CAPACITY: usize = 1024;

/// Maximum inline byte payload for zero-allocation lock-free MIDI callback delivery.
pub const MAX_INLINE_MIDI_BYTES: usize = 16;

/// Maximum events drained in a single FFI poll call to bound allocation size.
const MAX_POLL_BATCH: usize = 4096;

/// Maximum outbound feedback packets retained per loopback port before evicting oldest entries.
pub const MAX_LOOPBACK_OUTBOUND_LOG: usize = 4096;

/// Prefix for hardware `midir` input port IDs.
pub const HW_INPUT_ID_PREFIX: &str = "midir_in:";

/// Prefix for hardware `midir` output port IDs.
pub const HW_OUTPUT_ID_PREFIX: &str = "midir_out:";

/// Prefix for in-process loopback input port IDs.
pub const LOOPBACK_INPUT_ID_PREFIX: &str = "loopback_in:";

/// Prefix for in-process loopback output port IDs.
pub const LOOPBACK_OUTPUT_ID_PREFIX: &str = "loopback_out:";

/// FFI error code: null pointer passed across C ABI.
pub const MIDI_FFI_ERR_NULL_PTR: i32 = -1;
/// FFI error code: empty or invalid MIDI packet bytes.
pub const MIDI_FFI_ERR_INVALID_PACKET: i32 = -2;
/// FFI error code: target output/input port ID not found.
pub const MIDI_FFI_ERR_PORT_NOT_FOUND: i32 = -3;
/// FFI error code: OS MIDI driver rejected outbound send or ring was full.
pub const MIDI_FFI_ERR_IO: i32 = -4;
/// FFI error code: mutex poisoned or unwind caught across C ABI.
pub const MIDI_FFI_ERR_INTERNAL: i32 = -5;

/// Copy-only, stack-allocated MIDI packet pushed from `midir`'s real-time callback with zero heap allocs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineMidiPacket {
    /// Driver-reported timestamp in microseconds.
    pub timestamp_us: u64,
    /// Number of valid bytes in [`Self::bytes`] (`1..=MAX_INLINE_MIDI_BYTES`).
    pub len: u8,
    /// Inline raw MIDI 1.0 packet bytes.
    pub bytes: [u8; MAX_INLINE_MIDI_BYTES],
}

impl InlineMidiPacket {
    /// Packs `raw` into a fixed-size [`InlineMidiPacket`], returning `None` if empty or larger
    /// than [`MAX_INLINE_MIDI_BYTES`].
    #[must_use]
    pub fn from_slice(timestamp_us: u64, raw: &[u8]) -> Option<Self> {
        if raw.is_empty() || raw.len() > MAX_INLINE_MIDI_BYTES {
            return None;
        }
        let mut bytes = [0u8; MAX_INLINE_MIDI_BYTES];
        bytes[..raw.len()].copy_from_slice(raw);
        Some(Self {
            timestamp_us,
            len: raw.len() as u8,
            bytes,
        })
    }

    /// Borrows the active MIDI payload slice.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

/// Direction of a native MIDI port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiPortDirection {
    /// Hardware or loopback MIDI input port (controller -> DAW).
    Input,
    /// Hardware or loopback MIDI output port (DAW -> controller LEDs / motorized faders).
    Output,
}

/// Availability status of the OS MIDI input or output driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MidiBackendStatus {
    /// OS MIDI driver initialized cleanly (may have 0 or more attached ports).
    Ready,
    /// OS MIDI driver could not initialize (e.g. headless host without `/dev/snd/seq`).
    Unavailable {
        /// Human-readable driver error reason.
        reason: String,
    },
}

/// Metadata describing a discovered native MIDI input or output port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMidiPortInfo {
    /// Stable port identifier (`midir_in:<idx>:<name>` or `midir_out:<idx>:<name>`).
    pub id: String,
    /// Human-readable port name reported by the OS MIDI subsystem.
    pub name: String,
    /// Port direction (`input` or `output`).
    pub direction: MidiPortDirection,
    /// Whether an active subscription or output connection is currently open.
    pub is_connected: bool,
    /// True for an in-process bidirectional loopback endpoint.
    pub is_loopback: bool,
}

/// Snapshot returned by [`NativeMidiManager::enumerate_ports`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMidiPortSnapshot {
    /// Status of the OS MIDI input subsystem.
    pub input_status: MidiBackendStatus,
    /// Status of the OS MIDI output subsystem.
    pub output_status: MidiBackendStatus,
    /// Discovered input and output endpoints.
    pub ports: Vec<NativeMidiPortInfo>,
}

/// Summary returned by [`NativeMidiManager::subscribe_all_inputs`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMidiSubscribeReport {
    /// Total active input subscriptions (including already-open subscriptions).
    pub subscribed_count: usize,
    /// Port IDs of all active input subscriptions.
    pub subscribed_port_ids: Vec<String>,
    /// Input subsystem status observed during enumeration.
    pub input_status: MidiBackendStatus,
    /// Non-fatal per-port connection errors logged during subscription.
    pub errors: Vec<String>,
}

/// Classified MIDI 1.0 packet kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiPacketKind {
    /// Note Off (`0x8n` or `0x9n` with zero velocity).
    NoteOff,
    /// Note On (`0x9n` with non-zero velocity).
    NoteOn,
    /// Polyphonic key pressure (`0xAn`).
    PolyAftertouch,
    /// Control Change (`0xBn`).
    ControlChange,
    /// Program Change (`0xCn`).
    ProgramChange,
    /// Channel pressure (`0xDn`).
    ChannelAftertouch,
    /// 14-bit Pitch Bend (`0xEn`).
    PitchBend,
    /// System Exclusive (`0xF0..=0xF7`).
    SysEx,
    /// System Common (`0xF1..=0xF6`).
    SystemCommon,
    /// System Real-Time (`0xF8..=0xFF`, e.g. Clock/Start/Continue/Stop).
    SystemRealTime,
}

/// Decoded MIDI event drained from a subscribed input port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivedMidiEvent {
    /// Source port identifier.
    pub port_id: String,
    /// Source port display name.
    pub port_name: String,
    /// Driver timestamp in microseconds.
    pub timestamp_us: u64,
    /// Classified MIDI 1.0 message kind.
    pub kind: MidiPacketKind,
    /// 0-based MIDI channel (`0..=15`) for channel voice messages (`0` for system messages).
    pub channel: u8,
    /// First 7-bit data byte (note number, CC number, program, or LSB).
    pub data1: u8,
    /// Second 7-bit data byte (velocity, CC value, or MSB).
    pub data2: u8,
    /// Signed 14-bit centered pitch bend (`-8192..=8191`) when `kind == PitchBend`, else `0`.
    pub pitch_bend: i16,
    /// Exact raw MIDI packet bytes.
    pub bytes: Vec<u8>,
}

/// Snapshot returned by [`NativeMidiManager::drain_events`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMidiPollSnapshot {
    /// Ordered incoming MIDI events captured since the previous drain.
    pub events: Vec<ReceivedMidiEvent>,
    /// Cumulative packets dropped across all ports due to full ring or oversized `SysEx`.
    pub dropped_packets: u64,
}

/// Pair of port identifiers created by [`NativeMidiManager::attach_loopback`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopbackPortPair {
    /// Loopback input port ID (controller -> DAW).
    pub input_port_id: String,
    /// Loopback output port ID (DAW -> controller feedback).
    pub output_port_id: String,
    /// Display name shared by both ports.
    pub name: String,
}

/// Structured error returned by native MIDI operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeMidiError {
    /// Packet failed MIDI 1.0 status/data framing validation.
    InvalidPacket(String),
    /// Requested port identifier was not found among available endpoints.
    PortNotFound(String),
    /// Lock-free input ring was at capacity.
    RingFull(String),
    /// Underlying OS MIDI backend failed to initialize or send.
    BackendError(String),
}

impl fmt::Display for NativeMidiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPacket(msg) => write!(f, "invalid MIDI packet: {msg}"),
            Self::PortNotFound(id) => write!(f, "MIDI port not found: '{id}'"),
            Self::RingFull(id) => write!(f, "MIDI input ring full on port '{id}'"),
            Self::BackendError(msg) => write!(f, "native MIDI backend error: {msg}"),
        }
    }
}

impl std::error::Error for NativeMidiError {}

impl NativeMidiError {
    pub(crate) const fn ffi_code(&self) -> i32 {
        match self {
            Self::InvalidPacket(_) => MIDI_FFI_ERR_INVALID_PACKET,
            Self::PortNotFound(_) => MIDI_FFI_ERR_PORT_NOT_FOUND,
            Self::RingFull(_) | Self::BackendError(_) => MIDI_FFI_ERR_IO,
        }
    }
}

/// Validates a complete outbound/inbound MIDI 1.0 message slice before transmission.
///
/// # Errors
/// Returns [`NativeMidiError::InvalidPacket`] if the packet is empty, lacks a leading status byte,
/// has the wrong byte count for its status, or contains data bytes with MSB set.
pub fn validate_midi_packet(bytes: &[u8]) -> Result<MidiPacketKind, NativeMidiError> {
    let Some(&status) = bytes.first() else {
        return Err(NativeMidiError::InvalidPacket("empty packet".to_string()));
    };
    if status & 0x80 == 0 {
        return Err(NativeMidiError::InvalidPacket(format!(
            "missing status byte (leading byte 0x{status:02X} has MSB 0)"
        )));
    }
    if status >= 0xF8 {
        if bytes.len() != 1 {
            return Err(NativeMidiError::InvalidPacket(format!(
                "system real-time 0x{status:02X} must be 1 byte, got {}",
                bytes.len()
            )));
        }
        return Ok(MidiPacketKind::SystemRealTime);
    }
    if status == 0xF0 {
        if bytes.len() < 2 || bytes.last().copied() != Some(0xF7) {
            return Err(NativeMidiError::InvalidPacket(
                "SysEx packet must start with 0xF0 and end with 0xF7".to_string(),
            ));
        }
        if bytes[1..bytes.len() - 1].iter().any(|&b| b & 0x80 != 0) {
            return Err(NativeMidiError::InvalidPacket(
                "SysEx payload bytes must be 7-bit (< 0x80)".to_string(),
            ));
        }
        return Ok(MidiPacketKind::SysEx);
    }
    let (expected_len, kind) = match status & 0xF0 {
        0x80 => (3usize, MidiPacketKind::NoteOff),
        0x90 => {
            let is_zero_vel = bytes.get(2).copied() == Some(0);
            (
                3,
                if is_zero_vel {
                    MidiPacketKind::NoteOff
                } else {
                    MidiPacketKind::NoteOn
                },
            )
        }
        0xA0 => (3, MidiPacketKind::PolyAftertouch),
        0xB0 => (3, MidiPacketKind::ControlChange),
        0xC0 => (2, MidiPacketKind::ProgramChange),
        0xD0 => (2, MidiPacketKind::ChannelAftertouch),
        0xE0 => (3, MidiPacketKind::PitchBend),
        0xF0 => {
            let sys_len = match status {
                0xF2 => 3,
                0xF1 | 0xF3 => 2,
                0xF6 => 1,
                _ => {
                    return Err(NativeMidiError::InvalidPacket(format!(
                        "unsupported system status byte 0x{status:02X}"
                    )));
                }
            };
            (sys_len, MidiPacketKind::SystemCommon)
        }
        _ => {
            return Err(NativeMidiError::InvalidPacket(format!(
                "unrecognized status byte 0x{status:02X}"
            )));
        }
    };
    if bytes.len() != expected_len {
        return Err(NativeMidiError::InvalidPacket(format!(
            "status 0x{status:02X} expects {expected_len} bytes, got {}",
            bytes.len()
        )));
    }
    if bytes[1..].iter().any(|&b| b & 0x80 != 0) {
        return Err(NativeMidiError::InvalidPacket(
            "MIDI data bytes must be 7-bit (< 0x80)".to_string(),
        ));
    }
    Ok(kind)
}

fn decode_received_packet(
    port_id: &str,
    port_name: &str,
    pkt: &InlineMidiPacket,
) -> Option<ReceivedMidiEvent> {
    let raw = pkt.as_slice();
    let kind = match validate_midi_packet(raw) {
        Ok(k) => k,
        Err(err) => {
            tracing::debug!("Dropping malformed incoming MIDI packet on '{port_name}': {err}");
            return None;
        }
    };
    let status = raw[0];
    let channel = if status < 0xF0 { status & 0x0F } else { 0 };
    let data1 = raw.get(1).map_or(0, |&b| b & 0x7F);
    let data2 = raw.get(2).map_or(0, |&b| b & 0x7F);
    let pitch_bend = if kind == MidiPacketKind::PitchBend {
        let raw14 = (i16::from(data2) << 7) | i16::from(data1);
        raw14 - 8192
    } else {
        0
    };
    Some(ReceivedMidiEvent {
        port_id: port_id.to_string(),
        port_name: port_name.to_string(),
        timestamp_us: pkt.timestamp_us,
        kind,
        channel,
        data1,
        data2,
        pitch_bend,
        bytes: raw.to_vec(),
    })
}

struct InputSubscription {
    port_id: String,
    port_name: String,
    consumer: Consumer<InlineMidiPacket>,
    dropped: Arc<AtomicU64>,
    hw_connection: Option<MidiInputConnection<()>>,
}

struct LoopbackEndpoint {
    name: String,
    input_port_id: String,
    output_port_id: String,
    input_producer: Producer<InlineMidiPacket>,
    input_dropped: Arc<AtomicU64>,
    outbound_log: VecDeque<Vec<u8>>,
}

impl LoopbackEndpoint {
    fn record_outbound(&mut self, bytes: &[u8]) {
        if self.outbound_log.len() >= MAX_LOOPBACK_OUTBOUND_LOG {
            self.outbound_log.pop_front();
        }
        self.outbound_log.push_back(bytes.to_vec());
    }
}

/// Manages bidirectional `midir` hardware MIDI I/O plus deterministic in-process loopback ports.
pub struct NativeMidiManager {
    input_subs: Vec<InputSubscription>,
    output_conns: BTreeMap<String, MidiOutputConnection>,
    loopbacks: Vec<LoopbackEndpoint>,
    next_loopback_idx: usize,
    pub(crate) last_error: Option<String>,
}

impl fmt::Debug for NativeMidiManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeMidiManager")
            .field("subscribed_inputs", &self.input_subs.len())
            .field("open_outputs", &self.output_conns.len())
            .field("loopbacks", &self.loopbacks.len())
            .finish_non_exhaustive()
    }
}

impl Default for NativeMidiManager {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeMidiManager {
    /// Creates an idle [`NativeMidiManager`] with zero open OS connections.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            input_subs: Vec::new(),
            output_conns: BTreeMap::new(),
            loopbacks: Vec::new(),
            next_loopback_idx: 0,
            last_error: None,
        }
    }

    /// Returns the most recent diagnostic error recorded by this manager, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Enumerates all native `midir` input and output ports alongside any attached loopback ports.
    ///
    /// Never panics on headless systems lacking ALSA sequencer / `CoreMIDI` / `WinMM` support.
    pub fn enumerate_ports(&mut self) -> NativeMidiPortSnapshot {
        let mut ports = Vec::new();

        let input_status = match MidiInput::new(MIDI_CLIENT_NAME) {
            Ok(midi_in) => {
                for (idx, port) in midi_in.ports().iter().enumerate() {
                    let name = midi_in.port_name(port).unwrap_or_else(|err| {
                        tracing::debug!("MIDI input port {idx} name lookup failed: {err}");
                        format!("MIDI Input {idx}")
                    });
                    let id = format!("{HW_INPUT_ID_PREFIX}{idx}:{name}");
                    let is_connected = self.input_subs.iter().any(|s| s.port_id == id);
                    ports.push(NativeMidiPortInfo {
                        id,
                        name,
                        direction: MidiPortDirection::Input,
                        is_connected,
                        is_loopback: false,
                    });
                }
                MidiBackendStatus::Ready
            }
            Err(err) => {
                let reason = err.to_string();
                tracing::debug!("midir MidiInput unavailable on host: {reason}");
                MidiBackendStatus::Unavailable { reason }
            }
        };

        let output_status = match MidiOutput::new(MIDI_CLIENT_NAME) {
            Ok(midi_out) => {
                for (idx, port) in midi_out.ports().iter().enumerate() {
                    let name = midi_out.port_name(port).unwrap_or_else(|err| {
                        tracing::debug!("MIDI output port {idx} name lookup failed: {err}");
                        format!("MIDI Output {idx}")
                    });
                    let id = format!("{HW_OUTPUT_ID_PREFIX}{idx}:{name}");
                    let is_connected = self.output_conns.contains_key(&id);
                    ports.push(NativeMidiPortInfo {
                        id,
                        name,
                        direction: MidiPortDirection::Output,
                        is_connected,
                        is_loopback: false,
                    });
                }
                MidiBackendStatus::Ready
            }
            Err(err) => {
                let reason = err.to_string();
                tracing::debug!("midir MidiOutput unavailable on host: {reason}");
                MidiBackendStatus::Unavailable { reason }
            }
        };

        for lb in &self.loopbacks {
            ports.push(NativeMidiPortInfo {
                id: lb.input_port_id.clone(),
                name: lb.name.clone(),
                direction: MidiPortDirection::Input,
                is_connected: true,
                is_loopback: true,
            });
            ports.push(NativeMidiPortInfo {
                id: lb.output_port_id.clone(),
                name: lb.name.clone(),
                direction: MidiPortDirection::Output,
                is_connected: true,
                is_loopback: true,
            });
        }

        NativeMidiPortSnapshot {
            input_status,
            output_status,
            ports,
        }
    }

    /// Subscribes to every available hardware `midir` input port using dedicated lock-free SPSC
    /// rings so real-time callback threads never allocate or block on mutexes.
    pub fn subscribe_all_inputs(&mut self) -> NativeMidiSubscribeReport {
        let mut errors = Vec::new();
        let input_status = match MidiInput::new(MIDI_CLIENT_NAME) {
            Ok(enumerator) => {
                for (idx, port) in enumerator.ports().iter().enumerate() {
                    let name = enumerator.port_name(port).unwrap_or_else(|err| {
                        tracing::debug!("MIDI input port {idx} name lookup failed: {err}");
                        format!("MIDI Input {idx}")
                    });
                    let port_id = format!("{HW_INPUT_ID_PREFIX}{idx}:{name}");
                    if self.input_subs.iter().any(|s| s.port_id == port_id) {
                        continue;
                    }
                    let mut client = match MidiInput::new(&format!("{MIDI_CLIENT_NAME} In {idx}")) {
                        Ok(c) => c,
                        Err(err) => {
                            let msg = format!("failed creating MidiInput for '{name}': {err}");
                            tracing::warn!("{msg}");
                            errors.push(msg);
                            continue;
                        }
                    };
                    client.ignore(Ignore::None);
                    let (mut producer, consumer) =
                        RingBuffer::<InlineMidiPacket>::new(DEFAULT_MIDI_RING_CAPACITY);
                    let dropped = Arc::new(AtomicU64::new(0));
                    let cb_dropped = Arc::clone(&dropped);
                    let conn_label = format!("tona-studio-in-{idx}");
                    match client.connect(
                        port,
                        &conn_label,
                        move |timestamp_us, message, ()| {
                            if let Some(packet) =
                                InlineMidiPacket::from_slice(timestamp_us, message)
                            {
                                if producer.push(packet).is_err() {
                                    cb_dropped.fetch_add(1, Ordering::Relaxed);
                                }
                            } else if !message.is_empty() {
                                cb_dropped.fetch_add(1, Ordering::Relaxed);
                            }
                        },
                        (),
                    ) {
                        Ok(conn) => {
                            self.input_subs.push(InputSubscription {
                                port_id,
                                port_name: name,
                                consumer,
                                dropped,
                                hw_connection: Some(conn),
                            });
                        }
                        Err(err) => {
                            let msg = format!("failed connecting MIDI input '{name}': {err}");
                            tracing::warn!("{msg}");
                            errors.push(msg);
                        }
                    }
                }
                MidiBackendStatus::Ready
            }
            Err(err) => {
                let reason = err.to_string();
                tracing::debug!("midir input subscription skipped (driver unavailable): {reason}");
                MidiBackendStatus::Unavailable { reason }
            }
        };

        if let Some(last) = errors.last() {
            self.last_error = Some(last.clone());
        }
        let subscribed_port_ids: Vec<String> =
            self.input_subs.iter().map(|s| s.port_id.clone()).collect();
        NativeMidiSubscribeReport {
            subscribed_count: subscribed_port_ids.len(),
            subscribed_port_ids,
            input_status,
            errors,
        }
    }

    /// Drains up to `max_events` queued MIDI messages across all subscribed inputs without blocking.
    pub fn drain_events(&mut self, max_events: usize) -> NativeMidiPollSnapshot {
        let budget = max_events.clamp(1, MAX_POLL_BATCH);
        let mut events = Vec::new();
        let mut dropped_total = 0u64;

        for sub in &mut self.input_subs {
            dropped_total = dropped_total.saturating_add(sub.dropped.load(Ordering::Relaxed));
            while events.len() < budget {
                let Ok(pkt) = sub.consumer.pop() else {
                    break;
                };
                if let Some(decoded) = decode_received_packet(&sub.port_id, &sub.port_name, &pkt) {
                    events.push(decoded);
                }
            }
        }
        events.sort_by_key(|ev| ev.timestamp_us);
        NativeMidiPollSnapshot {
            events,
            dropped_packets: dropped_total,
        }
    }

    fn ensure_hw_output_open(&mut self, target_id: &str) -> Result<(), NativeMidiError> {
        if self.output_conns.contains_key(target_id) {
            return Ok(());
        }
        let midi_out = match MidiOutput::new(MIDI_CLIENT_NAME) {
            Ok(out) => out,
            Err(err) => {
                tracing::debug!(
                    "MIDI output backend unavailable while resolving '{target_id}': {err}"
                );
                return Err(NativeMidiError::PortNotFound(target_id.to_string()));
            }
        };
        for (idx, port) in midi_out.ports().iter().enumerate() {
            let name = midi_out.port_name(port).unwrap_or_else(|err| {
                tracing::debug!("MIDI output port {idx} name lookup failed: {err}");
                format!("MIDI Output {idx}")
            });
            let candidate_id = format!("{HW_OUTPUT_ID_PREFIX}{idx}:{name}");
            if candidate_id == target_id || name == target_id {
                let sender = MidiOutput::new(&format!("{MIDI_CLIENT_NAME} Out {idx}"))
                    .map_err(|e| NativeMidiError::BackendError(e.to_string()))?;
                let conn = sender
                    .connect(port, &format!("tona-studio-out-{idx}"))
                    .map_err(|e| NativeMidiError::BackendError(e.to_string()))?;
                self.output_conns.insert(candidate_id, conn);
                return Ok(());
            }
        }
        Err(NativeMidiError::PortNotFound(target_id.to_string()))
    }

    fn send_to_single_hw_port(
        &mut self,
        port_id: &str,
        bytes: &[u8],
    ) -> Result<(), NativeMidiError> {
        self.ensure_hw_output_open(port_id)?;
        let key = if self.output_conns.contains_key(port_id) {
            port_id.to_string()
        } else {
            self.output_conns
                .keys()
                .find(|k| k.ends_with(&format!(":{port_id}")))
                .cloned()
                .ok_or_else(|| NativeMidiError::PortNotFound(port_id.to_string()))?
        };
        let send_res = self
            .output_conns
            .get_mut(&key)
            .ok_or_else(|| NativeMidiError::PortNotFound(port_id.to_string()))?
            .send(bytes);
        if let Err(err) = send_res {
            tracing::warn!("Outbound MIDI send failed on '{key}' (closing stale handle): {err}");
            self.output_conns.remove(&key);
            return Err(NativeMidiError::BackendError(err.to_string()));
        }
        Ok(())
    }

    /// Sends validated raw MIDI 1.0 bytes (controller LED `NoteOn`/CC or motorized-fader `PitchBend`)
    /// to `target_port_id`, or broadcasts to all available output ports when `target_port_id` is `None`.
    ///
    /// # Errors
    /// Returns [`NativeMidiError`] if `bytes` is malformed, `target_port_id` does not exist, or
    /// the OS driver rejects the write.
    pub fn send_bytes(
        &mut self,
        target_port_id: Option<&str>,
        bytes: &[u8],
    ) -> Result<usize, NativeMidiError> {
        validate_midi_packet(bytes)?;
        let clean_target = target_port_id.map(str::trim).filter(|s| !s.is_empty());

        if let Some(target) = clean_target {
            if let Some(lb) = self
                .loopbacks
                .iter_mut()
                .find(|lb| lb.output_port_id == target || lb.name == target)
            {
                lb.record_outbound(bytes);
                return Ok(1);
            }
            self.send_to_single_hw_port(target, bytes)?;
            return Ok(1);
        }

        let mut sent = 0usize;
        for lb in &mut self.loopbacks {
            lb.record_outbound(bytes);
            sent += 1;
        }
        let hw_ids: Vec<String> = match MidiOutput::new(MIDI_CLIENT_NAME) {
            Ok(midi_out) => midi_out
                .ports()
                .iter()
                .enumerate()
                .map(|(idx, p)| {
                    let name = midi_out.port_name(p).unwrap_or_else(|err| {
                        tracing::debug!("MIDI output port {idx} name lookup failed: {err}");
                        format!("MIDI Output {idx}")
                    });
                    format!("{HW_OUTPUT_ID_PREFIX}{idx}:{name}")
                })
                .collect(),
            Err(err) => {
                tracing::debug!("Outbound MIDI broadcast found no OS output backend: {err}");
                Vec::new()
            }
        };
        let mut last_hw_err: Option<NativeMidiError> = None;
        for hw_id in hw_ids {
            match self.send_to_single_hw_port(&hw_id, bytes) {
                Ok(()) => sent += 1,
                Err(err) => last_hw_err = Some(err),
            }
        }
        if sent == 0
            && let Some(err) = last_hw_err
        {
            self.last_error = Some(err.to_string());
            return Err(err);
        }
        Ok(sent)
    }

    /// Attaches a lock-free bidirectional loopback port pair sharing the exact SPSC input ring
    /// and outbound validation/routing pipeline used by physical `midir` controllers.
    pub fn attach_loopback(&mut self, name: &str) -> LoopbackPortPair {
        let idx = self.next_loopback_idx;
        self.next_loopback_idx += 1;
        let clean_name = if name.trim().is_empty() {
            format!("Loopback Controller {idx}")
        } else {
            name.trim().to_string()
        };
        let input_port_id = format!("{LOOPBACK_INPUT_ID_PREFIX}{idx}:{clean_name}");
        let output_port_id = format!("{LOOPBACK_OUTPUT_ID_PREFIX}{idx}:{clean_name}");
        let (producer, consumer) = RingBuffer::<InlineMidiPacket>::new(DEFAULT_MIDI_RING_CAPACITY);
        let dropped = Arc::new(AtomicU64::new(0));
        self.input_subs.push(InputSubscription {
            port_id: input_port_id.clone(),
            port_name: clean_name.clone(),
            consumer,
            dropped: Arc::clone(&dropped),
            hw_connection: None,
        });
        self.loopbacks.push(LoopbackEndpoint {
            name: clean_name.clone(),
            input_port_id: input_port_id.clone(),
            output_port_id: output_port_id.clone(),
            input_producer: producer,
            input_dropped: dropped,
            outbound_log: VecDeque::new(),
        });
        LoopbackPortPair {
            input_port_id,
            output_port_id,
            name: clean_name,
        }
    }

    /// Pushes a raw MIDI 1.0 packet into a loopback input ring (simulating an arriving hardware frame).
    ///
    /// # Errors
    /// Returns [`NativeMidiError`] if `bytes` is invalid, `port_id` is unknown, or the ring is full.
    pub fn push_loopback_input(
        &mut self,
        port_id: &str,
        bytes: &[u8],
        timestamp_us: u64,
    ) -> Result<(), NativeMidiError> {
        validate_midi_packet(bytes)?;
        let packet = InlineMidiPacket::from_slice(timestamp_us, bytes).ok_or_else(|| {
            NativeMidiError::InvalidPacket(format!(
                "packet length {} exceeds inline capacity {MAX_INLINE_MIDI_BYTES}",
                bytes.len()
            ))
        })?;
        let lb = self
            .loopbacks
            .iter_mut()
            .find(|l| l.input_port_id == port_id || l.name == port_id)
            .ok_or_else(|| NativeMidiError::PortNotFound(port_id.to_string()))?;
        if lb.input_producer.push(packet).is_err() {
            lb.input_dropped.fetch_add(1, Ordering::Relaxed);
            return Err(NativeMidiError::RingFull(port_id.to_string()));
        }
        Ok(())
    }

    /// Drains all outbound feedback MIDI packets recorded by a loopback output port.
    ///
    /// # Errors
    /// Returns [`NativeMidiError::PortNotFound`] when `port_id` does not match an attached loopback.
    pub fn drain_loopback_output(
        &mut self,
        port_id: &str,
    ) -> Result<Vec<Vec<u8>>, NativeMidiError> {
        let lb = self
            .loopbacks
            .iter_mut()
            .find(|l| l.output_port_id == port_id || l.name == port_id)
            .ok_or_else(|| NativeMidiError::PortNotFound(port_id.to_string()))?;
        Ok(core::mem::take(&mut lb.outbound_log).into_iter().collect())
    }

    /// Closes all active hardware MIDI input subscriptions and output connections.
    pub fn close_all(&mut self) {
        let subs = core::mem::take(&mut self.input_subs);
        for sub in subs {
            if let Some(conn) = sub.hw_connection {
                let _closed = conn.close();
            }
        }
        let conns = core::mem::take(&mut self.output_conns);
        for (_id, conn) in conns {
            let _closed = conn.close();
        }
        self.loopbacks.clear();
    }
}

impl Drop for NativeMidiManager {
    fn drop(&mut self) {
        self.close_all();
    }
}

mod c_abi;
pub use c_abi::*;
