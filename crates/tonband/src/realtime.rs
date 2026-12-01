//! Native real-time full-duplex audio driver (`M1.1` / Wave 5A).
//!
//! Manages hardware audio streams via [`crate::hw::HwDriver`] (`CPAL`, `ALSA`, `JACK`) with
//! headless fallback, full-duplex input wiring, `AudioRouteManager` declick, and lock-free telemetry.

use alloc::{
    boxed::Box,
    string::{String, ToString},
    sync::Arc,
    vec,
    vec::Vec,
};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};
use spin::Mutex;

use crate::{
    AudioCommand, NodeId, TripleBufferConsumer,
    engine::{
        input_capture::{AudioInputChannel, InputCaptureManager, InputMonitorMode, RecordedTake},
        rt_os::{AudioRouteTransportState, RouteChangeEvent},
    },
    hw::{
        DEFAULT_HW_NPERIODS, HwBackendKind, HwDriver, HwDuplexMode, HwLatencyEstimate, HwOptions,
        compute_hw_latency_estimate, open_hw_driver,
    },
    logging::{debug, error, info, warn},
    telemetry::{MeterTelemetrySnapshot, ModulationTelemetrySnapshot, TransportSnapshot},
    triple_buffer,
};

mod realtime_context;
use realtime_context::{
    AudioThreadContext, AudioThreadContextInit, RealtimeGarbageCollector, RealtimeTelemetryState,
    push_input_samples_lock_free, push_samples_into_ring_lock_free,
};

/// Capacity of the SPSC command queue (up to 512 pending commands).
pub const REALTIME_COMMAND_QUEUE_CAPACITY: usize = 512;
/// Capacity of the lock-free SPSC input PCM ring buffer in `f32` samples.
pub const REALTIME_INPUT_RING_CAPACITY: usize = 65_536;
const INPUT_DRAIN_CHUNK_SIZE: usize = 4096;
/// Standard sample rates supported by `audio_engine`.
pub const STANDARD_SAMPLE_RATES: [u32; 3] = [44100, 48000, 96000];
/// Default sample rate in Hz (`44.1 kHz`).
pub const DEFAULT_SAMPLE_RATE_HZ: u32 = 44100;
/// Default buffer size in frames (`512`).
pub const DEFAULT_BUFFER_SIZE_FRAMES: u32 = 512;
/// Minimum supported real-time buffer size in frames (`64`).
pub const MIN_BUFFER_SIZE_FRAMES: u32 = 64;
/// Maximum supported real-time buffer size in frames (`1024`).
pub const MAX_BUFFER_SIZE_FRAMES: u32 = 1024;
/// Default stereo channel count (`2`).
pub const DEFAULT_STEREO_CHANNELS: usize = 2;
const MONO_CHANNEL_COUNT: u16 = 1;
const STEREO_CHANNEL_COUNT: u16 = 2;
/// Default initial tempo in BPM (`120.0`).
pub const DEFAULT_INITIAL_BPM: f64 = 120.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const NANOS_PER_SECOND: u64 = 1_000_000_000;
/// Default reference oscillator frequency in Hz (`440.0`).
pub const DEFAULT_SYNTH_FREQ_HZ: f32 = 440.0;
/// Default master output gain scalar (`0.22`).
pub const DEFAULT_SYNTH_GAIN: f32 = 0.22;
/// Default metronome click gain in dBFS (`-12.0 dB`).
pub const DEFAULT_METRONOME_GAIN_DB: f32 = -12.0;
const DEFAULT_METER_NUMERATOR: u8 = 4;
const DEFAULT_METER_DENOMINATOR: u8 = 4;
/// Default track identifier for hardware input capture.
pub const DEFAULT_INPUT_TRACK_ID: &str = "default_in";
const DEFAULT_OUTPUT_DEVICE_LABEL: &str = "Default output device";
const HEADLESS_DEVICE_NAME: &str = "Headless Virtual Audio Sink";
const HEADLESS_PUMP_THREAD_NAME: &str = "audio-headless-pump";

/// Audio device information queried from the audio backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub supported_sample_rates: Vec<u32>,
    pub channel_counts: Vec<u16>,
    pub is_default_input: bool,
    pub is_default_output: bool,
}

/// Configuration settings for the real-time audio driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealtimeAudioConfig {
    pub sample_rate: u32,
    pub buffer_size: u32,
    pub device_name: Option<String>,
    /// Optional explicit hardware input device name (`None` selects the OS default input).
    #[serde(default)]
    pub input_device_name: Option<String>,
    /// Full-duplex or output-only streaming mode.
    #[serde(default)]
    pub duplex_mode: HwDuplexMode,
    /// Target hardware audio backend (`Auto`, `Cpal`, `Alsa`, `Jack`, `Headless`, etc.).
    #[serde(default)]
    pub backend: HwBackendKind,
}

impl Default for RealtimeAudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: DEFAULT_SAMPLE_RATE_HZ,
            buffer_size: DEFAULT_BUFFER_SIZE_FRAMES,
            device_name: None,
            input_device_name: None,
            duplex_mode: HwDuplexMode::FullDuplex,
            backend: HwBackendKind::Auto,
        }
    }
}

impl RealtimeAudioConfig {
    /// Returns a validated copy of this configuration.
    #[must_use]
    pub fn validated(&self) -> Self {
        Self {
            sample_rate: if self.sample_rate == 0 {
                DEFAULT_SAMPLE_RATE_HZ
            } else {
                self.sample_rate
            },
            buffer_size: self
                .buffer_size
                .clamp(MIN_BUFFER_SIZE_FRAMES, MAX_BUFFER_SIZE_FRAMES),
            device_name: self.device_name.clone(),
            input_device_name: self.input_device_name.clone(),
            duplex_mode: self.duplex_mode,
            backend: self.backend,
        }
    }

