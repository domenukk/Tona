//! Shared native hardware MIDI input/output hub (`no_std` core + `std` OS backends).
//!
//! Provides:
//! - [`midi_message_byte_len`]: exact MIDI 1.0 wire length (`1`, `2`, or `3` bytes) for status bytes
//! - [`MidiOutputSink`] trait + [`LoopbackMidiSink`] (`no_std` + `alloc` virtual capture sink)
//! - `RawUnixMidiOutputSink` & `discover_unix_midi_devices` (`unix` + `std` raw `/dev/snd/midiC*`,
//!   `/dev/midi*`, `/dev/umidi*` non-blocking hardware MIDI output)
//! - [`HardwareMidiIngress`]: lock-free `rtrb::RingBuffer<TimestampedRawMidi>` converting hardware
//!   microsecond timestamps into sample-accurate intra-block offsets via [`crate::events::MidiParser`]

use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use core::fmt;

use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};
use spin::Mutex;

use crate::events::{MidiEvent, MidiMessage, MidiParser, TimedMidiEvent};

/// Default lock-free ring buffer capacity (in raw MIDI packets) for [`HardwareMidiIngress`].
pub const DEFAULT_MIDI_INGRESS_CAPACITY: usize = 1024;

/// Maximum raw MIDI bytes carried in a single [`TimestampedRawMidi`] packet.
pub const MAX_RAW_MIDI_PACKET_BYTES: usize = 3;

const MICROSECONDS_PER_SECOND_U128: u128 = 1_000_000;
const MICROSECONDS_PER_SECOND_HALF_U128: u128 = 500_000;
const MIDI_MAX_DATA_F32: f32 = 127.0;
const MIDI_PITCH_BEND_CENTER_F32: f32 = 8192.0;

#[cfg(all(unix, feature = "std"))]
const UNIX_ALSA_DEV_DIR: &str = "/dev/snd";
#[cfg(all(unix, feature = "std"))]
const UNIX_DEV_DIR: &str = "/dev";
#[cfg(all(unix, feature = "std"))]
const UNIX_ALSA_MIDI_PREFIX: &str = "midiC";
#[cfg(all(unix, feature = "std"))]
const UNIX_OSS_MIDI_PREFIX: &str = "midi";
#[cfg(all(unix, feature = "std"))]
const UNIX_BSD_MIDI_PREFIX: &str = "umidi";

#[cfg(all(target_os = "macos", feature = "std"))]
const PLATFORM_MACOS: &str = "macos";
#[cfg(all(target_os = "windows", feature = "std"))]
const PLATFORM_WINDOWS: &str = "windows";

/// Returns the exact MIDI 1.0 wire length (`1`, `2`, or `3` bytes) for a non-`SysEx` status byte.
///
/// Returns `0` for non-status data bytes (`< 0x80`), `SysEx` delimiters (`0xF0`, `0xF7`),
/// and undefined system bytes (`0xF4`, `0xF5`, `0xF9`, `0xFD`).
#[inline]
#[must_use]
pub const fn midi_message_byte_len(status: u8) -> usize {
    match status {
        0x80..=0xBF | 0xE0..=0xEF | 0xF2 => 3,
        0xC0..=0xDF | 0xF1 | 0xF3 => 2,
        0xF6 | 0xF8 | 0xFA..=0xFC | 0xFE | 0xFF => 1,
        _ => 0,
    }
}

/// Errors returned by hardware or virtual MIDI I/O operations.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MidiIoError {
    /// Attempted to transmit an empty MIDI byte slice.
    EmptyMessage,
    /// Encountered an invalid or non-status leading byte.
    InvalidStatusByte(u8),
    /// Requested MIDI port or device path does not exist.
    PortNotFound(String),
    /// Opening the OS MIDI device failed.
    OpenFailed {
        /// Port name or device path.
        port: String,
        /// Underlying OS error description.
        detail: String,
    },
    /// Writing raw MIDI bytes to the target sink failed.
    WriteFailed {
        /// Port name or device path.
        port: String,
        /// Underlying OS error description.
        detail: String,
    },
    /// Platform MIDI backend is unavailable in this build configuration.
    BackendUnavailable {
        /// Platform identifier (e.g. `"macos"`, `"windows"`).
        platform: &'static str,
        /// Human-readable diagnostic.
        detail: String,
    },
    /// Lock-free ingress ring buffer had insufficient free slots to enqueue the message.
    RingBufferFull,
}

