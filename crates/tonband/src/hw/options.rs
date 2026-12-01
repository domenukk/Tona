//! Strongly-typed hardware audio backend options, device descriptors, and errors.
//!
//! This module is `no_std` + `alloc` compatible so embedded targets, WebAssembly hosts,
//! and native desktop drivers share one canonical hardware configuration schema.

use alloc::{string::String, vec::Vec};
use core::fmt;

use serde::{Deserialize, Serialize};

/// Default hardware audio sample rate in Hz (`48 kHz`).
pub const DEFAULT_HW_SAMPLE_RATE_HZ: u32 = 48_000;
/// Default hardware callback quantum in frames (`256`).
pub const DEFAULT_HW_PERIOD_FRAMES: u32 = 256;
/// Default number of hardware buffer periods (`2`, double-buffered).
pub const DEFAULT_HW_NPERIODS: u32 = 2;
/// Default hardware stereo channel count (`2`).
pub const DEFAULT_HW_CHANNELS: u16 = 2;
/// Minimum supported hardware sample rate in Hz (`8 kHz`).
pub const MIN_HW_SAMPLE_RATE_HZ: u32 = 8_000;
/// Maximum supported hardware sample rate in Hz (`384 kHz`).
pub const MAX_HW_SAMPLE_RATE_HZ: u32 = 384_000;
/// Minimum supported hardware callback quantum in frames (`16`).
pub const MIN_HW_PERIOD_FRAMES: u32 = 16;
/// Maximum supported hardware callback quantum in frames (`8192`).
pub const MAX_HW_PERIOD_FRAMES: u32 = 8_192;
/// Minimum supported number of hardware periods (`1`).
pub const MIN_HW_NPERIODS: u32 = 1;
/// Maximum supported number of hardware periods (`16`).
pub const MAX_HW_NPERIODS: u32 = 16;

const LABEL_AUTO: &str = "auto";
const LABEL_CPAL: &str = "cpal";
const LABEL_ALSA: &str = "alsa";
const LABEL_JACK: &str = "jack";
const LABEL_COREAUDIO: &str = "coreaudio";
const LABEL_WASAPI: &str = "wasapi";
const LABEL_ASIO: &str = "asio";
const LABEL_HEADLESS: &str = "headless";

const LABEL_FMT_F32: &str = "f32";
const LABEL_FMT_I32: &str = "i32";
const LABEL_FMT_I24_PACKED: &str = "i24_packed";
const LABEL_FMT_I16: &str = "i16";
const LABEL_FMT_U16: &str = "u16";

/// Hardware audio driver backend selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum HwBackendKind {
    /// Automatically selects the lowest-latency available backend on the host OS.
    #[default]
    Auto,
    /// Cross-platform CPAL backend (`CoreAudio`, `WASAPI`, `ALSA`, `JACK`, `WebAudio`).
    Cpal,
    /// Native Linux ALSA mmap / read-write linked full-duplex backend (`hw-alsa`).
    Alsa,
    /// Native Unix JACK `AsyncClient` planar audio backend (`hw-jack`).
    Jack,
    /// Native macOS / iOS `CoreAudio` backend identifier.
    CoreAudio,
    /// Native Windows WASAPI backend identifier.
    Wasapi,
    /// Native Windows ASIO backend identifier.
    Asio,
    /// Deterministic virtual full-duplex loopback backend for testing and headless execution.
    Headless,
}

impl HwBackendKind {
    /// Returns a stable lowercase identifier for this backend kind.
    #[inline]
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => LABEL_AUTO,
            Self::Cpal => LABEL_CPAL,
            Self::Alsa => LABEL_ALSA,
            Self::Jack => LABEL_JACK,
            Self::CoreAudio => LABEL_COREAUDIO,
            Self::Wasapi => LABEL_WASAPI,
            Self::Asio => LABEL_ASIO,
            Self::Headless => LABEL_HEADLESS,
        }
    }
}

impl fmt::Display for HwBackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Duplex streaming topology requested for a hardware audio driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum HwDuplexMode {
    /// Playback-only output stream (zero capture channels).
    OutputOnly,
    /// Simultaneous hardware capture and playback streaming.
    #[default]
    FullDuplex,
}

impl HwDuplexMode {
    /// Returns `true` when hardware audio capture is active.
    #[inline]
    #[must_use]
    pub const fn has_input(self) -> bool {
        matches!(self, Self::FullDuplex)
    }
}

