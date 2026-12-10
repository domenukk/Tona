//! Strongly-typed option enums and export plan builder for [`super::ExportSettingsModal`].

use audio_engine::io::{BitDepth, DitherType, ExportFormat, ExportOptions};
use bevy::prelude::*;

#[cfg(target_arch = "wasm32")]
use crate::audio::persistence::normalize_stems_zip_filename;
use crate::audio::persistence::{normalize_export_filename_and_mime, sanitize_download_stem};

const DEFAULT_EXPORT_STEM: &str = "tona_export";
const SAMPLE_RATE_44100_THRESHOLD_HZ: f32 = 46_000.0;
const SAMPLE_RATE_96000_THRESHOLD_HZ: f32 = 72_000.0;

/// Supported audio container/codec formats in [`super::ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalFormat {
    #[default]
    Wav,
    Flac,
    Ogg,
}

impl ExportModalFormat {
    pub const ALL: [Self; 3] = [Self::Wav, Self::Flac, Self::Ogg];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Flac => "FLAC",
            Self::Ogg => "OGG",
        }
    }

    #[must_use]
    pub const fn to_export_format(self) -> ExportFormat {
        match self {
            Self::Wav => ExportFormat::Wav,
            Self::Flac => ExportFormat::Flac,
            Self::Ogg => ExportFormat::Ogg,
        }
    }
}

/// Supported sample rates in [`super::ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalSampleRate {
    Hz44100,
    #[default]
    Hz48000,
    Hz96000,
}

impl ExportModalSampleRate {
    pub const ALL: [Self; 3] = [Self::Hz44100, Self::Hz48000, Self::Hz96000];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hz44100 => "44.1 kHz",
            Self::Hz48000 => "48 kHz",
            Self::Hz96000 => "96 kHz",
        }
    }

    #[must_use]
    pub const fn hz(self) -> u32 {
        match self {
            Self::Hz44100 => 44_100,
            Self::Hz48000 => 48_000,
            Self::Hz96000 => 96_000,
        }
    }

    #[must_use]
    pub fn from_live_hz(live_hz: f32) -> Self {
        if !live_hz.is_finite() || live_hz <= 0.0 {
            return Self::Hz48000;
        }
        if live_hz < SAMPLE_RATE_44100_THRESHOLD_HZ {
            Self::Hz44100
        } else if live_hz >= SAMPLE_RATE_96000_THRESHOLD_HZ {
            Self::Hz96000
        } else {
            Self::Hz48000
        }
    }
}

/// Supported bit depths in [`super::ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalBitDepth {
    #[default]
    Pcm16,
    Pcm24,
    Float32,
}

impl ExportModalBitDepth {
    pub const ALL: [Self; 3] = [Self::Pcm16, Self::Pcm24, Self::Float32];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pcm16 => "16-bit",
            Self::Pcm24 => "24-bit",
            Self::Float32 => "32-bit Float",
        }
    }

    #[must_use]
    pub const fn to_bit_depth(self) -> BitDepth {
        match self {
            Self::Pcm16 => BitDepth::Pcm16,
            Self::Pcm24 => BitDepth::Pcm24,
            Self::Float32 => BitDepth::Float32,
        }
    }
}

/// Preset render lengths in [`super::ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalDuration {
    #[default]
    Secs10,
    Secs30,
    Secs60,
    Secs120,
    Secs180,
}

impl ExportModalDuration {
    pub const ALL: [Self; 5] = [
        Self::Secs10,
        Self::Secs30,
        Self::Secs60,
        Self::Secs120,
        Self::Secs180,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Secs10 => "10s",
            Self::Secs30 => "30s",
            Self::Secs60 => "1m",
            Self::Secs120 => "2m",
            Self::Secs180 => "3m",
        }
    }

    #[must_use]
    pub const fn secs(self) -> f64 {
        match self {
            Self::Secs10 => 10.0,
            Self::Secs30 => 30.0,
            Self::Secs60 => 60.0,
            Self::Secs120 => 120.0,
            Self::Secs180 => 180.0,
        }
    }
}

/// Reverb/delay tail lengths in [`super::ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalTail {
    #[default]
    Secs0,
    Secs2,
    Secs5,
}

impl ExportModalTail {
    pub const ALL: [Self; 3] = [Self::Secs0, Self::Secs2, Self::Secs5];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Secs0 => "0s",
            Self::Secs2 => "2s",
            Self::Secs5 => "5s",
        }
    }

    #[must_use]
    pub const fn secs(self) -> f64 {
        match self {
            Self::Secs0 => 0.0,
            Self::Secs2 => 2.0,
            Self::Secs5 => 5.0,
        }
    }
}