    /// Converts this driver configuration into unified [`HwOptions`].
    #[must_use]
    pub fn to_hw_options(&self) -> HwOptions {
        HwOptions {
            backend: self.backend,
            output_device: self.device_name.clone(),
            input_device: self.input_device_name.clone(),
            sample_rate_hz: self.sample_rate,
            period_frames: self.buffer_size,
            nperiods: DEFAULT_HW_NPERIODS,
            input_channels: if self.duplex_mode.has_input() {
                STEREO_CHANNEL_COUNT
            } else {
                0
            },
            output_channels: STEREO_CHANNEL_COUNT,
            duplex_mode: self.duplex_mode,
            exclusive: false,
            calibrated_input_latency_frames: 0,
            calibrated_output_latency_frames: 0,
        }
    }
}

/// Lock-free transport, route-change, and DSP graph commands sent from host to audio thread.
#[derive(Debug)]
pub enum RealtimeAudioCommand {
    Play,
    Stop,
    SeekBeat(f64),
    SetLoop {
        start: f64,
        end: f64,
        enabled: bool,
    },
    SetBpm(f64),
    SetMetronomeEnabled(bool),
    SetMetronomeGainDb(f32),
    /// Notifies the audio thread of an OS route transition (e.g. headphone unplug or device switch)
    /// so [`crate::engine::rt_os::AudioRouteManager`] applies its 64-sample declick ramp.
    NotifyAudioRouteChange(RouteChangeEvent),
    GraphCommand(Box<AudioCommand>),
}

impl PartialEq for RealtimeAudioCommand {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Play, Self::Play) | (Self::Stop, Self::Stop) => true,
            (Self::SeekBeat(a), Self::SeekBeat(b)) | (Self::SetBpm(a), Self::SetBpm(b)) => a == b,
            (
                Self::SetLoop {
                    start: s1,
                    end: e1,
                    enabled: en1,
                },
                Self::SetLoop {
                    start: s2,
                    end: e2,
                    enabled: en2,
                },
            ) => s1 == s2 && e1 == e2 && en1 == en2,
            (Self::SetMetronomeEnabled(a), Self::SetMetronomeEnabled(b)) => a == b,
            (Self::SetMetronomeGainDb(a), Self::SetMetronomeGainDb(b)) => a == b,
            (Self::NotifyAudioRouteChange(a), Self::NotifyAudioRouteChange(b)) => a == b,
            _ => false,
        }
    }
}

/// Snapshot of atomic telemetry exported from audio thread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RealtimeTelemetrySnapshot {
    pub underruns: u64,
    pub hw_samples: u64,
    pub playhead_sample: u64,
    pub peak_db: f32,
    pub rms_db: f32,
    pub cpu_load: f32,
    pub is_playing: bool,
}

/// Errors returned by the real-time audio driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeAudioError {
    DeviceNotFound(String),
    StreamBuildError(String),
    StreamPlayError(String),
    ThreadSpawnError(String),
    CommandQueueFull,
}

impl core::fmt::Display for RealtimeAudioError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::DeviceNotFound(name) => write!(f, "Audio device '{name}' not found"),
            Self::StreamBuildError(err) => write!(f, "Stream build failed: {err}"),
            Self::StreamPlayError(err) => write!(f, "Stream play failed: {err}"),
            Self::ThreadSpawnError(err) => write!(f, "Thread spawn failed: {err}"),
            Self::CommandQueueFull => f.write_str("Realtime command queue is full"),
        }
    }
}

impl std::error::Error for RealtimeAudioError {}

fn query_device_name(device: Option<cpal::Device>) -> Option<String> {
    match device?.description() {
        Ok(desc) => Some(desc.name().to_string()),
        Err(err) => {
            debug!("Failed to query audio device name: {err}");
            None
        }
    }
}

/// Enumerates available output and input audio devices.
#[must_use]
pub fn list_audio_devices() -> Vec<AudioDeviceInfo> {
    let host = cpal::default_host();
    let default_in_name = query_device_name(host.default_input_device());
    let default_out_name = query_device_name(host.default_output_device());

    let dev_iter = match host.devices() {
        Ok(iter) => iter,
        Err(err) => {
            debug!("Failed to enumerate cpal devices: {err}");
            return fallback_headless_devices();
        }
    };

    let mut devices = Vec::new();
    for device in dev_iter {
        let name = match device.description() {
            Ok(desc) => desc.name().to_string(),
            Err(err) => {
                debug!("Failed to get device name: {err}");
                continue;
            }
        };
        let mut supported_rates = Vec::new();
        let mut channel_counts = Vec::new();
        match device.supported_output_configs() {
            Ok(configs) => {
                for cfg in configs {
                    let (min_r, max_r) = (cfg.min_sample_rate(), cfg.max_sample_rate());
                    for rate in STANDARD_SAMPLE_RATES {
                        if rate >= min_r && rate <= max_r && !supported_rates.contains(&rate) {
                            supported_rates.push(rate);
                        }
                    }
                    if !channel_counts.contains(&cfg.channels()) {
                        channel_counts.push(cfg.channels());
                    }
                }
            }
            Err(err) => debug!("Failed to query supported configs for '{name}': {err}"),
        }
        if supported_rates.is_empty() {
            supported_rates.extend_from_slice(&STANDARD_SAMPLE_RATES);
        }
        if channel_counts.is_empty() {
            channel_counts.push(STEREO_CHANNEL_COUNT);
        }
        devices.push(AudioDeviceInfo {
            is_default_input: default_in_name.as_deref() == Some(&name),
            is_default_output: default_out_name.as_deref() == Some(&name),
            name,
            supported_sample_rates: supported_rates,
            channel_counts,
        });
    }
    if devices.is_empty() {
        fallback_headless_devices()
    } else {
        devices
    }
}