/// Hardware PCM sample representation negotiated with the OS audio driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum HwSampleFormat {
    /// 32-bit IEEE-754 floating-point PCM in `[-1.0, 1.0]`.
    #[default]
    F32,
    /// Signed 32-bit integer PCM.
    I32,
    /// Packed 24-bit little-endian signed integer PCM (`3` bytes per sample).
    I24Packed,
    /// Signed 16-bit integer PCM.
    I16,
    /// Unsigned 16-bit integer PCM centered at `32_768`.
    U16,
}

impl HwSampleFormat {
    /// Returns the significant bit width per sample for this format.
    #[inline]
    #[must_use]
    pub const fn bits_per_sample(self) -> u16 {
        match self {
            Self::F32 | Self::I32 => 32,
            Self::I24Packed => 24,
            Self::I16 | Self::U16 => 16,
        }
    }

    /// Returns the storage size in bytes per sample for this format.
    #[inline]
    #[must_use]
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::F32 | Self::I32 => 4,
            Self::I24Packed => 3,
            Self::I16 | Self::U16 => 2,
        }
    }

    /// Returns a stable lowercase identifier for this sample format.
    #[inline]
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::F32 => LABEL_FMT_F32,
            Self::I32 => LABEL_FMT_I32,
            Self::I24Packed => LABEL_FMT_I24_PACKED,
            Self::I16 => LABEL_FMT_I16,
            Self::U16 => LABEL_FMT_U16,
        }
    }
}

impl fmt::Display for HwSampleFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Unified hardware audio stream configuration passed when opening a [`super::HwDriver`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HwOptions {
    /// Target audio backend (`Auto`, `Cpal`, `Alsa`, `Jack`, `Headless`, etc.).
    pub backend: HwBackendKind,
    /// Optional explicit hardware output device identifier (`None` selects the OS default).
    pub output_device: Option<String>,
    /// Optional explicit hardware input device identifier (`None` selects the OS default).
    pub input_device: Option<String>,
    /// Requested hardware sample rate in Hz.
    pub sample_rate_hz: u32,
    /// Requested audio callback quantum in frames.
    pub period_frames: u32,
    /// Requested number of hardware buffer periods (`>= 1`).
    pub nperiods: u32,
    /// Requested hardware input channel count (`0` in `OutputOnly` mode).
    pub input_channels: u16,
    /// Requested hardware output channel count (`>= 1`).
    pub output_channels: u16,
    /// Duplex mode (`OutputOnly` vs `FullDuplex`).
    pub duplex_mode: HwDuplexMode,
    /// Requests exclusive hardware ownership when supported by the backend.
    pub exclusive: bool,
    /// Additional measured analog/converter input latency in frames (e.g. from MTDM calibration).
    pub calibrated_input_latency_frames: u32,
    /// Additional measured analog/converter output latency in frames (e.g. from MTDM calibration).
    pub calibrated_output_latency_frames: u32,
}

impl Default for HwOptions {
    fn default() -> Self {
        Self {
            backend: HwBackendKind::Auto,
            output_device: None,
            input_device: None,
            sample_rate_hz: DEFAULT_HW_SAMPLE_RATE_HZ,
            period_frames: DEFAULT_HW_PERIOD_FRAMES,
            nperiods: DEFAULT_HW_NPERIODS,
            input_channels: DEFAULT_HW_CHANNELS,
            output_channels: DEFAULT_HW_CHANNELS,
            duplex_mode: HwDuplexMode::FullDuplex,
            exclusive: false,
            calibrated_input_latency_frames: 0,
            calibrated_output_latency_frames: 0,
        }
    }
}

impl HwOptions {
    /// Returns a validated copy of these hardware options with all numeric parameters clamped
    /// to safe bounds and `input_channels` aligned with `duplex_mode`.
    #[must_use]
    pub fn validated(&self) -> Self {
        let sample_rate_hz = if self.sample_rate_hz == 0 {
            DEFAULT_HW_SAMPLE_RATE_HZ
        } else {
            self.sample_rate_hz
                .clamp(MIN_HW_SAMPLE_RATE_HZ, MAX_HW_SAMPLE_RATE_HZ)
        };
        let period_frames = if self.period_frames == 0 {
            DEFAULT_HW_PERIOD_FRAMES
        } else {
            self.period_frames
                .clamp(MIN_HW_PERIOD_FRAMES, MAX_HW_PERIOD_FRAMES)
        };
        let nperiods = if self.nperiods == 0 {
            DEFAULT_HW_NPERIODS
        } else {
            self.nperiods.clamp(MIN_HW_NPERIODS, MAX_HW_NPERIODS)
        };
        let output_channels = self.output_channels.max(1);
        let input_channels = match self.duplex_mode {
            HwDuplexMode::OutputOnly => 0,
            HwDuplexMode::FullDuplex => self.input_channels.max(1),
        };
        Self {
            backend: self.backend,
            output_device: self.output_device.clone(),
            input_device: self.input_device.clone(),
            sample_rate_hz,
            period_frames,
            nperiods,
            input_channels,
            output_channels,
            duplex_mode: self.duplex_mode,
            exclusive: self.exclusive,
            calibrated_input_latency_frames: self.calibrated_input_latency_frames,
            calibrated_output_latency_frames: self.calibrated_output_latency_frames,
        }
    }
}

/// Metadata describing an enumerated hardware audio device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HwDeviceDescriptor {
    /// Backend-specific device identifier (passable to [`HwOptions::output_device`] / [`HwOptions::input_device`]).
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Backend that discovered this device.
    pub backend: HwBackendKind,
    /// Maximum supported input channels (`0` for output-only devices).
    pub max_input_channels: u16,
    /// Maximum supported output channels (`0` for input-only devices).
    pub max_output_channels: u16,
    /// Supported standard sample rates in Hz.
    pub supported_sample_rates_hz: Vec<u32>,
    /// Preferred negotiated PCM sample format.
    pub preferred_format: HwSampleFormat,
    /// Whether this device is the OS default input endpoint.
    pub is_default_input: bool,
    /// Whether this device is the OS default output endpoint.
    pub is_default_output: bool,
}