impl fmt::Display for MidiIoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyMessage => f.write_str("MIDI message payload is empty"),
            Self::InvalidStatusByte(status) => {
                write!(f, "Invalid MIDI status byte: 0x{status:02X}")
            }
            Self::PortNotFound(port) => write!(f, "MIDI port '{port}' not found"),
            Self::OpenFailed { port, detail } => {
                write!(f, "Failed to open MIDI port '{port}': {detail}")
            }
            Self::WriteFailed { port, detail } => {
                write!(f, "Failed to write MIDI bytes to '{port}': {detail}")
            }
            Self::BackendUnavailable { platform, detail } => {
                write!(f, "Native MIDI backend unavailable on {platform}: {detail}")
            }
            Self::RingBufferFull => f.write_str("Hardware MIDI ingress ring buffer is full"),
        }
    }
}

impl core::error::Error for MidiIoError {}

/// Metadata describing an enumerated OS hardware or virtual MIDI port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiPortDescriptor {
    /// OS path or backend port identifier (e.g. `"/dev/snd/midiC1D0"`).
    pub path: String,
    /// Human-readable port name.
    pub name: String,
    /// Whether this port supports hardware MIDI input.
    pub supports_input: bool,
    /// Whether this port supports hardware MIDI output.
    pub supports_output: bool,
}

/// Abstract raw MIDI 1.0 output sink (`no_std`-compatible trait implemented by loopback and OS sinks).
pub trait MidiOutputSink: fmt::Debug + Send {
    /// Transmits an exact raw MIDI 1.0 wire frame (`1..=3` bytes for short messages or `0xF0..0xF7` `SysEx`).
    ///
    /// # Errors
    /// Returns [`MidiIoError`] if `bytes` is empty or the underlying device rejects the write.
    fn send_raw(&mut self, bytes: &[u8]) -> Result<(), MidiIoError>;

    /// Returns the human-readable port name or device path for this sink.
    #[must_use]
    fn port_name(&self) -> &str;
}

/// Thread-safe inspection handle attached to a [`LoopbackMidiSink`].
#[derive(Debug, Clone)]
pub struct LoopbackMidiCapture {
    messages: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl LoopbackMidiCapture {
    /// Returns a cloned snapshot of all raw MIDI messages captured so far.
    #[must_use]
    pub fn messages(&self) -> Vec<Vec<u8>> {
        self.messages.lock().clone()
    }

    /// Drains and returns all captured raw MIDI messages in FIFO order.
    #[must_use]
    pub fn drain_messages(&self) -> Vec<Vec<u8>> {
        let mut guard = self.messages.lock();
        core::mem::take(&mut *guard)
    }

    /// Returns the number of captured raw MIDI messages currently buffered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.messages.lock().len()
    }

    /// Returns `true` when no messages have been captured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.lock().is_empty()
    }

    /// Clears all buffered messages.
    pub fn clear(&self) {
        self.messages.lock().clear();
    }
}

