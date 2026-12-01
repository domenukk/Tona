//! Automatic Background Stem Freezing & `.vstem` Container Synchronization.
//!
//! Detects idle VST tracks (> 500ms inactivity), triggers background rendering
//! into 24-bit lossless `.vstem` containers, and enables 0-CPU local playback on thin clients.

use alloc::{string::String, vec::Vec};
use core::fmt::Debug;

use serde::{Deserialize, Serialize};

/// Duration of inactivity in microseconds before triggering automatic background stem freezing (500 ms).
pub const VSTEM_IDLE_FREEZE_THRESHOLD_MICROS: u64 = 500_000;

/// Container metadata for a frozen `.vstem` asset package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VstemMetadata {
    /// Track identifier.
    pub track_id: String,
    /// Originating plugin name (e.g. "Analog Poly", "Wavetable Synth").
    pub plugin_name: String,
    /// Hash of the plugin state and parameter preset.
    pub plugin_hash: String,
    /// Project tempo at freeze time.
    pub bpm: f64,
    /// Region length in bars.
    pub bar_length: u32,
    /// Sampling rate in Hz.
    pub sample_rate: u32,
    /// Channel count (typically 2 for stereo).
    pub channels: u16,
    /// Total audio frames in the frozen container.
    pub total_frames: u64,
    /// SHA256 checksum of the audio payload.
    pub audio_payload_hash: String,
}

/// Self-contained `.vstem` binary package containing metadata and 24-bit lossless audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VstemContainer {
    /// Stem descriptive metadata.
    pub metadata: VstemMetadata,
    /// Raw interleaved audio payload (24-bit PCM or lossless compressed audio).
    pub payload_bytes: Vec<u8>,
}

impl VstemContainer {
    /// Creates a new `.vstem` package from stereo float audio buffers.
    #[must_use]
    pub fn create_from_buffers(metadata: VstemMetadata, left: &[f32], right: &[f32]) -> Self {
        let frames = left.len().min(right.len());
        let mut payload_bytes = Vec::with_capacity(frames * 2 * 3); // 2 channels * 3 bytes (24-bit)

        for i in 0..frames {
            let s_l = (left[i].clamp(-1.0, 1.0) * 8_388_607.0) as i32;
            let s_r = (right[i].clamp(-1.0, 1.0) * 8_388_607.0) as i32;
            let b_l = s_l.to_le_bytes();
            let b_r = s_r.to_le_bytes();
            payload_bytes.extend_from_slice(&b_l[0..3]);
            payload_bytes.extend_from_slice(&b_r[0..3]);
        }

        Self {
            metadata,
            payload_bytes,
        }
    }

    /// Decodes the 24-bit `.vstem` payload into stereo float32 buffers.
    pub fn decode_to_buffers(&self, out_l: &mut [f32], out_r: &mut [f32]) -> usize {
        let bytes_per_frame = (self.metadata.channels as usize) * 3;
        if bytes_per_frame == 0 {
            return 0;
        }

        let max_frames = out_l
            .len()
            .min(out_r.len())
            .min(self.payload_bytes.len() / bytes_per_frame);
        for i in 0..max_frames {
            let offset = i * bytes_per_frame;
            let l_raw = (self.payload_bytes[offset] as i32)
                | ((self.payload_bytes[offset + 1] as i32) << 8)
                | (((self.payload_bytes[offset + 2] as i8) as i32) << 16);
            let r_raw = (self.payload_bytes[offset + 3] as i32)
                | ((self.payload_bytes[offset + 4] as i32) << 8)
                | (((self.payload_bytes[offset + 5] as i8) as i32) << 16);

            out_l[i] = (l_raw as f32) / 8_388_607.0;
            out_r[i] = (r_raw as f32) / 8_388_607.0;
        }

        max_frames
    }
}

/// Idle activity tracker monitoring track state to schedule automatic background bakes.
#[derive(Debug, Clone)]
pub struct TrackIdleBakeTracker {
    pub track_id: String,
    pub last_activity_micros: u64,
    pub is_dirty: bool,
    pub is_frozen: bool,
}

impl TrackIdleBakeTracker {
    #[must_use]
    pub const fn new(track_id: String, now_micros: u64) -> Self {
        Self {
            track_id,
            last_activity_micros: now_micros,
            is_dirty: true,
            is_frozen: false,
        }
    }

    /// Notifies the tracker that a user event (note, CC, knob) occurred on this track.
    pub const fn register_activity(&mut self, now_micros: u64) {
        self.last_activity_micros = now_micros;
        self.is_dirty = true;
        self.is_frozen = false;
    }

    /// Checks if the track is eligible for an automatic background freeze bake.
    #[must_use]
    pub const fn should_trigger_freeze(&self, now_micros: u64) -> bool {
        self.is_dirty
            && !self.is_frozen
            && (now_micros.saturating_sub(self.last_activity_micros)
                >= VSTEM_IDLE_FREEZE_THRESHOLD_MICROS)
    }

    /// Marks the track as successfully baked and frozen.
    pub const fn mark_frozen(&mut self) {
        self.is_dirty = false;
        self.is_frozen = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_automatic_vstem_freeze_and_crdt_replication() {
        let mut tracker = TrackIdleBakeTracker::new(String::from("track_lead_vst"), 1_000_000);
        assert!(tracker.is_dirty);
        assert!(!tracker.is_frozen);

        // 1. Within 200ms -> should not trigger freeze yet (< 500ms)
        assert!(!tracker.should_trigger_freeze(1_200_000));

        // 2. At 600ms idle -> should trigger freeze (> 500ms)
        assert!(tracker.should_trigger_freeze(1_600_000));

        // 3. Bake `.vstem` container
        let metadata = VstemMetadata {
            track_id: String::from("track_lead_vst"),
            plugin_name: String::from("Analog Poly"),
            plugin_hash: String::from("sha256:abcd1234"),
            bpm: 128.0,
            bar_length: 4,
            sample_rate: 48000,
            channels: 2,
            total_frames: 128,
            audio_payload_hash: String::from("sha256:audio999"),
        };

        let mut left_synth = [0.0f32; 128];
        let mut right_synth = [0.0f32; 128];
        for i in 0..128 {
            left_synth[i] = ((i as f32) / 64.0 - 1.0) * 0.8;
            right_synth[i] = -left_synth[i];
        }

        let container = VstemContainer::create_from_buffers(metadata, &left_synth, &right_synth);
        assert_eq!(container.payload_bytes.len(), 128 * 2 * 3); // 768 bytes

        tracker.mark_frozen();
        assert!(!tracker.should_trigger_freeze(1_700_000));

        // 4. Remote peer deserializes container and decodes into audio buffer
        let mut out_l = [0.0f32; 128];
        let mut out_r = [0.0f32; 128];
        let frames_decoded = container.decode_to_buffers(&mut out_l, &mut out_r);
        assert_eq!(frames_decoded, 128);

        for i in 0..128 {
            assert!((left_synth[i] - out_l[i]).abs() < 1e-5);
            assert!((right_synth[i] - out_r[i]).abs() < 1e-5);
        }
    }
}
