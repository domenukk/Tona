#![cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "nih-plug"
))]
//! Mock transport for safe initialization.

use nih_plug::prelude::Transport;

/// A struct that mirrors `nih_plug::prelude::Transport` public fields.
///
/// Since `nih_plug` does not expose a public constructor for `Transport`,
/// this struct serves as a builder: its `into_transport()` method creates a
/// `Transport` by setting each public field individually.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PluginTransportLayout {
    /// Playback state.
    pub playing: bool,
    /// Recording state.
    pub recording: bool,
    /// Preroll state.
    pub preroll_active: Option<bool>,

    /// Sample rate.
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

    /// Loop range in samples (start, end).
    pub loop_range_samples: Option<(i64, i64)>,
    /// Loop range in seconds (start, end).
    pub loop_range_seconds: Option<(f64, f64)>,
    /// Loop range in beats (start, end).
    pub loop_range_beats: Option<(f64, f64)>,
}

impl PluginTransportLayout {
    /// Create a new `PluginTransportLayout` with default (safe) values.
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

    /// Convert to `nih_plug` Transport by constructing it safely via `Transport::default()`.
    #[must_use]
    pub fn into_transport(self) -> Transport {
        let mut transport = Transport::default();
        transport.playing = self.playing;
        transport.recording = self.recording;
        transport.preroll_active = self.preroll_active;
        transport.sample_rate = self.sample_rate;
        transport.tempo = self.tempo;
        transport.time_sig_numerator = self.time_sig_numerator;
        transport.time_sig_denominator = self.time_sig_denominator;
        transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transport_layout_size_and_alignment() {
        assert_eq!(
            std::mem::size_of::<PluginTransportLayout>(),
            std::mem::size_of::<Transport>()
        );
        assert_eq!(
            std::mem::align_of::<PluginTransportLayout>(),
            std::mem::align_of::<Transport>()
        );
    }

    #[test]
    fn test_new_defaults_with_sample_rate() {
        let layout = PluginTransportLayout::new(48000.0);
        assert!(!layout.playing);
        assert!(!layout.recording);
        assert_eq!(layout.preroll_active, None);
        assert_eq!(layout.sample_rate, 48000.0);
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
    fn test_into_transport_preserves_fields() {
        let mut layout = PluginTransportLayout::new(44100.0);
        layout.playing = true;
        layout.recording = true;
        layout.preroll_active = Some(false);
        layout.tempo = Some(120.0);
        layout.time_sig_numerator = Some(4);
        layout.time_sig_denominator = Some(4);

        let transport = layout.into_transport();
        assert!(transport.playing);
        assert!(transport.recording);
        assert_eq!(transport.preroll_active, Some(false));
        assert_eq!(transport.sample_rate, 44100.0);
        assert_eq!(transport.tempo, Some(120.0));
        assert_eq!(transport.time_sig_numerator, Some(4));
        assert_eq!(transport.time_sig_denominator, Some(4));
    }
}
