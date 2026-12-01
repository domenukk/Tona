use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
};

use serde::{Deserialize, Serialize};

use super::NTP_CLOCK_WINDOW_SIZE;

/// Client-initiated NTP-style clock sync ping (`M8.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockPing {
    pub t0_client_ms: i64,
}

/// Server response to [`ClockPing`] carrying `t0_client_ms`, `server_ts_ms`, and client receipt `t1_client_ms` (`M8.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockPong {
    pub t0_client_ms: i64,
    pub server_ts_ms: i64,
    #[serde(default)]
    pub t1_client_ms: i64,
}

impl ClockPong {
    /// Returns a copy stamped with the client receipt timestamp `t1_client_ms`.
    #[must_use]
    pub const fn with_client_receive_ms(mut self, t1_client_ms: i64) -> Self {
        self.t1_client_ms = t1_client_ms;
        self
    }

    /// Round-trip time in milliseconds (`t1_client_ms - t0_client_ms`).
    #[must_use]
    pub const fn rtt_ms(&self) -> i64 {
        self.t1_client_ms - self.t0_client_ms
    }

    /// Instantaneous NTP clock offset sample in milliseconds.
    #[must_use]
    pub fn sample_offset_ms(&self) -> f64 {
        (self.server_ts_ms as f64) - ((self.t0_client_ms + self.t1_client_ms) as f64) * 0.5
    }

    /// Computes exact RFC 5905 4-timestamp NTP clock offset `((t1_server_recv - t0_client) + (t2_server_send - t3_client_recv)) / 2` (`P1-3`).
    #[must_use]
    pub fn ntp_offset_ms_4ts(
        t0_client_ms: i64,
        t1_server_recv_ms: i64,
        t2_server_send_ms: i64,
        t3_client_recv_ms: i64,
    ) -> f64 {
        (((t1_server_recv_ms - t0_client_ms) + (t2_server_send_ms - t3_client_recv_ms)) as f64)
            * 0.5
    }
}

/// 8-sample sliding window median NTP clock-offset estimator (`M8.4`).
///
/// Computes the median clock offset across the most recent 8 [`ClockPong`] samples
/// so outliers and network jitter spikes are rejected.
#[derive(Debug, Clone, Default)]
pub struct NtpClockSyncEstimator {
    offsets_ms: [f64; NTP_CLOCK_WINDOW_SIZE],
    rtts_ms: [f64; NTP_CLOCK_WINDOW_SIZE],
    write_idx: usize,
    sample_len: usize,
}

