//! Lock-free Real-Time Audio-to-External-I/O Bridge (`Track R.5`).
//!
//! Provides a 32-byte `#[repr(C)]` [`ExternalSignalEvent`] packet pushed over a pre-allocated
//! [`rtrb::RingBuffer`] from the real-time audio thread with zero heap allocations, zero mutex
//! locks, and zero system calls, paired with `ExternalIoWorker` (`std` feature) which drains the
//! ring buffer on a non-RT worker thread and dispatches:
//! - **OSC 1.0** (`Open Sound Control`) UDP datagrams (`4`-byte aligned big-endian wire format)
//! - **Art-Net DMX512** (`OpOutput` / `ArtDmx` `0x5000`) 530-byte UDP lighting packets
//! - **POSIX Shared Memory (`ShmRingBuffer`)** low-latency IPC frames
//! - **Hardware MIDI / DC-coupled CV / Network DSP** event streams

use alloc::{string::String, vec::Vec};

use bytemuck::{Pod, Zeroable};

/// Magic header for `ShmExternalFrame` (`"VIBE"` in ASCII).
pub const SHM_EXTERNAL_MAGIC: u32 = 0x5649_4245;

/// Art-Net 8-byte ASCII protocol identifier (`"Art-Net\0"`).
pub const ARTNET_HEADER_MAGIC: &[u8; 8] = b"Art-Net\0";

/// Art-Net `OpOutput` / `ArtDmx` opcode (`0x5000`, transmitted little-endian).
pub const ARTNET_OP_DMX: u16 = 0x5000;

/// Art-Net protocol version (`14`).
pub const ARTNET_PROTOCOL_VERSION: u16 = 14;

/// Total size in bytes of a 512-channel Art-Net DMX512 UDP packet (`18` header + `512` slots).
pub const ARTNET_DMX_PACKET_BYTES: usize = 530;

/// Maximum raw MIDI `SysEx` bytes carried in one 32-byte [`ExternalSignalEvent`] chunk packet.
pub const MIDI_SYSEX_CHUNK_MAX_BYTES: usize = 4;

#[cfg(feature = "std")]
const MIDI_SYSEX_START_BYTE: u8 = 0xF0;
#[cfg(feature = "std")]
const MIDI_SYSEX_END_BYTE: u8 = 0xF7;
#[cfg(feature = "std")]
const MIDI_STATUS_BIT_MASK: u8 = 0x80;
#[cfg(feature = "std")]
const MAX_ASSEMBLED_SYSEX_BYTES: usize = 4096;

/// Discriminant for [`ExternalSignalEvent::signal_kind`].
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalSignalKind {
    /// Open Sound Control (OSC 1.0) float tuple (`1..=4` `f32` arguments).
    OscFloat = 0,
    /// Open Sound Control (OSC 1.0) impulse/trigger message.
    OscTrigger = 1,
    /// 1-, 2-, or 3-byte MIDI 1.0 short message (`status`, `data1`, `data2`).
    MidiShort = 2,
    /// DMX512 slot update (`1..=4` consecutive slots starting at `param_id`).
    DmxChannel = 3,
    /// DC-coupled Control Voltage / Gate sample (`voltage`, `gate`, `velocity`, `pitch_bend`).
    CvSample = 4,
    /// Shared-memory IPC frame (`up to 4` float channels).
    ShmFrame = 5,
    /// Network DSP audio block notification.
    NetDspBlock = 6,
    /// Up to 4 raw MIDI `SysEx` wire bytes packed little-endian inside `param_id`.
    MidiSysExChunk = 7,
}

impl ExternalSignalKind {
    /// Converts a raw `u8` tag into an [`ExternalSignalKind`].
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::OscFloat),
            1 => Some(Self::OscTrigger),
            2 => Some(Self::MidiShort),
            3 => Some(Self::DmxChannel),
            4 => Some(Self::CvSample),
            5 => Some(Self::ShmFrame),
            6 => Some(Self::NetDspBlock),
            7 => Some(Self::MidiSysExChunk),
            _ => None,
        }
    }
}

/// Compact 32-byte lock-free event pushed from real-time audio nodes into `ExternalIoWorker`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ExternalSignalEvent {
    /// Absolute sample frame index when the event was generated.
    pub sample_frame: u64,
    /// Registered endpoint index in [`ExternalEndpointRegistry`].
    pub endpoint_id: u16,
    /// [`ExternalSignalKind`] discriminant (`0..=6`).
    pub signal_kind: u8,
    /// Protocol channel or argument count (`1..=4` for OSC/SHM, MIDI channel `0..=15`, CV channel).
    pub channel: u8,
    /// Protocol-specific parameter identifier (e.g. DMX start slot `1..=512` or MIDI CC/status).
    pub param_id: u32,
    /// Up to 4 floating-point payload values.
    pub values: [f32; 4],
}