/// Errors returned while enumerating, opening, configuring, or running a [`super::HwDriver`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HwDriverError {
    /// Requested hardware backend is not compiled or unsupported on this platform.
    BackendUnavailable {
        /// Backend that could not be opened.
        backend: HwBackendKind,
        /// Human-readable reason.
        reason: String,
    },
    /// Requested input or output device was not found.
    DeviceNotFound {
        /// Stream direction (`"input"` or `"output"`).
        direction: &'static str,
        /// Requested device name or identifier.
        name: String,
    },
    /// Hardware configuration was rejected as invalid.
    InvalidConfiguration(String),
    /// No compatible PCM sample format could be negotiated for the target device.
    UnsupportedSampleFormat {
        /// Device name or identifier.
        device: String,
        /// Detailed negotiation diagnostic.
        detail: String,
    },
    /// Opening or configuring the OS audio stream failed.
    StreamOpenFailed {
        /// Active backend.
        backend: HwBackendKind,
        /// Underlying OS/backend error description.
        detail: String,
    },
    /// Starting audio stream transport failed.
    StreamStartFailed {
        /// Active backend.
        backend: HwBackendKind,
        /// Underlying OS/backend error description.
        detail: String,
    },
    /// Runtime hardware I/O error during audio cycle execution.
    IoFailure {
        /// Active backend.
        backend: HwBackendKind,
        /// Underlying OS/backend error description.
        detail: String,
    },
    /// Spawning the dedicated real-time audio driver thread failed.
    ThreadSpawnFailed(String),
}

impl fmt::Display for HwDriverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BackendUnavailable { backend, reason } => {
                write!(f, "Hardware backend '{backend}' unavailable: {reason}")
            }
            Self::DeviceNotFound { direction, name } => {
                write!(f, "Audio {direction} device '{name}' not found")
            }
            Self::InvalidConfiguration(detail) => {
                write!(f, "Invalid hardware audio configuration: {detail}")
            }
            Self::UnsupportedSampleFormat { device, detail } => {
                write!(f, "Unsupported sample format on '{device}': {detail}")
            }
            Self::StreamOpenFailed { backend, detail } => {
                write!(f, "Failed to open {backend} audio stream: {detail}")
            }
            Self::StreamStartFailed { backend, detail } => {
                write!(f, "Failed to start {backend} audio stream: {detail}")
            }
            Self::IoFailure { backend, detail } => {
                write!(f, "Hardware {backend} audio I/O error: {detail}")
            }
            Self::ThreadSpawnFailed(detail) => {
                write!(f, "Failed to spawn real-time audio driver thread: {detail}")
            }
        }
    }
}

impl core::error::Error for HwDriverError {}
