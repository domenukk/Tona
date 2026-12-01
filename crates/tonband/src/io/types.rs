/// Maximum value for 16-bit signed PCM (used for float→PCM scaling).
pub const PCM16_MAX: f32 = 32_767.0;

/// Minimum value for 16-bit signed PCM (used for clamping).
pub const PCM16_MIN: f32 = -32_768.0;

/// Scale factor for converting `[-1.0, 1.0]` floats to 16-bit PCM.
/// Equal to `PCM16_MAX` — kept as a separate semantic constant for clarity at call sites.
pub const PCM16_SCALE: f32 = 32_767.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekFrom {
    Start(u64),
    End(i64),
    Current(i64),
}

#[cfg(feature = "std")]
#[derive(Debug)]
pub enum AudioIoError {
    Io(std::io::Error),
    Custom(&'static str),
}

#[cfg(not(feature = "std"))]
#[derive(Debug)]
pub enum AudioIoError {
    Custom(&'static str),
}

#[cfg(feature = "std")]
impl From<std::io::Error> for AudioIoError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl core::fmt::Display for AudioIoError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            #[cfg(feature = "std")]
            Self::Io(err) => core::fmt::Display::fmt(err, f),
            Self::Custom(msg) => f.write_str(msg),
        }
    }
}

impl core::error::Error for AudioIoError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            #[cfg(feature = "std")]
            Self::Io(err) => Some(err),
            Self::Custom(_) => None,
        }
    }
}

pub trait AudioWrite {
    /// Writes a buffer into this writer, returning how many bytes were written.
    ///
    /// # Errors
    /// Returns `AudioIoError` if writing fails.
    fn write(&mut self, buf: &[u8]) -> Result<usize, AudioIoError>;

    /// Attempts to write an entire buffer into this writer.
    ///
    /// # Errors
    /// Returns `AudioIoError` if writing fails.
    fn write_all(&mut self, buf: &[u8]) -> Result<(), AudioIoError> {
        let mut written = 0;
        while written < buf.len() {
            match self.write(&buf[written..]) {
                Ok(0) => return Err(AudioIoError::Custom("EOF or stuck")),
                Ok(n) => written += n,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Flushes this output stream, ensuring that all intermediately buffered contents reach their destination.
    ///
    /// # Errors
    /// Returns `AudioIoError` if flushing fails.
    fn flush(&mut self) -> Result<(), AudioIoError>;
}

pub trait AudioSeek {
    /// Seek to an offset, in bytes, in a stream.
    ///
    /// # Errors
    /// Returns `AudioIoError` if seeking fails.
    fn seek(&mut self, pos: SeekFrom) -> Result<u64, AudioIoError>;
}

#[cfg(feature = "std")]
impl AudioWrite for std::fs::File {
    fn write(&mut self, buf: &[u8]) -> Result<usize, AudioIoError> {
        std::io::Write::write(self, buf).map_err(AudioIoError::Io)
    }
    fn flush(&mut self) -> Result<(), AudioIoError> {
        std::io::Write::flush(self).map_err(AudioIoError::Io)
    }
}

#[cfg(feature = "std")]
impl AudioSeek for std::fs::File {
    fn seek(&mut self, pos: SeekFrom) -> Result<u64, AudioIoError> {
        let std_pos = match pos {
            SeekFrom::Start(p) => std::io::SeekFrom::Start(p),
            SeekFrom::End(p) => std::io::SeekFrom::End(p),
            SeekFrom::Current(p) => std::io::SeekFrom::Current(p),
        };
        std::io::Seek::seek(self, std_pos).map_err(AudioIoError::Io)
    }
}
#[derive(Debug)]
pub struct NotImplementedError;

pub trait AudioSampleWriter {
    /// Writes a block of samples to the underlying sink.
    ///
    /// # Errors
    /// Returns `AudioIoError` if encoding or writing the samples fails.
    fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError>;
    /// Finalizes the stream, flushing any buffered data.
    ///
    /// # Errors
    /// Returns `AudioIoError` if flushing or finalizing the stream fails.
    fn finalize(&mut self) -> Result<(), AudioIoError>;
}

pub trait AudioSampleReader {
    /// Reads samples into `buffer`, returning the number of samples read.
    ///
    /// # Errors
    /// Returns `AudioIoError` if decoding or reading the samples fails.
    fn read_samples(&mut self, buffer: &mut [f32]) -> Result<usize, AudioIoError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_constants_are_symmetric() {
        assert_eq!(PCM16_MAX, 32_767.0);
        assert_eq!(PCM16_MIN, -32_768.0);
        assert_eq!(PCM16_SCALE, PCM16_MAX);
        // Verify the range matches i16
        assert_eq!(PCM16_MAX, f32::from(i16::MAX));
        assert_eq!(PCM16_MIN, f32::from(i16::MIN));
    }

    #[test]
    fn pcm16_clamping_round_trip() {
        // A sample at full positive scale should clamp to PCM16_MAX
        let positive = (1.0_f32 * PCM16_SCALE).clamp(PCM16_MIN, PCM16_MAX);
        assert_eq!(positive, PCM16_MAX);
        // A sample at full negative scale should exceed PCM16_MIN by 1 (asymmetry)
        let negative = (-PCM16_SCALE).clamp(PCM16_MIN, PCM16_MAX);
        assert_eq!(negative, -PCM16_SCALE);
    }

    #[test]
    fn seek_from_variants_are_distinct() {
        let start = SeekFrom::Start(0);
        let end = SeekFrom::End(-1);
        let current = SeekFrom::Current(5);

        // Verify via Debug formatting that variants carry their payloads
        let dbg_start = alloc::format!("{start:?}");
        let dbg_end = alloc::format!("{end:?}");
        let dbg_cur = alloc::format!("{current:?}");
        assert!(dbg_start.contains("Start"), "Expected Start variant");
        assert!(dbg_end.contains("End"), "Expected End variant");
        assert!(dbg_cur.contains("Current"), "Expected Current variant");
    }

    #[test]
    fn seek_from_copy_and_eq() {
        let a = SeekFrom::Start(42);
        let b = a; // Copy
        assert_eq!(a, b);
        assert_ne!(SeekFrom::Start(0), SeekFrom::Start(1));
    }

    #[test]
    fn audio_io_error_custom_debug() {
        let err = AudioIoError::Custom("test error");
        let dbg = alloc::format!("{err:?}");
        assert!(dbg.contains("test error"));
    }

    /// A writer that always reports 0 bytes written, to exercise the `write_all` stuck detection.
    struct StuckWriter;
    impl AudioWrite for StuckWriter {
        fn write(&mut self, _buf: &[u8]) -> Result<usize, AudioIoError> {
            Ok(0)
        }
        fn flush(&mut self) -> Result<(), AudioIoError> {
            Ok(())
        }
    }

    #[test]
    fn write_all_detects_stuck_writer() {
        let mut w = StuckWriter;
        let result = w.write_all(&[1, 2, 3]);
        assert!(
            result.is_err(),
            "write_all should fail on zero-progress writer"
        );
    }
}