const _: () = assert!(core::mem::size_of::<ExternalSignalEvent>() == 32);

impl ExternalSignalEvent {
    /// Creates an OSC float message event carrying `arg_count` (`1..=4`) float arguments.
    #[inline]
    #[must_use]
    pub const fn osc_float(
        sample_frame: u64,
        endpoint_id: u16,
        arg_count: u8,
        values: [f32; 4],
    ) -> Self {
        let clamped_count = if arg_count == 0 {
            1
        } else if arg_count > 4 {
            4
        } else {
            arg_count
        };
        Self {
            sample_frame,
            endpoint_id,
            signal_kind: ExternalSignalKind::OscFloat as u8,
            channel: clamped_count,
            param_id: 0,
            values,
        }
    }

    /// Creates an OSC trigger event carrying a single float value.
    #[inline]
    #[must_use]
    pub const fn osc_trigger(sample_frame: u64, endpoint_id: u16, value: f32) -> Self {
        Self {
            sample_frame,
            endpoint_id,
            signal_kind: ExternalSignalKind::OscTrigger as u8,
            channel: 1,
            param_id: 0,
            values: [value, 0.0, 0.0, 0.0],
        }
    }

    /// Creates a 1-, 2-, or 3-byte MIDI short message event (`status`, `data1`, `data2`).
    #[inline]
    #[must_use]
    pub fn midi_short(
        sample_frame: u64,
        endpoint_id: u16,
        channel: u8,
        status: u8,
        data1: u8,
        data2: u8,
    ) -> Self {
        let packed = (u32::from(status) << 16) | (u32::from(data1) << 8) | u32::from(data2);
        Self {
            sample_frame,
            endpoint_id,
            signal_kind: ExternalSignalKind::MidiShort as u8,
            channel,
            param_id: packed,
            values: [f32::from(status), f32::from(data1), f32::from(data2), 0.0],
        }
    }

    /// Creates a MIDI `SysEx` chunk event carrying `1..=4` raw bytes packed little-endian inside
    /// `param_id` while preserving the exact 32-byte `#[repr(C)]` layout.
    #[inline]
    #[must_use]
    pub fn midi_sysex_chunk(sample_frame: u64, endpoint_id: u16, chunk: &[u8]) -> Self {
        let len = chunk.len().min(MIDI_SYSEX_CHUNK_MAX_BYTES);
        let mut raw = [0u8; MIDI_SYSEX_CHUNK_MAX_BYTES];
        raw[..len].copy_from_slice(&chunk[..len]);
        Self {
            sample_frame,
            endpoint_id,
            signal_kind: ExternalSignalKind::MidiSysExChunk as u8,
            channel: len as u8,
            param_id: u32::from_le_bytes(raw),
            values: [0.0; 4],
        }
    }

    /// Creates a DMX512 slot update event for `slot_count` (`1..=4`) contiguous channels
    /// starting at 1-based `start_channel` (`1..=512`).
    #[inline]
    #[must_use]
    pub const fn dmx_channels(
        sample_frame: u64,
        endpoint_id: u16,
        slot_count: u8,
        start_channel: u32,
        values: [f32; 4],
    ) -> Self {
        let count = if slot_count == 0 {
            1
        } else if slot_count > 4 {
            4
        } else {
            slot_count
        };
        Self {
            sample_frame,
            endpoint_id,
            signal_kind: ExternalSignalKind::DmxChannel as u8,
            channel: count,
            param_id: start_channel,
            values,
        }
    }

    /// Creates a DC-coupled Control Voltage / Gate sample event.
    #[inline]
    #[must_use]
    pub fn cv_sample(
        sample_frame: u64,
        endpoint_id: u16,
        channel: u8,
        voltage: f32,
        gate: f32,
        velocity: f32,
        pitch_bend: f32,
    ) -> Self {
        Self {
            sample_frame,
            endpoint_id,
            signal_kind: ExternalSignalKind::CvSample as u8,
            channel,
            param_id: u32::from(channel),
            values: [voltage, gate, velocity, pitch_bend],
        }
    }

    /// Creates a shared-memory IPC frame event.
    #[inline]
    #[must_use]
    pub const fn shm_frame(
        sample_frame: u64,
        endpoint_id: u16,
        channels: u8,
        values: [f32; 4],
    ) -> Self {
        Self {
            sample_frame,
            endpoint_id,
            signal_kind: ExternalSignalKind::ShmFrame as u8,
            channel: channels,
            param_id: 0,
            values,
        }
    }

