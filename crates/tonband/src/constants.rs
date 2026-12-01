//! Global constants for the audio engine.

/// The default reference frequency for tuning (A4 = 440Hz).
pub const DEFAULT_REFERENCE_FREQUENCY: f32 = 440.0;

/// The default sample rate used when no hardware rate is known yet (Hz).
pub const DEFAULT_SAMPLE_RATE: f32 = 44100.0;

/// MIDI note number for A4 (concert pitch reference).
pub const A4_MIDI_NOTE: f32 = 69.0;

/// Number of semitones per octave in 12-TET.
pub const SEMITONES_PER_OCTAVE: f32 = 12.0;

/// Maximum BPM for estimation.
pub const MAX_BPM: f32 = 240.0;

/// Minimum BPM for estimation.
pub const MIN_BPM: f32 = 30.0;

/// Maximum pitch shift range for granular module in semitones.
pub const GRANULAR_PITCH_RANGE: f32 = 240.0;

/// Number of drum pads in the `DrumMachineNode`.
pub const DRUM_PAD_COUNT: usize = 16;

/// Maximum number of active voices globally across the engine.
///
/// Firmware targets (e.g. RP2350) cap global polyphony at 16 voices to bound
/// PSRAM voice-pool footprint (`UX spec §1.2`), while desktop/studio/offline
/// builds allow 128 simultaneous voices so multi-instrument full-band
/// arrangements never prematurely steal sustained vocal phrases, chords, or cymbals.
pub const MAX_GLOBAL_VOICES: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    16
} else {
    128
};

/// CPU headroom threshold for triggering auto-bypass (95% usage = 5% headroom).
pub const AUTO_BYPASS_THRESHOLD_PERCENT: u32 = 95;
/// CPU usage threshold for re-enabling bypassed nodes (hysteresis).
pub const AUTO_BYPASS_HYSTERESIS_PERCENT: u32 = 80;

/// Number of frames for delay buffers in standard environment.
pub const MIXER_STD_DELAY_FRAMES: usize = 19200;

/// Number of frames for delay buffers in firmware environment (to save RAM).
pub const MIXER_FIRMWARE_DELAY_FRAMES: usize = 64;

/// Capacity for mixer scratch buffers.
pub const MIXER_SCRATCH_CAPACITY: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp"))
{
    256
} else {
    1024
};

/// Maximum number of tracks in the sequencer.
pub const MAX_SEQUENCER_TRACKS: usize = 16;

/// Maximum number of MIDI CC values tracked per channel.
pub const MAX_MIDI_CC: usize = 128;

/// Scale factor for converting between `f64` `[0, 1)` and `u64` `[0, 2^64)`.
///
/// Used for fixed-point phase accumulators in oscillators, LFOs, and granular processors.
pub const U64_PHASE_SCALE: f64 = 18_446_744_073_709_551_616.0;

/// Maximum value for signed 16-bit PCM audio samples.
pub const PCM16_MAX: f32 = 32767.0;

/// Minimum value for signed 16-bit PCM audio samples.
pub const PCM16_MIN: f32 = -32768.0;

/// Scale factor for converting 15-bit unsigned PRNG output to `[0, 1)` range.
///
/// Used with `(rand_seed >> 16) & 0x7fff` to produce noise in `[0.0, 1.0)`.
pub const NOISE_SCALE_15BIT: f32 = 1.0 / 32768.0;

/// Minimum cutoff frequency for audio filters (Hz).
/// Matches the lower bound of human hearing.
pub const MIN_CUTOFF_HZ: f32 = 20.0;

/// Maximum cutoff frequency for audio filters (Hz).
/// Matches the upper bound of human hearing.
pub const MAX_CUTOFF_HZ: f32 = 20000.0;

/// Scale factor mapping MPE pressure (0..1) to filter cutoff offset (Hz).
/// At full pressure this adds 5 kHz to the base cutoff.
pub const MPE_PRESSURE_CUTOFF_SCALE: f32 = 5000.0;

/// Fast-release envelope time in seconds (10 ms).
/// Used for voice-stealing fade-outs with 10ms equal-power cosine crossfade to prevent clicks.
pub const FAST_RELEASE_TIME: f32 = 0.010;

/// Fraction of a sixteenth-note step used as the maximum swing delay.
///
/// When swing = 1.0, off-beat notes are delayed by `SWING_FACTOR × step_length`
/// samples. Used consistently across the sequencer, groove node, arpeggiator,
/// and recorder modules.
pub const SWING_FACTOR: f64 = 0.33;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_sample_rate_is_cd_quality() {
        assert_eq!(DEFAULT_SAMPLE_RATE, 44100.0);
        const { assert!(DEFAULT_SAMPLE_RATE > 0.0) };
    }

    #[test]
    fn default_reference_frequency_is_a440() {
        assert_eq!(DEFAULT_REFERENCE_FREQUENCY, 440.0);
    }

    #[test]
    fn bpm_range_is_sensible() {
        const { assert!(MIN_BPM > 0.0) };
        const { assert!(MAX_BPM > MIN_BPM) };
        const { assert!(MIN_BPM >= 20.0) };
        const { assert!(MAX_BPM <= 300.0) };
    }

    #[test]
    fn drum_pad_count_is_power_of_two() {
        assert_eq!(DRUM_PAD_COUNT, 16);
        assert!(DRUM_PAD_COUNT.is_power_of_two());
    }

    #[test]
    fn max_global_voices_is_bounded() {
        const { assert!(MAX_GLOBAL_VOICES > 0) };
        const { assert!(MAX_GLOBAL_VOICES <= 128) };
    }

    #[test]
    fn auto_bypass_thresholds_have_hysteresis() {
        const { assert!(AUTO_BYPASS_HYSTERESIS_PERCENT < AUTO_BYPASS_THRESHOLD_PERCENT) };
        const { assert!(AUTO_BYPASS_THRESHOLD_PERCENT <= 100) };
    }

    #[test]
    fn mixer_delay_frames_firmware_is_smaller() {
        const { assert!(MIXER_FIRMWARE_DELAY_FRAMES < MIXER_STD_DELAY_FRAMES) };
    }

    #[test]
    fn u64_phase_scale_is_two_to_64() {
        // 2^64 = 18446744073709551616
        assert_eq!(U64_PHASE_SCALE, 2.0_f64.powi(64));
    }

    #[test]
    fn mixer_scratch_capacity_is_reasonable() {
        const { assert!(MIXER_SCRATCH_CAPACITY >= 64) };
        const { assert!(MIXER_SCRATCH_CAPACITY <= 8192) };
    }

    #[test]
    fn max_midi_cc_is_128() {
        assert_eq!(MAX_MIDI_CC, 128);
    }
}