fn fallback_headless_devices() -> Vec<AudioDeviceInfo> {
    vec![AudioDeviceInfo {
        name: String::from(HEADLESS_DEVICE_NAME),
        supported_sample_rates: STANDARD_SAMPLE_RATES.to_vec(),
        channel_counts: vec![MONO_CHANNEL_COUNT, STEREO_CHANNEL_COUNT],
        is_default_input: true,
        is_default_output: true,
    }]
}

enum StreamBackend {
    Hw(Box<dyn HwDriver>),
    Headless {
        shutdown: Arc<AtomicBool>,
        thread_handle: Option<std::thread::JoinHandle<()>>,
    },
    Manual {
        context: Box<AudioThreadContext>,
        input_pcm_tx: rtrb::Producer<f32>,
    },
}

impl core::fmt::Debug for StreamBackend {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Hw(driver) => f.debug_tuple("StreamBackend::Hw").field(driver).finish(),
            Self::Headless { .. } => f.write_str("StreamBackend::Headless"),
            Self::Manual { .. } => f.write_str("StreamBackend::Manual"),
        }
    }
}

struct SnapshotConsumers {
    meter: Arc<TripleBufferConsumer<MeterTelemetrySnapshot>>,
    transport: Arc<TripleBufferConsumer<TransportSnapshot>>,
    modulation: Arc<TripleBufferConsumer<ModulationTelemetrySnapshot>>,
}

/// Real-time audio driver managing hardware audio streams and full-duplex graph I/O.
#[derive(Debug)]
pub struct RealtimeAudioDriver {
    config: RealtimeAudioConfig,
    default_synth_id: NodeId,
    command_tx: Mutex<rtrb::Producer<RealtimeAudioCommand>>,
    live_input_tx: Mutex<rtrb::Producer<f32>>,
    input_pcm_rx: Mutex<rtrb::Consumer<f32>>,
    telemetry: Arc<RealtimeTelemetryState>,
    meter_snapshot_consumer: Arc<TripleBufferConsumer<MeterTelemetrySnapshot>>,
    transport_snapshot_consumer: Arc<TripleBufferConsumer<TransportSnapshot>>,
    modulation_snapshot_consumer: Arc<TripleBufferConsumer<ModulationTelemetrySnapshot>>,
    gc: RealtimeGarbageCollector,
    input_capture: Arc<Mutex<InputCaptureManager>>,
    hw_input_channels: Arc<AtomicUsize>,
    backend: StreamBackend,
}

struct DriverCoreFields {
    default_synth_id: NodeId,
    producer: rtrb::Producer<RealtimeAudioCommand>,
    live_input_tx: rtrb::Producer<f32>,
    input_pcm_rx: rtrb::Consumer<f32>,
    telemetry: Arc<RealtimeTelemetryState>,
    snapshots: SnapshotConsumers,
    gc: RealtimeGarbageCollector,
    input_capture: Arc<Mutex<InputCaptureManager>>,
    hw_input_channels: Arc<AtomicUsize>,
}

struct DriverInitParts {
    core: DriverCoreFields,
    context: AudioThreadContext,
    input_pcm_tx: rtrb::Producer<f32>,
}

fn extract_snapshot_consumers(context: &mut AudioThreadContext) -> SnapshotConsumers {
    let meter = if let Some(consumer) = context.take_meter_snapshot_consumer() {
        consumer
    } else {
        warn!(
            "AudioThreadContext meter snapshot consumer already taken; creating detached consumer"
        );
        triple_buffer(MeterTelemetrySnapshot::default()).1
    };
    let transport = if let Some(consumer) = context.take_transport_snapshot_consumer() {
        consumer
    } else {
        warn!(
            "AudioThreadContext transport snapshot consumer already taken; creating detached consumer"
        );
        triple_buffer(TransportSnapshot::default()).1
    };
    let modulation = if let Some(consumer) = context.take_modulation_snapshot_consumer() {
        consumer
    } else {
        warn!(
            "AudioThreadContext modulation snapshot consumer already taken; creating detached consumer"
        );
        triple_buffer(ModulationTelemetrySnapshot::default()).1
    };
    SnapshotConsumers {
        meter: Arc::new(meter),
        transport: Arc::new(transport),
        modulation: Arc::new(modulation),
    }
}

impl RealtimeAudioDriver {
    fn from_core(
        config: RealtimeAudioConfig,
        core: DriverCoreFields,
        backend: StreamBackend,
    ) -> Self {
        Self {
            config,
            default_synth_id: core.default_synth_id,
            command_tx: Mutex::new(core.producer),
            live_input_tx: Mutex::new(core.live_input_tx),
            input_pcm_rx: Mutex::new(core.input_pcm_rx),
            telemetry: core.telemetry,
            meter_snapshot_consumer: core.snapshots.meter,
            transport_snapshot_consumer: core.snapshots.transport,
            modulation_snapshot_consumer: core.snapshots.modulation,
            gc: core.gc,
            input_capture: core.input_capture,
            hw_input_channels: core.hw_input_channels,
            backend,
        }
    }