    /// Creates a Network DSP block telemetry/dispatch event.
    #[inline]
    #[must_use]
    pub const fn net_dsp_block(
        sample_frame: u64,
        endpoint_id: u16,
        channels: u8,
        frames: u32,
        preview: [f32; 4],
    ) -> Self {
        Self {
            sample_frame,
            endpoint_id,
            signal_kind: ExternalSignalKind::NetDspBlock as u8,
            channel: channels,
            param_id: frames,
            values: preview,
        }
    }
}

/// Shared-memory frame layout written by `ExternalIoWorker` into `crate::shm::ShmRingBuffer`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ShmExternalFrame {
    /// Magic identifier ([`SHM_EXTERNAL_MAGIC`]).
    pub magic: u32,
    /// Struct format version (`1`).
    pub version: u16,
    /// Number of active channels (`1..=4`).
    pub channels: u16,
    /// Monotonically increasing frame sequence number.
    pub sequence: u64,
    /// Audio engine sample frame timestamp.
    pub sample_frame: u64,
    /// Latest channel values (`L`, `R`, `Aux0`, `Aux1`).
    pub values: [f32; 4],
}

const _: () = assert!(core::mem::size_of::<ShmExternalFrame>() == 40);

/// Writes a [`ShmExternalFrame`] into the beginning of `buf` if `buf.len() >= 40`.
pub fn write_shm_external_frame(
    buf: &mut [u8],
    sequence: u64,
    sample_frame: u64,
    channels: u16,
    values: [f32; 4],
) -> bool {
    let frame_size = core::mem::size_of::<ShmExternalFrame>();
    if buf.len() < frame_size {
        return false;
    }
    let frame = ShmExternalFrame {
        magic: SHM_EXTERNAL_MAGIC,
        version: 1,
        channels,
        sequence,
        sample_frame,
        values,
    };
    buf[..frame_size].copy_from_slice(bytemuck::bytes_of(&frame));
    true
}

/// Reads a [`ShmExternalFrame`] from the beginning of `buf`.
#[must_use]
pub fn read_shm_external_frame(buf: &[u8]) -> Option<ShmExternalFrame> {
    let frame_size = core::mem::size_of::<ShmExternalFrame>();
    if buf.len() < frame_size {
        return None;
    }
    let frame: ShmExternalFrame = bytemuck::pod_read_unaligned(&buf[..frame_size]);
    if frame.magic == SHM_EXTERNAL_MAGIC && frame.version == 1 {
        Some(frame)
    } else {
        None
    }
}

/// Encodes a standard 530-byte Art-Net `OpOutput` (`0x5000`) DMX512 UDP packet.
#[must_use]
pub fn encode_artnet_dmx_packet(
    universe: u16,
    sequence: u8,
    slots: &[u8; 512],
) -> [u8; ARTNET_DMX_PACKET_BYTES] {
    let mut pkt = [0u8; ARTNET_DMX_PACKET_BYTES];
    pkt[0..8].copy_from_slice(ARTNET_HEADER_MAGIC);
    // OpCode 0x5000 in little-endian
    pkt[8..10].copy_from_slice(&ARTNET_OP_DMX.to_le_bytes());
    // Protocol version 14 in big-endian
    pkt[10..12].copy_from_slice(&ARTNET_PROTOCOL_VERSION.to_be_bytes());
    pkt[12] = sequence;
    pkt[13] = 0; // Physical port 0
    // SubUni + Net in little-endian
    pkt[14..16].copy_from_slice(&universe.to_le_bytes());
    // Data length (512) in big-endian
    pkt[16..18].copy_from_slice(&(512u16).to_be_bytes());
    pkt[18..ARTNET_DMX_PACKET_BYTES].copy_from_slice(slots);
    pkt
}

/// Parses and validates an Art-Net `OpOutput` (`0x5000`) DMX512 UDP packet, returning
/// `(universe, sequence, dmx_slots)`.
#[must_use]
pub fn parse_artnet_dmx_packet(bytes: &[u8]) -> Option<(u16, u8, &[u8])> {
    if bytes.len() < 18 {
        return None;
    }
    if &bytes[0..8] != ARTNET_HEADER_MAGIC {
        return None;
    }
    let opcode = u16::from_le_bytes([bytes[8], bytes[9]]);
    if opcode != ARTNET_OP_DMX {
        return None;
    }
    let proto_ver = u16::from_be_bytes([bytes[10], bytes[11]]);
    if proto_ver < ARTNET_PROTOCOL_VERSION {
        return None;
    }
    let sequence = bytes[12];
    let universe = u16::from_le_bytes([bytes[14], bytes[15]]);
    let length = u16::from_be_bytes([bytes[16], bytes[17]]) as usize;
    if bytes.len() < 18 + length {
        return None;
    }
    Some((universe, sequence, &bytes[18..18 + length]))
}