/// Deterministic virtual loopback [`MidiOutputSink`] backed by a thread-safe shared capture buffer.
#[derive(Debug, Clone)]
pub struct LoopbackMidiSink {
    port_name: String,
    messages: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl LoopbackMidiSink {
    /// Creates a new [`LoopbackMidiSink`] with the given logical port name.
    #[must_use]
    pub fn new(port_name: impl Into<String>) -> Self {
        Self {
            port_name: port_name.into(),
            messages: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Creates a `(LoopbackMidiSink, LoopbackMidiCapture)` pair sharing the same capture buffer.
    #[must_use]
    pub fn with_capture(port_name: impl Into<String>) -> (Self, LoopbackMidiCapture) {
        let sink = Self::new(port_name);
        let capture = sink.capture_handle();
        (sink, capture)
    }

    /// Returns a shared [`LoopbackMidiCapture`] handle that observes messages written to this sink.
    #[must_use]
    pub fn capture_handle(&self) -> LoopbackMidiCapture {
        LoopbackMidiCapture {
            messages: Arc::clone(&self.messages),
        }
    }
}

impl MidiOutputSink for LoopbackMidiSink {
    fn send_raw(&mut self, bytes: &[u8]) -> Result<(), MidiIoError> {
        if bytes.is_empty() {
            return Err(MidiIoError::EmptyMessage);
        }
        self.messages.lock().push(bytes.to_vec());
        Ok(())
    }

    fn port_name(&self) -> &str {
        &self.port_name
    }
}

/// Compact lock-free timestamped raw MIDI wire packet pushed from OS MIDI callbacks into
/// [`HardwareMidiIngress`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimestampedRawMidi {
    /// Hardware monotonic capture timestamp in microseconds.
    pub timestamp_us: u64,
    /// Number of valid bytes in [`Self::bytes`] (`1..=3`).
    pub len: u8,
    /// Raw MIDI wire bytes (`bytes[..len]`).
    pub bytes: [u8; MAX_RAW_MIDI_PACKET_BYTES],
}

impl TimestampedRawMidi {
    /// Creates a [`TimestampedRawMidi`] from a `1..=3` byte slice, returning `None` if empty or `> 3` bytes.
    #[must_use]
    pub fn new(timestamp_us: u64, raw: &[u8]) -> Option<Self> {
        if raw.is_empty() || raw.len() > MAX_RAW_MIDI_PACKET_BYTES {
            return None;
        }
        let mut bytes = [0u8; MAX_RAW_MIDI_PACKET_BYTES];
        bytes[..raw.len()].copy_from_slice(raw);
        Some(Self {
            timestamp_us,
            len: raw.len() as u8,
            bytes,
        })
    }

    /// Creates a [`TimestampedRawMidi`] for a standard MIDI 1.0 status message, automatically
    /// sizing `len` (`1`, `2`, or `3` bytes) via [`midi_message_byte_len`].
    #[must_use]
    pub const fn short(timestamp_us: u64, status: u8, data1: u8, data2: u8) -> Self {
        let len = midi_message_byte_len(status) as u8;
        Self {
            timestamp_us,
            len,
            bytes: [status, data1, data2],
        }
    }

    /// Returns the valid byte slice `&self.bytes[..self.len]`.
    #[inline]
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        let clamped = usize::from(self.len).min(MAX_RAW_MIDI_PACKET_BYTES);
        &self.bytes[..clamped]
    }
}

/// Parsed MIDI message from [`HardwareMidiIngress`] with exact intra-block sample offset and raw timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedHardwareMidiMessage {
    /// Sample-accurate frame offset within the current audio block (`0..block_frames`).
    pub timing: u32,
    /// Original hardware capture timestamp in microseconds.
    pub timestamp_us: u64,
    /// Decoded MIDI message (preserving Clock, Start/Continue/Stop, MTC, SPP, `ProgramChange`,
    /// `ChannelPressure`, `PolyPressure`, and `SysEx`).
    pub message: MidiMessage,
}

/// Parsed MIDI `SysEx` payload from [`HardwareMidiIngress`] with sample-accurate block offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedSysExMessage {
    /// Sample-accurate frame offset within the current audio block (`0..block_frames`).
    pub timing: u32,
    /// Original hardware capture timestamp in microseconds.
    pub timestamp_us: u64,
    /// Decoded `SysEx` body bytes (between `0xF0` and `0xF7`).
    pub payload: Box<heapless::Vec<u8, 256>>,
}

/// Converts a hardware MIDI microsecond timestamp into an exact intra-block sample frame offset
/// clamped to `0..block_frames` (returning `0` when `block_frames == 0` or `sample_rate <= 0.0`).
#[must_use]
pub fn timestamp_us_to_block_frame_offset(
    event_us: u64,
    block_start_us: u64,
    sample_rate: f64,
    block_frames: usize,
) -> usize {
    if block_frames == 0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return 0;
    }
    if event_us <= block_start_us {
        return 0;
    }
    let delta_us = event_us.saturating_sub(block_start_us);
    let sr_hz = libm::round(sample_rate).max(1.0) as u128;
    let rounded_frames = u128::from(delta_us)
        .saturating_mul(sr_hz)
        .saturating_add(MICROSECONDS_PER_SECOND_HALF_U128)
        / MICROSECONDS_PER_SECOND_U128;
    let max_frame = block_frames.saturating_sub(1);
    rounded_frames.min(max_frame as u128) as usize
}

