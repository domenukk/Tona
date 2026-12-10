//! Host-side UDP LAN Peer Sync Bridge for `tona-server`.
//!
//! Bridges local-network `TONASYN1` UDP multicast/unicast beacons (`tonband::sync::lan_udp`)
//! into active browser WebSocket collaboration sessions via [`TransportKeyframe`] broadcasts,
//! allowing browser tabs and mobile web clients to lock tempo, phase, and start/stop with
//! native desktop Tondaw peers on the same LAN.

use std::sync::{Arc, Mutex};

use audio_engine::sync::{
    LINK_DEFAULT_BPM, LINK_MAX_BPM, LINK_MIN_BPM, LanSyncConfig, LanSyncService,
    LinkSyncStatusSnapshot, TONA_LAN_SYNC_DEFAULT_PORT,
};
use serde::Deserialize;
use tonalang::collab::{
    CollabSessionManager, TransportKeyframe, TransportSyncState, current_unix_ms,
};

const LAN_BRIDGE_PEER_ID: &str = "lan_sync_bridge";

/// JSON request body for `POST /api/sync/lan`.
#[derive(Debug, Default, Deserialize)]
pub struct LanSyncUpdateRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub is_playing: Option<bool>,
    #[serde(default)]
    pub beat: Option<f64>,
}

struct LanSyncBridgeInner {
    port: u16,
    last_bpm: f64,
    last_relayed_generation: u64,
    last_pushed_room_seq: u64,
    service: Option<LanSyncService>,
}

/// Thread-safe handle managing the optional `tona-server` UDP LAN peer sync daemon.
#[derive(Clone)]
pub struct LanSyncBridgeHandle {
    inner: Arc<Mutex<LanSyncBridgeInner>>,
}

impl std::fmt::Debug for LanSyncBridgeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let snap = self.status();
        f.debug_struct("LanSyncBridgeHandle")
            .field("enabled", &snap.enabled)
            .field("port", &snap.port)
            .field("peer_count", &snap.peer_count)
            .finish()
    }
}