/// Configuration for an external signal endpoint registered in [`ExternalEndpointRegistry`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalEndpointConfig {
    /// Open Sound Control (OSC 1.0) UDP target and address pattern.
    OscUdp {
        /// Destination socket address (e.g. `"127.0.0.1:9000"`).
        target_addr: String,
        /// OSC address path (e.g. `"/vibe/kick_env"`).
        address_pattern: String,
    },
    /// Art-Net (`0x5000`) DMX512 UDP target and 15-bit universe.
    ArtNetUdp {
        /// Destination socket address (e.g. `"127.0.0.1:6454"`).
        target_addr: String,
        /// Art-Net universe (`0..=32767`).
        universe: u16,
    },
    /// Shared-memory IPC segment.
    ShmRing {
        /// Segment hint name (e.g. `"/tona_vis_0"`).
        name: String,
        /// Segment capacity in bytes (default `4096`).
        capacity_bytes: usize,
    },
    /// Hardware or virtual MIDI output port.
    MidiPort {
        /// Target MIDI port identifier.
        port_name: String,
    },
    /// DC-coupled Control Voltage hardware output channel.
    CvChannel {
        /// 1-based hardware output channel index.
        channel: u8,
    },
    /// Remote Network DSP UDP endpoint.
    NetDspUdp {
        /// Destination socket address (e.g. `"127.0.0.1:9100"`).
        target_addr: String,
    },
}

/// Lookup table mapping compact `u16` endpoint IDs to [`ExternalEndpointConfig`] descriptors.
#[derive(Clone, Debug, Default)]
pub struct ExternalEndpointRegistry {
    endpoints: Vec<ExternalEndpointConfig>,
}

impl ExternalEndpointRegistry {
    /// Creates an empty endpoint registry.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            endpoints: Vec::new(),
        }
    }

    /// Registers an endpoint configuration (or returns the existing `u16` ID if already registered).
    pub fn register(&mut self, config: ExternalEndpointConfig) -> u16 {
        if let Some(idx) = self.endpoints.iter().position(|c| *c == config) {
            return idx as u16;
        }
        let id = self.endpoints.len() as u16;
        self.endpoints.push(config);
        id
    }

    /// Looks up an endpoint configuration by its compact `u16` ID.
    #[must_use]
    pub fn get(&self, id: u16) -> Option<&ExternalEndpointConfig> {
        self.endpoints.get(usize::from(id))
    }

    /// Returns the total number of registered endpoints.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.endpoints.len()
    }

    /// Returns `true` if no endpoints are registered.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.endpoints.is_empty()
    }
}

/// Telemetry counters tracked by `ExternalIoWorker`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExternalWorkerStats {
    /// Total OSC 1.0 UDP packets transmitted.
    pub osc_packets_sent: u64,
    /// Total Art-Net DMX512 UDP packets transmitted.
    pub dmx_packets_sent: u64,
    /// Total shared-memory IPC frames written.
    pub shm_frames_written: u64,
    /// Total MIDI short messages dispatched.
    pub midi_events_sent: u64,
    /// Total DC-coupled CV samples recorded.
    pub cv_events_sent: u64,
    /// Total Network DSP block events processed.
    pub net_dsp_events_sent: u64,
}

/// Pushes an [`ExternalSignalEvent`] into a bounded lock-free [`rtrb::Producer`], returning
/// `true` if the ring had capacity or `false` if the ring was full (real-time non-blocking drop).
#[inline]
pub fn try_push_external_signal(
    producer: &mut rtrb::Producer<ExternalSignalEvent>,
    event: ExternalSignalEvent,
) -> bool {
    matches!(producer.push(event), Ok(()))
}