    fn init_parts(valid_config: &RealtimeAudioConfig) -> DriverInitParts {
        let (producer, consumer) = rtrb::RingBuffer::new(REALTIME_COMMAND_QUEUE_CAPACITY);
        let (live_input_tx, live_input_rx) = rtrb::RingBuffer::new(REALTIME_INPUT_RING_CAPACITY);
        let (input_pcm_tx, input_pcm_rx) = rtrb::RingBuffer::new(REALTIME_INPUT_RING_CAPACITY);
        let telemetry = Arc::new(RealtimeTelemetryState::new(DEFAULT_INITIAL_BPM));
        telemetry
            .output_latency_frames
            .store(u64::from(valid_config.buffer_size), Ordering::Relaxed);
        let gc = RealtimeGarbageCollector::new();
        let input_capture = Arc::new(Mutex::new(InputCaptureManager::new(
            valid_config.sample_rate,
        )));
        let hw_input_channels = Arc::new(AtomicUsize::new(DEFAULT_STEREO_CHANNELS));
        let default_synth_id = NodeId::new();
        let device_label = valid_config
            .device_name
            .clone()
            .unwrap_or_else(|| String::from(DEFAULT_OUTPUT_DEVICE_LABEL));
        let mut context = AudioThreadContext::new(AudioThreadContextInit {
            command_rx: consumer,
            live_input_rx,
            telemetry: Arc::clone(&telemetry),
            gc: gc.clone(),
            sample_rate: f64::from(valid_config.sample_rate),
            buffer_frames: valid_config.buffer_size,
            channels: DEFAULT_STEREO_CHANNELS,
            initial_bpm: DEFAULT_INITIAL_BPM,
            default_synth_id,
            output_device_label: device_label,
        });
        context.set_output_latency_frames(u64::from(valid_config.buffer_size));
        let snapshots = extract_snapshot_consumers(&mut context);
        DriverInitParts {
            core: DriverCoreFields {
                default_synth_id,
                producer,
                live_input_tx,
                input_pcm_rx,
                telemetry,
                snapshots,
                gc,
                input_capture,
                hw_input_channels,
            },
            context,
            input_pcm_tx,
        }
    }

    /// Creates a new driver with the given configuration, falling back to a headless pump if needed.
    ///
    /// # Errors
    /// Returns [`RealtimeAudioError`] if the audio driver fails to initialize.
    pub fn new(config: RealtimeAudioConfig) -> Result<Self, RealtimeAudioError> {
        Self::new_with_input_channels(config, STEREO_CHANNEL_COUNT)
    }

    /// Opens a driver requesting `requested_input_channels` physical input channels in full-duplex mode.
    ///
    /// # Errors
    /// Returns [`RealtimeAudioError`] if the audio driver fails to initialize.
    pub fn new_with_input_channels(
        config: RealtimeAudioConfig,
        requested_input_channels: u16,
    ) -> Result<Self, RealtimeAudioError> {
        let valid_config = config.validated();
        if valid_config.backend == HwBackendKind::Headless {
            return Ok(Self::new_headless(valid_config));
        }
        let parts = Self::init_parts(&valid_config);
        let core = parts.core;
        let context_holder = Arc::new(Mutex::new(Some(parts.context)));
        let input_tx_holder = Arc::new(Mutex::new(Some(parts.input_pcm_tx)));
        let mut hw_options = valid_config.to_hw_options();
        if valid_config.duplex_mode.has_input() {
            let clamped_in = requested_input_channels.clamp(1, AudioInputChannel::MAX_CHANNEL);
            hw_options.input_channels = clamped_in;
            core.hw_input_channels
                .store(usize::from(clamped_in), Ordering::Relaxed);
        }

        let cb_ctx_holder = Arc::clone(&context_holder);
        let cb_in_holder = Arc::clone(&input_tx_holder);
        let cb_hw_in_ch = Arc::clone(&core.hw_input_channels);
        let mut local_ctx: Option<AudioThreadContext> = None;
        let mut local_in_tx: Option<rtrb::Producer<f32>> = None;

        match open_hw_driver(&hw_options, move |out, hw_in, meta| {
            if meta.input_channels > 0 {
                cb_hw_in_ch.store(meta.input_channels, Ordering::Relaxed);
            }
            if local_ctx.is_none()
                && let Some(mut guard) = cb_ctx_holder.try_lock()
            {
                local_ctx = guard.take();
            }
            if local_in_tx.is_none()
                && let Some(mut guard) = cb_in_holder.try_lock()
            {
                local_in_tx = guard.take();
            }
            match local_ctx.as_mut() {
                Some(ctx) => {
                    if let Some(in_samples) = hw_in
                        && let Some(tx) = local_in_tx.as_mut()
                    {
                        push_input_samples_lock_free(tx, &ctx.telemetry, in_samples);
                    }
                    ctx.process_buffer_with_input(out, hw_in);
                }
                None => out.fill(0.0),
            }
        }) {
            Ok(hw_driver) => {
                let negotiated_in = usize::from(hw_driver.input_channels());
                if negotiated_in > 0 {
                    core.hw_input_channels
                        .store(negotiated_in, Ordering::Relaxed);
                }
                Ok(Self::from_core(
                    valid_config,
                    core,
                    StreamBackend::Hw(hw_driver),
                ))
            }
            Err(err) => {
                info!("Hardware audio backend unavailable ({err}), falling back to headless pump");
                core.hw_input_channels
                    .store(DEFAULT_STEREO_CHANNELS, Ordering::Relaxed);
                let recovered_ctx = context_holder.lock().take();
                let recovered_in_tx = input_tx_holder.lock().take();
                Self::finish_headless(valid_config, core, recovered_ctx, recovered_in_tx)
            }
        }
    }

    /// Explicitly creates a headless timed pump driver without touching audio hardware.
    #[must_use]
    pub fn new_headless(config: RealtimeAudioConfig) -> Self {
        let valid_config = config.validated();
        let parts = Self::init_parts(&valid_config);
        let (shutdown, thread_handle) =
            match spawn_headless_pump(valid_config.clone(), parts.context, parts.input_pcm_tx) {
                Ok((s, h)) => (s, Some(h)),
                Err(err) => {
                    error!("Failed to spawn headless audio pump thread: {err}");
                    (Arc::new(AtomicBool::new(true)), None)
                }
            };
        Self::from_core(
            valid_config,
            parts.core,
            StreamBackend::Headless {
                shutdown,
                thread_handle,
            },
        )
    }

