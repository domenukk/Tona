//! Decentralized Ableton Link Peer Clock Synchronization Engine.
//!
//! Provides peer-to-peer tempo, phase, and quantum synchronization across
//! local network devices without requiring a centralized master server.

use alloc::vec::Vec;
use core::fmt::Debug;

use serde::{Deserialize, Serialize};

use crate::fast_math::ext::MissingFloatExt;

/// Standard Ableton Link quantum in beats (typically 4 beats = 1 bar in 4/4).
pub const LINK_DEFAULT_QUANTUM: f64 = 4.0;
/// Default tempo in BPM.
pub const LINK_DEFAULT_BPM: f64 = 120.0;
/// Minimum allowed tempo in BPM.
pub const LINK_MIN_BPM: f64 = 20.0;
/// Maximum allowed tempo in BPM.
pub const LINK_MAX_BPM: f64 = 999.0;
/// Number of microseconds per minute.
pub const MICROS_PER_MINUTE: f64 = 60_000_000.0;
/// Default UDP port for Link-compatible reference constants.
pub const LINK_DEFAULT_UDP_PORT: u16 = 20808;
/// Default UDP port for Tona's LAN peer sync protocol.
pub const TONA_LAN_SYNC_DEFAULT_PORT: u16 = 20809;
/// Default IPv4 local-scope multicast group octets (`239.255.76.75`) for Tona LAN peer sync.
pub const TONA_LAN_SYNC_MULTICAST_OCTETS: [u8; 4] = [239, 255, 76, 75];
/// Canonical wire protocol identifier reported in status endpoints and diagnostics.
pub const TONA_LAN_SYNC_PROTOCOL_ID: &str = "tona-lan-sync-v1";
/// SPDX license expression for Tona's first-party LAN sync implementation.
pub const TONA_LAN_SYNC_LICENSE: &str = "MIT OR Apache-2.0";
/// 8-byte binary header identifying Tona LAN sync v1 UDP datagrams.
pub const TONA_LAN_SYNC_WIRE_MAGIC: &[u8; 8] = b"TONASYN1";
/// Maximum encoded wire size in bytes of any [`LinkPacket`].
pub const TONA_LAN_SYNC_MAX_PACKET_BYTES: usize = 64;

const WIRE_KIND_PING: u8 = 1;
const WIRE_KIND_PONG: u8 = 2;
const WIRE_KIND_TIMELINE_SYNC: u8 = 3;
const WIRE_KIND_TRANSPORT_TIMELINE_SYNC: u8 = 4;
const WIRE_FLAG_IS_PLAYING: u8 = 1 << 0;
const WIRE_FLAG_START_STOP_SYNC: u8 = 1 << 1;

/// Strongly-typed snapshot of LAN peer clock & transport sync state exposed over FFI and HTTP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkSyncStatusSnapshot {
    pub enabled: bool,
    pub peer_count: usize,
    pub bpm: f64,
    pub quantum: f64,
    pub beat: f64,
    pub phase: f64,
    pub is_playing: bool,
    pub start_stop_sync_enabled: bool,
    pub generation: u64,
    pub avg_rtt_ms: f64,
    pub port: u16,
    pub multicast_group: alloc::string::String,
    pub protocol: alloc::string::String,
    pub license: alloc::string::String,
}

impl Default for LinkSyncStatusSnapshot {
    fn default() -> Self {
        Self {
            enabled: false,
            peer_count: 0,
            bpm: LINK_DEFAULT_BPM,
            quantum: LINK_DEFAULT_QUANTUM,
            beat: 0.0,
            phase: 0.0,
            is_playing: false,
            start_stop_sync_enabled: true,
            generation: 0,
            avg_rtt_ms: 0.0,
            port: TONA_LAN_SYNC_DEFAULT_PORT,
            multicast_group: alloc::string::String::from("239.255.76.75"),
            protocol: alloc::string::String::from(TONA_LAN_SYNC_PROTOCOL_ID),
            license: alloc::string::String::from(TONA_LAN_SYNC_LICENSE),
        }
    }
}

/// Link timeline session state representing the beat-time mapping function.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LinkTimelineState {
    /// Reference session tempo in BPM.
    pub bpm: f64,
    /// Metric quantum in quarter-note beats (typically 4.0).
    pub quantum: f64,
    /// Reference anchor timestamp in microseconds.
    pub time_origin_micros: u64,
    /// Beat position corresponding to `time_origin_micros`.
    pub beat_origin: f64,
}

