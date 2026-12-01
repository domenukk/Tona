#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DitherType {
    None,
    Tpdf,
    NoiseShaping,
}

/// Supported bit depths for WAV export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BitDepth {
    /// 16-bit PCM.
    #[default]
    Pcm16,
    /// 24-bit PCM.
    Pcm24,
    /// 32-bit Float.
    Float32,
}

/// Supported export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// WAV format.
    Wav,
    /// FLAC format.
    Flac,
    /// OGG format.
    Ogg,
    /// MP3 format.
    Mp3,
    /// AIFF (Audio Interchange File Format).
    Aiff,
    /// AAC (Advanced Audio Coding) via external encoder.
    Aac,
}

/// Options for exporting audio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExportOptions {
    /// The format to export to.
    pub format: ExportFormat,
    /// The bit depth for WAV export.
    pub bit_depth: BitDepth,
    /// The dithering algorithm to use.
    pub dither_type: DitherType,
    /// Tail length for reverb/delay tails in seconds.
    pub tail_length_seconds: f64,
    /// Start position for export in seconds.
    pub start_seconds: f64,
    /// Optional sample rate override for export.
    pub sample_rate: Option<u32>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Wav,
            bit_depth: BitDepth::Pcm16,
            dither_type: DitherType::Tpdf,
            tail_length_seconds: 0.0,
            start_seconds: 0.0,
            sample_rate: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_options_default_is_wav_pcm16_tpdf() {
        let opts = ExportOptions::default();
        assert_eq!(opts.format, ExportFormat::Wav);
        assert_eq!(opts.bit_depth, BitDepth::Pcm16);
        assert_eq!(opts.dither_type, DitherType::Tpdf);
        assert_eq!(opts.tail_length_seconds, 0.0);
        assert_eq!(opts.start_seconds, 0.0);
        assert!(opts.sample_rate.is_none());
    }

    #[test]
    fn dither_type_equality() {
        assert_eq!(DitherType::None, DitherType::None);
        assert_ne!(DitherType::None, DitherType::Tpdf);
        assert_ne!(DitherType::Tpdf, DitherType::NoiseShaping);
    }

    #[test]
    fn bit_depth_variants_are_distinct() {
        let depths = [BitDepth::Pcm16, BitDepth::Pcm24, BitDepth::Float32];
        for (i, a) in depths.iter().enumerate() {
            for (j, b) in depths.iter().enumerate() {
                if i == j {
                    assert_eq!(a, b);
                } else {
                    assert_ne!(a, b);
                }
            }
        }
    }

    #[test]
    fn export_format_all_variants() {
        // Ensure all formats can be created and compared
        let formats = [
            ExportFormat::Wav,
            ExportFormat::Flac,
            ExportFormat::Ogg,
            ExportFormat::Mp3,
            ExportFormat::Aiff,
            ExportFormat::Aac,
        ];
        assert_eq!(formats.len(), 6);
        // Each should be equal to itself
        for f in &formats {
            assert_eq!(f, f);
        }
    }

    #[test]
    fn export_options_clone_and_copy() {
        let opts = ExportOptions {
            format: ExportFormat::Flac,
            bit_depth: BitDepth::Pcm24,
            dither_type: DitherType::NoiseShaping,
            tail_length_seconds: 2.5,
            start_seconds: 1.0,
            sample_rate: Some(48000),
        };
        let copied = opts;
        assert_eq!(copied.format, ExportFormat::Flac);
        assert_eq!(copied.sample_rate, Some(48000));
        assert_eq!(copied.tail_length_seconds, 2.5);
    }
}