impl NtpClockSyncEstimator {
    /// Creates an empty 8-sample sliding window [`NtpClockSyncEstimator`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            offsets_ms: [0.0; NTP_CLOCK_WINDOW_SIZE],
            rtts_ms: [0.0; NTP_CLOCK_WINDOW_SIZE],
            write_idx: 0,
            sample_len: 0,
        }
    }

    /// Records a [`ClockPong`] sample (using `pong.t1_client_ms`) and returns the updated median offset in ms.
    pub fn ingest_pong(&mut self, pong: ClockPong) -> f64 {
        self.record_sample(pong.t0_client_ms, pong.server_ts_ms, pong.t1_client_ms)
    }

    /// Records a `(t0_client_ms, server_ts_ms, t1_client_ms)` triplet into the 8-sample sliding window
    /// and returns the median clock offset.
    pub fn record_sample(
        &mut self,
        t0_client_ms: i64,
        server_ts_ms: i64,
        t1_client_ms: i64,
    ) -> f64 {
        let theta = (server_ts_ms as f64) - ((t0_client_ms + t1_client_ms) as f64) * 0.5;
        let rtt = (t1_client_ms - t0_client_ms).max(0) as f64;
        self.offsets_ms[self.write_idx] = theta;
        self.rtts_ms[self.write_idx] = rtt;
        self.write_idx = (self.write_idx + 1) % NTP_CLOCK_WINDOW_SIZE;
        if self.sample_len < NTP_CLOCK_WINDOW_SIZE {
            self.sample_len += 1;
        }
        self.median_offset_ms()
    }

    /// Records a 4-timestamp `(t0_client_ms, t1_server_recv_ms, t2_server_send_ms, t3_client_recv_ms)`
    /// NTP sample into the 8-sample sliding window and returns the updated median clock offset (`P1-3`).
    pub fn record_sample_4ts(
        &mut self,
        t0_client_ms: i64,
        t1_server_recv_ms: i64,
        t2_server_send_ms: i64,
        t3_client_recv_ms: i64,
    ) -> f64 {
        let theta = ClockPong::ntp_offset_ms_4ts(
            t0_client_ms,
            t1_server_recv_ms,
            t2_server_send_ms,
            t3_client_recv_ms,
        );
        let rtt = ((t3_client_recv_ms - t0_client_ms) - (t2_server_send_ms - t1_server_recv_ms))
            .max(0) as f64;
        self.offsets_ms[self.write_idx] = theta;
        self.rtts_ms[self.write_idx] = rtt;
        self.write_idx = (self.write_idx + 1) % NTP_CLOCK_WINDOW_SIZE;
        if self.sample_len < NTP_CLOCK_WINDOW_SIZE {
            self.sample_len += 1;
        }
        self.median_offset_ms()
    }

    /// Number of samples currently in the sliding window (`0..=8`).
    #[must_use]
    pub const fn sample_count(&self) -> usize {
        self.sample_len
    }

    /// Sliding-window median clock offset in milliseconds.
    #[must_use]
    pub fn median_offset_ms(&self) -> f64 {
        if self.sample_len == 0 {
            return 0.0;
        }
        let mut sorted = self.offsets_ms;
        let window = &mut sorted[..self.sample_len];
        window.sort_by(f64::total_cmp);
        let mid = window.len() / 2;
        if window.len().is_multiple_of(2) {
            f64::midpoint(window[mid - 1], window[mid])
        } else {
            window[mid]
        }
    }

    /// Minimum observed round-trip time in milliseconds across the current window.
    #[must_use]
    pub fn min_rtt_ms(&self) -> f64 {
        self.rtts_ms[..self.sample_len]
            .iter()
            .copied()
            .min_by(f64::total_cmp)
            .unwrap_or(0.0)
    }

    /// Converts a client local timestamp `local_client_ms` into estimated server timestamp in ms (`local + \hat{\theta}`).
    #[must_use]
    pub fn estimated_server_time_ms(&self, local_client_ms: i64) -> f64 {
        (local_client_ms as f64) + self.median_offset_ms()
    }
}

/// Shared session transport playback state (`M8.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TransportSyncState {
    Playing,
    #[default]
    Stopped,
    Paused,
}

/// Per-peer transport synchronization mode (`M8.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TransportSyncMode {
    /// Local Play/Stop/Seek broadcasts a room [`TransportKeyframe`] and incoming room keyframes drive local playback.
    #[default]
    FollowSessionTransport,
    /// Local Play/Stop/Seek/Solo stays strictly local (`Independent Audition`) and incoming room keyframes do not override local playback.
    IndependentAudition,
}

/// Authoritative room transport keyframe broadcast when a peer in `FollowSessionTransport` mode presses Play, Stop, or Seek (`M8.4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportKeyframe {
    pub state: TransportSyncState,
    pub anchor_beat: f64,
    pub anchor_server_ms: i64,
    pub bpm: f64,
    pub loop_region: Option<(f64, f64)>,
    pub initiated_by: String,
}

impl TransportKeyframe {
    /// Computes the exact clock-offset-compensated beat position at `server_now_ms`.
    #[must_use]
    pub fn compute_compensated_beat_at_server_ms(&self, server_now_ms: f64) -> f64 {
        if self.state != TransportSyncState::Playing || self.bpm <= 0.0 {
            return self.anchor_beat.max(0.0);
        }
        let elapsed_ms = server_now_ms - (self.anchor_server_ms as f64);
        let raw_beat = self.anchor_beat + (elapsed_ms / 60_000.0) * self.bpm;
        if let Some((loop_start, loop_end)) = self.loop_region
            && loop_end > loop_start
            && raw_beat >= loop_end
        {
            let span = loop_end - loop_start;
            return loop_start + (raw_beat - loop_start).rem_euclid(span);
        }
        raw_beat.max(0.0)
    }

    /// Computes the exact clock-offset-compensated beat position for a peer at `local_client_ms`
    /// using the peer's [`NtpClockSyncEstimator`].
    #[must_use]
    pub fn compute_compensated_beat_at(
        &self,
        local_client_ms: i64,
        estimator: &NtpClockSyncEstimator,
    ) -> f64 {
        let est_server_ms = estimator.estimated_server_time_ms(local_client_ms);
        self.compute_compensated_beat_at_server_ms(est_server_ms)
    }