/// Converts a parsed [`MidiMessage`] into a [`MidiEvent`].
///
/// Normalizes `NoteOn` with `velocity == 0` to [`MidiEvent::NoteOff`] and returns `None`
/// only for non-[`MidiEvent`] variants (`SysEx`, `TuneRequest`, `SystemReset`).
#[must_use]
pub fn midi_message_to_event(message: &MidiMessage) -> Option<MidiEvent> {
    match message {
        MidiMessage::Clock => Some(MidiEvent::Clock),
        MidiMessage::Start => Some(MidiEvent::Start),
        MidiMessage::Continue => Some(MidiEvent::Continue),
        MidiMessage::Stop => Some(MidiEvent::Stop),
        MidiMessage::NoteOn {
            channel,
            note,
            velocity,
        } => {
            if *velocity == 0 {
                Some(MidiEvent::NoteOff {
                    channel: *channel,
                    note: *note,
                    velocity: 0.0,
                })
            } else {
                Some(MidiEvent::NoteOn {
                    channel: *channel,
                    note: *note,
                    velocity: f32::from(*velocity) / MIDI_MAX_DATA_F32,
                })
            }
        }
        MidiMessage::NoteOff {
            channel,
            note,
            velocity,
        } => Some(MidiEvent::NoteOff {
            channel: *channel,
            note: *note,
            velocity: f32::from(*velocity) / MIDI_MAX_DATA_F32,
        }),
        MidiMessage::ControlChange {
            channel,
            controller,
            value,
        } => Some(MidiEvent::ControlChange {
            channel: *channel,
            controller: *controller,
            value: f32::from(*value) / MIDI_MAX_DATA_F32,
        }),
        MidiMessage::PitchBend { channel, value } => Some(MidiEvent::PitchBend {
            channel: *channel,
            value: (f32::from(*value) - MIDI_PITCH_BEND_CENTER_F32) / MIDI_PITCH_BEND_CENTER_F32,
        }),
        MidiMessage::PolyPressure {
            channel,
            note,
            pressure,
        } => Some(MidiEvent::PolyPressure {
            channel: *channel,
            note: *note,
            pressure: f32::from(*pressure) / MIDI_MAX_DATA_F32,
        }),
        MidiMessage::ChannelPressure { channel, pressure } => Some(MidiEvent::ChannelPressure {
            channel: *channel,
            pressure: f32::from(*pressure) / MIDI_MAX_DATA_F32,
        }),
        MidiMessage::ProgramChange { channel, program } => Some(MidiEvent::ProgramChange {
            channel: *channel,
            program: *program,
        }),
        MidiMessage::MidiTimeCode(msg) => Some(MidiEvent::MidiTimeCode { msg: *msg }),
        MidiMessage::SongPositionPointer(value) => {
            Some(MidiEvent::SongPositionPointer { value: *value })
        }
        MidiMessage::SongSelect(song) => Some(MidiEvent::SongSelect { song: *song }),
        MidiMessage::SysEx(_) | MidiMessage::TuneRequest | MidiMessage::SystemReset => None,
    }
}

/// Producer half of [`HardwareMidiIngress`], owned by the OS MIDI input callback or reader thread.
pub struct HardwareMidiIngressProducer {
    producer: Producer<TimestampedRawMidi>,
}

impl fmt::Debug for HardwareMidiIngressProducer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HardwareMidiIngressProducer")
            .field("available_slots", &self.producer.slots())
            .finish()
    }
}

impl HardwareMidiIngressProducer {
    /// Pushes a single [`TimestampedRawMidi`] packet into the lock-free ingress ring buffer.
    ///
    /// # Errors
    /// Returns [`MidiIoError::EmptyMessage`] if `packet.len == 0` or [`MidiIoError::RingBufferFull`]
    /// if the ring buffer has no free capacity.
    pub fn push(&mut self, packet: TimestampedRawMidi) -> Result<(), MidiIoError> {
        if packet.len == 0 {
            return Err(MidiIoError::EmptyMessage);
        }
        match self.producer.push(packet) {
            Ok(()) => Ok(()),
            Err(push_err) => {
                crate::logging::warn!(
                    "HardwareMidiIngressProducer: ring buffer full while pushing timestamped packet: {push_err}"
                );
                Err(MidiIoError::RingBufferFull)
            }
        }
    }

    /// Pushes an arbitrary-length raw MIDI byte slice (including multi-packet `SysEx` frames `0xF0..0xF7`)
    /// atomically into the lock-free ring buffer with `timestamp_us`, returning the packet count enqueued.
    ///
    /// # Errors
    /// Returns [`MidiIoError::EmptyMessage`] if `raw` is empty, or [`MidiIoError::RingBufferFull`]
    /// without pushing partial packets if insufficient free slots remain.
    pub fn push_bytes(&mut self, timestamp_us: u64, raw: &[u8]) -> Result<usize, MidiIoError> {
        if raw.is_empty() {
            return Err(MidiIoError::EmptyMessage);
        }
        let chunks_needed = raw.len().div_ceil(MAX_RAW_MIDI_PACKET_BYTES);
        if self.producer.slots() < chunks_needed {
            return Err(MidiIoError::RingBufferFull);
        }
        let mut pushed = 0usize;
        for chunk in raw.chunks(MAX_RAW_MIDI_PACKET_BYTES) {
            let mut bytes = [0u8; MAX_RAW_MIDI_PACKET_BYTES];
            bytes[..chunk.len()].copy_from_slice(chunk);
            self.push(TimestampedRawMidi {
                timestamp_us,
                len: chunk.len() as u8,
                bytes,
            })?;
            pushed += 1;
        }
        Ok(pushed)
    }

    /// Returns the number of free [`TimestampedRawMidi`] slots currently available in the ring buffer.
    #[must_use]
    pub fn available_slots(&self) -> usize {
        self.producer.slots()
    }
}

