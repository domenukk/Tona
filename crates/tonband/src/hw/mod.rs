//! Unified hardware audio driver architecture (`no_std`-friendly trait + native desktop drivers).
//!
//! Provides:
//! - `no_std` + `alloc` configuration, latency estimation, callback metadata, and
//!   [`HwDriver`] trait
//! - [`HeadlessHwDriver`]: deterministic virtual full-duplex loopback driver
//! - `cpal_backend::CpalHwDriver` (`realtime-cpal`): format-negotiating `F32`/`I32`/`I16`/`U16` CPAL driver
//! - `alsa_backend::AlsaHwDriver` (`hw-alsa`, Linux): native ALSA mmap/RW linked full-duplex driver
//! - `jack_backend::JackHwDriver` (`hw-jack`, Unix): native JACK `AsyncClient` planar driver

#[cfg(all(target_os = "linux", feature = "hw-alsa"))]
pub mod alsa_backend;
#[cfg(feature = "realtime-cpal")]
pub mod cpal_backend;
pub mod headless_backend;
#[cfg(all(unix, feature = "hw-jack"))]
pub mod jack_backend;
pub mod latency;
pub mod midi;
pub mod options;
pub mod traits;

#[cfg(feature = "std")]
use alloc::boxed::Box;

#[cfg(all(target_os = "linux", feature = "hw-alsa"))]
pub use alsa_backend::{
    AlsaAccessMode, AlsaHwDriver, AlsaNegotiatedFormat, AlsaSwThresholds, alsa_format_ladder,
    compute_alsa_sw_thresholds, transfer_mmap_period,
};
#[cfg(feature = "realtime-cpal")]
pub use cpal_backend::{
    CpalHwDriver, cpal_format_to_hw, decode_cpal_i16_to_f32, decode_cpal_i32_to_f32,
    decode_cpal_u16_to_f32, encode_f32_to_cpal_i16, encode_f32_to_cpal_i32, encode_f32_to_cpal_u16,
    enumerate_cpal_devices, negotiate_cpal_sample_format,
};
pub use headless_backend::HeadlessHwDriver;
#[cfg(all(unix, feature = "hw-jack"))]
pub use jack_backend::{JackHwDriver, pack_planar_inputs, unpack_interleaved_outputs};
pub use latency::{
    HwLatencyEstimate, compute_hw_latency_estimate, compute_hw_latency_estimate_from_options,
};
#[cfg(all(target_os = "macos", feature = "std"))]
pub use midi::CoreMidiOutputSink;
#[cfg(all(target_os = "windows", feature = "std"))]
pub use midi::WinMmMidiOutputSink;
#[cfg(feature = "std")]
pub use midi::discover_midi_devices;
pub use midi::{
    DEFAULT_MIDI_INGRESS_CAPACITY, HardwareMidiIngress, HardwareMidiIngressProducer,
    LoopbackMidiCapture, LoopbackMidiSink, MAX_RAW_MIDI_PACKET_BYTES, MidiIoError, MidiOutputSink,
    MidiPortDescriptor, TimedHardwareMidiMessage, TimedSysExMessage, TimestampedRawMidi,
    midi_message_byte_len, midi_message_to_event, timestamp_us_to_block_frame_offset,
};
#[cfg(all(unix, feature = "std"))]
pub use midi::{RawUnixMidiOutputSink, discover_unix_midi_devices};
pub use options::{
    DEFAULT_HW_CHANNELS, DEFAULT_HW_NPERIODS, DEFAULT_HW_PERIOD_FRAMES, DEFAULT_HW_SAMPLE_RATE_HZ,
    HwBackendKind, HwDeviceDescriptor, HwDriverError, HwDuplexMode, HwOptions, HwSampleFormat,
    MAX_HW_NPERIODS, MAX_HW_PERIOD_FRAMES, MAX_HW_SAMPLE_RATE_HZ, MIN_HW_NPERIODS,
    MIN_HW_PERIOD_FRAMES, MIN_HW_SAMPLE_RATE_HZ,
};
pub use traits::{HwCallbackMeta, HwDriver, HwRenderCallback};