    /// Converts a beat discrepancy between two peers at `bpm` into milliseconds of transport skew.
    #[must_use]
    pub fn beat_skew_ms(beat_a: f64, beat_b: f64, bpm: f64) -> f64 {
        if bpm <= 0.0 {
            return 0.0;
        }
        ((beat_a - beat_b).abs() / bpm) * 60_000.0
    }
}

/// Client-side controller managing `FollowSessionTransport` vs `IndependentAudition` playback and clock sync (`M8.4`).
#[derive(Debug, Clone)]
pub struct PeerTransportSyncController {
    peer_id: String,
    mode: TransportSyncMode,
    estimator: NtpClockSyncEstimator,
    local_state: TransportSyncState,
    local_anchor_beat: f64,
    local_anchor_client_ms: i64,
    local_bpm: f64,
    local_loop_region: Option<(f64, f64)>,
    local_solo_tracks: BTreeSet<String>,
    last_room_keyframe: Option<TransportKeyframe>,
}

impl PeerTransportSyncController {
    /// Creates a new [`PeerTransportSyncController`] for `peer_id` defaulting to [`TransportSyncMode::FollowSessionTransport`].
    #[must_use]
    pub fn new(peer_id: impl Into<String>, initial_bpm: f64) -> Self {
        Self {
            peer_id: peer_id.into(),
            mode: TransportSyncMode::FollowSessionTransport,
            estimator: NtpClockSyncEstimator::new(),
            local_state: TransportSyncState::Stopped,
            local_anchor_beat: 0.0,
            local_anchor_client_ms: 0,
            local_bpm: if initial_bpm > 0.0 {
                initial_bpm
            } else {
                120.0
            },
            local_loop_region: None,
            local_solo_tracks: BTreeSet::new(),
            last_room_keyframe: None,
        }
    }

    /// Peer ID owning this transport controller.
    #[must_use]
    pub fn peer_id(&self) -> &str {
        &self.peer_id
    }

    /// Current [`TransportSyncMode`] (`FollowSessionTransport` or `IndependentAudition`).
    #[must_use]
    pub const fn mode(&self) -> TransportSyncMode {
        self.mode
    }

    /// Returns `true` if `Independent Audition` mode is active.
    #[must_use]
    pub const fn is_independent_audition(&self) -> bool {
        matches!(self.mode, TransportSyncMode::IndependentAudition)
    }

    /// Reference to the peer's 8-sample [`NtpClockSyncEstimator`].
    #[must_use]
    pub const fn clock_estimator(&self) -> &NtpClockSyncEstimator {
        &self.estimator
    }

    /// Mutable reference to the peer's 8-sample [`NtpClockSyncEstimator`].
    pub const fn clock_estimator_mut(&mut self) -> &mut NtpClockSyncEstimator {
        &mut self.estimator
    }

    /// Ingests a [`ClockPong`] sample into the peer's [`NtpClockSyncEstimator`].
    pub fn ingest_clock_pong(&mut self, pong: ClockPong) -> f64 {
        self.estimator.ingest_pong(pong)
    }

    /// Switches between [`TransportSyncMode::FollowSessionTransport`] and [`TransportSyncMode::IndependentAudition`].
    ///
    /// When switching back to `FollowSessionTransport`, immediately re-locks to the latest room
    /// [`TransportKeyframe`] if one was received while auditioning independently.
    pub fn set_mode(&mut self, mode: TransportSyncMode, local_now_ms: i64) {
        self.mode = mode;
        if mode == TransportSyncMode::FollowSessionTransport {
            self.local_solo_tracks.clear();
            if let Some(ref room_kf) = self.last_room_keyframe.clone() {
                self.apply_keyframe_to_local(room_kf, local_now_ms);
            }
        }
    }