/// Lock-free consumer half of the hardware MIDI ingress bridge, owned by the real-time audio thread.
///
/// Drains [`TimestampedRawMidi`] packets directly into [`MidiParser`] and converts hardware
/// microsecond timestamps into exact intra-block sample offsets with zero UI-thread jitter.
pub struct HardwareMidiIngress {
    consumer: Consumer<TimestampedRawMidi>,
    parser: MidiParser,
}

impl fmt::Debug for HardwareMidiIngress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HardwareMidiIngress")
            .field("pending_packets", &self.consumer.slots())
            .field("parser", &self.parser)
            .finish()
    }
}

impl HardwareMidiIngress {
    /// Creates a connected lock-free `(HardwareMidiIngressProducer, HardwareMidiIngress)` pair
    /// with the specified packet `capacity` (minimum `16`).
    #[must_use]
    pub fn new(capacity: usize) -> (HardwareMidiIngressProducer, Self) {
        let cap = capacity.max(16);
        let (producer, consumer) = RingBuffer::<TimestampedRawMidi>::new(cap);
        (
            HardwareMidiIngressProducer { producer },
            Self {
                consumer,
                parser: MidiParser::new(),
            },
        )
    }

    /// Returns the number of queued raw packets waiting to be drained.
    #[must_use]
    pub fn pending_packets(&self) -> usize {
        self.consumer.slots()
    }

    /// Resets the internal streaming [`MidiParser`] state.
    pub fn reset_parser(&mut self) {
        self.parser = MidiParser::new();
    }

    /// Drains all queued raw packets into `out` with exact intra-block sample offsets.
    ///
    /// Feeds every byte through [`MidiParser`], preserving Clock, Start/Continue/Stop, MTC, SPP,
    /// `ProgramChange`, `ChannelPressure`, `PolyPressure`, and `SysEx`. Returns the count appended.
    pub fn drain_messages(
        &mut self,
        block_start_us: u64,
        sample_rate: f64,
        block_frames: usize,
        out: &mut Vec<TimedHardwareMidiMessage>,
    ) -> usize {
        let mut count = 0usize;
        while let Ok(packet) = self.consumer.pop() {
            let timing = timestamp_us_to_block_frame_offset(
                packet.timestamp_us,
                block_start_us,
                sample_rate,
                block_frames,
            ) as u32;
            for &byte in packet.as_slice() {
                if let Some(message) = self.parser.parse_byte(byte) {
                    out.push(TimedHardwareMidiMessage {
                        timing,
                        timestamp_us: packet.timestamp_us,
                        message,
                    });
                    count += 1;
                }
            }
        }
        count
    }

    /// Drains all queued raw packets through [`MidiParser`] via zero-allocation callbacks.
    ///
    /// Invokes `on_event` for every [`TimedMidiEvent`] and `on_sysex` for every [`TimedSysExMessage`]
    /// (except `SysEx` payloads boxed inside [`MidiMessage::SysEx`]). Returns total messages processed.
    pub fn drain_parsed_events_with<FEv, FSys>(
        &mut self,
        block_start_us: u64,
        sample_rate: f64,
        block_frames: usize,
        mut on_event: FEv,
        mut on_sysex: FSys,
    ) -> usize
    where
        FEv: FnMut(TimedMidiEvent, u64),
        FSys: FnMut(TimedSysExMessage),
    {
        let mut count = 0usize;
        while let Ok(packet) = self.consumer.pop() {
            let timing = timestamp_us_to_block_frame_offset(
                packet.timestamp_us,
                block_start_us,
                sample_rate,
                block_frames,
            ) as u32;
            for &byte in packet.as_slice() {
                if let Some(message) = self.parser.parse_byte(byte) {
                    count += 1;
                    if let Some(event) = midi_message_to_event(&message) {
                        on_event(TimedMidiEvent { timing, event }, packet.timestamp_us);
                    } else if let MidiMessage::SysEx(payload) = message {
                        on_sysex(TimedSysExMessage {
                            timing,
                            timestamp_us: packet.timestamp_us,
                            payload,
                        });
                    }
                }
            }
        }
        count
    }

    /// Drains all queued raw packets into `out_events` (all channel, realtime, and system events)
    /// and `out_sysex` (`SysEx` messages), returning the total number of decoded messages.
    pub fn drain_events(
        &mut self,
        block_start_us: u64,
        sample_rate: f64,
        block_frames: usize,
        out_events: &mut Vec<TimedMidiEvent>,
        out_sysex: &mut Vec<TimedSysExMessage>,
    ) -> usize {
        self.drain_parsed_events_with(
            block_start_us,
            sample_rate,
            block_frames,
            |ev, _ts_us| out_events.push(ev),
            |sysex| out_sysex.push(sysex),
        )
    }
}

