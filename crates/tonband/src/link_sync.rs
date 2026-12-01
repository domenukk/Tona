use core::fmt;

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const DEFAULT_BPM: f64 = 120.0;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const LINK_QUANTUM: f64 = 4.0;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const BPM_DIFF_THRESHOLD: f32 = 0.01;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const BPM_SLEW_FACTOR: f32 = 0.15;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const BEAT_SNAP_THRESHOLD: f64 = 0.1;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const BEAT_SLEW_THRESHOLD: f64 = 0.001;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const BEAT_SLEW_FACTOR: f64 = 0.2;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const PHASE_ALIGN_FACTOR: f64 = 0.05;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const MIN_PLAYBACK_SPEED: f32 = 0.8;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const MAX_PLAYBACK_SPEED: f32 = 1.2;
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
const NORMAL_PLAYBACK_SPEED: f32 = 1.0;

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
use rusty_link::{AblLink, SessionState};

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
pub struct LinkTransportSync {
    link: AblLink,
    state: SessionState,
    enabled: bool,
}

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
// SAFETY: The Link session handle and its `SessionState` are designed to be thread-safe
// across GUI and real-time audio threads.
unsafe impl Send for LinkTransportSync {}
#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
// SAFETY: Same justification as `Send` — Link session synchronization is thread-safe
// across GUI and audio callback threads.
unsafe impl Sync for LinkTransportSync {}

#[cfg(not(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none")))))]
#[derive(Default)]
pub struct LinkTransportSync;

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
impl fmt::Debug for LinkTransportSync {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkTransportSync")
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

#[cfg(not(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none")))))]
impl fmt::Debug for LinkTransportSync {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkTransportSync")
            .field("enabled", &false)
            .finish()
    }
}

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
impl Default for LinkTransportSync {
    fn default() -> Self {
        Self::new(DEFAULT_BPM)
    }
}

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
impl LinkTransportSync {
    #[must_use]
    pub fn new(bpm: f64) -> Self {
        let link = AblLink::new(bpm);
        link.enable(false);
        link.enable_start_stop_sync(true);
        Self {
            link,
            state: SessionState::new(),
            enabled: false,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.link.enable(enabled);
    }

    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn sync_transport(&mut self, transport: &mut crate::graph::Transport) {
        if !self.enabled {
            return;
        }

        self.link.capture_audio_session_state(&mut self.state);

        let link_bpm = self.state.tempo() as f32;
        if !link_bpm.is_finite() || link_bpm <= 0.0 {
            return;
        }
        let clock_micros = self.link.clock_micros();
        let link_beat = self.state.beat_at_time(clock_micros, LINK_QUANTUM);
        let link_playing = self.state.is_playing();

        // Smoothly slew the BPM (faster convergence, smoother warping)
        let diff = link_bpm - transport.bpm;
        if diff.abs() > BPM_DIFF_THRESHOLD {
            // Apply a smooth low-pass filter to the BPM to prevent audio dropouts/glitches
            transport.bpm += diff * BPM_SLEW_FACTOR;

            // Adjust playback_speed to temporarily "warp" the playing decks
            // This is crucial for DJ Master Clock synchronization
            let warp_factor = transport.bpm / link_bpm;
            transport.playback_speed = warp_factor.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED);
        } else {
            transport.bpm = link_bpm;
            transport.playback_speed = NORMAL_PLAYBACK_SPEED;
        }

        // Synchronous network beat positions over Wi-fi
        let beat_diff = link_beat - transport.position;
        if link_playing {
            if beat_diff.abs() > BEAT_SNAP_THRESHOLD {
                // Snap if far away (e.g. jump)
                transport.position = link_beat;
            } else if beat_diff.abs() > BEAT_SLEW_THRESHOLD {
                // Smoothly slew phase by momentarily adjusting speed slightly
                transport.position += beat_diff * BEAT_SLEW_FACTOR;

                // Add a micro-adjustment to playback speed to phase-align
                transport.playback_speed += (beat_diff * PHASE_ALIGN_FACTOR) as f32;
                transport.playback_speed = transport
                    .playback_speed
                    .clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED);
            }
        }

        if transport.playing != link_playing {
            transport.playing = link_playing;
        }
    }
}

#[cfg(not(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none")))))]
impl LinkTransportSync {
    #[must_use]
    pub const fn new(_bpm: f64) -> Self {
        Self
    }
    pub const fn set_enabled(&mut self, _enabled: bool) {}
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        false
    }
    pub const fn sync_transport(&mut self, _transport: &mut crate::graph::Transport) {}
}

#[cfg(test)]
mod tests {
    #[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
    use super::*;
    #[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
    use crate::graph::Transport;

    #[test]
    #[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
    fn test_network_link_transport_phase_synchronization() {
        let mut sync = LinkTransportSync::new(120.0);
        sync.set_enabled(true);

        let mut transport = Transport {
            bpm: 120.0,
            position: 0.0,
            playing: true,
            ..Default::default()
        };

        // Simulate sync call where phase might be adjusted
        sync.sync_transport(&mut transport);

        // We ensure that playback speed is clamped appropriately if adjusting phase
        assert!(transport.playback_speed >= MIN_PLAYBACK_SPEED);
        assert!(transport.playback_speed <= MAX_PLAYBACK_SPEED);
    }

    #[test]
    fn test_link_resolution() {
        // Stub test for link-time testing (ensures all modules resolve).
    }
}