impl Default for LinkTimelineState {
    fn default() -> Self {
        Self {
            bpm: LINK_DEFAULT_BPM,
            quantum: LINK_DEFAULT_QUANTUM,
            time_origin_micros: 0,
            beat_origin: 0.0,
        }
    }
}

impl LinkTimelineState {
    /// Creates a new timeline state with the given BPM and quantum.
    #[must_use]
    pub fn new(bpm: f64, quantum: f64, time_origin_micros: u64, beat_origin: f64) -> Self {
        let clamped_bpm = bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        let safe_quantum = if quantum > 0.0 {
            quantum
        } else {
            LINK_DEFAULT_QUANTUM
        };
        Self {
            bpm: clamped_bpm,
            quantum: safe_quantum,
            time_origin_micros,
            beat_origin,
        }
    }

    /// Calculates continuous beat position at a given wall-clock timestamp (in microseconds).
    #[must_use]
    pub fn beat_at_time(&self, time_micros: u64) -> f64 {
        let dt_micros = time_micros as f64 - self.time_origin_micros as f64;
        let elapsed_beats = (dt_micros * self.bpm) / MICROS_PER_MINUTE;
        self.beat_origin + elapsed_beats
    }

    /// Calculates metric phase within the quantum at a given timestamp (in `[0.0, quantum)`).
    ///
    /// Phase represents the fractional progression through the current measure/quantum.
    #[must_use]
    pub fn phase_at_time(&self, time_micros: u64) -> f64 {
        let beat = self.beat_at_time(time_micros);
        let mod_val = beat % self.quantum;
        if mod_val < 0.0 {
            mod_val + self.quantum
        } else {
            mod_val
        }
    }

    /// Calculates the wall-clock timestamp (in microseconds) for a target beat position.
    #[must_use]
    pub fn time_at_beat(&self, target_beat: f64) -> u64 {
        let delta_beats = target_beat - self.beat_origin;
        let dt_micros = (delta_beats * MICROS_PER_MINUTE) / self.bpm;
        let target_micros = self.time_origin_micros as f64 + dt_micros;
        if target_micros < 0.0 {
            0
        } else {
            MissingFloatExt::round(target_micros) as u64
        }
    }

    /// Calculates the timestamp of the next downbeat / quantum boundary from `time_micros`.
    #[must_use]
    pub fn time_at_next_quantum(&self, time_micros: u64) -> u64 {
        let current_beat = self.beat_at_time(time_micros);
        let next_quantum_beat =
            libm::floor(current_beat / self.quantum) * self.quantum + self.quantum;
        self.time_at_beat(next_quantum_beat)
    }

    /// Updates tempo while preserving continuity at `transition_time_micros`.
    pub fn set_tempo(&mut self, new_bpm: f64, transition_time_micros: u64) {
        let current_beat = self.beat_at_time(transition_time_micros);
        self.bpm = new_bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        self.time_origin_micros = transition_time_micros;
        self.beat_origin = current_beat;
    }

    /// Adjusts beat position at `transition_time_micros` (nudging or jump).
    pub const fn request_beat_at_time(&mut self, new_beat: f64, transition_time_micros: u64) {
        self.time_origin_micros = transition_time_micros;
        self.beat_origin = new_beat;
    }
}

/// Link packet message types exchanged over UDP multicast.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum LinkPacket {
    /// Ping message sent to discover peers and measure RTT.
    Ping {
        sender_id: u64,
        client_send_time_micros: u64,
    },
    /// Pong response containing server receive and reply timestamps.
    Pong {
        sender_id: u64,
        client_send_time_micros: u64,
        server_receive_time_micros: u64,
        server_reply_time_micros: u64,
    },
    /// Timeline synchronization beacon broadcasting the current session grid.
    TimelineSync {
        sender_id: u64,
        timeline: LinkTimelineState,
        generation: u64,
    },
    /// Timeline + start/stop transport beacon for Tona's first-party UDP LAN sync v1.
    TransportTimelineSync {
        sender_id: u64,
        timeline: LinkTimelineState,
        generation: u64,
        is_playing: bool,
        start_stop_sync_enabled: bool,
    },
}

