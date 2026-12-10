use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use audio_engine::engine::{AudioDiagnostics, AudioThreadState};
use bevy::prelude::*;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use instant::Instant;
#[cfg(not(target_arch = "wasm32"))]
use thread_priority::{ThreadPriority, set_current_thread_priority};

use super::{AudioBackend, PendingAudioEngine};

/// Environment variable to specify a file path for capturing master audio output to WAV.
pub const TONARACK_RECORD_AUDIO_ENV: &str = "TONARACK_RECORD_AUDIO_PATH";
/// Environment variable that forces the headless realtime audio pump instead of CPAL.
pub const TONARACK_NO_CPAL_ENV: &str = "TONARACK_NO_CPAL";

const MIN_DRAIN_SAMPLE_THRESHOLD: usize = 1024;
const DRAIN_POLL_SLEEP_MS: u64 = 1;
const RECORD_CHANNEL_CAPACITY: usize = 2048;
const RECORD_RECV_TIMEOUT_MS: u64 = 50;
const AUDIO_CAPTURE_WORKER_THREAD_NAME: &str = "AudioCaptureWorker";
#[cfg(not(target_arch = "wasm32"))]
const HEADLESS_AUDIO_PUMP_THREAD_NAME: &str = "HeadlessAudioPump";
const HEADLESS_PUMP_FRAMES: usize = 512;
const HEADLESS_PUMP_CHANNELS: u16 = 2;
const HEADLESS_PUMP_SAMPLE_RATE_HZ: u32 = 48_000;
const HEADLESS_PUMP_SAMPLE_RATE: f64 = 48_000.0;
const MICROS_PER_SECOND: f32 = 1_000_000.0;

static RECORD_BUDGET_ENABLED: AtomicBool = AtomicBool::new(false);
static RECORD_PHASE_ACTIVE: AtomicBool = AtomicBool::new(false);
static RECORD_SAMPLES_REMAINING: AtomicUsize = AtomicUsize::new(0);
#[cfg(not(target_arch = "wasm32"))]
static RT_PRIORITY_FAILED_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Enables frame-locked audio recording where samples are captured strictly when granted by video frames.
pub fn enable_frame_synced_audio_recording() {
    RECORD_SAMPLES_REMAINING.store(0, Ordering::SeqCst);
    RECORD_PHASE_ACTIVE.store(false, Ordering::SeqCst);
    RECORD_BUDGET_ENABLED.store(true, Ordering::SeqCst);
}

/// Grants `samples` (`frames * channels`) of audio capture budget for the current video frame.
pub fn allow_audio_recording_samples(samples: usize) {
    RECORD_PHASE_ACTIVE.store(true, Ordering::SeqCst);
    RECORD_SAMPLES_REMAINING.fetch_add(samples, Ordering::SeqCst);
}