/// Atomically pushes a complete `SysEx` wire frame (`0xF0 ... 0xF7`) into `producer`.
///
/// Splits the payload across 4-byte [`ExternalSignalKind::MidiSysExChunk`] packets, returning
/// `false` without writing partial chunks if `sysex_bytes` is empty or insufficient slots remain.
pub fn push_midi_sysex_events(
    producer: &mut rtrb::Producer<ExternalSignalEvent>,
    sample_frame: u64,
    endpoint_id: u16,
    sysex_bytes: &[u8],
) -> bool {
    if sysex_bytes.is_empty() {
        return false;
    }
    let chunks_needed = sysex_bytes.len().div_ceil(MIDI_SYSEX_CHUNK_MAX_BYTES);
    if producer.slots() < chunks_needed {
        return false;
    }
    for chunk in sysex_bytes.chunks(MIDI_SYSEX_CHUNK_MAX_BYTES) {
        let ev = ExternalSignalEvent::midi_sysex_chunk(sample_frame, endpoint_id, chunk);
        if !try_push_external_signal(producer, ev) {
            return false;
        }
    }
    true
}

#[cfg(feature = "std")]
mod std_worker {
    use alloc::boxed::Box;

    #[cfg(not(target_arch = "wasm32"))]
    use super::write_shm_external_frame;
    use super::{
        ExternalEndpointConfig, ExternalEndpointRegistry, ExternalSignalEvent, ExternalSignalKind,
        ExternalWorkerStats, MAX_ASSEMBLED_SYSEX_BYTES, MIDI_STATUS_BIT_MASK,
        MIDI_SYSEX_CHUNK_MAX_BYTES, MIDI_SYSEX_END_BYTE, MIDI_SYSEX_START_BYTE, String, Vec,
        encode_artnet_dmx_packet,
    };
    use crate::{
        hw::midi::{MidiOutputSink, midi_message_byte_len},
        io::osc::{OscArg, OscMessage, serialize_message},
    };

    const INITIAL_SYSEX_ASSEMBLY_CAPACITY: usize = 256;

    struct ArtNetUniverseState {
        target_addr: String,
        universe: u16,
        sequence: u8,
        slots: [u8; 512],
    }

    /// Non-real-time worker that drains [`ExternalSignalEvent`] packets from an `rtrb::Consumer`
    /// and performs all UDP socket, Art-Net DMX512, POSIX shared-memory, and hardware MIDI I/O
    /// off the audio thread.
    pub struct ExternalIoWorker {
        consumer: rtrb::Consumer<ExternalSignalEvent>,
        registry: ExternalEndpointRegistry,
        udp_socket: Option<std::net::UdpSocket>,
        dmx_universes: Vec<Option<ArtNetUniverseState>>,
        #[cfg(not(target_arch = "wasm32"))]
        shm_segments: Vec<Option<crate::shm::ShmRingBuffer>>,
        #[cfg(not(target_arch = "wasm32"))]
        shm_sequences: Vec<u64>,
        midi_sink: Option<Box<dyn MidiOutputSink + Send>>,
        sysex_assembly: Vec<u8>,
        stats: ExternalWorkerStats,
        last_cv_values: [f32; 4],
        last_midi_message: Option<(u8, u8, u8)>,
    }