/// Real non-blocking Unix raw MIDI device output sink (`/dev/snd/midiC*`, `/dev/midi*`, `/dev/umidi*`).
#[cfg(all(unix, feature = "std"))]
pub struct RawUnixMidiOutputSink {
    port_name: String,
    file: std::fs::File,
}

#[cfg(all(unix, feature = "std"))]
impl fmt::Debug for RawUnixMidiOutputSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawUnixMidiOutputSink")
            .field("port_name", &self.port_name)
            .finish_non_exhaustive()
    }
}

#[cfg(all(unix, feature = "std"))]
impl RawUnixMidiOutputSink {
    /// Opens a Unix raw MIDI device node (e.g. `"/dev/snd/midiC0D0"`, `"/dev/midi0"`, `"/dev/umidi0.0"`)
    /// in non-blocking write-only mode (`O_WRONLY | O_NONBLOCK`).
    ///
    /// # Errors
    /// Returns [`MidiIoError::PortNotFound`] if the device path does not exist, or
    /// [`MidiIoError::OpenFailed`] if opening the OS file descriptor fails.
    pub fn open(path: impl Into<String>) -> Result<Self, MidiIoError> {
        use std::os::unix::fs::OpenOptionsExt;

        let port_name = path.into();
        let open_res = std::fs::OpenOptions::new()
            .read(false)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&port_name);
        match open_res {
            Ok(file) => Ok(Self { port_name, file }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                Err(MidiIoError::PortNotFound(port_name))
            }
            Err(err) => Err(MidiIoError::OpenFailed {
                port: port_name,
                detail: alloc::format!("{err}"),
            }),
        }
    }

    /// Wraps an already-opened Unix [`std::fs::File`] descriptor (such as a raw MIDI device,
    /// FIFO, or pipe) as a [`RawUnixMidiOutputSink`].
    #[must_use]
    pub fn from_file(port_name: impl Into<String>, file: std::fs::File) -> Self {
        Self {
            port_name: port_name.into(),
            file,
        }
    }
}

#[cfg(all(unix, feature = "std"))]
impl MidiOutputSink for RawUnixMidiOutputSink {
    fn send_raw(&mut self, bytes: &[u8]) -> Result<(), MidiIoError> {
        use std::io::Write;

        if bytes.is_empty() {
            return Err(MidiIoError::EmptyMessage);
        }
        self.file
            .write_all(bytes)
            .map_err(|err| MidiIoError::WriteFailed {
                port: self.port_name.clone(),
                detail: alloc::format!("{err}"),
            })
    }

    fn port_name(&self) -> &str {
        &self.port_name
    }
}

/// Discovers Unix raw MIDI hardware device nodes under `/dev/snd/midiC*`, `/dev/midi*`, and `/dev/umidi*`.
#[cfg(all(unix, feature = "std"))]
#[must_use]
pub fn discover_unix_midi_devices() -> Vec<MidiPortDescriptor> {
    discover_unix_midi_devices_in(
        std::path::Path::new(UNIX_ALSA_DEV_DIR),
        std::path::Path::new(UNIX_DEV_DIR),
    )
}

#[cfg(all(unix, feature = "std"))]
fn discover_unix_midi_devices_in(
    dev_snd: &std::path::Path,
    dev_root: &std::path::Path,
) -> Vec<MidiPortDescriptor> {
    let mut devices = Vec::new();
    scan_midi_dir(dev_snd, &[UNIX_ALSA_MIDI_PREFIX], &mut devices);
    scan_midi_dir(
        dev_root,
        &[UNIX_OSS_MIDI_PREFIX, UNIX_BSD_MIDI_PREFIX],
        &mut devices,
    );
    devices.sort_by(|a, b| a.path.cmp(&b.path));
    devices.dedup_by(|a, b| a.path == b.path);
    devices
}

#[cfg(all(unix, feature = "std"))]
fn scan_midi_dir(dir: &std::path::Path, prefixes: &[&str], out: &mut Vec<MidiPortDescriptor>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(err) => {
            crate::logging::debug!(
                "discover_unix_midi_devices: skipping directory '{}': {err}",
                dir.display()
            );
            return;
        }
    };
    for entry_res in entries {
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                crate::logging::debug!(
                    "discover_unix_midi_devices: failed reading entry in '{}': {err}",
                    dir.display()
                );
                continue;
            }
        };
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if prefixes.iter().any(|prefix| name.starts_with(prefix)) {
            let full_path = entry.path().to_string_lossy().into_owned();
            out.push(MidiPortDescriptor {
                path: full_path,
                name: name.into_owned(),
                supports_input: true,
                supports_output: true,
            });
        }
    }
}