/// Waits until the headless audio pump has consumed the granted sample budget (up to `max_wait`).
pub fn wait_for_recorded_samples_drain(max_wait: std::time::Duration) {
    let start = Instant::now();
    while RECORD_SAMPLES_REMAINING.load(Ordering::Relaxed) >= MIN_DRAIN_SAMPLE_THRESHOLD
        && start.elapsed() < max_wait
    {
        std::thread::sleep(std::time::Duration::from_millis(DRAIN_POLL_SLEEP_MS));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn should_pump_and_record_chunk(chunk_len: usize) -> (bool, bool) {
    if !RECORD_BUDGET_ENABLED.load(Ordering::Relaxed) {
        return (true, true);
    }
    if !RECORD_PHASE_ACTIVE.load(Ordering::Relaxed) {
        return (true, false);
    }
    let mut rem = RECORD_SAMPLES_REMAINING.load(Ordering::Relaxed);
    while rem >= chunk_len {
        match RECORD_SAMPLES_REMAINING.compare_exchange_weak(
            rem,
            rem - chunk_len,
            Ordering::SeqCst,
            Ordering::Relaxed,
        ) {
            Ok(_) => return (true, true),
            Err(actual) => rem = actual,
        }
    }
    (false, false)
}

#[derive(Clone, Debug)]
pub struct SessionAudioCapture {
    sender: crossbeam_channel::Sender<Vec<f32>>,
    pool_tx: crossbeam_channel::Sender<Vec<f32>>,
    pool_rx: crossbeam_channel::Receiver<Vec<f32>>,
    dropped_chunks: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl SessionAudioCapture {
    fn recycle_buffer(&self, mut buf: Vec<f32>) {
        buf.clear();
        if let Err(err) = self.pool_tx.try_send(buf) {
            // Track recycle saturation atomically on the RT path without logging or panicking.
            self.dropped_chunks.fetch_add(
                u64::from(err.is_full()),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
    }

    pub fn record(&self, chunk: &[f32]) {
        match self.pool_rx.try_recv() {
            Ok(mut buf) => {
                buf.clear();
                if buf.capacity() >= chunk.len() {
                    buf.extend_from_slice(chunk);
                    match self.sender.try_send(buf) {
                        Ok(()) => {}
                        Err(
                            crossbeam_channel::TrySendError::Full(returned)
                            | crossbeam_channel::TrySendError::Disconnected(returned),
                        ) => {
                            self.dropped_chunks
                                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            self.recycle_buffer(returned);
                        }
                    }
                } else {
                    self.dropped_chunks
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    self.recycle_buffer(buf);
                }
            }
            Err(
                crossbeam_channel::TryRecvError::Empty
                | crossbeam_channel::TryRecvError::Disconnected,
            ) => {
                self.dropped_chunks
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    #[must_use]
    pub fn dropped_chunks(&self) -> u64 {
        self.dropped_chunks
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn new_bounded_for_test(
        channel_cap: usize,
        chunk_samples_cap: usize,
    ) -> (Self, crossbeam_channel::Receiver<Vec<f32>>) {
        let (sender, receiver) = crossbeam_channel::bounded::<Vec<f32>>(channel_cap);
        let (pool_tx, pool_rx) = crossbeam_channel::bounded::<Vec<f32>>(channel_cap);
        for _ in 0..channel_cap {
            assert!(
                pool_tx
                    .try_send(Vec::with_capacity(chunk_samples_cap))
                    .is_ok()
            );
        }
        (
            Self {
                sender,
                pool_tx,
                pool_rx,
                dropped_chunks: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            },
            receiver,
        )
    }
}

pub struct SessionAudioRecorder {
    capture: SessionAudioCapture,
    shutdown_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    join_handle: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for SessionAudioRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionAudioRecorder")
            .field("capture", &self.capture)
            .field("shutdown_flag", &self.shutdown_flag)
            .field("has_join_handle", &self.join_handle.is_some())
            .finish()
    }
}

const RECORD_DC_BLOCK_R: f32 = 0.9995;
const RECORD_MASTER_CLIP_KNEE: f32 = 0.72;
const RECORD_MASTER_CLIP_CEILING: f32 = 0.84;
const RECORD_MASTER_CLIP_RANGE: f32 = RECORD_MASTER_CLIP_CEILING - RECORD_MASTER_CLIP_KNEE;

impl SessionAudioRecorder {
    pub fn try_create(path_str: &str, sample_rate: u32, channels: u16) -> Option<Self> {
        if channels == 0 {
            bevy::log::error!("Cannot create SessionAudioRecorder with 0 channels");
            return None;
        }
        let path = std::path::PathBuf::from(path_str);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            bevy::log::error!("Failed to create directory for audio capture {parent:?}: {e}");
            return None;
        }
        let file = match std::fs::File::create(&path) {
            Ok(f) => f,
            Err(e) => {
                bevy::log::error!("Failed to create audio recording file {path:?}: {e}");
                return None;
            }
        };

        let mut writer = match audio_engine::io::WavWriter::new(
            file,
            sample_rate,
            channels,
            audio_engine::io::DitherType::None,
            audio_engine::io::BitDepth::Float32,
        ) {
            Ok(w) => w,
            Err(e) => {
                bevy::log::error!("Failed to initialize WavWriter for {path:?}: {e:?}");
                return None;
            }
        };

        let (sender, receiver) = crossbeam_channel::bounded::<Vec<f32>>(RECORD_CHANNEL_CAPACITY);
        let (pool_tx, pool_rx) = crossbeam_channel::bounded::<Vec<f32>>(RECORD_CHANNEL_CAPACITY);
        let prealloc_len = MAX_CHUNK_FRAMES * (channels.max(2) as usize);
        for _ in 0..RECORD_CHANNEL_CAPACITY {
            if let Err(send_err) = pool_tx.try_send(Vec::with_capacity(prealloc_len)) {
                bevy::log::warn!("Audio capture prealloc pool_tx full: {send_err}");
            }
        }
        let dropped_chunks = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let capture = SessionAudioCapture {
            sender,
            pool_tx: pool_tx.clone(),
            pool_rx,
            dropped_chunks,
        };
        let capture_for_worker = capture.clone();
        let shutdown_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag_clone = shutdown_flag.clone();
        let path_for_log = path;

        let join_handle = match std::thread::Builder::new()
            .name(AUDIO_CAPTURE_WORKER_THREAD_NAME.into())
            .spawn(move || {
                let mut total_samples = 0usize;
                let ch_count = channels as usize;
                let mut dc_prev_x = vec![0.0f32; ch_count];
                let mut dc_prev_y = vec![0.0f32; ch_count];
                let mut write_chunk = |chunk: &mut Vec<f32>| -> Result<(), _> {
                    Self::apply_dc_block_and_soft_clip(
                        chunk,
                        ch_count,
                        &mut dc_prev_x,
                        &mut dc_prev_y,
                    );
                    total_samples += chunk.len();
                    writer.write_samples(chunk)
                };

                while !flag_clone.load(std::sync::atomic::Ordering::Relaxed) {
                    let timeout = std::time::Duration::from_millis(RECORD_RECV_TIMEOUT_MS);
                    match receiver.recv_timeout(timeout) {
                        Ok(mut chunk) => {
                            let res = write_chunk(&mut chunk);
                            chunk.clear();
                            if let Err(recycle_err) = pool_tx.try_send(chunk) {
                                bevy::log::debug!(
                                    "Audio capture buffer recycle skipped: {recycle_err}"
                                );
                            }
                            if let Err(e) = res {
                                bevy::log::error!(
                                    "Error writing audio chunk to {path_for_log:?}: {e:?}"
                                );
                                break;
                            }
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    }
                }
                while let Ok(mut chunk) = receiver.try_recv() {
                    if let Err(e) = write_chunk(&mut chunk) {
                        bevy::log::error!(
                            "Error writing trailing audio chunk to {path_for_log:?}: {e:?}"
                        );
                    }
                    chunk.clear();
                    if let Err(recycle_err) = pool_tx.try_send(chunk) {
                        bevy::log::debug!(
                            "Audio capture trailing buffer recycle skipped: {recycle_err}"
                        );
                    }
                }
                let dropped = capture_for_worker.dropped_chunks();
                if let Err(e) = writer.finalize() {
                    bevy::log::error!("Error finalizing audio recording {path_for_log:?}: {e:?}");
                } else {
                    bevy::log::info!(
                        "Audio capture complete: {total_samples} samples written to {path_for_log:?} (dropped_chunks={dropped})"
                    );
                }
            }) {
            Ok(handle) => handle,
            Err(e) => {
                bevy::log::error!("Failed to spawn AudioCaptureWorker thread: {e}");
                return None;
            }
        };

        Some(Self {
            capture,
            shutdown_flag,
            join_handle: Some(join_handle),
        })
    }

    fn apply_dc_block_and_soft_clip(
        chunk: &mut [f32],
        ch_count: usize,
        dc_prev_x: &mut [f32],
        dc_prev_y: &mut [f32],
    ) {
        if ch_count == 0 {
            return;
        }
        for frame in chunk.chunks_exact_mut(ch_count) {
            for (ch, sample) in frame.iter_mut().enumerate() {
                let x = *sample;
                let y = x - dc_prev_x[ch] + RECORD_DC_BLOCK_R * dc_prev_y[ch];
                dc_prev_x[ch] = x;
                dc_prev_y[ch] = y;
                let abs_y = y.abs();
                *sample = if abs_y > RECORD_MASTER_CLIP_KNEE {
                    let over = abs_y - RECORD_MASTER_CLIP_KNEE;
                    let limited = RECORD_MASTER_CLIP_KNEE
                        + RECORD_MASTER_CLIP_RANGE * (over / RECORD_MASTER_CLIP_RANGE).tanh();
                    if y >= 0.0 { limited } else { -limited }
                } else {
                    y
                };
            }
        }
    }

    #[must_use]
    pub fn from_env(sample_rate: u32, channels: u16) -> Option<Self> {
        let path = std::env::var_os(TONARACK_RECORD_AUDIO_ENV)?;
        Self::try_create(&path.to_string_lossy(), sample_rate, channels)
    }

    #[must_use]
    pub fn capture(&self) -> SessionAudioCapture {
        self.capture.clone()
    }

    #[must_use]
    pub fn dropped_chunks(&self) -> u64 {
        self.capture.dropped_chunks()
    }

    pub fn stop_and_wait(&mut self) {
        self.shutdown_flag
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(handle) = self.join_handle.take()
            && let Err(e) = handle.join()
        {
            bevy::log::error!("AudioCaptureWorker thread panicked during shutdown: {e:?}");
        }
        let dropped = self.capture.dropped_chunks();
        if dropped > 0 {
            bevy::log::warn!(
                "SessionAudioRecorder stopped with {dropped} dropped master audio chunks"
            );
        }
    }
}

/// Non-Send audio stream, worker, and session recorder handle.
pub struct AudioContextWrapper {
    stream: Option<cpal::Stream>,
    #[cfg(target_arch = "wasm32")]
    wasm_worklet: Option<super::wasm_worklet::WasmWorkletAudioHandle>,
    pump_shutdown: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(target_os = "android")]
    android_paused: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(target_os = "android")]
    is_suspended: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pump_handle: Option<std::thread::JoinHandle<()>>,
    recorder: Option<SessionAudioRecorder>,
}

impl AudioContextWrapper {
    const fn empty() -> Self {
        Self {
            stream: None,
            #[cfg(target_arch = "wasm32")]
            wasm_worklet: None,
            pump_shutdown: None,
            #[cfg(target_os = "android")]
            android_paused: None,
            #[cfg(target_os = "android")]
            is_suspended: false,
            #[cfg(not(target_arch = "wasm32"))]
            pump_handle: None,
            recorder: None,
        }
    }

    /// Pauses the hardware audio stream on mobile backgrounding and finalizes any active WAV capture.
    #[cfg(target_os = "android")]
    pub(crate) fn suspend_for_background(&mut self) {
        if self.is_suspended {
            return;
        }
        self.is_suspended = true;
        if let Some(ref paused) = self.android_paused {
            paused.store(true, Ordering::Release);
        }
        if let Some(ref stream) = self.stream
            && let Err(err) = stream.pause()
        {
            bevy::log::warn!("Failed pausing Android audio stream on suspend: {err}");
        }
        if let Some(mut rec) = self.recorder.take() {
            rec.stop_and_wait();
        }
    }

    /// Resumes the hardware audio stream when returning to the foreground on Android.
    #[cfg(target_os = "android")]
    pub(crate) fn resume_from_background(&mut self) {
        if !self.is_suspended {
            return;
        }
        self.is_suspended = false;
        if let Some(ref paused) = self.android_paused {
            paused.store(false, Ordering::Release);
        }
        if let Some(ref stream) = self.stream
            && let Err(err) = stream.play()
        {
            bevy::log::warn!("Failed resuming Android audio stream on foreground: {err}");
        }
    }
}

impl Drop for AudioContextWrapper {
    fn drop(&mut self) {
        if let Some(flag) = self.pump_shutdown.take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        #[cfg(target_arch = "wasm32")]
        drop(self.wasm_worklet.take());
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(handle) = self.pump_handle.take()
            && let Err(e) = handle.join()
        {
            bevy::log::error!("HeadlessAudioPump thread panicked during shutdown: {e:?}");
        }
        if let Some(mut rec) = self.recorder.take() {
            rec.stop_and_wait();
        }
        // Leak CPAL stream on shutdown to avoid ALSA-specific teardown panics from cpal bugs
        if let Some(stream) = self.stream.take() {
            std::mem::forget(stream);
        }
    }
}

/// Selects the best available CPAL audio host for the current platform.
fn select_audio_host() -> cpal::Host {
    #[cfg(all(target_os = "linux", feature = "jack"))]
    if cpal::available_hosts().contains(&cpal::HostId::Jack) {
        match cpal::host_from_id(cpal::HostId::Jack) {
            Ok(h) => {
                bevy::log::info!("Using JACK audio host");
                return h;
            }
            Err(err) => {
                bevy::log::debug!("JACK host reported available but failed to open: {err}");
            }
        }
    }
    cpal::default_host()
}

impl FromWorld for AudioContextWrapper {
    fn from_world(world: &mut World) -> Self {
        let Some(mut pending) = world.remove_non_send::<PendingAudioEngine>() else {
            bevy::log::error!("PendingAudioEngine missing when initializing AudioContextWrapper");
            return Self::empty();
        };
        let Some(state) = pending.inner.take() else {
            bevy::log::error!("PendingAudioEngine inner AudioThreadState already consumed");
            return Self::empty();
        };
        #[cfg(not(target_arch = "wasm32"))]
        let mut state = state;
        let rx = pending.rx;
        let diag_clone = world
            .get_resource::<AudioBackend>()
            .map_or_else(AudioDiagnostics::default, |b| b.diagnostics.clone());

        #[cfg(target_arch = "wasm32")]
        let (mut state, rx) = match super::wasm_worklet::try_start_wasm_worklet_audio(
            state,
            rx,
            diag_clone.clone(),
            None,
        ) {
            Ok((worklet_handle, hw_sr)) => {
                bevy::log::info!("AudioWorklet initialized at {hw_sr} Hz");
                return Self {
                    stream: None,
                    wasm_worklet: Some(worklet_handle),
                    pump_shutdown: None,
                    recorder: None,
                };
            }
            Err((returned_state, returned_rx, reason)) => {
                bevy::log::warn!(
                    "AudioWorklet unavailable ({reason}); falling back to CPAL WebAudio"
                );
                (returned_state, returned_rx)
            }
        };

        let Some((device, config)) = select_output_device() else {
            bevy::log::info!(
                "No hardware audio output device available; initializing headless realtime audio pump"
            );
            state.hot_swap_sample_rate_and_channels(
                HEADLESS_PUMP_SAMPLE_RATE as f32,
                HEADLESS_PUMP_CHANNELS as usize,
            );
            diag_clone
                .sample_rate_hz
                .store(HEADLESS_PUMP_SAMPLE_RATE_HZ, Ordering::Release);
            diag_clone
                .output_latency_frames
                .store(HEADLESS_PUMP_FRAMES as u32, Ordering::Release);
            state.set_output_latency_frames(HEADLESS_PUMP_FRAMES as u64);
            let shutdown_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let recorder = SessionAudioRecorder::from_env(
                HEADLESS_PUMP_SAMPLE_RATE_HZ,
                HEADLESS_PUMP_CHANNELS,
            );
            let audio_capture = recorder.as_ref().map(SessionAudioRecorder::capture);
            if let Some(mut backend) = world.get_resource_mut::<AudioBackend>() {
                backend.active_capture.clone_from(&audio_capture);
            }

            #[cfg(not(target_arch = "wasm32"))]
            let pump_handle = {
                let flag_clone = shutdown_flag.clone();
                let diag_inner = diag_clone;
                match std::thread::Builder::new()
                    .name(HEADLESS_AUDIO_PUMP_THREAD_NAME.into())
                    .spawn(move || {
                        let chunk_duration = std::time::Duration::from_secs_f64(
                            HEADLESS_PUMP_FRAMES as f64 / HEADLESS_PUMP_SAMPLE_RATE,
                        );
                        let mut buffer =
                            vec![0.0f32; HEADLESS_PUMP_FRAMES * HEADLESS_PUMP_CHANNELS as usize];
                        while !flag_clone.load(std::sync::atomic::Ordering::Relaxed) {
                            let (should_pump, should_rec) =
                                should_pump_and_record_chunk(buffer.len());
                            if !should_pump {
                                std::thread::sleep(std::time::Duration::from_millis(
                                    DRAIN_POLL_SLEEP_MS,
                                ));
                                continue;
                            }
                            let start = Instant::now();
                            buffer.fill(0.0);
                            state.process(&mut buffer, None, &rx);
                            diag_inner.record_graph_telemetry(state.last_graph_telemetry);
                            if should_rec && let Some(ref cap) = audio_capture {
                                cap.record(&buffer);
                            }
                            let elapsed = start.elapsed();
                            diag_inner.last_dsp_micros.store(
                                elapsed.as_micros() as u32,
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            if let Some(remaining) = chunk_duration.checked_sub(elapsed) {
                                std::thread::sleep(remaining);
                            }
                        }
                    }) {
                    Ok(handle) => Some(handle),
                    Err(e) => {
                        bevy::log::error!("Failed to spawn headless audio pump worker: {e}");
                        None
                    }
                }
            };
            #[cfg(target_arch = "wasm32")]
            bevy::log::warn!(
                "No hardware audio output device available on wasm32; waiting for user gesture or audio device"
            );
            return Self {
                stream: None,
                #[cfg(target_arch = "wasm32")]
                wasm_worklet: None,
                pump_shutdown: Some(shutdown_flag),
                #[cfg(target_os = "android")]
                android_paused: None,
                #[cfg(target_os = "android")]
                is_suspended: false,
                #[cfg(not(target_arch = "wasm32"))]
                pump_handle,
                recorder,
            };
        };
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        let config_stream: cpal::StreamConfig = config.into();
        #[cfg(target_os = "android")]
        let config_stream: cpal::StreamConfig = {
            let mut stream_cfg: cpal::StreamConfig = config.into();
            stream_cfg.buffer_size = cpal::BufferSize::Fixed(ANDROID_DSP_CHUNK_FRAMES as u32);
            stream_cfg
        };
        #[cfg(target_arch = "wasm32")]
        let config_stream: cpal::StreamConfig = {
            const WASM_TARGET_BUFFER_FRAMES: u32 = 4096;
            let mut stream_cfg: cpal::StreamConfig = config.into();
            stream_cfg.buffer_size = match config.buffer_size() {
                cpal::SupportedBufferSize::Range { min, max } => {
                    cpal::BufferSize::Fixed(WASM_TARGET_BUFFER_FRAMES.clamp(*min, *max))
                }
                _ => cpal::BufferSize::Fixed(WASM_TARGET_BUFFER_FRAMES),
            };
            stream_cfg
        };

        let hw_channels = (config_stream.channels as usize).max(1);
        let hw_sample_rate = config.sample_rate().max(8_000);
        state.hot_swap_sample_rate_and_channels(hw_sample_rate as f32, hw_channels);
        #[cfg(target_os = "android")]
        {
            state.parallel_enabled = false;
        }
        diag_clone
            .sample_rate_hz
            .store(hw_sample_rate, Ordering::Release);
        let recorder = SessionAudioRecorder::from_env(config.sample_rate(), config.channels());
        let audio_capture = recorder.as_ref().map(SessionAudioRecorder::capture);
        if let Some(mut backend) = world.get_resource_mut::<AudioBackend>() {
            backend.active_capture.clone_from(&audio_capture);
        }
        #[cfg(target_os = "android")]
        {
            let (stream, pump_shutdown, android_paused, pump_handle) =
                build_android_ring_output_stream(
                    device,
                    config_stream,
                    config,
                    state,
                    rx,
                    diag_clone,
                    audio_capture,
                );
            return Self {
                stream,
                pump_shutdown,
                android_paused,
                is_suspended: false,
                pump_handle,
                recorder,
            };
        }

        #[cfg(not(target_os = "android"))]
        {
            let stream = build_audio_output_stream(
                device,
                config_stream,
                config,
                state,
                rx,
                diag_clone,
                audio_capture,
            );
            Self {
                stream,
                #[cfg(target_arch = "wasm32")]
                wasm_worklet: None,
                pump_shutdown: None,
                #[cfg(not(target_arch = "wasm32"))]
                pump_handle: None,
                recorder,
            }
        }
    }
}

fn select_output_device() -> Option<(cpal::Device, cpal::SupportedStreamConfig)> {
    if std::env::var_os(TONARACK_NO_CPAL_ENV).is_some() {
        return None;
    }
    let host = select_audio_host();
    bevy::log::info!("Using audio host: {:?}", host.id());
    let Some(device) = host.default_output_device() else {
        bevy::log::warn!("No default output device available");
        return None;
    };
    match device.default_output_config() {
        Ok(c) => Some((device, c)),
        Err(e) => {
            bevy::log::warn!("Failed to get default output config: {e}");
            None
        }
    }
}

const MAX_CHUNK_FRAMES: usize = 1024;
#[cfg(not(target_os = "android"))]
const HIGH_LOAD_THRESHOLD_RATIO: u64 = 4;
#[cfg(not(target_os = "android"))]
const HIGH_LOAD_DIVISOR: u64 = 5;

#[cfg(target_os = "android")]
const ANDROID_DSP_THREAD_NAME: &str = "TonaAndroidDsp";
#[cfg(target_os = "android")]
const ANDROID_DSP_CHUNK_FRAMES: usize = 256;
#[cfg(target_os = "android")]
const ANDROID_RING_CAPACITY_FRAMES: usize = 32_768;
#[cfg(target_os = "android")]
const ANDROID_TARGET_LEAD_FRAMES: usize = 2048;
#[cfg(target_os = "android")]
const ANDROID_MAX_LEAD_FRAMES: usize = 16_384;
#[cfg(target_os = "android")]
const ANDROID_DSP_IDLE_PARK_MS: u64 = 1;

#[cfg(target_os = "android")]
type AndroidAudioStartResult = (
    Option<cpal::Stream>,
    Option<std::sync::Arc<AtomicBool>>,
    Option<std::sync::Arc<AtomicBool>>,
    Option<std::thread::JoinHandle<()>>,
);

/// Decouples Android DSP synthesis from AAudio callbacks using a lock-free `rtrb` SPSC ring.
///
/// Android's non-MMAP AAudio callbacks can experience variable burst sizes and big.LITTLE CFS
/// scheduling jitter; rendering fixed 256-frame DSP chunks on a dedicated producer thread with a
/// 2048-frame lookahead keeps hardware callbacks under ~3 microseconds with zero xruns.
#[cfg(target_os = "android")]
fn build_android_ring_output_stream(
    device: cpal::Device,
    config_stream: cpal::StreamConfig,
    config: cpal::SupportedStreamConfig,
    mut state: AudioThreadState,
    rx: audio_engine::queues::CommandQueue,
    diag_clone: AudioDiagnostics,
    capture: Option<SessionAudioCapture>,
) -> AndroidAudioStartResult {
    let channels = (config.channels() as usize).max(1);
    let ring_capacity_samples = ANDROID_RING_CAPACITY_FRAMES * channels;
    let initial_lead_samples = ANDROID_TARGET_LEAD_FRAMES * channels;
    let max_lead_samples = ANDROID_MAX_LEAD_FRAMES * channels;
    let chunk_samples = ANDROID_DSP_CHUNK_FRAMES * channels;
    let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(ring_capacity_samples);

    let shutdown = std::sync::Arc::new(AtomicBool::new(false));
    let paused = std::sync::Arc::new(AtomicBool::new(false));
    let underrun_count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let max_cb_frames = std::sync::Arc::new(AtomicUsize::new(ANDROID_DSP_CHUNK_FRAMES));
    let shutdown_worker = shutdown.clone();
    let paused_worker = paused.clone();
    let max_cb_worker = max_cb_frames.clone();
    let underrun_worker = underrun_count.clone();
    let diag_worker = diag_clone.clone();

    let mut scratch = vec![0.0f32; chunk_samples];
    // Pre-fill initial lookahead synchronously before AAudio begins pulling so startup has zero gaps.
    state.set_output_latency_frames(ANDROID_TARGET_LEAD_FRAMES as u64);
    diag_clone
        .output_latency_frames
        .store(ANDROID_TARGET_LEAD_FRAMES as u32, Ordering::Relaxed);
    while ring_capacity_samples.saturating_sub(producer.slots()) < initial_lead_samples
        && producer.slots() >= chunk_samples
    {
        scratch.fill(0.0);
        state.process(&mut scratch, None, &rx);
        match producer.write_chunk_uninit(chunk_samples) {
            Ok(chunk) => {
                chunk.fill_from_iter(scratch.iter().copied());
            }
            Err(err) => {
                bevy::log::debug!("Android ring prefill ended early: {err}");
                break;
            }
        }
    }

    let handle = match std::thread::Builder::new()
        .name(ANDROID_DSP_THREAD_NAME.into())
        .spawn(move || {
            if set_current_thread_priority(ThreadPriority::Max).is_err() {
                RT_PRIORITY_FAILED_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            let sample_rate = config.sample_rate().max(1) as f32;
            let chunk_budget_us =
                (ANDROID_DSP_CHUNK_FRAMES as f32 / sample_rate * MICROS_PER_SECOND) as u64;
            let mut render_buf = vec![0.0f32; chunk_samples];
            let mut logged_while_paused = false;
            while !shutdown_worker.load(Ordering::Acquire) {
                if paused_worker.load(Ordering::Acquire) {
                    if !logged_while_paused {
                        logged_while_paused = true;
                        bevy::log::info!(
                            "Android AAudio ring telemetry on pause: max_cb={}f underruns={}",
                            max_cb_worker.load(Ordering::Relaxed),
                            underrun_worker.load(Ordering::Relaxed)
                        );
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
                logged_while_paused = false;
                let observed_cb = max_cb_worker.load(Ordering::Relaxed);
                let target_lead_samples = ((observed_cb * 3 + ANDROID_DSP_CHUNK_FRAMES * 2)
                    * channels)
                    .clamp(initial_lead_samples, max_lead_samples);
                let buffered = ring_capacity_samples.saturating_sub(producer.slots());
                if buffered < target_lead_samples && producer.slots() >= chunk_samples {
                    let start = Instant::now();
                    render_buf.fill(0.0);
                    state.process(&mut render_buf, None, &rx);
                    diag_worker.record_graph_telemetry(state.last_graph_telemetry);
                    let elapsed_us = start.elapsed().as_micros() as u32;
                    diag_worker
                        .last_dsp_micros
                        .store(elapsed_us, Ordering::Relaxed);
                    if u64::from(elapsed_us) > chunk_budget_us {
                        diag_worker.high_load_count.fetch_add(1, Ordering::Relaxed);
                    }
                    match producer.write_chunk_uninit(chunk_samples) {
                        Ok(chunk) => {
                            chunk.fill_from_iter(render_buf.iter().copied());
                        }
                        Err(err) => {
                            bevy::log::trace!("Android ring full while pushing chunk: {err}");
                            std::thread::park_timeout(std::time::Duration::from_millis(
                                ANDROID_DSP_IDLE_PARK_MS,
                            ));
                        }
                    }
                } else {
                    std::thread::park_timeout(std::time::Duration::from_millis(
                        ANDROID_DSP_IDLE_PARK_MS,
                    ));
                }
            }
        }) {
        Ok(h) => Some(h),
        Err(err) => {
            bevy::log::error!("Failed spawning Android DSP producer thread: {err}");
            return (None, None, None, None);
        }
    };

    let worker_thread = handle.as_ref().map(|h| h.thread().clone());
    let underruns_cb = underrun_count.clone();
    let max_cb_callback = max_cb_frames;
    let max_capture_samples = MAX_CHUNK_FRAMES * channels;
    let mut android_dc_blocker =
        super::dc_blocker::OutputDcBlocker::new(channels, config.sample_rate().max(1) as f32);
    let mut underrun_active = false;

    let stream = match device.build_output_stream(
        config_stream,
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let needed = data.len();
            let cb_frames = needed / channels;
            max_cb_callback.fetch_max(cb_frames, Ordering::Relaxed);
            let avail = consumer.slots();
            let to_read = needed.min(avail);
            let mut valid_samples = 0usize;
            if to_read > 0 {
                match consumer.read_chunk(to_read) {
                    Ok(chunk) => {
                        let (s1, s2) = chunk.as_slices();
                        let s1_len = s1.len();
                        let s2_len = s2.len();
                        data[..s1_len].copy_from_slice(s1);
                        if s2_len > 0 {
                            data[s1_len..s1_len + s2_len].copy_from_slice(s2);
                        }
                        chunk.commit_all();
                        valid_samples = s1_len + s2_len;
                    }
                    Err(rtrb::chunks::ChunkError::TooFewSlots(_)) => {
                        data.fill(0.0);
                        underruns_cb.fetch_add(1, Ordering::Relaxed);
                        underrun_active = true;
                    }
                }
            }
            if valid_samples > 0 && underrun_active {
                super::dc_blocker::apply_raised_cosine_fade_in(
                    &mut data[..valid_samples],
                    channels,
                );
                underrun_active = false;
            }
            if valid_samples < needed {
                if valid_samples > 0 {
                    super::dc_blocker::apply_raised_cosine_fade_out(
                        &mut data[..valid_samples],
                        channels,
                    );
                }
                data[valid_samples..].fill(0.0);
                underruns_cb.fetch_add(1, Ordering::Relaxed);
                underrun_active = true;
            }
            android_dc_blocker.process_interleaved(data);
            if let Some(ref cap) = capture {
                for slice in data.chunks(max_capture_samples) {
                    cap.record(slice);
                }
            }
            if let Some(ref thread) = worker_thread {
                thread.unpark();
            }
        },
        move |err| {
            error!("CPAL Stream Error: {}", err);
        },
        None,
    ) {
        Ok(s) => s,
        Err(e) => {
            bevy::log::error!("Failed to build Android AAudio output stream: {e}");
            shutdown.store(true, Ordering::Release);
            if let Some(h) = handle {
                h.thread().unpark();
                if let Err(join_err) = h.join() {
                    bevy::log::error!("Android DSP thread join error: {join_err:?}");
                }
            }
            return (None, None, None, None);
        }
    };

    if let Err(e) = stream.play() {
        bevy::log::error!("Failed to start Android AAudio stream playback: {e}");
        shutdown.store(true, Ordering::Release);
        if let Some(h) = handle {
            h.thread().unpark();
            if let Err(join_err) = h.join() {
                bevy::log::error!("Android DSP thread join error: {join_err:?}");
            }
        }
        return (None, None, None, None);
    }

    bevy::log::info!(
        "Android lock-free AAudio ring active: sr={}Hz ch={} chunk={}f lead={}f",
        config.sample_rate(),
        channels,
        ANDROID_DSP_CHUNK_FRAMES,
        ANDROID_TARGET_LEAD_FRAMES
    );
    (Some(stream), Some(shutdown), Some(paused), handle)
}

#[cfg(not(target_os = "android"))]
fn render_cpal_f32_chunk(
    chunk: &mut [f32],
    dc_blocker: &mut super::dc_blocker::OutputDcBlocker,
    state: &mut AudioThreadState,
    rx: &audio_engine::queues::CommandQueue,
    diag_clone: &AudioDiagnostics,
    capture: Option<&SessionAudioCapture>,
) {
    chunk.fill(0.0);
    state.process(chunk, None, rx);
    diag_clone.record_graph_telemetry(state.last_graph_telemetry);
    dc_blocker.process_interleaved(chunk);
    if let Some(cap) = capture {
        cap.record(chunk);
    }
}

#[cfg(not(target_os = "android"))]
fn build_typed_output_stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config_stream: cpal::StreamConfig,
    config: cpal::SupportedStreamConfig,
    mut state: AudioThreadState,
    rx: audio_engine::queues::CommandQueue,
    diag_clone: AudioDiagnostics,
    capture: Option<SessionAudioCapture>,
) -> Result<cpal::Stream, String> {
    let priority_once = std::sync::Arc::new(std::sync::Once::new());
    let channels = (config.channels() as usize).max(1);
    let sample_rate = config.sample_rate().max(1) as f32;
    let mut dc_blocker = super::dc_blocker::OutputDcBlocker::new(channels, sample_rate);
    let mut f32_scratch = vec![0.0f32; MAX_CHUNK_FRAMES * channels];

    device
        .build_output_stream(
            config_stream,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                priority_once.call_once(|| {
                    #[cfg(not(target_arch = "wasm32"))]
                    if set_current_thread_priority(ThreadPriority::Max).is_err() {
                        RT_PRIORITY_FAILED_COUNT.fetch_add(1, Ordering::Relaxed);
                    }
                });

                let start = Instant::now();
                let callback_frames = (data.len() / channels) as u32;
                diag_clone
                    .output_latency_frames
                    .store(callback_frames, Ordering::Relaxed);
                state.set_output_latency_frames(u64::from(callback_frames));
                let mut offset = 0;
                while offset < data.len() {
                    let chunk_len = (data.len() - offset).min(MAX_CHUNK_FRAMES * channels);
                    let buf = &mut f32_scratch[..chunk_len];
                    render_cpal_f32_chunk(
                        buf,
                        &mut dc_blocker,
                        &mut state,
                        &rx,
                        &diag_clone,
                        capture.as_ref(),
                    );
                    for (dst, &src) in data[offset..offset + chunk_len].iter_mut().zip(buf.iter()) {
                        *dst = T::from_sample(src);
                    }
                    offset += chunk_len;
                }

                let micros = start.elapsed().as_micros() as u32;
                diag_clone
                    .last_dsp_micros
                    .store(micros, std::sync::atomic::Ordering::Relaxed);

                let budget_micros =
                    (data.len() as f32 / channels as f32 / sample_rate * MICROS_PER_SECOND) as u64;
                if u64::from(micros) > budget_micros * HIGH_LOAD_THRESHOLD_RATIO / HIGH_LOAD_DIVISOR
                {
                    diag_clone
                        .high_load_count
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            },
            move |err| {
                error!("CPAL Stream Error: {}", err);
            },
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "android"))]
fn build_audio_output_stream(
    device: cpal::Device,
    config_stream: cpal::StreamConfig,
    config: cpal::SupportedStreamConfig,
    state: AudioThreadState,
    rx: audio_engine::queues::CommandQueue,
    diag_clone: AudioDiagnostics,
    capture: Option<SessionAudioCapture>,
) -> Option<cpal::Stream> {
    let build_res = match config.sample_format() {
        cpal::SampleFormat::F32 => build_typed_output_stream::<f32>(
            &device,
            config_stream,
            config,
            state,
            rx,
            diag_clone,
            capture,
        ),
        cpal::SampleFormat::I16 => build_typed_output_stream::<i16>(
            &device,
            config_stream,
            config,
            state,
            rx,
            diag_clone,
            capture,
        ),
        cpal::SampleFormat::I32 => build_typed_output_stream::<i32>(
            &device,
            config_stream,
            config,
            state,
            rx,
            diag_clone,
            capture,
        ),
        cpal::SampleFormat::U16 => build_typed_output_stream::<u16>(
            &device,
            config_stream,
            config,
            state,
            rx,
            diag_clone,
            capture,
        ),
        other => {
            bevy::log::error!("Unsupported CPAL output sample format: {other:?}");
            return None;
        }
    };
    let stream = match build_res {
        Ok(s) => s,
        Err(e) => {
            bevy::log::error!("Failed to build CPAL output stream: {e}");
            return None;
        }
    };

    if let Err(e) = stream.play() {
        bevy::log::error!("Failed to start CPAL stream playback: {e}");
        return None;
    }

    Some(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_audio_capture_recycles_buffer_on_oversized_chunk_and_full_channel() {
        let (capture, rx) = SessionAudioCapture::new_bounded_for_test(1, 4);
        // Oversized chunk exceeds buffer capacity (4): must drop and recycle buffer back to pool.
        let oversized = [0.5_f32; 8];
        capture.record(&oversized);
        assert_eq!(capture.dropped_chunks(), 1);
        assert!(rx.try_recv().is_err(), "Oversized chunk must not be sent");

        // Pool must NOT have drained: a valid chunk of length 4 must still succeed.
        let valid = [0.25_f32; 4];
        capture.record(&valid);
        assert_eq!(capture.dropped_chunks(), 1);
        let captured = rx
            .try_recv()
            .expect("Recycled buffer must allow subsequent valid chunk");
        assert_eq!(captured, valid);

        // Zero-channel guard must not panic.
        let mut samples = [0.1_f32; 4];
        SessionAudioRecorder::apply_dc_block_and_soft_clip(&mut samples, 0, &mut [], &mut []);
        assert!(SessionAudioRecorder::try_create("/tmp/unused.wav", 48_000, 0).is_none());
    }
}