    /// Creates a deterministic caller-stepped driver owning `AudioThreadContext` without threads or OS audio.
    #[must_use]
    pub fn new_manual(config: RealtimeAudioConfig) -> Self {
        let valid_config = config.validated();
        let parts = Self::init_parts(&valid_config);
        Self::from_core(
            valid_config,
            parts.core,
            StreamBackend::Manual {
                context: Box::new(parts.context),
                input_pcm_tx: parts.input_pcm_tx,
            },
        )
    }

    fn finish_headless(
        config: RealtimeAudioConfig,
        mut core: DriverCoreFields,
        mut recovered_ctx: Option<AudioThreadContext>,
        mut recovered_in_tx: Option<rtrb::Producer<f32>>,
    ) -> Result<Self, RealtimeAudioError> {
        let context = if let Some(existing_ctx) = recovered_ctx.take() {
            existing_ctx
        } else {
            let (new_prod, new_cons) = rtrb::RingBuffer::new(REALTIME_COMMAND_QUEUE_CAPACITY);
            let (new_live_tx, new_live_rx) = rtrb::RingBuffer::new(REALTIME_INPUT_RING_CAPACITY);
            core.producer = new_prod;
            core.live_input_tx = new_live_tx;
            let device_label = config
                .device_name
                .clone()
                .unwrap_or_else(|| String::from(HEADLESS_DEVICE_NAME));
            let mut fresh = AudioThreadContext::new(AudioThreadContextInit {
                command_rx: new_cons,
                live_input_rx: new_live_rx,
                telemetry: Arc::clone(&core.telemetry),
                gc: core.gc.clone(),
                sample_rate: f64::from(config.sample_rate),
                buffer_frames: config.buffer_size,
                channels: DEFAULT_STEREO_CHANNELS,
                initial_bpm: DEFAULT_INITIAL_BPM,
                default_synth_id: core.default_synth_id,
                output_device_label: device_label,
            });
            fresh.set_output_latency_frames(u64::from(config.buffer_size));
            core.snapshots = extract_snapshot_consumers(&mut fresh);
            fresh
        };
        let input_pcm_tx = if let Some(existing_tx) = recovered_in_tx.take() {
            existing_tx
        } else {
            let (new_in_tx, new_in_rx) = rtrb::RingBuffer::new(REALTIME_INPUT_RING_CAPACITY);
            core.input_pcm_rx = new_in_rx;
            new_in_tx
        };
        let (shutdown, handle) = spawn_headless_pump(config.clone(), context, input_pcm_tx)?;
        Ok(Self::from_core(
            config,
            core,
            StreamBackend::Headless {
                shutdown,
                thread_handle: Some(handle),
            },
        ))
    }

    /// Reconfigures and reopens the audio stream with updated settings while preserving transport state.
    ///
    /// # Errors
    /// Returns [`RealtimeAudioError`] if the reconfigured driver fails to initialize.
    pub fn reconfigure(
        &mut self,
        new_config: RealtimeAudioConfig,
    ) -> Result<(), RealtimeAudioError> {
        let bpm = self.bpm();
        let was_playing = self.is_playing();
        let beat = self.current_beat();
        let loop_enabled = self.telemetry.loop_enabled.load(Ordering::Relaxed);
        let old_sr = f64::from(self.sample_rate().max(1));
        let beats_per_sec = bpm / SECONDS_PER_MINUTE;
        let loop_start_beat = (self.telemetry.loop_start_sample.load(Ordering::Relaxed) as f64
            / old_sr)
            * beats_per_sec;
        let loop_end_beat = (self.telemetry.loop_end_sample.load(Ordering::Relaxed) as f64
            / old_sr)
            * beats_per_sec;

        let armed_tracks = self.input_capture.lock().armed_track_configs();
        let req_in_ch = self
            .hardware_input_channels()
            .min(usize::from(AudioInputChannel::MAX_CHANNEL)) as u16;
        self.shutdown();
        let new_driver = Self::new_with_input_channels(new_config, req_in_ch)?;
        {
            let mut mgr = new_driver.input_capture.lock();
            for cfg in armed_tracks {
                mgr.arm_track(&cfg.track_id, cfg.input_channel, cfg.monitor_mode);
            }
        }
        new_driver.set_bpm(bpm)?;
        new_driver.set_loop(loop_start_beat, loop_end_beat, loop_enabled)?;
        new_driver.seek_beat(beat)?;
        if was_playing {
            new_driver.play()?;
        }
        *self = new_driver;
        Ok(())
    }

    /// Steps one interleaved output block synchronously when constructed with [`Self::new_manual`].
    ///
    /// Returns `true` when executed on a manual driver and `false` on threaded/hardware drivers.
    pub fn process_manual_block(&mut self, output: &mut [f32]) -> bool {
        if let StreamBackend::Manual {
            context,
            input_pcm_tx,
        } = &mut self.backend
        {
            context.process_buffer(output);
            push_input_samples_lock_free(input_pcm_tx, &context.telemetry, output);
            true
        } else {
            false
        }
    }

    /// Steps one full-duplex block synchronously on a [`Self::new_manual`] driver with `hw_input`
    /// interleaved across `hw_input_channels` physical channels (`1..=64`).
    pub fn process_manual_duplex_block(
        &mut self,
        hw_input: &[f32],
        hw_input_channels: usize,
        output: &mut [f32],
    ) -> bool {
        self.set_hardware_input_channels(hw_input_channels);
        if let StreamBackend::Manual {
            context,
            input_pcm_tx,
        } = &mut self.backend
        {
            push_input_samples_lock_free(input_pcm_tx, &context.telemetry, hw_input);
            context.process_buffer_with_input(output, Some(hw_input));
            true
        } else {
            false
        }
    }