/// Platform placeholder for macOS `CoreMIDI` output when native framework bindings are not linked.
#[cfg(all(target_os = "macos", feature = "std"))]
#[derive(Debug)]
pub struct CoreMidiOutputSink {
    port_name: String,
}

#[cfg(all(target_os = "macos", feature = "std"))]
impl CoreMidiOutputSink {
    /// Attempts to open a macOS `CoreMIDI` output endpoint.
    ///
    /// # Errors
    /// Returns [`MidiIoError::BackendUnavailable`] unless native `CoreMIDI` bindings are linked.
    pub fn open(port_name: impl Into<String>) -> Result<Self, MidiIoError> {
        let _port = port_name.into();
        Err(MidiIoError::BackendUnavailable {
            platform: PLATFORM_MACOS,
            detail: String::from(
                "CoreMIDI framework bindings are not linked; use LoopbackMidiSink or RawUnixMidiOutputSink",
            ),
        })
    }
}

#[cfg(all(target_os = "macos", feature = "std"))]
impl MidiOutputSink for CoreMidiOutputSink {
    fn send_raw(&mut self, _bytes: &[u8]) -> Result<(), MidiIoError> {
        Err(MidiIoError::BackendUnavailable {
            platform: PLATFORM_MACOS,
            detail: String::from("CoreMIDI output sink is unavailable"),
        })
    }

    fn port_name(&self) -> &str {
        &self.port_name
    }
}

/// Platform placeholder for Windows `WinMM` MIDI output when native `winmm.dll` bindings are not linked.
#[cfg(all(target_os = "windows", feature = "std"))]
#[derive(Debug)]
pub struct WinMmMidiOutputSink {
    port_name: String,
}

#[cfg(all(target_os = "windows", feature = "std"))]
impl WinMmMidiOutputSink {
    /// Attempts to open a Windows `WinMM` MIDI output device.
    ///
    /// # Errors
    /// Returns [`MidiIoError::BackendUnavailable`] unless native `WinMM` bindings are linked.
    pub fn open(port_name: impl Into<String>) -> Result<Self, MidiIoError> {
        let _port = port_name.into();
        Err(MidiIoError::BackendUnavailable {
            platform: PLATFORM_WINDOWS,
            detail: String::from(
                "WinMM MIDI output bindings are not linked; use LoopbackMidiSink for virtual routing",
            ),
        })
    }
}

#[cfg(all(target_os = "windows", feature = "std"))]
impl MidiOutputSink for WinMmMidiOutputSink {
    fn send_raw(&mut self, _bytes: &[u8]) -> Result<(), MidiIoError> {
        Err(MidiIoError::BackendUnavailable {
            platform: PLATFORM_WINDOWS,
            detail: String::from("WinMM MIDI output sink is unavailable"),
        })
    }

    fn port_name(&self) -> &str {
        &self.port_name
    }
}

/// Enumerates available native OS MIDI devices on the active platform.
#[cfg(all(feature = "std", unix))]
#[must_use]
pub fn discover_midi_devices() -> Vec<MidiPortDescriptor> {
    discover_unix_midi_devices()
}