    impl core::fmt::Debug for ExternalIoWorker {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("ExternalIoWorker")
                .field("registry", &self.registry)
                .field("midi_sink", &self.midi_sink)
                .field("stats", &self.stats)
                .field("last_cv_values", &self.last_cv_values)
                .field("last_midi_message", &self.last_midi_message)
                .finish_non_exhaustive()
        }
    }

    impl ExternalIoWorker {
        /// Creates a new [`ExternalIoWorker`] bound to `consumer` and `registry`.
        #[must_use]
        pub fn new(
            consumer: rtrb::Consumer<ExternalSignalEvent>,
            registry: ExternalEndpointRegistry,
        ) -> Self {
            let udp_socket = match std::net::UdpSocket::bind("127.0.0.1:0")
                .or_else(|loopback_err| {
                    crate::logging::debug!(
                        "ExternalIoWorker: loopback UDP bind failed ({loopback_err}), retrying 0.0.0.0:0"
                    );
                    std::net::UdpSocket::bind("0.0.0.0:0")
                }) {
                Ok(sock) => Some(sock),
                Err(bind_err) => {
                    crate::logging::warn!(
                        "ExternalIoWorker: failed to bind UDP socket: {bind_err}"
                    );
                    None
                }
            };
            if let Some(ref sock) = udp_socket
                && let Err(e) = sock.set_nonblocking(true)
            {
                crate::logging::warn!(
                    "ExternalIoWorker: failed to set nonblocking UDP socket: {e}"
                );
            }

            let count = registry.len();
            let mut dmx_universes = Vec::with_capacity(count);
            #[cfg(not(target_arch = "wasm32"))]
            let mut shm_segments = Vec::with_capacity(count);
            #[cfg(not(target_arch = "wasm32"))]
            let shm_sequences = alloc::vec![0u64; count];

            for idx in 0..count {
                match registry.get(idx as u16) {
                    Some(ExternalEndpointConfig::ArtNetUdp {
                        target_addr,
                        universe,
                    }) => {
                        dmx_universes.push(Some(ArtNetUniverseState {
                            target_addr: target_addr.clone(),
                            universe: *universe,
                            sequence: 1,
                            slots: [0u8; 512],
                        }));
                        #[cfg(not(target_arch = "wasm32"))]
                        shm_segments.push(None);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    Some(ExternalEndpointConfig::ShmRing {
                        name,
                        capacity_bytes,
                    }) => {
                        dmx_universes.push(None);
                        let cap = (*capacity_bytes).max(4096);
                        match crate::shm::ShmRingBuffer::create(name, cap) {
                            Ok(seg) => shm_segments.push(Some(seg)),
                            Err(e) => {
                                crate::logging::warn!(
                                    "ExternalIoWorker: failed to create SHM ring '{name}': {e}"
                                );
                                shm_segments.push(None);
                            }
                        }
                    }
                    _ => {
                        dmx_universes.push(None);
                        #[cfg(not(target_arch = "wasm32"))]
                        shm_segments.push(None);
                    }
                }
            }

            Self {
                consumer,
                registry,
                udp_socket,
                dmx_universes,
                #[cfg(not(target_arch = "wasm32"))]
                shm_segments,
                #[cfg(not(target_arch = "wasm32"))]
                shm_sequences,
                midi_sink: None,
                sysex_assembly: Vec::with_capacity(INITIAL_SYSEX_ASSEMBLY_CAPACITY),
                stats: ExternalWorkerStats::default(),
                last_cv_values: [0.0; 4],
                last_midi_message: None,
            }
        }

        /// Attaches a hardware or virtual [`MidiOutputSink`] to transmit outgoing MIDI bytes.
        #[must_use]
        pub fn with_midi_output_sink(mut self, sink: Box<dyn MidiOutputSink + Send>) -> Self {
            self.midi_sink = Some(sink);
            self
        }

        /// Replaces or clears the active [`MidiOutputSink`].
        pub fn set_midi_output_sink(&mut self, sink: Option<Box<dyn MidiOutputSink + Send>>) {
            self.midi_sink = sink;
        }

        /// Returns the active MIDI output sink port name, if attached.
        #[must_use]
        pub fn midi_output_port_name(&self) -> Option<&str> {
            self.midi_sink.as_deref().map(MidiOutputSink::port_name)
        }

        /// Returns the OS-assigned shared-memory segment ID for `endpoint_id` so external
        /// reader processes can open it via [`crate::shm::ShmRingBuffer::open`].
        #[cfg(not(target_arch = "wasm32"))]
        #[must_use]
        pub fn shm_segment_name(&self, endpoint_id: u16) -> Option<&str> {
            self.shm_segments
                .get(usize::from(endpoint_id))
                .and_then(|s| s.as_ref())
                .map(|seg| seg.name.as_str())
        }

        /// Returns the current worker telemetry counters.
        #[must_use]
        pub const fn stats(&self) -> ExternalWorkerStats {
            self.stats
        }

        /// Returns the most recently received DC-coupled CV sample `[voltage, gate, vel, pb]`.
        #[must_use]
        pub const fn last_cv_values(&self) -> [f32; 4] {
            self.last_cv_values
        }

        /// Returns the most recently dispatched 3-byte MIDI short message `(status, data1, data2)`.
        #[must_use]
        pub const fn last_midi_message(&self) -> Option<(u8, u8, u8)> {
            self.last_midi_message
        }

        /// Drains all currently queued [`ExternalSignalEvent`]s from the lock-free ring buffer
        /// and dispatches their protocol payloads. Returns the number of events processed.
        pub fn drain_pending(&mut self) -> usize {
            let mut processed = 0usize;
            while let Ok(ev) = self.consumer.pop() {
                self.dispatch_event(&ev);
                processed += 1;
            }
            processed
        }

        fn dispatch_event(&mut self, ev: &ExternalSignalEvent) {
            let Some(kind) = ExternalSignalKind::from_u8(ev.signal_kind) else {
                return;
            };
            let ep_idx = usize::from(ev.endpoint_id);
            match kind {
                ExternalSignalKind::OscFloat | ExternalSignalKind::OscTrigger => {
                    if let Some(ExternalEndpointConfig::OscUdp {
                        target_addr,
                        address_pattern,
                    }) = self.registry.get(ev.endpoint_id)
                    {
                        let count = usize::from(ev.channel.clamp(1, 4));
                        let mut args = Vec::with_capacity(count);
                        for &val in ev.values.iter().take(count) {
                            args.push(OscArg::Float(val));
                        }
                        let msg = OscMessage {
                            address: address_pattern.clone(),
                            args,
                        };
                        let packet_bytes = serialize_message(&msg);
                        if let Some(ref sock) = self.udp_socket {
                            if let Err(e) = sock.send_to(&packet_bytes, target_addr.as_str()) {
                                crate::logging::warn!(
                                    "ExternalIoWorker: OSC UDP send_to {target_addr} failed: {e}"
                                );
                            } else {
                                self.stats.osc_packets_sent += 1;
                            }
                        }
                    }
                }
                ExternalSignalKind::DmxChannel => {
                    if let Some(Some(univ)) = self.dmx_universes.get_mut(ep_idx) {
                        let packed_univ = ((ev.param_id >> 16) & 0x7FFF) as u16;
                        if packed_univ != 0 {
                            univ.universe = packed_univ;
                        }
                        let start_slot =
                            ((ev.param_id & 0xFFFF) as usize).saturating_sub(1).min(511);
                        let count = usize::from(ev.channel.clamp(1, 4));
                        for (i, &val) in ev.values.iter().enumerate().take(count) {
                            let slot_idx = start_slot + i;
                            if slot_idx < 512 {
                                let byte_val = (val.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                                univ.slots[slot_idx] = byte_val;
                            }
                        }
                        let pkt =
                            encode_artnet_dmx_packet(univ.universe, univ.sequence, &univ.slots);
                        univ.sequence = univ.sequence.wrapping_add(1);
                        if univ.sequence == 0 {
                            univ.sequence = 1;
                        }
                        if let Some(ref sock) = self.udp_socket {
                            if let Err(e) = sock.send_to(&pkt, univ.target_addr.as_str()) {
                                crate::logging::warn!(
                                    "ExternalIoWorker: Art-Net UDP send_to {} failed: {e}",
                                    univ.target_addr
                                );
                            } else {
                                self.stats.dmx_packets_sent += 1;
                            }
                        }
                    }
                }
                ExternalSignalKind::ShmFrame => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(Some(seg)) = self.shm_segments.get_mut(ep_idx) {
                        let seq = self.shm_sequences[ep_idx].wrapping_add(1);
                        self.shm_sequences[ep_idx] = seq;
                        if write_shm_external_frame(
                            seg,
                            seq,
                            ev.sample_frame,
                            u16::from(ev.channel.max(1)),
                            ev.values,
                        ) {
                            self.stats.shm_frames_written += 1;
                        }
                    }
                }
                ExternalSignalKind::MidiShort => {
                    let status = ((ev.param_id >> 16) & 0xFF) as u8;
                    let data1 = ((ev.param_id >> 8) & 0xFF) as u8;
                    let data2 = (ev.param_id & 0xFF) as u8;
                    self.last_midi_message = Some((status, data1, data2));
                    self.transmit_midi_short(status, data1, data2);
                }
                ExternalSignalKind::MidiSysExChunk => {
                    self.handle_midi_sysex_chunk(ev.channel, ev.param_id);
                }
                ExternalSignalKind::CvSample => {
                    self.last_cv_values = ev.values;
                    self.stats.cv_events_sent += 1;
                }
                ExternalSignalKind::NetDspBlock => {
                    if let Some(ExternalEndpointConfig::NetDspUdp { target_addr }) =
                        self.registry.get(ev.endpoint_id)
                        && let Some(ref sock) = self.udp_socket
                    {
                        let byte_slice = bytemuck::bytes_of(&ev.values);
                        if let Err(e) = sock.send_to(byte_slice, target_addr.as_str()) {
                            crate::logging::warn!(
                                "ExternalIoWorker: NetDSP UDP send_to {target_addr} failed: {e}"
                            );
                        } else {
                            self.stats.net_dsp_events_sent += 1;
                        }
                    }
                }
            }
        }

        fn transmit_midi_short(&mut self, status: u8, data1: u8, data2: u8) {
            let msg_len = midi_message_byte_len(status);
            let raw = [status, data1, data2];
            if let Some(ref mut sink) = self.midi_sink {
                if msg_len == 0 {
                    crate::logging::warn!(
                        "ExternalIoWorker: ignoring MIDI short message with invalid status 0x{status:02X}"
                    );
                } else if let Err(err) = sink.send_raw(&raw[..msg_len]) {
                    crate::logging::warn!(
                        "ExternalIoWorker: MIDI output sink '{}' write failed: {err}",
                        sink.port_name()
                    );
                } else {
                    self.stats.midi_events_sent += 1;
                }
            } else {
                self.stats.midi_events_sent += 1;
            }
        }

        fn handle_midi_sysex_chunk(&mut self, chunk_len: u8, packed: u32) {
            let len = usize::from(chunk_len).min(MIDI_SYSEX_CHUNK_MAX_BYTES);
            let bytes = packed.to_le_bytes();
            for &byte in &bytes[..len] {
                if byte == MIDI_SYSEX_START_BYTE {
                    self.sysex_assembly.clear();
                    self.sysex_assembly.push(MIDI_SYSEX_START_BYTE);
                } else if byte == MIDI_SYSEX_END_BYTE {
                    if self.sysex_assembly.first() == Some(&MIDI_SYSEX_START_BYTE) {
                        self.sysex_assembly.push(MIDI_SYSEX_END_BYTE);
                        if let Some(ref mut sink) = self.midi_sink {
                            if let Err(err) = sink.send_raw(&self.sysex_assembly) {
                                crate::logging::warn!(
                                    "ExternalIoWorker: MIDI SysEx write to '{}' failed: {err}",
                                    sink.port_name()
                                );
                            } else {
                                self.stats.midi_events_sent += 1;
                            }
                        } else {
                            self.stats.midi_events_sent += 1;
                        }
                        self.sysex_assembly.clear();
                    }
                } else if (byte & MIDI_STATUS_BIT_MASK) == 0
                    && self.sysex_assembly.first() == Some(&MIDI_SYSEX_START_BYTE)
                {
                    if self.sysex_assembly.len() < MAX_ASSEMBLED_SYSEX_BYTES {
                        self.sysex_assembly.push(byte);
                    } else {
                        crate::logging::warn!(
                            "ExternalIoWorker: SysEx frame exceeded {MAX_ASSEMBLED_SYSEX_BYTES} bytes, discarding"
                        );
                        self.sysex_assembly.clear();
                    }
                }
            }
        }

        /// Spawns a dedicated background OS thread that polls [`Self::drain_pending`] at
        /// `poll_interval` until the returned [`ExternalIoWorkerHandle`] is stopped or dropped.
        #[must_use]
        pub fn spawn_thread(
            mut self,
            poll_interval: std::time::Duration,
        ) -> ExternalIoWorkerHandle {
            use std::sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
            };

            let running = Arc::new(AtomicBool::new(true));
            let running_bg = Arc::clone(&running);
            let spawn_res = std::thread::Builder::new()
                .name(String::from("tona-ext-io"))
                .spawn(move || {
                    while running_bg.load(Ordering::Relaxed) {
                        let count = self.drain_pending();
                        if count == 0 {
                            std::thread::sleep(poll_interval);
                        }
                    }
                    let _final_drained = self.drain_pending();
                    self
                });
            let handle = match spawn_res {
                Ok(h) => Some(h),
                Err(spawn_err) => {
                    crate::logging::error!(
                        "ExternalIoWorker: failed to spawn background worker thread: {spawn_err}"
                    );
                    None
                }
            };

            ExternalIoWorkerHandle { running, handle }
        }
    }

    /// Handle to a background [`ExternalIoWorker`] thread.
    pub struct ExternalIoWorkerHandle {
        running: std::sync::Arc<core::sync::atomic::AtomicBool>,
        handle: Option<std::thread::JoinHandle<ExternalIoWorker>>,
    }

    impl core::fmt::Debug for ExternalIoWorkerHandle {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("ExternalIoWorkerHandle")
                .field("running", &self.running)
                .finish_non_exhaustive()
        }
    }

    impl ExternalIoWorkerHandle {
        /// Signals the background worker thread to stop, joins it, and returns the [`ExternalIoWorker`].
        #[must_use]
        pub fn stop(mut self) -> Option<ExternalIoWorker> {
            self.running
                .store(false, core::sync::atomic::Ordering::Relaxed);
            let h = self.handle.take()?;
            match h.join() {
                Ok(worker) => Some(worker),
                Err(_panic_payload) => {
                    crate::logging::error!(
                        "ExternalIoWorker: background worker thread panicked during stop()"
                    );
                    None
                }
            }
        }
    }

    impl Drop for ExternalIoWorkerHandle {
        fn drop(&mut self) {
            self.running
                .store(false, core::sync::atomic::Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                drop(h.join());
            }
        }
    }
}

#[cfg(feature = "std")]
pub use std_worker::{ExternalIoWorker, ExternalIoWorkerHandle};