fn lock_bridge(inner: &Mutex<LanSyncBridgeInner>) -> std::sync::MutexGuard<'_, LanSyncBridgeInner> {
    inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl LanSyncBridgeHandle {
    /// Creates a new handle configured for `port` (default `20809`).
    /// If `start_enabled` is `true`, binds the LAN UDP socket immediately.
    ///
    /// # Errors
    /// Returns an error description if `start_enabled` is `true` and binding the UDP socket fails.
    pub fn new(port: u16, start_enabled: bool) -> Result<Self, String> {
        let effective_port = if port == 0 {
            TONA_LAN_SYNC_DEFAULT_PORT
        } else {
            port
        };
        let service = if start_enabled {
            let cfg = LanSyncConfig::lan_multicast(effective_port, LINK_DEFAULT_BPM);
            Some(
                LanSyncService::start(cfg)
                    .map_err(|err| format!("Failed to start LAN sync bridge: {err}"))?,
            )
        } else {
            None
        };
        let initial_gen = service
            .as_ref()
            .map_or(0, |svc| svc.status_snapshot().generation);
        Ok(Self {
            inner: Arc::new(Mutex::new(LanSyncBridgeInner {
                port: effective_port,
                last_bpm: LINK_DEFAULT_BPM,
                last_relayed_generation: initial_gen,
                last_pushed_room_seq: 0,
                service,
            })),
        })
    }

    /// Returns the current strongly-typed LAN sync status snapshot.
    #[must_use]
    pub fn status(&self) -> LinkSyncStatusSnapshot {
        let guard = lock_bridge(&self.inner);
        guard.service.as_ref().map_or_else(
            || LinkSyncStatusSnapshot {
                enabled: false,
                bpm: guard.last_bpm,
                port: guard.port,
                ..LinkSyncStatusSnapshot::default()
            },
            LanSyncService::status_snapshot,
        )
    }

    /// Applies an enable/disable toggle and/or tempo/transport update from `POST /api/sync/lan`.
    ///
    /// # Errors
    /// Returns an error string if enabling the LAN UDP socket fails or numeric inputs are non-finite.
    pub fn apply_update(
        &self,
        req: &LanSyncUpdateRequest,
    ) -> Result<LinkSyncStatusSnapshot, String> {
        if let Some(bpm) = req.bpm
            && (!bpm.is_finite() || !(LINK_MIN_BPM..=LINK_MAX_BPM).contains(&bpm))
        {
            return Err(format!(
                "Invalid bpm {bpm}; expected finite value in {LINK_MIN_BPM}..={LINK_MAX_BPM}"
            ));
        }
        if let Some(beat) = req.beat
            && (!beat.is_finite() || beat < 0.0)
        {
            return Err(format!("Invalid beat {beat}; expected finite value >= 0.0"));
        }

        let mut guard = lock_bridge(&self.inner);
        if let Some(bpm) = req.bpm {
            guard.last_bpm = bpm;
        }
        if let Some(enable) = req.enabled {
            if enable && guard.service.is_none() {
                let cfg = LanSyncConfig::lan_multicast(guard.port, guard.last_bpm);
                let svc = LanSyncService::start(cfg)
                    .map_err(|err| format!("Failed to start LAN sync bridge: {err}"))?;
                guard.last_relayed_generation = svc.status_snapshot().generation;
                guard.service = Some(svc);
            } else if !enable {
                guard.service = None;
            }
        }
        let target_bpm = guard.last_bpm;
        let updated_snap = if let Some(ref svc) = guard.service {
            let mut published = false;
            if req.is_playing.is_some() || req.beat.is_some() {
                let cur = svc.status_snapshot();
                svc.publish_transport(
                    req.is_playing.unwrap_or(cur.is_playing),
                    req.beat.unwrap_or(cur.beat),
                    req.bpm.unwrap_or(target_bpm),
                );
                published = true;
            } else if let Some(bpm) = req.bpm {
                svc.publish_tempo(bpm);
                published = true;
            }
            Some((svc.status_snapshot(), published))
        } else {
            None
        };
        if let Some((snap, published)) = updated_snap {
            if published {
                guard.last_relayed_generation = snap.generation;
            }
            Ok(snap)
        } else {
            Ok(LinkSyncStatusSnapshot {
                enabled: false,
                bpm: guard.last_bpm,
                port: guard.port,
                ..LinkSyncStatusSnapshot::default()
            })
        }
    }

    /// Checks whether a remote LAN peer advanced the timeline generation and, if so, fans out
    /// a synchronized [`TransportKeyframe`] to active browser WebSocket rooms.
    #[must_use]
    pub fn relay_remote_changes_to_rooms(&self, collab_manager: &CollabSessionManager) -> usize {
        let keyframe_opt = {
            let mut guard = lock_bridge(&self.inner);
            let Some(ref svc) = guard.service else {
                return 0;
            };
            let snap = svc.status_snapshot();
            if snap.generation <= guard.last_relayed_generation || snap.peer_count == 0 {
                return 0;
            }
            guard.last_relayed_generation = snap.generation;
            guard.last_bpm = snap.bpm;
            drop(guard);
            let state = if snap.is_playing {
                TransportSyncState::Playing
            } else {
                TransportSyncState::Stopped
            };
            Some(TransportKeyframe {
                state,
                anchor_beat: snap.beat.max(0.0),
                anchor_server_ms: i64::try_from(current_unix_ms())
                    .expect("wall-clock milliseconds since UNIX_EPOCH exceed i64"),
                bpm: snap.bpm,
                loop_region: None,
                initiated_by: String::from(LAN_BRIDGE_PEER_ID),
            })
        };
        keyframe_opt.map_or(0, |kf| collab_manager.broadcast_lan_transport_keyframe(&kf))
    }

    /// Relays the latest peer-initiated browser room [`TransportKeyframe`] out to UDP LAN peers
    /// without echoing it back into WebSocket rooms.
    #[must_use]
    pub fn relay_room_changes_to_lan(&self, collab_manager: &CollabSessionManager) -> bool {
        let mut guard = lock_bridge(&self.inner);
        let Some((seq, kf)) =
            collab_manager.latest_room_transport_keyframe_since(guard.last_pushed_room_seq)
        else {
            return false;
        };
        guard.last_pushed_room_seq = seq;
        if kf.initiated_by == LAN_BRIDGE_PEER_ID
            || !kf.bpm.is_finite()
            || !(LINK_MIN_BPM..=LINK_MAX_BPM).contains(&kf.bpm)
        {
            return false;
        }
        let published_snap = if let Some(ref svc) = guard.service {
            let is_playing = matches!(kf.state, TransportSyncState::Playing);
            let now_ms = current_unix_ms() as f64;
            let beat = kf.compute_compensated_beat_at_server_ms(now_ms).max(0.0);
            svc.publish_transport(is_playing, beat, kf.bpm);
            Some(svc.status_snapshot())
        } else {
            None
        };
        if let Some(snap) = published_snap {
            guard.last_relayed_generation = snap.generation;
            guard.last_bpm = snap.bpm;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        net::UdpSocket,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use audio_engine::sync::{
        LINK_DEFAULT_BPM, LanSyncConfig, LanSyncService, LinkPacket, TONA_LAN_SYNC_LICENSE,
        TONA_LAN_SYNC_MAX_PACKET_BYTES, TONA_LAN_SYNC_PROTOCOL_ID, unix_clock_micros,
    };
    use tonalang::collab::{
        CollabSessionManager, TransportKeyframe, TransportSyncState, current_unix_ms,
    };

    use super::{LanSyncBridgeHandle, LanSyncBridgeInner, LanSyncUpdateRequest};

    #[test]
    fn lan_bridge_toggle_and_validation_work() {
        let bridge = LanSyncBridgeHandle::new(20809, false).expect("init disabled bridge");
        let initial = bridge.status();
        assert!(!initial.enabled);
        assert_eq!(initial.protocol, TONA_LAN_SYNC_PROTOCOL_ID);
        assert_eq!(initial.license, TONA_LAN_SYNC_LICENSE);

        let enabled = bridge
            .apply_update(&LanSyncUpdateRequest {
                enabled: Some(true),
                bpm: Some(130.0),
                is_playing: Some(true),
                beat: Some(2.0),
            })
            .expect("enable bridge");
        assert!(enabled.enabled);
        assert!((enabled.bpm - 130.0).abs() < 0.01);
        assert!(enabled.is_playing);

        assert!(
            bridge
                .apply_update(&LanSyncUpdateRequest {
                    bpm: Some(f64::NAN),
                    ..LanSyncUpdateRequest::default()
                })
                .is_err()
        );

        let disabled = bridge
            .apply_update(&LanSyncUpdateRequest {
                enabled: Some(false),
                ..LanSyncUpdateRequest::default()
            })
            .expect("disable bridge");
        assert!(!disabled.enabled);
    }

    #[test]
    fn lan_bridge_relays_room_keyframes_to_udp_peers_without_echo() {
        let svc = LanSyncService::start(LanSyncConfig::loopback_ephemeral(LINK_DEFAULT_BPM))
            .expect("loopback LAN service");
        let svc_addr = svc.local_addr();
        let initial_gen = svc.status_snapshot().generation;
        let bridge = LanSyncBridgeHandle {
            inner: Arc::new(Mutex::new(LanSyncBridgeInner {
                port: svc_addr.port(),
                last_bpm: LINK_DEFAULT_BPM,
                last_relayed_generation: initial_gen,
                last_pushed_room_seq: 0,
                service: Some(svc),
            })),
        };

        let peer_sock = UdpSocket::bind("127.0.0.1:0").expect("bind peer UDP");
        peer_sock
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("set read timeout");
        let mut ping_buf = [0_u8; TONA_LAN_SYNC_MAX_PACKET_BYTES];
        let ping_len = LinkPacket::Ping {
            sender_id: 0xABCD_1234_5678_90EF,
            client_send_time_micros: unix_clock_micros(),
        }
        .encode_wire(&mut ping_buf)
        .expect("encode Ping");
        peer_sock
            .send_to(&ping_buf[..ping_len], svc_addr)
            .expect("register UDP peer via Ping");

        let tmp = tempfile::tempdir().expect("tempdir");
        let mgr = CollabSessionManager::with_storage(tmp.path()).expect("collab manager");
        let (_sub_id, _view, _rx) = mgr
            .try_subscribe_session_with_id("bidi_lan_room")
            .expect("subscribe room");

        let wait_peer_deadline = Instant::now() + Duration::from_secs(1);
        while bridge.status().peer_count == 0 && Instant::now() < wait_peer_deadline {
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(
            bridge.status().peer_count >= 1,
            "Ping must register UDP peer"
        );

        let now_ms = i64::try_from(current_unix_ms()).expect("unix ms fits i64");
        mgr.submit_peer_transport_action(
            "bidi_lan_room",
            TransportKeyframe {
                state: TransportSyncState::Playing,
                anchor_beat: 8.0,
                anchor_server_ms: now_ms,
                bpm: 142.0,
                loop_region: None,
                initiated_by: String::from("peer_browser_a"),
            },
        )
        .expect("submit browser keyframe");

        assert!(bridge.relay_room_changes_to_lan(&mgr));
        assert!(!bridge.relay_room_changes_to_lan(&mgr));
        assert_eq!(
            bridge.relay_remote_changes_to_rooms(&mgr),
            0,
            "Outbound browser keyframe must not echo back into WS rooms"
        );

        let mut buf = [0_u8; TONA_LAN_SYNC_MAX_PACKET_BYTES];
        let mut saw_playing_142 = false;
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            match peer_sock.recv_from(&mut buf) {
                Ok((n, _)) => {
                    if let Some(LinkPacket::TransportTimelineSync {
                        timeline,
                        is_playing,
                        ..
                    }) = LinkPacket::decode_wire(&buf[..n])
                        && is_playing
                        && (timeline.bpm - 142.0).abs() < 0.05
                    {
                        saw_playing_142 = true;
                        break;
                    }
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(err) => panic!("unexpected UDP recv_from error: {err}"),
            }
        }
        assert!(
            saw_playing_142,
            "UDP peer must receive relayed 142 BPM Playing beacon from browser room"
        );
    }
}