/// Whether to render the master bus mix or per-source stems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalTarget {
    #[default]
    Master,
    Stems,
}

impl ExportModalTarget {
    pub const ALL: [Self; 2] = [Self::Master, Self::Stems];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Master => "Master Mix",
            #[cfg(target_arch = "wasm32")]
            Self::Stems => "Stems (ZIP)",
            #[cfg(not(target_arch = "wasm32"))]
            Self::Stems => "Stems",
        }
    }
}

/// Strongly-typed selector attached to each option chip in [`super::ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportModalOption {
    Format(ExportModalFormat),
    SampleRate(ExportModalSampleRate),
    BitDepth(ExportModalBitDepth),
    Duration(ExportModalDuration),
    Tail(ExportModalTail),
    Target(ExportModalTarget),
}

/// Current user selections held on the [`super::ExportSettingsModal`] entity.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct ExportSettingsState {
    pub patch_stem: String,
    pub format: ExportModalFormat,
    pub sample_rate: ExportModalSampleRate,
    pub bit_depth: ExportModalBitDepth,
    pub duration: ExportModalDuration,
    pub tail: ExportModalTail,
    pub target: ExportModalTarget,
}

impl ExportSettingsState {
    #[must_use]
    pub fn new(patch_title: Option<&str>, live_sample_rate_hz: f32) -> Self {
        let stem =
            patch_title.map_or_else(|| DEFAULT_EXPORT_STEM.to_string(), sanitize_download_stem);
        Self {
            patch_stem: stem,
            format: ExportModalFormat::Wav,
            sample_rate: ExportModalSampleRate::from_live_hz(live_sample_rate_hz),
            bit_depth: ExportModalBitDepth::Pcm16,
            duration: ExportModalDuration::Secs10,
            tail: ExportModalTail::Secs0,
            target: ExportModalTarget::Master,
        }
    }

    #[must_use]
    pub fn is_selected(&self, opt: ExportModalOption) -> bool {
        match opt {
            ExportModalOption::Format(v) => self.format == v,
            ExportModalOption::SampleRate(v) => self.sample_rate == v,
            ExportModalOption::BitDepth(v) => self.bit_depth == v,
            ExportModalOption::Duration(v) => self.duration == v,
            ExportModalOption::Tail(v) => self.tail == v,
            ExportModalOption::Target(v) => self.target == v,
        }
    }

    pub const fn apply_option(&mut self, opt: ExportModalOption) {
        match opt {
            ExportModalOption::Format(v) => {
                self.format = v;
                if matches!(v, ExportModalFormat::Flac)
                    && matches!(self.bit_depth, ExportModalBitDepth::Float32)
                {
                    self.bit_depth = ExportModalBitDepth::Pcm24;
                }
            }
            ExportModalOption::SampleRate(v) => self.sample_rate = v,
            ExportModalOption::BitDepth(v) => {
                if !(matches!(self.format, ExportModalFormat::Flac)
                    && matches!(v, ExportModalBitDepth::Float32))
                {
                    self.bit_depth = v;
                }
            }
            ExportModalOption::Duration(v) => self.duration = v,
            ExportModalOption::Tail(v) => self.tail = v,
            ExportModalOption::Target(v) => self.target = v,
        }
    }

    /// Computes the normalized default output filename and [`ExportOptions`] for the current selection.
    #[must_use]
    pub fn build_export_plan(&self) -> (String, ExportOptions, std::ops::Range<f64>) {
        let format = self.format.to_export_format();
        let bit_depth = self.bit_depth.to_bit_depth();
        let dither_type = match bit_depth {
            BitDepth::Float32 => DitherType::None,
            BitDepth::Pcm16 | BitDepth::Pcm24 => DitherType::Tpdf,
        };
        let options = ExportOptions {
            format,
            bit_depth,
            dither_type,
            tail_length_seconds: self.tail.secs(),
            start_seconds: 0.0,
            sample_rate: Some(self.sample_rate.hz()),
        };
        let range = 0.0..self.duration.secs();
        let filename = match self.target {
            ExportModalTarget::Master => {
                normalize_export_filename_and_mime(&self.patch_stem, DEFAULT_EXPORT_STEM, format).0
            }
            ExportModalTarget::Stems => {
                let raw_stems = format!("{}_stems", self.patch_stem);
                #[cfg(target_arch = "wasm32")]
                {
                    normalize_stems_zip_filename(&raw_stems, DEFAULT_EXPORT_STEM)
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    format!("{raw_stems}/")
                }
            }
        };
        (filename, options, range)
    }
}