    /// Applies a local Play/Stop/Pause/Seek action at `local_now_ms`.
    ///
    /// - In [`TransportSyncMode::FollowSessionTransport`], updates local transport and returns
    ///   `Some(TransportKeyframe)` stamped with the NTP-compensated `anchor_server_ms` to broadcast to the room.
    /// - In [`TransportSyncMode::IndependentAudition`], updates local audition transport only and
    ///   returns `None` (never broadcasts to the room).
    pub fn trigger_local_transport(
        &mut self,
        state: TransportSyncState,
        anchor_beat: f64,
        local_now_ms: i64,
        bpm: f64,
        loop_region: Option<(f64, f64)>,
    ) -> Option<TransportKeyframe> {
        self.local_state = state;
        self.local_anchor_beat = anchor_beat.max(0.0);
        self.local_anchor_client_ms = local_now_ms;
        if bpm > 0.0 {
            self.local_bpm = bpm;
        }
        self.local_loop_region = loop_region;

        if self.mode == TransportSyncMode::IndependentAudition {
            return None;
        }

        let anchor_server_ms = self
            .estimator
            .estimated_server_time_ms(local_now_ms)
            .round() as i64;
        let kf = TransportKeyframe {
            state,
            anchor_beat: self.local_anchor_beat,
            anchor_server_ms,
            bpm: self.local_bpm,
            loop_region,
            initiated_by: self.peer_id.clone(),
        };
        self.last_room_keyframe = Some(kf.clone());
        Some(kf)
    }

    /// Handles an incoming room [`TransportKeyframe`] at `local_now_ms`.
    ///
    /// Returns `true` if applied to local playback (`FollowSessionTransport`), or `false` if ignored
    /// because the peer is in `IndependentAudition` mode.
    pub fn on_room_transport_keyframe(
        &mut self,
        keyframe: &TransportKeyframe,
        local_now_ms: i64,
    ) -> bool {
        self.last_room_keyframe = Some(keyframe.clone());
        if self.mode == TransportSyncMode::IndependentAudition {
            return false;
        }
        self.apply_keyframe_to_local(keyframe, local_now_ms);
        true
    }

    /// Sets a local-only track solo state during `Independent Audition`.
    pub fn set_local_audition_solo(&mut self, track_id: impl Into<String>, solo: bool) {
        let id = track_id.into();
        if solo {
            self.local_solo_tracks.insert(id);
        } else {
            self.local_solo_tracks.remove(&id);
        }
    }

    /// Returns the set of locally soloed track IDs.
    #[must_use]
    pub const fn local_solo_tracks(&self) -> &BTreeSet<String> {
        &self.local_solo_tracks
    }

    /// Current local transport state.
    #[must_use]
    pub const fn local_state(&self) -> TransportSyncState {
        self.local_state
    }

    /// Current local BPM.
    #[must_use]
    pub const fn local_bpm(&self) -> f64 {
        self.local_bpm
    }

    /// Computes the peer's current local playhead beat at `local_now_ms`.
    #[must_use]
    pub fn current_beat_at(&self, local_now_ms: i64) -> f64 {
        if self.mode == TransportSyncMode::FollowSessionTransport
            && let Some(ref kf) = self.last_room_keyframe
        {
            return kf.compute_compensated_beat_at(local_now_ms, &self.estimator);
        }
        if self.local_state != TransportSyncState::Playing || self.local_bpm <= 0.0 {
            return self.local_anchor_beat;
        }
        let elapsed_ms = (local_now_ms - self.local_anchor_client_ms) as f64;
        let raw_beat = self.local_anchor_beat + (elapsed_ms / 60_000.0) * self.local_bpm;
        if let Some((loop_start, loop_end)) = self.local_loop_region
            && loop_end > loop_start
            && raw_beat >= loop_end
        {
            return loop_start + (raw_beat - loop_start).rem_euclid(loop_end - loop_start);
        }
        raw_beat.max(0.0)
    }

    fn apply_keyframe_to_local(&mut self, keyframe: &TransportKeyframe, local_now_ms: i64) {
        let compensated_beat = keyframe.compute_compensated_beat_at(local_now_ms, &self.estimator);
        self.local_state = keyframe.state;
        self.local_anchor_beat = compensated_beat;
        self.local_anchor_client_ms = local_now_ms;
        if keyframe.bpm > 0.0 {
            self.local_bpm = keyframe.bpm;
        }
        self.local_loop_region = keyframe.loop_region;
    }
}

/// Server-side per-session transport synchronization state (`M8.4`).
#[derive(Debug, Clone, Default)]
pub struct SessionTransportSyncState {
    pub peer_modes: BTreeMap<String, TransportSyncMode>,
    pub latest_keyframe: Option<TransportKeyframe>,
}
