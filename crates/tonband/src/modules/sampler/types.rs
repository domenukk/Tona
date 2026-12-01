use alloc::{sync::Arc, vec::Vec};

use crate::graph::LoopMode;

/// Sample data storage: either fully loaded into RAM or referencing disk metadata.
#[derive(Debug, Clone)]
pub enum SampleData {
    Ram(Arc<Vec<f32>>),
    Disk(crate::data_model::storage::SampleInfo),
}

impl SampleData {
    /// Returns `true` if the sample contains no audio data.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the total number of interleaved samples (frames × channels).
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Ram(arc) => arc.len(),
            Self::Disk(info) => (info.num_samples * u32::from(info.channels)) as usize,
        }
    }
}

/// High-resolution zone configuration for `Sampler`.
#[derive(Debug, Clone)]
pub struct SampleZone {
    /// Sample data.
    pub data: SampleData,
    /// Number of channels in the sample data.
    pub channels: u32,
    /// Sample rate of the original audio.
    pub sample_rate: f32,
    /// Root MIDI note for this zone.
    pub root_note: u8,
    /// MIDI Note range for which this zone is active.
    pub note_range: (u8, u8),
    /// Velocity range for which this zone is active (0.0 - 1.0).
    pub velocity_range: (f32, f32),
    /// Looping behavior.
    pub loop_mode: LoopMode,
    /// Loop start point (normalized 0.0 to 1.0).
    pub loop_start: f32,
    /// Loop end point (normalized 0.0 to 1.0).
    pub loop_end: f32,
    /// Sample start offset (normalized 0.0 to 1.0).
    pub offset: f32,
    /// Sample end point (normalized 0.0 to 1.0).
    pub end: f32,
    /// Fine tuning in cents.
    pub tune_cents: i32,
    /// Fixed attenuation for the zone.
    pub attenuation_db: f32,
    /// The `ampeg_attack`.
    pub ampeg_attack: Option<f32>,
    /// The `ampeg_decay`.
    pub ampeg_decay: Option<f32>,
    /// The `ampeg_sustain`.
    pub ampeg_sustain: Option<f32>,
    /// The `ampeg_release`.
    pub ampeg_release: Option<f32>,
    /// The `base_bpm`.
    pub base_bpm: Option<f32>,
    /// The `pan`.
    pub pan: f32,
    /// The `layer`.
    pub layer: u8,
    /// Loop crossfade length in samples.
    pub loop_crossfade_samples: usize,
}

impl Default for SampleZone {
    fn default() -> Self {
        Self {
            data: SampleData::Ram(Arc::new(Vec::new())),
            channels: 1,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            root_note: 60,
            note_range: (0, 127),
            velocity_range: (0.0, 1.0),
            loop_mode: LoopMode::Off,
            loop_start: 0.0,
            loop_end: 1.0,
            offset: 0.0,
            end: 1.0,
            tune_cents: 0,
            attenuation_db: 0.0,
            ampeg_attack: None,
            ampeg_decay: None,
            ampeg_sustain: None,
            ampeg_release: None,
            base_bpm: None,
            pan: 0.0,
            layer: 0,
            loop_crossfade_samples: 0,
        }
    }
}

/// Multi-velocity crossfade, round-robin, and bandlimited MIP-map metadata for a [`SampleZone`].
#[derive(Debug, Clone)]
pub struct SampleZoneArticulation {
    /// Equal-power fade-in width in MIDI velocity steps (`0..=127`) at the bottom of `velocity_range`.
    pub vel_xfade_low: u8,
    /// Equal-power fade-out width in MIDI velocity steps (`0..=127`) at the top of `velocity_range`.
    pub vel_xfade_high: u8,
    /// Round-robin group index (`0..8`).
    pub rr_group: u8,
    /// 0-indexed position in the round-robin sequence (`0..seq_length`).
    pub seq_position: u8,
    /// Total number of round-robin variations in this group (`1` = no round-robin).
    pub seq_length: u8,
    /// Optional pre-filtered bandlimited MIP-map pyramid for mono RAM samples.
    pub mip_map: Option<Arc<crate::dsp::sinc_interp::MipMappedSampleBuffer>>,
    /// SFZ exclusive voice group identifier (`group=<n>`).
    pub exclusive_group: Option<u32>,
    /// SFZ choke group identifier (`off_by=<n>`): voices matching this zone are fast-released
    /// whenever a zone belonging to `exclusive_group == Some(n)` is triggered.
    pub off_by: Option<u32>,
}

