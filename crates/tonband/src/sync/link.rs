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
/// Default UDP port for Ableton Link protocol multicast/broadcast.
pub const LINK_DEFAULT_UDP_PORT: u16 = 20808;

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

                if let Some(peer) = self.peers.iter_mut().find(|p| p.peer_id == sender_id) {
                    peer.last_seen_micros = now_micros;
                    peer.proposed_bpm = timeline.bpm;
                    peer.generation = generation;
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

                // If remote generation is higher, adopt remote tempo and phase seamlessly
                if generation > self.generation {
                    self.timeline = timeline;
                    self.generation = generation;
                }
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