/// Opens a hardware audio driver matching `options.backend`.
///
/// - [`HwBackendKind::Headless`] opens [`HeadlessHwDriver`] without touching OS hardware.
/// - [`HwBackendKind::Alsa`] opens `AlsaHwDriver` on Linux when `hw-alsa` is enabled.
/// - [`HwBackendKind::Jack`] opens `JackHwDriver` on Unix when `hw-jack` is enabled.
/// - [`HwBackendKind::Cpal`] (or `CoreAudio` / `Wasapi` / `Asio` via CPAL host) opens `CpalHwDriver`
///   when `realtime-cpal` is enabled.
/// - [`HwBackendKind::Auto`] prefers CPAL when `realtime-cpal` is compiled, falling back to
///   native ALSA / JACK if only those features are compiled.
///
/// # Errors
/// Returns [`HwDriverError`] when the requested backend is not compiled on this platform or
/// fails to open the target audio device.
#[cfg(feature = "std")]
pub fn open_hw_driver<F: HwRenderCallback>(
    options: &HwOptions,
    callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    let valid = options.validated();
    match valid.backend {
        HwBackendKind::Headless => Ok(Box::new(HeadlessHwDriver::new(&valid, callback))),
        HwBackendKind::Alsa => open_alsa_driver(&valid, callback),
        HwBackendKind::Jack => open_jack_driver(&valid, callback),
        HwBackendKind::Cpal
        | HwBackendKind::CoreAudio
        | HwBackendKind::Wasapi
        | HwBackendKind::Asio => open_cpal_driver(&valid, callback),
        HwBackendKind::Auto => open_auto_driver(&valid, callback),
    }
}

#[cfg(all(feature = "std", target_os = "linux", feature = "hw-alsa"))]
fn open_alsa_driver<F: HwRenderCallback>(
    options: &HwOptions,
    callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    AlsaHwDriver::open(options, callback).map(|drv| Box::new(drv) as Box<dyn HwDriver>)
}

#[cfg(all(feature = "std", not(all(target_os = "linux", feature = "hw-alsa"))))]
fn open_alsa_driver<F: HwRenderCallback>(
    _options: &HwOptions,
    _callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    Err(HwDriverError::BackendUnavailable {
        backend: HwBackendKind::Alsa,
        reason: alloc::string::String::from(
            "compile on Linux with feature `hw-alsa` to enable native ALSA",
        ),
    })
}

#[cfg(all(feature = "std", unix, feature = "hw-jack"))]
fn open_jack_driver<F: HwRenderCallback>(
    options: &HwOptions,
    callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    JackHwDriver::open(options, callback).map(|drv| Box::new(drv) as Box<dyn HwDriver>)
}

#[cfg(all(feature = "std", not(all(unix, feature = "hw-jack"))))]
fn open_jack_driver<F: HwRenderCallback>(
    _options: &HwOptions,
    _callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    Err(HwDriverError::BackendUnavailable {
        backend: HwBackendKind::Jack,
        reason: alloc::string::String::from(
            "compile on Unix with feature `hw-jack` to enable native JACK",
        ),
    })
}

#[cfg(all(feature = "std", feature = "realtime-cpal"))]
fn open_cpal_driver<F: HwRenderCallback>(
    options: &HwOptions,
    callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    CpalHwDriver::open(options, callback).map(|drv| Box::new(drv) as Box<dyn HwDriver>)
}

#[cfg(all(feature = "std", not(feature = "realtime-cpal")))]
fn open_cpal_driver<F: HwRenderCallback>(
    options: &HwOptions,
    _callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    Err(HwDriverError::BackendUnavailable {
        backend: options.backend,
        reason: alloc::string::String::from(
            "compile with feature `realtime-cpal` to enable CPAL audio output",
        ),
    })
}

#[cfg(all(
    feature = "std",
    not(feature = "realtime-cpal"),
    not(all(target_os = "linux", feature = "hw-alsa")),
    not(all(unix, feature = "hw-jack"))
))]
fn open_auto_driver<F: HwRenderCallback>(
    _options: &HwOptions,
    _callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    Err(HwDriverError::BackendUnavailable {
        backend: HwBackendKind::Auto,
        reason: alloc::string::String::from("no native hardware audio backend feature enabled"),
    })
}

#[cfg(all(
    feature = "std",
    any(
        feature = "realtime-cpal",
        all(target_os = "linux", feature = "hw-alsa"),
        all(unix, feature = "hw-jack")
    )
))]
fn open_auto_driver<F: HwRenderCallback>(
    options: &HwOptions,
    callback: F,
) -> Result<Box<dyn HwDriver>, HwDriverError> {
    #[cfg(feature = "realtime-cpal")]
    {
        open_cpal_driver(options, callback)
    }
    #[cfg(all(
        not(feature = "realtime-cpal"),
        target_os = "linux",
        feature = "hw-alsa"
    ))]
    {
        open_alsa_driver(options, callback)
    }
    #[cfg(all(
        not(feature = "realtime-cpal"),
        not(all(target_os = "linux", feature = "hw-alsa")),
        unix,
        feature = "hw-jack"
    ))]
    {
        open_jack_driver(options, callback)
    }
}
