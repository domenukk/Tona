use super::{AudioIoError, AudioSampleWriter, BitDepth, DitherType, WavWriter};

/// Available external AAC encoder backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AacEncoder {
    /// The `fdkaac` command-line encoder (preferred).
    Fdkaac,
    /// `FFmpeg` with AAC encoding support.
    Ffmpeg,
}

/// Searches for an available AAC encoder on the system PATH.
///
/// Returns `Some(AacEncoder)` if a usable encoder is found, `None` otherwise.
/// Prefers `fdkaac` over `ffmpeg`.
fn find_encoder() -> Option<AacEncoder> {
    if std::process::Command::new("fdkaac")
        .arg("--help")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        // NOLINT: a successful process exit (Ok) indicates fdkaac is installed and runnable; any error means it is unavailable.
        .is_ok()
    {
        return Some(AacEncoder::Fdkaac);
    }
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        // NOLINT: a successful process exit (Ok) indicates ffmpeg is installed and runnable; any error means it is unavailable.
        .is_ok()
    {
        return Some(AacEncoder::Ffmpeg);
    }
    None
}

/// An AAC audio encoder that delegates to an external command-line tool.
///
/// Since AAC encoding requires a licensed codec, this writer first collects
/// all samples, writes them to a temporary WAV file, then invokes an external
/// encoder (`fdkaac` or `ffmpeg`) to produce the AAC output. The temporary
/// WAV file is cleaned up after encoding.
#[derive(Debug)]
pub struct AacWriter {
    /// Collected interleaved samples.
    samples: alloc::vec::Vec<f32>,
    sample_rate: u32,
    channels: u16,
    /// Path to the final AAC output file.
    output_path: alloc::string::String,
}

impl AacWriter {
    /// Creates a new AAC writer targeting the given output path.
    ///
    /// The actual encoding happens in [`finalize`](Self::finalize).
    #[must_use]
    pub fn new(output_path: &str, sample_rate: u32, channels: u16) -> Self {
        Self {
            samples: alloc::vec::Vec::new(),
            sample_rate,
            channels,
            output_path: alloc::string::String::from(output_path),
        }
    }
}

impl AudioSampleWriter for AacWriter {
    fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioIoError> {
        self.samples.extend_from_slice(samples);
        Ok(())
    }

    fn finalize(&mut self) -> Result<(), AudioIoError> {
        let encoder = find_encoder().ok_or_else(|| {
            crate::logging::error!(
                "No AAC encoder found. Install fdkaac or ffmpeg to enable AAC export."
            );
            AudioIoError::Custom(
                "No AAC encoder found on PATH. Install fdkaac or ffmpeg to enable AAC export.",
            )
        })?;

        // Write samples to a temporary WAV file
        let tmp_path = alloc::format!("{}.tmp.wav", self.output_path);
        let tmp_file = std::fs::File::create(&tmp_path).map_err(|e| {
            crate::logging::error!("Failed to create temp WAV file: {e:?}");
            AudioIoError::Io(e)
        })?;

        let mut wav_writer = WavWriter::new(
            tmp_file,
            self.sample_rate,
            self.channels,
            DitherType::None,
            BitDepth::Pcm16,
        )?;
        wav_writer.write_samples(&self.samples)?;
        wav_writer.finalize()?;

        // Encode using external tool
        let status = match encoder {
            AacEncoder::Fdkaac => std::process::Command::new("fdkaac")
                .args(["-o", &self.output_path, &tmp_path])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .status(),
            AacEncoder::Ffmpeg => std::process::Command::new("ffmpeg")
                .args([
                    "-y",
                    "-i",
                    &tmp_path,
                    "-c:a",
                    "aac",
                    "-b:a",
                    "256k",
                    &self.output_path,
                ])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .status(),
        };

        // Clean up temp file regardless of encoding result
        if let Err(e) = std::fs::remove_file(&tmp_path) {
            crate::logging::error!("Failed to remove temp WAV file {tmp_path}: {e:?}");
        }

        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => {
                crate::logging::error!("AAC encoder exited with status: {s}");
                Err(AudioIoError::Custom("AAC encoder failed"))
            }
            Err(e) => {
                crate::logging::error!("Failed to run AAC encoder: {e:?}");
                Err(AudioIoError::Io(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aac_writer_construction() {
        let writer = AacWriter::new("target/test_output.aac", 44100, 2);
        assert_eq!(writer.sample_rate, 44100);
        assert_eq!(writer.channels, 2);
        assert_eq!(writer.output_path, "target/test_output.aac");
        assert_eq!(writer.samples.len(), 0);
    }

    #[test]
    fn test_aac_writer_accumulates_samples() {
        let mut writer = AacWriter::new("target/test_output.aac", 48000, 1);
        let samples: Vec<f32> = (0..1024).map(|i| (i as f32) * 0.001).collect();
        writer
            .write_samples(&samples)
            .expect("write_samples should succeed");
        assert_eq!(writer.samples.len(), 1024);

        // Write more samples
        writer
            .write_samples(&[0.5, 0.6, 0.7])
            .expect("second write should succeed");
        assert_eq!(writer.samples.len(), 1027);
    }

    #[test]
    fn test_aac_writer_empty_write() {
        let mut writer = AacWriter::new("target/test_output.aac", 44100, 2);
        writer
            .write_samples(&[])
            .expect("empty write should succeed");
        assert_eq!(writer.samples.len(), 0);
    }

    #[test]
    fn test_aac_encoder_enum_variants() {
        let fdkaac = AacEncoder::Fdkaac;
        let ffmpeg = AacEncoder::Ffmpeg;
        assert_ne!(fdkaac, ffmpeg);
        assert_eq!(fdkaac, AacEncoder::Fdkaac);
        assert_eq!(ffmpeg, AacEncoder::Ffmpeg);
    }
}