    /// Sets the active physical hardware input channel count (`1..=64`) used when demultiplexing
    /// the SPSC capture ring into armed tracks.
    pub fn set_hardware_input_channels(&self, channels: usize) {
        let clamped = channels.clamp(1, usize::from(AudioInputChannel::MAX_CHANNEL));
        self.hw_input_channels.store(clamped, Ordering::Relaxed);
    }

    /// Returns the active physical hardware input channel count (`1..=64`).
    #[must_use]
    pub fn hardware_input_channels(&self) -> usize {
        self.hw_input_channels
            .load(Ordering::Relaxed)
            .clamp(1, usize::from(AudioInputChannel::MAX_CHANNEL))
    }

    /// Pushes interleaved live hardware input samples into the lock-free full-duplex input ring
    /// consumed by `AudioInNode` / `HardwarePingNode` inside `AudioThreadState::process`.
    pub fn push_live_input_samples(&self, samples: &[f32]) -> usize {
        let mut tx = self.live_input_tx.lock();
        push_samples_into_ring_lock_free(&mut tx, &self.telemetry, samples)
    }

    #[must_use]
    pub const fn default_synth_node_id(&self) -> NodeId {
        self.default_synth_id
    }
    #[must_use]
    pub const fn config(&self) -> &RealtimeAudioConfig {
        &self.config
    }
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.config.sample_rate
    }
    #[must_use]
    pub const fn buffer_size(&self) -> u32 {
        self.config.buffer_size
    }
    #[must_use]
    pub const fn is_headless(&self) -> bool {
        matches!(
            self.backend,
            StreamBackend::Headless { .. } | StreamBackend::Manual { .. }
        )
    }
    #[must_use]
    pub fn is_cpal(&self) -> bool {
        matches!(&self.backend, StreamBackend::Hw(drv) if drv.backend_kind() == HwBackendKind::Cpal)
    }
    /// Returns the active concrete [`HwBackendKind`] backing this driver.
    #[must_use]
    pub fn active_backend(&self) -> HwBackendKind {
        match &self.backend {
            StreamBackend::Hw(drv) => drv.backend_kind(),
            StreamBackend::Headless { .. } | StreamBackend::Manual { .. } => {
                HwBackendKind::Headless
            }
        }
    }
    /// Returns the deterministic [`HwLatencyEstimate`] for this driver's active stream.
    #[must_use]
    pub fn latency_estimate(&self) -> HwLatencyEstimate {
        match &self.backend {
            StreamBackend::Hw(drv) => drv.latency_estimate(),
            StreamBackend::Headless { .. } | StreamBackend::Manual { .. } => {
                compute_hw_latency_estimate(
                    self.config.buffer_size,
                    DEFAULT_HW_NPERIODS,
                    self.config.duplex_mode,
                    0,
                    0,
                )
            }
        }
    }
    /// Returns cumulative xruns reported by the underlying hardware driver and command ring.
    #[must_use]
    pub fn xrun_count(&self) -> u64 {
        let hw_xruns = match &self.backend {
            StreamBackend::Hw(drv) => drv.xrun_count(),
            StreamBackend::Headless { .. } | StreamBackend::Manual { .. } => 0,
        };
        hw_xruns.saturating_add(self.underruns())
    }
    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.telemetry.underrun_counter.load(Ordering::Relaxed)
    }
    #[must_use]
    pub fn input_overruns(&self) -> u64 {
        self.telemetry.input_overruns.load(Ordering::Relaxed)
    }
    #[must_use]
    pub fn hw_sample_counter(&self) -> u64 {
        self.telemetry.hw_sample_counter.load(Ordering::Relaxed)
    }
    #[must_use]
    pub fn playhead_sample(&self) -> u64 {
        self.telemetry.playhead_sample.load(Ordering::Relaxed)
    }
    #[must_use]
    pub fn peak_db(&self) -> f32 {
        f32::from_bits(self.telemetry.peak_db_bits.load(Ordering::Relaxed))
    }
    #[must_use]
    pub fn rms_db(&self) -> f32 {
        f32::from_bits(self.telemetry.rms_db_bits.load(Ordering::Relaxed))
    }
    #[must_use]
    pub fn cpu_load(&self) -> f32 {
        f32::from_bits(self.telemetry.cpu_load_bits.load(Ordering::Relaxed))
    }
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.telemetry.is_playing.load(Ordering::Relaxed)
    }
    /// Returns `true` when playback was automatically paused by an audio route headphone unplug.
    #[must_use]
    pub fn is_paused_by_headphone_unplug(&self) -> bool {
        self.telemetry
            .route_paused_by_unplug
            .load(Ordering::Relaxed)
    }
    /// Returns the active [`AudioRouteTransportState`] observed on the audio thread.
    #[must_use]
    pub fn route_transport_state(&self) -> AudioRouteTransportState {
        if let StreamBackend::Manual { context, .. } = &self.backend {
            return context.route_transport_state();
        }
        if self.is_paused_by_headphone_unplug() {
            AudioRouteTransportState::PausedByHeadphoneUnplug
        } else if self.is_playing() {
            AudioRouteTransportState::Playing
        } else {
            AudioRouteTransportState::PausedByUser
        }
    }
    #[must_use]
    pub fn bpm(&self) -> f64 {
        f64::from_bits(self.telemetry.bpm_bits.load(Ordering::Relaxed))
    }

    #[must_use]
    pub fn current_beat(&self) -> f64 {
        let sample_rate = f64::from(self.sample_rate());
        if sample_rate > 0.0 {
            (self.playhead_sample() as f64 / sample_rate) * (self.bpm() / SECONDS_PER_MINUTE)
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn telemetry_snapshot(&self) -> RealtimeTelemetrySnapshot {
        self.gc.drain();
        self.drain_input_capture();
        RealtimeTelemetrySnapshot {
            underruns: self.underruns(),
            hw_samples: self.hw_sample_counter(),
            playhead_sample: self.playhead_sample(),
            peak_db: self.peak_db(),
            rms_db: self.rms_db(),
            cpu_load: self.cpu_load(),
            is_playing: self.is_playing(),
        }
    }

    /// Returns a shared handle to the lock-free triple-buffer meter snapshot consumer.
    #[must_use]
    pub fn meter_snapshot_consumer(&self) -> Arc<TripleBufferConsumer<MeterTelemetrySnapshot>> {
        Arc::clone(&self.meter_snapshot_consumer)
    }

    /// Returns a shared handle to the lock-free triple-buffer transport snapshot consumer.
    #[must_use]
    pub fn transport_snapshot_consumer(&self) -> Arc<TripleBufferConsumer<TransportSnapshot>> {
        Arc::clone(&self.transport_snapshot_consumer)
    }

    /// Returns a shared handle to the lock-free triple-buffer modulation snapshot consumer.
    #[must_use]
    pub fn modulation_snapshot_consumer(
        &self,
    ) -> Arc<TripleBufferConsumer<ModulationTelemetrySnapshot>> {
        Arc::clone(&self.modulation_snapshot_consumer)
    }

    /// Reads and clones the latest unread [`MeterTelemetrySnapshot`] without blocking.
    #[must_use]
    pub fn latest_meter_snapshot(&self) -> Option<MeterTelemetrySnapshot> {
        self.meter_snapshot_consumer.read_latest_clone()
    }

    /// Reads and clones the latest unread [`TransportSnapshot`] without blocking.
    #[must_use]
    pub fn latest_transport_snapshot(&self) -> Option<TransportSnapshot> {
        self.transport_snapshot_consumer.read_latest_clone()
    }

    /// Reads and clones the latest unread [`ModulationTelemetrySnapshot`] without blocking.
    #[must_use]
    pub fn latest_modulation_snapshot(&self) -> Option<ModulationTelemetrySnapshot> {
        self.modulation_snapshot_consumer.read_latest_clone()
    }

    /// Updates the reported output path latency in frames used to derive [`TransportSnapshot::audible_sample`].
    pub fn set_output_latency_frames(&self, frames: u64) {
        self.telemetry
            .output_latency_frames
            .store(frames, Ordering::Relaxed);
    }

    /// Returns the configured output path latency in frames.
    #[must_use]
    pub fn output_latency_frames(&self) -> u64 {
        self.telemetry.output_latency_frames.load(Ordering::Relaxed)
    }

    /// Sends a lock-free transport, route-change, or graph command to the audio thread.
    ///
    /// # Errors
    /// Returns [`RealtimeAudioError::CommandQueueFull`] if the lock-free ring buffer is full.
    pub fn send_command(&self, cmd: RealtimeAudioCommand) -> Result<(), RealtimeAudioError> {
        self.gc.drain();
        match self.command_tx.lock().push(cmd) {
            Ok(()) => Ok(()),
            Err(rtrb::PushError::Full(_)) => {
                self.telemetry
                    .underrun_counter
                    .fetch_add(1, Ordering::Relaxed);
                Err(RealtimeAudioError::CommandQueueFull)
            }
        }
    }

    /// # Errors
    /// Returns [`RealtimeAudioError::CommandQueueFull`] if the command queue is full.
    pub fn send_graph_command(&self, cmd: AudioCommand) -> Result<(), RealtimeAudioError> {
        self.send_command(RealtimeAudioCommand::GraphCommand(Box::new(cmd)))
    }
    /// Enqueues an OS audio route change event for click-free [`crate::engine::rt_os::AudioRouteManager`]
    /// fade-out / pause handling on the audio thread.
    ///
    /// # Errors
    /// Returns [`RealtimeAudioError::CommandQueueFull`] if the command queue is full.
    pub fn notify_audio_route_change(
        &self,
        event: RouteChangeEvent,
    ) -> Result<(), RealtimeAudioError> {
        self.send_command(RealtimeAudioCommand::NotifyAudioRouteChange(event))
    }
    /// # Errors
    /// Returns [`RealtimeAudioError::CommandQueueFull`] if the command queue is full.
    pub fn play(&self) -> Result<(), RealtimeAudioError> {
        self.send_command(RealtimeAudioCommand::Play)
    }
    /// # Errors
    /// Returns [`RealtimeAudioError::CommandQueueFull`] if the command queue is full.
    pub fn stop(&self) -> Result<(), RealtimeAudioError> {
        self.send_command(RealtimeAudioCommand::Stop)
    }
    /// # Errors
    /// Returns [`RealtimeAudioError::CommandQueueFull`] if the command queue is full.
    pub fn seek_beat(&self, beat: f64) -> Result<(), RealtimeAudioError> {
        self.send_command(RealtimeAudioCommand::SeekBeat(beat))
    }
    /// # Errors
    /// Returns [`RealtimeAudioError::CommandQueueFull`] if the command queue is full.
    pub fn set_loop(&self, start: f64, end: f64, enabled: bool) -> Result<(), RealtimeAudioError> {
        self.send_command(RealtimeAudioCommand::SetLoop {
            start,
            end,
            enabled,
        })
    }
    /// # Errors
    /// Returns [`RealtimeAudioError::CommandQueueFull`] if the command queue is full.
    pub fn set_bpm(&self, bpm: f64) -> Result<(), RealtimeAudioError> {
        if bpm > 0.0 {
            self.telemetry
                .bpm_bits
                .store(bpm.to_bits(), Ordering::Relaxed);
        }
        self.send_command(RealtimeAudioCommand::SetBpm(bpm))
    }

    #[must_use]
    pub fn input_capture(&self) -> &Mutex<InputCaptureManager> {
        &self.input_capture
    }

    /// Drains whole interleaved hardware frames from the lock-free SPSC ring into [`InputCaptureManager`].
    pub fn drain_input_capture(&self) -> usize {
        let mut rx = self.input_pcm_rx.lock();
        let hw_ch = self.hardware_input_channels();
        if rx.slots() < hw_ch {
            return 0;
        }
        let chunk_cap = (INPUT_DRAIN_CHUNK_SIZE / hw_ch) * hw_ch;
        let mut scratch = [0.0_f32; INPUT_DRAIN_CHUNK_SIZE];
        let mut total = 0;
        let mut mgr = self.input_capture.lock();
        loop {
            let avail = rx.slots();
            let aligned = (avail - (avail % hw_ch)).min(chunk_cap);
            if aligned == 0 {
                break;
            }
            let mut count = 0;
            while count < aligned
                && let Ok(sample) = rx.pop()
            {
                scratch[count] = sample;
                count += 1;
            }
            let whole = count - (count % hw_ch);
            if whole == 0 {
                break;
            }
            mgr.feed_hardware_interleaved_pcm(&scratch[..whole], hw_ch);
            total += whole;
        }
        total
    }

    pub fn arm_input_track(
        &self,
        track_id: &str,
        channel: AudioInputChannel,
        monitor: InputMonitorMode,
    ) {
        self.input_capture
            .lock()
            .arm_track(track_id, channel, monitor);
    }
    pub fn disarm_input_track(&self, track_id: &str) {
        self.input_capture.lock().disarm_track(track_id);
    }
    #[must_use]
    pub fn is_input_track_armed(&self, track_id: &str) -> bool {
        self.input_capture.lock().is_track_armed(track_id)
    }

    pub fn start_input_recording(&self, punch_in_beat: f64) {
        {
            let mut mgr = self.input_capture.lock();
            if !mgr.has_any_armed_track() {
                let fallback_ch = mgr
                    .track_input_channel(DEFAULT_INPUT_TRACK_ID)
                    .unwrap_or(AudioInputChannel::Stereo(1, 2));
                mgr.arm_track(DEFAULT_INPUT_TRACK_ID, fallback_ch, InputMonitorMode::Auto);
            }
            mgr.start_recording(punch_in_beat);
        }
        self.telemetry
            .is_recording_input
            .store(true, Ordering::Release);
    }

    pub fn feed_input_pcm(&self, track_id: &str, pcm: &[f32]) {
        self.input_capture.lock().feed_input_pcm(track_id, pcm);
    }
    /// Demultiplexes an interleaved `hw_channels` hardware block directly across all armed tracks.
    pub fn feed_hardware_input_pcm(&self, interleaved_hw: &[f32], hw_channels: usize) {
        self.input_capture
            .lock()
            .feed_hardware_interleaved_pcm(interleaved_hw, hw_channels);
    }
    pub fn stop_input_recording(&self, end_beat: f64, bpm: f64) -> Vec<RecordedTake> {
        self.telemetry
            .is_recording_input
            .store(false, Ordering::Release);
        self.drain_input_capture();
        self.input_capture.lock().stop_recording(end_beat, bpm)
    }

    pub fn shutdown(&mut self) {
        match &mut self.backend {
            StreamBackend::Hw(driver) => {
                driver.stop();
            }
            StreamBackend::Headless {
                shutdown,
                thread_handle,
            } => {
                shutdown.store(true, Ordering::Release);
                if let Some(handle) = thread_handle.take()
                    && let Err(err) = handle.join()
                {
                    warn!("Audio headless pump thread join error: {err:?}");
                }
            }
            StreamBackend::Manual { .. } => {}
        }
        self.gc.drain();
    }
}

impl Drop for RealtimeAudioDriver {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn spawn_headless_pump(
    config: RealtimeAudioConfig,
    mut context: AudioThreadContext,
    mut input_pcm_tx: rtrb::Producer<f32>,
) -> Result<(Arc<AtomicBool>, std::thread::JoinHandle<()>), RealtimeAudioError> {
    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_clone = Arc::clone(&shutdown);
    let handle = std::thread::Builder::new()
        .name(String::from(HEADLESS_PUMP_THREAD_NAME))
        .spawn(move || {
            let buffer_frames = config.buffer_size as usize;
            let mut buffer = vec![0.0_f32; buffer_frames * DEFAULT_STEREO_CHANNELS];
            let sample_rate = u64::from(config.sample_rate).max(1);
            let sleep_dur = std::time::Duration::from_nanos(
                (buffer_frames as u64 * NANOS_PER_SECOND) / sample_rate,
            );
            let mut next_deadline = std::time::Instant::now() + sleep_dur;
            while !shutdown_clone.load(Ordering::Relaxed) {
                context.process_buffer(&mut buffer);
                push_input_samples_lock_free(&mut input_pcm_tx, &context.telemetry, &buffer);
                let now = std::time::Instant::now();
                if next_deadline > now {
                    std::thread::sleep(next_deadline - now);
                    next_deadline += sleep_dur;
                } else {
                    context
                        .telemetry
                        .underrun_counter
                        .fetch_add(1, Ordering::Relaxed);
                    next_deadline = now + sleep_dur;
                }
            }
        })
        .map_err(|err| RealtimeAudioError::ThreadSpawnError(err.to_string()))?;
    Ok((shutdown, handle))
}