impl Default for SampleZoneArticulation {
    fn default() -> Self {
        Self {
            vel_xfade_low: 0,
            vel_xfade_high: 0,
            rr_group: 0,
            seq_position: 0,
            seq_length: 1,
            mip_map: None,
            exclusive_group: None,
            off_by: None,
        }
    }
}

/// A single grain of audio for warped playback.
#[derive(Debug, Clone)]
pub struct WarpGrain {
    /// Whether this grain is currently producing output.
    pub active: bool,
    /// Playback position in the source sample (fractional sample index).
    pub pos: f64,
    /// Authoritative Q31.32 fixed-point grain position (`1.0 == 1 << 32`).
    pub(crate) pos_q32: i64,
    /// Last `pos.to_bits()` mirrored from `pos_q32` (detects external `pos` writes).
    pub(crate) synced_pos_bits: u64,
    /// Current grain-envelope phase (0.0–1.0).
    pub phase: u64,
    /// Per-sample phase increment for the grain envelope.
    pub phase_inc: f32,
}

impl Default for WarpGrain {
    fn default() -> Self {
        Self {
            active: false,
            pos: 0.0,
            pos_q32: 0,
            synced_pos_bits: 0.0_f64.to_bits(),
            phase: 0,
            phase_inc: 0.0,
        }
    }
}

impl WarpGrain {
    /// Reads the authoritative Q31.32 grain position, resyncing from `self.pos` if mutated externally.
    #[inline]
    #[must_use]
    pub(crate) const fn pos_q32(&self) -> i64 {
        if self.pos.to_bits() == self.synced_pos_bits {
            self.pos_q32
        } else {
            crate::fast_math::f64_to_i64_q32_32_soft_free(self.pos)
        }
    }

    /// Sets the authoritative Q31.32 grain position and mirrors `self.pos` (`0` soft-float calls).
    #[inline]
    pub(crate) const fn set_pos_q32(&mut self, pos_q32: i64) {
        self.pos_q32 = pos_q32;
        let mirrored = crate::fast_math::i64_q32_32_to_f64_soft_free(pos_q32);
        self.pos = mirrored;
        self.synced_pos_bits = mirrored.to_bits();
    }
}

/// Thread-safe wrapper around `rtrb::Producer` (adds `Sync`).
#[derive(Debug)]
pub struct SyncProducer<T>(pub rtrb::Producer<T>);
// SAFETY: SyncProducer wraps `rtrb::Producer<T>`; only written via `&mut self` on the audio thread, no concurrent access.
unsafe impl<T: Send> Sync for SyncProducer<T> {}

/// Thread-safe wrapper around `rtrb::Consumer` (adds `Sync`).
#[derive(Debug)]
pub struct SyncConsumer<T>(pub rtrb::Consumer<T>);
// SAFETY: SyncConsumer wraps `rtrb::Consumer<T>`. The consumer endpoint is
// only read via `&mut self` on a single thread; no concurrent access occurs.
unsafe impl<T: Send> Sync for SyncConsumer<T> {}

/// Wrapper around an optional `Arc<Mutex<dyn Storage>>` for disk-streaming access.
#[derive(Clone)]
pub struct StorageWrapper(pub Option<Arc<spin::Mutex<dyn crate::data_model::storage::Storage>>>);

impl core::fmt::Debug for StorageWrapper {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("StorageWrapper")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sample_data_ram_len() {
        let data = SampleData::Ram(Arc::new(vec![1.0, 2.0, 3.0, 4.0]));
        assert_eq!(data.len(), 4);
        assert_ne!(data.len(), 0);
    }

    #[test]
    fn test_sample_data_ram_empty() {
        let data = SampleData::Ram(Arc::new(vec![]));
        assert_eq!(data.len(), 0);
        assert_eq!(data.len(), 0);
    }

    #[test]
    fn test_warp_grain_default() {
        let grain = WarpGrain::default();
        assert!(!grain.active);
        assert_eq!(grain.pos, 0.0);
        assert_eq!(grain.phase, 0);
        assert_eq!(grain.phase_inc, 0.0);
    }

    #[test]
    fn test_storage_wrapper_debug() {
        let wrapper = StorageWrapper(None);
        let debug = alloc::format!("{wrapper:?}");
        assert_eq!(debug, "StorageWrapper");
    }

    #[test]
    fn test_storage_wrapper_none() {
        let wrapper = StorageWrapper(None);
        assert!(wrapper.0.is_none());
    }

    #[test]
    fn test_sample_data_clone() {
        let data = SampleData::Ram(Arc::new(vec![1.0, 2.0]));
        let cloned = data;
        assert_eq!(cloned.len(), 2);
    }
}