fn read_u64_le(bytes: &[u8], offset: usize) -> Option<u64> {
    let s = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn read_f64_le(bytes: &[u8], offset: usize) -> Option<f64> {
    let val = f64::from_bits(read_u64_le(bytes, offset)?);
    val.is_finite().then_some(val)
}

impl LinkPacket {
    /// Encodes this packet into a compact, fixed-width little-endian `TONASYN1` datagram.
    #[must_use]
    pub fn encode_wire(&self, out: &mut [u8]) -> Option<usize> {
        if out.len() < 9 {
            return None;
        }
        out[0..8].copy_from_slice(TONA_LAN_SYNC_WIRE_MAGIC);
        match *self {
            Self::Ping {
                sender_id,
                client_send_time_micros,
            } => {
                if out.len() < 25 {
                    return None;
                }
                out[8] = WIRE_KIND_PING;
                out[9..17].copy_from_slice(&sender_id.to_le_bytes());
                out[17..25].copy_from_slice(&client_send_time_micros.to_le_bytes());
                Some(25)
            }
            Self::Pong {
                sender_id,
                client_send_time_micros,
                server_receive_time_micros,
                server_reply_time_micros,
            } => {
                if out.len() < 41 {
                    return None;
                }
                out[8] = WIRE_KIND_PONG;
                out[9..17].copy_from_slice(&sender_id.to_le_bytes());
                out[17..25].copy_from_slice(&client_send_time_micros.to_le_bytes());
                out[25..33].copy_from_slice(&server_receive_time_micros.to_le_bytes());
                out[33..41].copy_from_slice(&server_reply_time_micros.to_le_bytes());
                Some(41)
            }
            Self::TimelineSync {
                sender_id,
                timeline,
                generation,
            } => {
                if out.len() < 57 {
                    return None;
                }
                out[8] = WIRE_KIND_TIMELINE_SYNC;
                out[9..17].copy_from_slice(&sender_id.to_le_bytes());
                out[17..25].copy_from_slice(&generation.to_le_bytes());
                out[25..33].copy_from_slice(&timeline.bpm.to_bits().to_le_bytes());
                out[33..41].copy_from_slice(&timeline.quantum.to_bits().to_le_bytes());
                out[41..49].copy_from_slice(&timeline.time_origin_micros.to_le_bytes());
                out[49..57].copy_from_slice(&timeline.beat_origin.to_bits().to_le_bytes());
                Some(57)
            }
            Self::TransportTimelineSync {
                sender_id,
                timeline,
                generation,
                is_playing,
                start_stop_sync_enabled,
            } => {
                if out.len() < 58 {
                    return None;
                }
                out[8] = WIRE_KIND_TRANSPORT_TIMELINE_SYNC;
                out[9..17].copy_from_slice(&sender_id.to_le_bytes());
                out[17..25].copy_from_slice(&generation.to_le_bytes());
                out[25..33].copy_from_slice(&timeline.bpm.to_bits().to_le_bytes());
                out[33..41].copy_from_slice(&timeline.quantum.to_bits().to_le_bytes());
                out[41..49].copy_from_slice(&timeline.time_origin_micros.to_le_bytes());
                out[49..57].copy_from_slice(&timeline.beat_origin.to_bits().to_le_bytes());
                let mut flags = 0_u8;
                if is_playing {
                    flags |= WIRE_FLAG_IS_PLAYING;
                }
                if start_stop_sync_enabled {
                    flags |= WIRE_FLAG_START_STOP_SYNC;
                }
                out[57] = flags;
                Some(58)
            }
        }
    }

    /// Strictly parses and validates a `TONASYN1` UDP datagram, rejecting invalid magic, length,
    /// non-finite floats, or out-of-range BPM/quantum values.
    #[must_use]
    pub fn decode_wire(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 9 || &bytes[0..8] != TONA_LAN_SYNC_WIRE_MAGIC {
            return None;
        }
        match bytes[8] {
            WIRE_KIND_PING if bytes.len() == 25 => Some(Self::Ping {
                sender_id: read_u64_le(bytes, 9)?,
                client_send_time_micros: read_u64_le(bytes, 17)?,
            }),
            WIRE_KIND_PONG if bytes.len() == 41 => Some(Self::Pong {
                sender_id: read_u64_le(bytes, 9)?,
                client_send_time_micros: read_u64_le(bytes, 17)?,
                server_receive_time_micros: read_u64_le(bytes, 25)?,
                server_reply_time_micros: read_u64_le(bytes, 33)?,
            }),
            WIRE_KIND_TIMELINE_SYNC if bytes.len() == 57 => {
                let sender_id = read_u64_le(bytes, 9)?;
                let generation = read_u64_le(bytes, 17)?;
                let bpm = read_f64_le(bytes, 25)?;
                let quantum = read_f64_le(bytes, 33)?;
                let time_origin_micros = read_u64_le(bytes, 41)?;
                let beat_origin = read_f64_le(bytes, 49)?;
                if !(LINK_MIN_BPM..=LINK_MAX_BPM).contains(&bpm)
                    || !(0.25..=64.0).contains(&quantum)
                {
                    return None;
                }
                Some(Self::TimelineSync {
                    sender_id,
                    timeline: LinkTimelineState {
                        bpm,
                        quantum,
                        time_origin_micros,
                        beat_origin,
                    },
                    generation,
                })
            }
            WIRE_KIND_TRANSPORT_TIMELINE_SYNC if bytes.len() == 58 => {
                let sender_id = read_u64_le(bytes, 9)?;
                let generation = read_u64_le(bytes, 17)?;
                let bpm = read_f64_le(bytes, 25)?;
                let quantum = read_f64_le(bytes, 33)?;
                let time_origin_micros = read_u64_le(bytes, 41)?;
                let beat_origin = read_f64_le(bytes, 49)?;
                let flags = bytes[57];
                if !(LINK_MIN_BPM..=LINK_MAX_BPM).contains(&bpm)
                    || !(0.25..=64.0).contains(&quantum)
                {
                    return None;
                }
                Some(Self::TransportTimelineSync {
                    sender_id,
                    timeline: LinkTimelineState {
                        bpm,
                        quantum,
                        time_origin_micros,
                        beat_origin,
                    },
                    generation,
                    is_playing: (flags & WIRE_FLAG_IS_PLAYING) != 0,
                    start_stop_sync_enabled: (flags & WIRE_FLAG_START_STOP_SYNC) != 0,
                })
            }
            _ => None,
        }
    }
}

/// Discovered peer node on the local Link network.
#[derive(Debug, Clone)]
pub struct LinkPeerNode {
    pub peer_id: u64,
    pub last_seen_micros: u64,
    pub rtt_micros: u64,
    pub clock_offset_micros: i64,
    pub proposed_bpm: f64,
    pub generation: u64,
}

/// Decentralized Ableton Link Session Controller.
#[derive(Debug, Clone)]
pub struct LinkSession {
    /// Unique 64-bit ID identifying this local node.
    pub local_peer_id: u64,
    /// Active synchronized timeline state.
    pub timeline: LinkTimelineState,
    /// Monotonically increasing configuration generation.
    pub generation: u64,
    /// List of active peer nodes on the network.
    pub peers: Vec<LinkPeerNode>,
    /// Whether Link synchronization is enabled.
    pub enabled: bool,
    /// Whether start/stop transport state is synchronized with peers.
    pub start_stop_sync_enabled: bool,
    /// Current transport play state.
    pub is_playing: bool,
}

impl LinkSession {
    /// Creates a new Link session with the given local peer ID and initial tempo.
    #[must_use]
    pub fn new(local_peer_id: u64, initial_bpm: f64) -> Self {
        Self {
            local_peer_id,
            timeline: LinkTimelineState::new(initial_bpm, LINK_DEFAULT_QUANTUM, 0, 0.0),
            generation: 1,
            peers: Vec::new(),
            enabled: true,
            start_stop_sync_enabled: true,
            is_playing: false,
        }
    }

    /// Sets local tempo and increments generation to propagate consensus to peers.
    pub fn set_tempo(&mut self, bpm: f64, now_micros: u64) {
        self.timeline.set_tempo(bpm, now_micros);
        self.generation += 1;
    }

    /// Updates local play/stop state, beat anchor, and tempo atomically and increments generation.
    pub const fn set_transport_state(
        &mut self,
        is_playing: bool,
        beat: f64,
        bpm: f64,
        now_micros: u64,
    ) {
        self.timeline.bpm = bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        self.timeline.time_origin_micros = now_micros;
        self.timeline.beat_origin = if beat.is_finite() { beat.max(0.0) } else { 0.0 };
        self.is_playing = is_playing;
        self.generation += 1;
    }

    fn adopt_remote_timeline(
        &mut self,
        sender_id: u64,
        mut timeline: LinkTimelineState,
        generation: u64,
        remote_playing: Option<(bool, bool)>,
        now_micros: u64,
    ) {
        let mut measured_offset = 0_i64;
        if let Some(peer) = self.peers.iter_mut().find(|p| p.peer_id == sender_id) {
            peer.last_seen_micros = now_micros;
            peer.proposed_bpm = timeline.bpm;
            peer.generation = generation;
            measured_offset = peer.clock_offset_micros;
        } else {
            self.peers.push(LinkPeerNode {
                peer_id: sender_id,
                last_seen_micros: now_micros,
                rtt_micros: 1000,
                clock_offset_micros: 0,
                proposed_bpm: timeline.bpm,
                generation,
            });
        }

        if generation > self.generation {
            let adjusted_origin = i128::from(timeline.time_origin_micros)
                .saturating_sub(i128::from(measured_offset))
                .clamp(0, i128::from(u64::MAX)) as u64;
            timeline.time_origin_micros = adjusted_origin;
            self.timeline = timeline;
            self.generation = generation;
            if let Some((playing, remote_start_stop)) = remote_playing
                && self.start_stop_sync_enabled
                && remote_start_stop
            {
                self.is_playing = playing;
            }
        }
    }

    /// Processes an incoming Link network packet.
    pub fn handle_packet(&mut self, packet: LinkPacket, now_micros: u64) -> Option<LinkPacket> {
        if !self.enabled {
            return None;
        }

        match packet {
            LinkPacket::Ping {
                sender_id,
                client_send_time_micros,
            } => {
                if sender_id == self.local_peer_id {
                    return None;
                }
                if let Some(peer) = self.peers.iter_mut().find(|p| p.peer_id == sender_id) {
                    peer.last_seen_micros = now_micros;
                } else {
                    self.peers.push(LinkPeerNode {
                        peer_id: sender_id,
                        last_seen_micros: now_micros,
                        rtt_micros: 1000,
                        clock_offset_micros: 0,
                        proposed_bpm: self.timeline.bpm,
                        generation: 0,
                    });
                }
                Some(LinkPacket::Pong {
                    sender_id: self.local_peer_id,
                    client_send_time_micros,
                    server_receive_time_micros: now_micros,
                    server_reply_time_micros: now_micros,
                })
            }
            LinkPacket::Pong {
                sender_id,
                client_send_time_micros,
                server_receive_time_micros,
                server_reply_time_micros,
            } => {
                if sender_id == self.local_peer_id {
                    return None;
                }
                let rtt = now_micros.saturating_sub(client_send_time_micros);
                let clock_offset =
                    i64::midpoint(
                        server_receive_time_micros as i64,
                        server_reply_time_micros as i64,
                    ) - i64::midpoint(client_send_time_micros as i64, now_micros as i64);

                if let Some(peer) = self.peers.iter_mut().find(|p| p.peer_id == sender_id) {
                    peer.last_seen_micros = now_micros;
                    peer.rtt_micros = rtt;
                    peer.clock_offset_micros = clock_offset;
                } else {
                    self.peers.push(LinkPeerNode {
                        peer_id: sender_id,
                        last_seen_micros: now_micros,
                        rtt_micros: rtt,
                        clock_offset_micros: clock_offset,
                        proposed_bpm: self.timeline.bpm,
                        generation: 0,
                    });
                }
                None
            }
            LinkPacket::TimelineSync {
                sender_id,
                timeline,
                generation,
            } => {
                if sender_id == self.local_peer_id {
                    return None;
                }
                self.adopt_remote_timeline(sender_id, timeline, generation, None, now_micros);
                None
            }
            LinkPacket::TransportTimelineSync {
                sender_id,
                timeline,
                generation,
                is_playing,
                start_stop_sync_enabled,
            } => {
                if sender_id == self.local_peer_id {
                    return None;
                }
                self.adopt_remote_timeline(
                    sender_id,
                    timeline,
                    generation,
                    Some((is_playing, start_stop_sync_enabled)),
                    now_micros,
                );
                None
            }
        }
    }

    /// Emits a periodic heartbeat / sync beacon packet.
    #[must_use]
    pub const fn create_timeline_beacon(&self) -> LinkPacket {
        LinkPacket::TimelineSync {
            sender_id: self.local_peer_id,
            timeline: self.timeline,
            generation: self.generation,
        }
    }

    /// Emits a timeline + start/stop transport beacon for Tona's UDP LAN sync v1 protocol.
    #[must_use]
    pub const fn create_transport_beacon(&self) -> LinkPacket {
        LinkPacket::TransportTimelineSync {
            sender_id: self.local_peer_id,
            timeline: self.timeline,
            generation: self.generation,
            is_playing: self.is_playing,
            start_stop_sync_enabled: self.start_stop_sync_enabled,
        }
    }

    /// Mean round-trip time across currently known peers in microseconds (`0` when isolated).
    #[must_use]
    pub fn avg_rtt_micros(&self) -> u64 {
        if self.peers.is_empty() {
            return 0;
        }
        let sum: u128 = self.peers.iter().map(|p| u128::from(p.rtt_micros)).sum();
        (sum / self.peers.len() as u128) as u64
    }

    /// Prunes stale peers that have not sent beacons within `timeout_micros`.
    pub fn prune_stale_peers(&mut self, now_micros: u64, timeout_micros: u64) {
        self.peers
            .retain(|p| now_micros.saturating_sub(p.last_seen_micros) <= timeout_micros);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ableton_link_timeline_math() {
        let timeline = LinkTimelineState::new(120.0, 4.0, 0, 0.0);
        // At 120 BPM, 1 beat = 0.5s = 500,000 micros
        assert!((timeline.beat_at_time(500_000) - 1.0).abs() < 1e-6);
        assert!((timeline.beat_at_time(1_000_000) - 2.0).abs() < 1e-6);
        assert!((timeline.phase_at_time(1_000_000) - 2.0).abs() < 1e-6);
        assert!((timeline.phase_at_time(2_000_000) - 0.0).abs() < 1e-6); // Beat 4.0 wraps to 0.0 in quantum 4

        // Next quantum boundary from 500_000 (Beat 1.0) is Beat 4.0 = 2_000_000 micros
        assert_eq!(timeline.time_at_next_quantum(500_000), 2_000_000);
    }

    #[test]
    fn test_ableton_link_tempo_and_phase_sync() {
        let mut node_a = LinkSession::new(101, 120.0);
        let mut node_b = LinkSession::new(102, 120.0);
        let mut node_c = LinkSession::new(103, 120.0);

        // Node A changes tempo to 128 BPM
        let change_time = 1_000_000;
        node_a.set_tempo(128.0, change_time);
        assert_eq!(node_a.generation, 2);

        // Node A broadcasts beacon
        let beacon = node_a.create_timeline_beacon();

        // Node B and C receive beacon
        node_b.handle_packet(beacon.clone(), change_time + 5_000); // 5ms latency
        node_c.handle_packet(beacon, change_time + 8_000); // 8ms latency

        // Verify all 3 nodes converged to 128.0 BPM in < 20 ms
        assert_eq!(node_b.timeline.bpm, 128.0);
        assert_eq!(node_c.timeline.bpm, 128.0);
        assert_eq!(node_b.generation, 2);
        assert_eq!(node_c.generation, 2);

        // Verify phase alignment across nodes at t = 2.0s
        let eval_time = 2_000_000;
        let phase_a = node_a.timeline.phase_at_time(eval_time);
        let phase_b = node_b.timeline.phase_at_time(eval_time);
        let phase_c = node_c.timeline.phase_at_time(eval_time);
        assert!((phase_a - phase_b).abs() < 1e-6);
        assert!((phase_a - phase_c).abs() < 1e-6);
    }

    #[test]
    fn test_ableton_link_ping_pong_rtt() {
        let mut server = LinkSession::new(1, 120.0);
        let mut client = LinkSession::new(2, 120.0);

        let t0 = 100_000;
        let ping = LinkPacket::Ping {
            sender_id: 2,
            client_send_time_micros: t0,
        };

        let t1 = 104_000; // 4ms transit
        let pong = server.handle_packet(ping, t1).expect("Server replies pong");

        let t2 = 108_000; // 4ms return
        client.handle_packet(pong, t2);

        assert_eq!(client.peers.len(), 1);
        assert_eq!(client.peers[0].peer_id, 1);
        assert_eq!(client.peers[0].rtt_micros, 8_000); // Total RTT = 8ms
    }
}
