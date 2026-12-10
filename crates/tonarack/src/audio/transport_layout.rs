//! Portable plugin transport snapshot shared by hosted plugin adapters and tests.

/// Strongly-typed snapshot of host transport fields passed into audio plugins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PluginTransportLayout {
    /// Playback state.
    pub playing: bool,
    /// Recording state.
    pub recording: bool,
    /// Preroll state.
    pub preroll_active: Option<bool>,

    /// Sample rate in Hz.
    pub sample_rate: f32,
    /// Tempo (BPM).
    pub tempo: Option<f64>,
    /// Time signature numerator.
    pub time_sig_numerator: Option<i32>,
    /// Time signature denominator.
    pub time_sig_denominator: Option<i32>,

    /// Position in samples.
    pub pos_samples: Option<i64>,
    /// Position in seconds.
    pub pos_seconds: Option<f64>,
    /// Position in beats.
    pub pos_beats: Option<f64>,
    /// Bar start position in beats.
    pub bar_start_pos_beats: Option<f64>,
    /// Bar number.
    pub bar_number: Option<i32>,

    /// Loop range in samples `(start, end)`.
    pub loop_range_samples: Option<(i64, i64)>,
    /// Loop range in seconds `(start, end)`.
    pub loop_range_seconds: Option<(f64, f64)>,
    /// Loop range in beats `(start, end)`.
    pub loop_range_beats: Option<(f64, f64)>,
}

impl PluginTransportLayout {
    /// Creates a new `PluginTransportLayout` with stopped default values at `sample_rate`.
    #[must_use]
    pub const fn new(sample_rate: f32) -> Self {
        Self {
            playing: false,
            recording: false,
            preroll_active: None,
            sample_rate,
            tempo: None,
            time_sig_numerator: None,
            time_sig_denominator: None,
            pos_samples: None,
            pos_seconds: None,
            pos_beats: None,
            bar_start_pos_beats: None,
            bar_number: None,
            loop_range_samples: None,
            loop_range_seconds: None,
            loop_range_beats: None,
        }
    }

    /// Updates playback and tempo fields from an `audio_engine` transport reference.
    pub fn sync_from_engine(&mut self, playing: bool, bpm: f32) {
        self.playing = playing;
        self.tempo = if bpm > 0.0 {
            Some(f64::from(bpm))
        } else {
            None
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_defaults_with_sample_rate() {
        let layout = PluginTransportLayout::new(48_000.0);
        assert!(!layout.playing);
        assert!(!layout.recording);
        assert_eq!(layout.preroll_active, None);
        assert_eq!(layout.sample_rate, 48_000.0);
        assert_eq!(layout.tempo, None);
        assert_eq!(layout.time_sig_numerator, None);
        assert_eq!(layout.time_sig_denominator, None);
        assert_eq!(layout.pos_samples, None);
        assert_eq!(layout.pos_seconds, None);
        assert_eq!(layout.pos_beats, None);
        assert_eq!(layout.bar_start_pos_beats, None);
        assert_eq!(layout.bar_number, None);
        assert_eq!(layout.loop_range_samples, None);
        assert_eq!(layout.loop_range_seconds, None);
        assert_eq!(layout.loop_range_beats, None);
    }

    #[test]
    fn test_various_sample_rates() {
        for &rate in &[22_050.0_f32, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            let layout = PluginTransportLayout::new(rate);
            assert_eq!(layout.sample_rate, rate, "sample rate mismatch for {rate}");
        }
    }

    #[test]
    fn test_sync_from_engine_updates_playing_and_tempo() {
        let mut layout = PluginTransportLayout::new(44_100.0);
        layout.sync_from_engine(true, 128.0);
        assert!(layout.playing);
        assert_eq!(layout.tempo, Some(128.0));

        layout.sync_from_engine(false, 0.0);
        assert!(!layout.playing);
        assert_eq!(layout.tempo, None);
    }
}
