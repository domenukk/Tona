//! Lock-free engine adapter for Tona's UDP LAN peer
//! clock & transport synchronization engine ([`crate::sync::lan_udp::LanSyncService`]).

use core::fmt;

use crate::sync::LinkSyncStatusSnapshot;

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const DEFAULT_BPM: f64 = 120.0;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const BPM_DIFF_THRESHOLD: f32 = 0.01;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const BPM_SLEW_FACTOR: f32 = 0.15;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const BEAT_SNAP_THRESHOLD: f64 = 0.1;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const BEAT_SLEW_THRESHOLD: f64 = 0.001;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const BEAT_SLEW_FACTOR: f64 = 0.2;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const PHASE_ALIGN_FACTOR: f64 = 0.05;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const MIN_PLAYBACK_SPEED: f32 = 0.8;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const MAX_PLAYBACK_SPEED: f32 = 1.2;
#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
const NORMAL_PLAYBACK_SPEED: f32 = 1.0;

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
use std::sync::Arc;

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
use crate::sync::{
    LINK_DEFAULT_QUANTUM, LINK_MAX_BPM, LINK_MIN_BPM, LanSyncConfig, LanSyncService,
    LanSyncSharedAtomics, TONA_LAN_SYNC_DEFAULT_PORT, unix_clock_micros,
};

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
pub struct LinkTransportSync {
    initial_bpm: f64,
    port: u16,
    service: Option<LanSyncService>,
    atomics: Option<Arc<LanSyncSharedAtomics>>,
    last_observed_generation: u64,
    enabled: bool,
}

#[cfg(not(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none")))))]
#[derive(Default)]
pub struct LinkTransportSync {
    initial_bpm: f64,
}

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
impl fmt::Debug for LinkTransportSync {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkTransportSync")
            .field("enabled", &self.enabled)
            .field("port", &self.port)
            .field("peer_count", &self.peer_count())
            .finish_non_exhaustive()
    }
}

#[cfg(not(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none")))))]
impl fmt::Debug for LinkTransportSync {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkTransportSync")
            .field("enabled", &false)
            .finish()
    }
}

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
impl Default for LinkTransportSync {
    fn default() -> Self {
        Self::new(DEFAULT_BPM)
    }
}

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
impl LinkTransportSync {
    #[must_use]
    pub const fn new(bpm: f64) -> Self {
        Self {
            initial_bpm: bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM),
            port: TONA_LAN_SYNC_DEFAULT_PORT,
            service: None,
            atomics: None,
            last_observed_generation: 0,
            enabled: false,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        if enabled {
            let cfg = LanSyncConfig::lan_multicast(self.port, self.initial_bpm);
            match LanSyncService::start(cfg) {
                Ok(svc) => {
                    self.atomics = Some(svc.atomics());
                    self.service = Some(svc);
                    self.last_observed_generation = 0;
                    self.enabled = true;
                }
                Err(err) => {
                    #[cfg(feature = "logging")]
                    log::warn!("Failed to start LAN peer sync socket: {err}");
                    #[cfg(not(feature = "logging"))]
                    eprintln!("Failed to start LAN peer sync socket: {err}");
                    self.service = None;
                    self.atomics = None;
                    self.enabled = false;
                }
            }
        } else {
            self.enabled = false;
            self.atomics = None;
            self.service = None;
        }
    }

    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[must_use]
    pub fn peer_count(&self) -> usize {
        self.atomics.as_ref().map_or(0, |a| {
            a.peer_count.load(std::sync::atomic::Ordering::Acquire)
        })
    }

    pub fn publish_local_tempo(&mut self, bpm: f64) {
        if !bpm.is_finite() {
            return;
        }
        let clamped = bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        self.initial_bpm = clamped;
        if let Some(ref svc) = self.service {
            svc.publish_tempo(clamped);
        }
    }

    pub fn publish_local_transport(&mut self, playing: bool, beat: f64, bpm: f64) {
        if !bpm.is_finite() || !beat.is_finite() {
            return;
        }
        let clamped = bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        self.initial_bpm = clamped;
        if let Some(ref svc) = self.service {
            svc.publish_transport(playing, beat.max(0.0), clamped);
        }
    }

    #[must_use]
    pub fn status_snapshot(&self) -> LinkSyncStatusSnapshot {
        self.service.as_ref().map_or_else(
            || LinkSyncStatusSnapshot {
                enabled: false,
                bpm: self.initial_bpm,
                quantum: LINK_DEFAULT_QUANTUM,
                port: self.port,
                ..LinkSyncStatusSnapshot::default()
            },
            LanSyncService::status_snapshot,
        )
    }

    pub fn sync_transport(&mut self, transport: &mut crate::graph::Transport) {
        if !self.enabled {
            return;
        }
        let Some(ref atomics) = self.atomics else {
            return;
        };
        let snap = atomics.read_audio_frame(unix_clock_micros());
        let link_bpm = snap.bpm as f32;
        if !link_bpm.is_finite() || link_bpm <= 0.0 {
            return;
        }
        let diff = link_bpm - transport.bpm;
        if diff.abs() > BPM_DIFF_THRESHOLD {
            transport.bpm += diff * BPM_SLEW_FACTOR;
            let warp_factor = transport.bpm / link_bpm;
            transport.playback_speed = warp_factor.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED);
        } else {
            transport.bpm = link_bpm;
            transport.playback_speed = NORMAL_PLAYBACK_SPEED;
        }

        if snap.is_playing {
            let beat_diff = snap.beat - transport.position;
            if beat_diff.abs() > BEAT_SNAP_THRESHOLD {
                transport.position = snap.beat;
            } else if beat_diff.abs() > BEAT_SLEW_THRESHOLD {
                transport.position += beat_diff * BEAT_SLEW_FACTOR;
                transport.playback_speed = (transport.playback_speed
                    + (beat_diff * PHASE_ALIGN_FACTOR) as f32)
                    .clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED);
            }
        }

        if snap.generation > self.last_observed_generation {
            self.last_observed_generation = snap.generation;
            if snap.peer_count > 0
                && snap.start_stop_sync_enabled
                && transport.playing != snap.is_playing
            {
                transport.playing = snap.is_playing;
            }
        }
    }
}

#[cfg(not(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none")))))]
impl LinkTransportSync {
    #[inline(always)]
    #[must_use]
    pub const fn new(bpm: f64) -> Self {
        Self { initial_bpm: bpm }
    }

    #[inline(always)]
    pub const fn set_enabled(&mut self, _enabled: bool) {}

    #[inline(always)]
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        false
    }

    #[inline(always)]
    #[must_use]
    pub const fn peer_count(&self) -> usize {
        0
    }

    #[inline(always)]
    pub const fn publish_local_tempo(&mut self, bpm: f64) {
        self.initial_bpm = bpm;
    }

    #[inline(always)]
    pub const fn publish_local_transport(&mut self, _playing: bool, _beat: f64, bpm: f64) {
        self.initial_bpm = bpm;
    }

    #[must_use]
    pub fn status_snapshot(&self) -> LinkSyncStatusSnapshot {
        LinkSyncStatusSnapshot {
            enabled: false,
            bpm: self.initial_bpm,
            ..LinkSyncStatusSnapshot::default()
        }
    }

    #[inline(always)]
    pub const fn sync_transport(&mut self, _transport: &mut crate::graph::Transport) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_link_sync_initialization() {
        let mut sync = LinkTransportSync::new(120.0);
        assert!(!sync.is_enabled());
        sync.set_enabled(false);
        assert!(!sync.is_enabled());
    }
}
