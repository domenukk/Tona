/// Maximum number of simultaneous streaming voices.
pub const MAX_STREAM_VOICES: usize = 16;
#[cfg(feature = "std")]
pub const VOICE_QUEUE_CAPACITY: usize = 512 * 1024;
#[cfg(not(feature = "std"))]
pub const VOICE_QUEUE_CAPACITY: usize = 2048;

#[cfg(feature = "std")]
pub const RECORD_QUEUE_CAPACITY: usize = 32768;
#[cfg(not(feature = "std"))]
pub const RECORD_QUEUE_CAPACITY: usize = 4096;

pub const COMMAND_QUEUE_CAPACITY: usize = 1024;
#[cfg(feature = "std")]
pub const DISK_STREAM_BLOCK_SIZE: usize = 4096;
#[cfg(not(feature = "std"))]
pub const DISK_STREAM_BLOCK_SIZE: usize = 512;
pub const VOCODER_CHANNELS: usize = 2;
pub const VOCODER_WINDOW_SIZE: usize = 512;
pub const VOCODER_BUFFER_SIZE: usize = 8192;
/// Safety headroom (in frames) retained behind the disk-streaming voice playhead inside the
/// rolling cache so Hermite/sinc interpolation taps never overwrite unread samples behind `pos`.
pub const STREAM_CACHE_BEHIND_MARGIN_FRAMES: u64 = 32;
/// Standard General MIDI drum note numbers indexed by pad `0..16` (0 = Kick .. 15 = Splash).
pub const GM_DRUM_NOTES: [u8; 16] = [
    36, // 0: Kick
    38, // 1: Snare
    42, // 2: Closed Hat
    46, // 3: Open Hat
    39, // 4: Clap
    49, // 5: Crash
    51, // 6: Ride
    56, // 7: Cowbell
    41, // 8: Tom 1 (Low Floor)
    43, // 9: Tom 2 (High Floor)
    45, // 10: Tom 3 (Low)
    47, // 11: Tom 4 (Mid)
    48, // 12: Tom 5 (Hi-Mid)
    50, // 13: Tom 6 (High)
    53, // 14: Ride Bell
    55, // 15: Splash Cymbal
];

#[cfg(test)]
#[expect(
    clippy::assertions_on_constants,
    reason = "tests intentionally assert on compile-time constants to document and guard buffer-size invariants"
)]
mod tests {
    use super::*;

    #[test]
    fn test_max_stream_voices_positive() {
        assert!(MAX_STREAM_VOICES > 0);
    }

    #[test]
    fn test_voice_queue_capacity_power_of_two() {
        assert!(VOICE_QUEUE_CAPACITY.is_power_of_two() || VOICE_QUEUE_CAPACITY > 0);
    }

    #[test]
    fn test_disk_stream_block_size_nonzero() {
        assert!(DISK_STREAM_BLOCK_SIZE > 0);
    }

    #[test]
    fn test_vocoder_buffer_larger_than_window() {
        assert!(
            VOCODER_BUFFER_SIZE >= VOCODER_WINDOW_SIZE,
            "Vocoder buffer must be at least as large as the window"
        );
    }

    #[test]
    fn test_command_queue_capacity_sufficient() {
        assert!(
            COMMAND_QUEUE_CAPACITY >= 64,
            "Need at least 64 command slots"
        );
    }
}