/// Enumerates native OS MIDI devices on non-Unix `std` / WebAssembly platforms (empty).
#[cfg(all(feature = "std", not(unix)))]
#[must_use]
pub const fn discover_midi_devices() -> Vec<MidiPortDescriptor> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_midi_message_byte_len_covers_1_2_3_byte_messages() {
        assert_eq!(midi_message_byte_len(0xF8), 1); // Clock
        assert_eq!(midi_message_byte_len(0xFA), 1); // Start
        assert_eq!(midi_message_byte_len(0xFB), 1); // Continue
        assert_eq!(midi_message_byte_len(0xFC), 1); // Stop
        assert_eq!(midi_message_byte_len(0xF6), 1); // Tune Request
        assert_eq!(midi_message_byte_len(0xC3), 2); // Program Change
        assert_eq!(midi_message_byte_len(0xD2), 2); // Channel Pressure
        assert_eq!(midi_message_byte_len(0xF1), 2); // MTC Quarter Frame
        assert_eq!(midi_message_byte_len(0xF3), 2); // Song Select
        assert_eq!(midi_message_byte_len(0x80), 3); // Note Off
        assert_eq!(midi_message_byte_len(0x90), 3); // Note On
        assert_eq!(midi_message_byte_len(0xA4), 3); // Poly Pressure
        assert_eq!(midi_message_byte_len(0xB1), 3); // Control Change
        assert_eq!(midi_message_byte_len(0xE0), 3); // Pitch Bend
        assert_eq!(midi_message_byte_len(0xF2), 3); // Song Position Pointer
        assert_eq!(midi_message_byte_len(0xF0), 0); // SysEx start (variable)
        assert_eq!(midi_message_byte_len(0x7F), 0); // Data byte
    }

    #[test]
    fn test_timestamp_us_to_block_frame_offset_exact_clamping() {
        assert_eq!(
            timestamp_us_to_block_frame_offset(1_000_000, 1_000_000, 48_000.0, 256),
            0
        );
        assert_eq!(
            timestamp_us_to_block_frame_offset(1_001_000, 1_000_000, 48_000.0, 256),
            48
        );
        assert_eq!(
            timestamp_us_to_block_frame_offset(1_002_500, 1_000_000, 48_000.0, 256),
            120
        );
        assert_eq!(
            timestamp_us_to_block_frame_offset(999_500, 1_000_000, 48_000.0, 256),
            0
        );
        assert_eq!(
            timestamp_us_to_block_frame_offset(1_010_000, 1_000_000, 48_000.0, 256),
            255
        );
        assert_eq!(
            timestamp_us_to_block_frame_offset(1_001_000, 1_000_000, 48_000.0, 0),
            0
        );
    }

    #[test]
    fn test_loopback_sink_and_hardware_ingress_preserve_all_messages() {
        let (mut sink, capture) = LoopbackMidiSink::with_capture("loopback-0");
        assert_eq!(sink.port_name(), "loopback-0");
        assert_eq!(sink.send_raw(&[0xF8]), Ok(()));
        assert_eq!(sink.send_raw(&[0xC0, 7]), Ok(()));
        assert_eq!(sink.send_raw(&[0x90, 60, 100]), Ok(()));
        assert_eq!(sink.send_raw(&[]), Err(MidiIoError::EmptyMessage));
        assert_eq!(
            capture.messages(),
            alloc::vec![
                alloc::vec![0xF8],
                alloc::vec![0xC0, 7],
                alloc::vec![0x90, 60, 100]
            ]
        );

        let (mut prod, mut ingress) = HardwareMidiIngress::new(64);
        assert_eq!(
            prod.push(TimestampedRawMidi::short(2_000_000, 0xF8, 0, 0)),
            Ok(())
        );
        assert_eq!(
            prod.push(TimestampedRawMidi::short(2_001_000, 0xD2, 90, 0)),
            Ok(())
        );
        assert_eq!(
            prod.push_bytes(2_002_000, &[0xF0, 0x7E, 0x01, 0x02, 0xF7]),
            Ok(2)
        );

        let mut events = Vec::new();
        let mut sysex = Vec::new();
        let total = ingress.drain_events(2_000_000, 48_000.0, 256, &mut events, &mut sysex);
        assert_eq!(total, 3);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].timing, 0);
        assert_eq!(events[0].event, MidiEvent::Clock);
        assert_eq!(events[1].timing, 48);
        assert!(matches!(
            events[1].event,
            MidiEvent::ChannelPressure { channel: 2, .. }
        ));
        assert_eq!(sysex.len(), 1);
        assert_eq!(sysex[0].timing, 96);
        assert_eq!(sysex[0].payload.as_slice(), &[0x7E, 0x01, 0x02]);
    }

    #[cfg(all(unix, feature = "std"))]
    #[test]
    fn test_unix_raw_midi_sink_writes_exact_bytes_to_pipe() {
        use std::{io::Read, os::fd::FromRawFd};

        let mut fds = [0_i32; 2];
        // SAFETY: `fds` is a valid 2-element stack buffer for `libc::pipe`.
        let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
        assert_eq!(rc, 0, "libc::pipe must succeed");

        // SAFETY: `fds[0]` and `fds[1]` are fresh, unowned file descriptors from `libc::pipe`.
        let (mut read_end, write_end) = unsafe {
            (
                std::fs::File::from_raw_fd(fds[0]),
                std::fs::File::from_raw_fd(fds[1]),
            )
        };
        let mut sink = RawUnixMidiOutputSink::from_file("/dev/snd/midiC0D0", write_end);
        assert_eq!(sink.send_raw(&[0xF8]), Ok(()));
        assert_eq!(sink.send_raw(&[0xC1, 12]), Ok(()));
        assert_eq!(sink.send_raw(&[0x90, 60, 100]), Ok(()));
        drop(sink);

        let mut received = Vec::new();
        let bytes_read = read_end.read_to_end(&mut received).expect("read pipe");
        assert_eq!(bytes_read, 6);
        assert_eq!(received, alloc::vec![0xF8, 0xC1, 12, 0x90, 60, 100]);
    }
}
