//! Dedicated background worker thread hosting `StudioCore`.
//!
//! Processes incoming [`ClientEnvelope`] commands over a bounded lock-free
//! channel, mutates [`StudioCore`], and pushes resulting [`ServerEnvelope`]
//! events to a registered callback or Dart push port. Also generates 60 Hz
//! real-time telemetry frames without blocking or polling.

mod audio_prefs;
mod audio_sync;
pub(crate) mod calibration_tone;
mod commands_ext;
mod live_audition_and_stop;
pub(crate) mod missing_policy;
mod plan_sync;
mod sequence_playback;
mod transport_clock;

use std::{
    cell::RefCell,
    ffi::{CString, c_char},
    sync::Arc,
    thread::{Builder, JoinHandle},
    time::{Duration, Instant},
};

use audio_engine::{
    AudioDeviceInfo, RealtimeAudioConfig, RealtimeAudioDriver, realtime::list_audio_devices,
};
use crossbeam_channel::{Receiver, Sender, bounded, never, select, tick};
use parking_lot::RwLock;
use tona_studio_core::{
    StudioCore, extract_all_slices, extract_arrangement_slice, extract_collab_slice,
    extract_transport_slice, extract_workspace_slice,
};
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand, TransportCommand},
    ids::{Beat, ClientSeq, Db, Rev},
    intent::StudioIntent,
    server::{ActiveSourceSpanDto, ServerEnvelope, StateDelta, StudioSlice},
};
use tracing::{error, info, warn};

pub(crate) use self::audio_prefs::{
    resolve_preferred_input_index_for_track, sync_vst_preferences_from_state_json,
};
pub use self::{
    audio_prefs::discover_vst3_plugins_in_search_path,
    calibration_tone::{
        CALIBRATION_TEST_TONE_AMPLITUDE, CALIBRATION_TEST_TONE_HZ, CalibrationTestToneControl,
        CalibrationTestToneGenerator,
    },
    commands_ext::apply_native_quantized_launch,
};
use self::{
    audio_sync::{
        AudioPreferencesPayload, SCHEDULED_SEQUENCE, apply_discovered_hardware_audio,
        apply_live_intent_to_driver, dispatch_events_in_window, sync_compiled_graph_to_driver,
    },
    commands_ext::{
        handle_agent_chat_command, handle_bind_shortcut, handle_export_file,
        handle_update_preferences, try_translate_quantized_launch_event_envelope,
    },
    live_audition_and_stop::{
        ExtendedMeterFields, LiveAuditionRequest, NativeLiveAuditionAndMeters,
        extract_extended_meter_fields, handle_live_audition_request,
        retrigger_spanning_events_on_live_seek, silence_all_driver_voices_and_samplers,
        tick_live_audition_housekeeping, try_parse_live_audition_request,
    },
    transport_clock::{
        LOOP_BOUND_EPSILON_BEATS, MIN_NATIVE_LOOP_SPAN_BEATS, anchor_sequence_clock,
        step_incremental_playhead,
    },
};
use crate::{
    ffi::{record_push_buffer_allocated, tona_studio_native_free_string},
    persistence::{WorkerPersistence, collect_workspace_diagnostics},
};

/// Default capacity for bounded crossbeam command channel.
pub const DEFAULT_CHANNEL_CAPACITY: usize = 4096;

/// C-ABI callback signature for pushing serialized server envelope bytes.
///
/// Ownership of `data_ptr` (`CString::into_raw`) is transferred to the callback receiver,
/// which must free it via [`crate::ffi::tona_studio_native_free_string`] after decoding.
pub type EventCallback = extern "C" fn(data_ptr: *const u8, data_len: usize);

/// Target telemetry emission rate in Hz (`60 Hz`).
const TELEMETRY_RATE_HZ: u64 = 60;

/// Nanoseconds per second (`1_000_000_000`).
const NANOS_PER_SECOND: u64 = 1_000_000_000;

/// Standard client error rejection code (`400`).
pub(super) const REJECT_CODE_BAD_REQUEST: u32 = 400;

/// Worker thread name.
const WORKER_THREAD_NAME: &str = "tona-studio-worker";

/// Helper thread name for asynchronous hardware audio device enumeration.
const AUDIO_HW_INIT_THREAD_NAME: &str = "tonband-hw-init";

/// Empty JSON object literal.
const EMPTY_JSON_OBJECT: &str = "{}";

/// Initial capacity for the worker thread's reusable JSON serialization scratch buffer.
const SCRATCH_JSON_CAPACITY: usize = 4096;

thread_local! {
    /// Reusable worker-thread scratch buffer avoiding intermediate `Vec` growth allocations
    /// during `serde_json::to_writer` before allocating the exact-sized FFI transfer buffer.
    static SCRATCH_JSON_BUF: RefCell<Vec<u8>> = RefCell::new(Vec::with_capacity(SCRATCH_JSON_CAPACITY));
}

#[derive(Debug)]
enum WorkerMessage {
    Envelope(ClientEnvelope),
    LiveAudition(LiveAuditionRequest),
}

#[derive(Debug)]
struct ActiveWorkerControl {
    callback_slot: Arc<RwLock<Option<EventCallback>>>,
    shutdown_tx: Sender<()>,
}

fn active_worker_registry() -> &'static parking_lot::Mutex<Vec<std::sync::Weak<ActiveWorkerControl>>>
{
    static REGISTRY: std::sync::OnceLock<
        parking_lot::Mutex<Vec<std::sync::Weak<ActiveWorkerControl>>>,
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| parking_lot::Mutex::new(Vec::new()))
}

/// Synchronously clears push callbacks and signals background worker threads to stop cleanly.
///
/// Safe to invoke before host isolate teardown (such as Android `MainActivity.onDestroy()`).
/// Acquiring each `callback_slot` write lock guarantees no worker thread is inside or can enter a
/// Dart `NativeCallable` after this function returns.
pub fn quiesce_all_native_workers() {
    let live_controls: Vec<Arc<ActiveWorkerControl>> = {
        let mut guard = active_worker_registry().lock();
        guard.retain(|weak| weak.strong_count() > 0);
        guard.iter().filter_map(std::sync::Weak::upgrade).collect()
    };
    for ctrl in live_controls {
        *ctrl.callback_slot.write() = None;
        if let Err(err) = ctrl.shutdown_tx.try_send(()) {
            tracing::debug!(
                "Worker shutdown signal already queued or closed during quiesce: {err}"
            );
        }
    }
}

/// Handles background worker lifecycle and command submission.
#[derive(Debug)]
pub struct StudioWorkerHandle {
    sender: Sender<WorkerMessage>,
    shutdown_tx: Sender<()>,
    callback_slot: Arc<RwLock<Option<EventCallback>>>,
    calibration_control: Arc<CalibrationTestToneControl>,
    _active_control: Arc<ActiveWorkerControl>,
    thread_handle: Option<JoinHandle<()>>,
}

impl StudioWorkerHandle {
    /// Spawns a new background worker thread hosting a fresh [`StudioCore`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_core(StudioCore::new())
    }

    /// Spawns a new background worker thread hosting the given [`StudioCore`].
    #[must_use]
    pub fn with_core(core: StudioCore) -> Self {
        let (cmd_tx, cmd_rx) = bounded::<WorkerMessage>(DEFAULT_CHANNEL_CAPACITY);
        let (shutdown_tx, shutdown_rx) = bounded::<()>(1);
        let callback_slot = Arc::new(RwLock::new(None));
        let calibration_control = Arc::new(CalibrationTestToneControl::new());
        let active_control = Arc::new(ActiveWorkerControl {
            callback_slot: Arc::clone(&callback_slot),
            shutdown_tx: shutdown_tx.clone(),
        });
        {
            let mut guard = active_worker_registry().lock();
            guard.retain(|weak| weak.strong_count() > 0);
            guard.push(Arc::downgrade(&active_control));
        }

        let callback_slot_clone = Arc::clone(&callback_slot);
        let calibration_control_clone = Arc::clone(&calibration_control);

        let thread_handle =
            match Builder::new()
                .name(WORKER_THREAD_NAME.to_string())
                .spawn(move || {
                    worker_event_loop(
                        core,
                        cmd_rx,
                        shutdown_rx,
                        callback_slot_clone,
                        calibration_control_clone,
                    );
                }) {
                Ok(handle) => Some(handle),
                Err(err) => {
                    error!("Failed to spawn {WORKER_THREAD_NAME} thread: {err}");
                    None
                }
            };

        Self {
            sender: cmd_tx,
            shutdown_tx,
            callback_slot,
            calibration_control,
            _active_control: active_control,
            thread_handle,
        }
    }

    /// Returns the shared lock-free control block for the `440 Hz` `-18 dBFS` calibration tone.
    #[must_use]
    pub const fn calibration_control(&self) -> &Arc<CalibrationTestToneControl> {
        &self.calibration_control
    }

    /// Queries the host audio backend for available input and output devices.
    #[must_use]
    pub fn available_audio_devices(&self) -> Vec<AudioDeviceInfo> {
        list_audio_devices()
    }

    /// Registers or unregisters the C-ABI event callback.
    pub fn register_callback(&self, callback: Option<EventCallback>) {
        *self.callback_slot.write() = callback;
    }

    /// Enqueues a command non-blockingly. Returns `true` if enqueued immediately.
    #[must_use]
    pub fn post_envelope(&self, envelope: ClientEnvelope) -> bool {
        match self.sender.try_send(WorkerMessage::Envelope(envelope)) {
            Ok(()) => true,
            Err(err) => {
                warn!("Failed to enqueue ClientEnvelope on native studio worker: {err}");
                false
            }
        }
    }

    fn post_live_audition(&self, req: LiveAuditionRequest) -> bool {
        match self.sender.try_send(WorkerMessage::LiveAudition(req)) {
            Ok(()) => true,
            Err(err) => {
                warn!("Failed to enqueue LiveAuditionRequest on native studio worker: {err}");
                false
            }
        }
    }

    /// Parses and posts a UTF-8 command byte slice non-blockingly without `strlen` or
    /// redundant UTF-8 pre-validation passes.
    #[must_use]
    pub fn post_command_bytes(&self, json_bytes: &[u8]) -> bool {
        if let Some(live_req) = try_parse_live_audition_request(json_bytes) {
            return self.post_live_audition(live_req);
        }
        let envelope = match serde_json::from_slice::<ClientEnvelope>(json_bytes) {
            Ok(env) => env,
            Err(env_err) => match serde_json::from_slice::<StudioCommand>(json_bytes) {
                Ok(cmd) => ClientEnvelope::new(ClientSeq(0), Rev(0), cmd),
                Err(_cmd_err) => match serde_json::from_slice::<StudioIntent>(json_bytes) {
                    Ok(intent) => ClientEnvelope::new(
                        ClientSeq(0),
                        Rev(0),
                        StudioCommand::ApplyIntent(intent),
                    ),
                    Err(intent_err) => {
                        if let Some(translated) =
                            try_translate_quantized_launch_event_envelope(json_bytes)
                        {
                            translated
                        } else {
                            warn!(
                                "Failed to parse command JSON as ClientEnvelope ({env_err}) or StudioIntent ({intent_err})"
                            );
                            return false;
                        }
                    }
                },
            },
        };

        self.post_envelope(envelope)
    }

    /// Parses and posts a command string non-blockingly.
    #[must_use]
    pub fn post_command_str(&self, json_str: &str) -> bool {
        self.post_command_bytes(json_str.as_bytes())
    }

    /// Explicitly shuts down the worker thread and waits for it to exit.
    pub fn shutdown(&mut self) {
        match self.shutdown_tx.send(()) {
            Ok(()) => {}
            Err(err) => tracing::debug!("Worker shutdown channel closed: {err}"),
        }
        if let Some(handle) = self.thread_handle.take() {
            match handle.join() {
                Ok(()) => {}
                Err(err) => warn!("Worker thread join error: {err:?}"),
            }
        }
        *self.callback_slot.write() = None;
    }
}

impl Default for StudioWorkerHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for StudioWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The main event loop running on the dedicated background thread.
fn worker_event_loop(
    mut studio_core: StudioCore,
    cmd_rx: Receiver<WorkerMessage>,
    shutdown_rx: Receiver<()>,
    callback_slot: Arc<RwLock<Option<EventCallback>>>,
    calibration_control: Arc<CalibrationTestToneControl>,
) {
    info!("tona-studio-worker thread started");

    sync_vst_preferences_from_state_json(&mut studio_core);
    let mut persistence = WorkerPersistence::new();
    let mut live_state = NativeLiveAuditionAndMeters::default();
    let mut audio_driver = RealtimeAudioDriver::new_headless(RealtimeAudioConfig::default());
    if let Err(err) = audio_driver.set_bpm(studio_core.state().transport.bpm) {
        tracing::debug!("Failed to sync initial BPM with audio driver: {err}");
    }
    let (init_loop_start, init_loop_end) = studio_core.state().transport.loop_region;
    if let Err(err) = audio_driver.set_loop(
        init_loop_start.0,
        init_loop_end.0,
        studio_core.state().transport.loop_enabled,
    ) {
        tracing::debug!("Failed to sync initial loop region with audio driver: {err}");
    }
    sequence_playback::sync_metronome_to_driver(&studio_core, None, &audio_driver);
    sync_compiled_graph_to_driver(
        &studio_core,
        persistence.project_root(),
        &audio_driver,
        true,
        &calibration_control,
    );

    if studio_core.state().preferences_json.trim() == EMPTY_JSON_OBJECT
        || studio_core.state().preferences_json.trim().is_empty()
    {
        let initial_prefs = AudioPreferencesPayload {
            sample_rate: Some(audio_driver.sample_rate()),
            buffer_size: Some(audio_driver.buffer_size()),
            ..AudioPreferencesPayload::default()
        };
        match serde_json::to_string(&initial_prefs) {
            Ok(serialized) => {
                studio_core.state_mut().preferences_json = serialized;
            }
            Err(err) => {
                warn!("Failed to serialize initial audio preferences: {err}");
            }
        }
    }

    let (hw_tx, mut hw_rx) = bounded::<Vec<AudioDeviceInfo>>(1);
    if let Err(err) = Builder::new()
        .name(String::from(AUDIO_HW_INIT_THREAD_NAME))
        .spawn(move || {
            let discovered_devices = list_audio_devices();
            if let Err(send_err) = hw_tx.send(discovered_devices) {
                tracing::debug!("Worker exited before audio hw init finished: {send_err}");
            }
        })
    {
        warn!("Failed to spawn tonband-hw-init helper thread: {err}");
    }

    let tick_budget = Duration::from_nanos(NANOS_PER_SECOND / TELEMETRY_RATE_HZ);
    let ticker = tick(tick_budget);
    let mut last_tick = Instant::now();
    let mut monitoring_hw_liveness = false;
    let mut last_hw_samples: u64 = 0;
    let mut hw_stall_secs: f64 = 0.0;

    loop {
        select! {
            recv(cmd_rx) -> msg => {
                match msg {
                    Ok(worker_msg) => {
                        dispatch_worker_message(
                            &mut studio_core,
                            &mut persistence,
                            &mut live_state,
                            worker_msg,
                            &callback_slot,
                            &mut audio_driver,
                            &calibration_control,
                        );
                        // Drain any additional pending commands in sequential FIFO order
                        while let Ok(next_msg) = cmd_rx.try_recv() {
                            dispatch_worker_message(
                                &mut studio_core,
                                &mut persistence,
                                &mut live_state,
                                next_msg,
                                &callback_slot,
                                &mut audio_driver,
                                &calibration_control,
                            );
                        }
                    }
                    Err(err) => {
                        tracing::debug!("Native studio worker command channel closed: {err}");
                        break;
                    }
                }
            }
            recv(hw_rx) -> msg => {
                hw_rx = never();
                match msg {
                    Ok(discovered_devices) => {
                        monitoring_hw_liveness = apply_discovered_hardware_audio(
                            &mut studio_core,
                            persistence.project_root(),
                            &mut audio_driver,
                            discovered_devices,
                            &calibration_control,
                        );
                        last_hw_samples = audio_driver.hw_sample_counter();
                        hw_stall_secs = 0.0;
                    }
                    Err(err) => {
                        tracing::debug!("Audio hardware discovery channel closed without result: {err}");
                    }
                }
            }
            recv(ticker) -> _ => {
                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f64();
                last_tick = now;
                if monitoring_hw_liveness {
                    let cur_hw = audio_driver.hw_sample_counter();
                    if cur_hw == last_hw_samples {
                        hw_stall_secs += dt;
                        if hw_stall_secs >= audio_prefs::HW_CALLBACK_STALL_TIMEOUT_SECS {
                            audio_prefs::fallback_stalled_hw_to_headless(
                                &studio_core,
                                persistence.project_root(),
                                &mut audio_driver,
                                &calibration_control,
                            );
                            monitoring_hw_liveness = false;
                        }
                    } else {
                        last_hw_samples = cur_hw;
                        hw_stall_secs = 0.0;
                    }
                }
                if studio_core.state().transport.is_recording {
                    audio_driver.drain_input_capture();
                }
                tick_live_audition_housekeeping(
                    &studio_core,
                    &mut live_state,
                    &audio_driver,
                    &calibration_control,
                );
                emit_telemetry(&mut studio_core, &mut live_state, dt, &callback_slot, &audio_driver);
            }
            recv(shutdown_rx) -> _ => {
                break;
            }
        }
    }

    audio_driver.shutdown();
    plan_sync::shutdown_thread_plan_sync();
    info!("tona-studio-worker thread exiting cleanly");
}

/// Serializes `envelope` via the worker thread's reusable scratch buffer into a single
/// exact-sized [`CString`] allocation (`capacity == len + 1`, zero growth or shrink reallocations).
fn allocate_envelope_c_string(envelope: &ServerEnvelope) -> Option<(*mut c_char, usize)> {
    SCRATCH_JSON_BUF.with(|cell| {
        let mut scratch = cell.borrow_mut();
        scratch.clear();
        if let Err(err) = serde_json::to_writer(&mut *scratch, envelope) {
            error!("Failed to serialize ServerEnvelope: {err}");
            return None;
        }

        let len = scratch.len();
        let mut exact_buf = Vec::with_capacity(len + 1);
        exact_buf.extend_from_slice(&scratch);

        let Ok(c_string) = CString::new(exact_buf) else {
            error!("Serialized ServerEnvelope contained interior NUL byte");
            return None;
        };

        record_push_buffer_allocated();
        Some((c_string.into_raw(), len))
    })
}

/// Serializes and pushes a [`ServerEnvelope`] to the registered event callback,
/// transferring ownership of the heap-allocated [`CString`] to the receiver
/// (which frees it via [`crate::ffi::tona_studio_native_free_string`] or
/// [`crate::ffi::tona_studio_native_free_buffer`]).
pub(super) fn push_server_envelope(
    envelope: &ServerEnvelope,
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
) {
    if callback_slot.read().is_none() {
        return;
    }

    let Some((raw_ptr, len)) = allocate_envelope_c_string(envelope) else {
        return;
    };

    // Hold the read lock across the callback invocation so `register_callback(None)`
    // cannot return while a callback invocation is still in progress on the worker thread.
    let invoked = {
        let callback_guard = callback_slot.read();
        callback_guard.is_some_and(|callback| {
            callback(raw_ptr.cast::<u8>(), len);
            true
        })
    };
    if !invoked {
        // SAFETY: `raw_ptr` was just allocated by `allocate_envelope_c_string` and never dispatched.
        unsafe {
            tona_studio_native_free_string(raw_ptr);
        }
    }
}

/// Emits a 60 Hz [`ServerEnvelope::RealtimeTelemetry`] frame driven by hardware sample counter.
fn emit_telemetry(
    studio_core: &mut StudioCore,
    live_state: &mut NativeLiveAuditionAndMeters,
    dt: f64,
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
    audio_driver: &RealtimeAudioDriver,
) {
    let tick_start = Instant::now();
    let snapshot = audio_driver.telemetry_snapshot();

    let mut active_source_spans = Vec::new();
    if studio_core.state().transport.is_playing {
        let sample_rate = audio_driver.sample_rate();
        let bpm = studio_core.state().transport.bpm;
        let (loop_start, loop_end) = studio_core.state().transport.loop_region;
        let loop_enabled = studio_core.state().transport.loop_enabled;
        let current_beat = SCHEDULED_SEQUENCE.with(|cell| {
            let mut seq = cell.borrow_mut();
            let step = step_incremental_playhead(
                &mut seq,
                snapshot.playhead_sample,
                sample_rate,
                bpm,
                (loop_start.0, loop_end.0),
                loop_enabled,
            );
            if let Some((from_b, to_b)) = step.primary_window {
                dispatch_events_in_window(&mut seq, from_b, to_b, audio_driver);
            }
            if let Some((wrap_from, wrap_to)) = step.wrapped_window {
                dispatch_events_in_window(&mut seq, wrap_from, wrap_to, audio_driver);
            }
            if !seq.active_span_index.is_empty() {
                let query_beat =
                    if loop_enabled && seq.loop_length_beats >= MIN_NATIVE_LOOP_SPAN_BEATS {
                        step.current_beat
                            .max(0.0)
                            .rem_euclid(seq.loop_length_beats.max(MIN_NATIVE_LOOP_SPAN_BEATS))
                    } else {
                        step.current_beat.max(0.0)
                    };
                active_source_spans = seq
                    .active_span_index
                    .query_at_beat(query_beat)
                    .into_iter()
                    .filter_map(|sp| {
                        match (u32::try_from(sp.start_byte), u32::try_from(sp.end_byte)) {
                            (Ok(s), Ok(e)) => Some(ActiveSourceSpanDto::new(s, e, sp.until_beat)),
                            _ => None,
                        }
                    })
                    .collect();
            }
            step.current_beat
        });
        studio_core.state_mut().transport.playhead = Beat(current_beat);
    }

    if callback_slot.read().is_none() {
        return;
    }

    let ExtendedMeterFields {
        peak_l,
        peak_r,
        lufs,
        track_peaks,
    } = SCHEDULED_SEQUENCE
        .with(|cell| extract_extended_meter_fields(live_state, &cell.borrow(), audio_driver));

    let worker_elapsed_s = tick_start.elapsed().as_secs_f64();
    let budget_s = if dt > 0.0 {
        dt
    } else {
        1.0 / (TELEMETRY_RATE_HZ as f64)
    };
    let worker_load = (worker_elapsed_s / budget_s) as f32;
    let measured_cpu_load = snapshot.cpu_load.max(worker_load).clamp(0.0, 1.0);

    let telemetry = ServerEnvelope::RealtimeTelemetry {
        playhead_beat: studio_core.state().transport.playhead,
        bpm: studio_core.state().transport.bpm,
        is_playing: studio_core.state().transport.is_playing,
        cpu_load: measured_cpu_load,
        peak_db: Db(snapshot.peak_db),
        rms_db: Db(snapshot.rms_db),
        peak_l,
        peak_r,
        lufs,
        track_peaks,
        active_source_spans,
    };

    push_server_envelope(&telemetry, callback_slot);
}

fn dispatch_worker_message(
    studio_core: &mut StudioCore,
    persistence: &mut WorkerPersistence,
    live_state: &mut NativeLiveAuditionAndMeters,
    msg: WorkerMessage,
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
    audio_driver: &mut RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    match msg {
        WorkerMessage::Envelope(envelope) => {
            process_envelope(
                studio_core,
                persistence,
                live_state,
                &envelope,
                callback_slot,
                audio_driver,
                calibration_control,
            );
        }
        WorkerMessage::LiveAudition(req) => {
            if matches!(req, LiveAuditionRequest::PreviewInstrument { .. }) {
                plan_sync::with_thread_plan_sync(
                    plan_sync::NativePlanSync::mark_untracked_external_spawn,
                );
            }
            handle_live_audition_request(
                studio_core,
                persistence.project_root(),
                req,
                live_state,
                audio_driver,
                calibration_control,
            );
        }
    }
}

/// Dispatches a single [`ClientEnvelope`] against [`StudioCore`].
fn process_envelope(
    studio_core: &mut StudioCore,
    persistence: &mut WorkerPersistence,
    live_state: &mut NativeLiveAuditionAndMeters,
    envelope: &ClientEnvelope,
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
    audio_driver: &mut RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    static WORKER_CLOCK_ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    match &envelope.command {
        StudioCommand::ApplyIntent(intent) => {
            let now_ms = WORKER_CLOCK_ORIGIN
                .get_or_init(Instant::now)
                .elapsed()
                .as_millis();
            studio_core.set_gesture_clock_ms((now_ms.min(u128::from(u64::MAX)) as u64).max(1));
            let is_code_edit = matches!(intent, StudioIntent::EditCodeText { .. });
            let pre_state = studio_core.state().clone();
            match studio_core.apply_intent(intent.clone()) {
                Ok(mut delta) => {
                    if let StudioIntent::SetTempoBpm { bpm } = intent
                        && let Err(err) = audio_driver.set_bpm(*bpm)
                    {
                        warn!("Failed to sync SetTempoBpm with audio driver: {err}");
                    }
                    let post_state = studio_core.state().clone();
                    if (post_state.transport.bpm - pre_state.transport.bpm).abs() > f64::EPSILON
                        && let Err(err) = audio_driver.set_bpm(post_state.transport.bpm)
                    {
                        warn!("Failed to sync intent BPM with audio driver: {err}");
                    }
                    if (post_state.transport.loop_region != pre_state.transport.loop_region
                        || post_state.transport.loop_enabled != pre_state.transport.loop_enabled)
                        && let Err(err) = audio_driver.set_loop(
                            post_state.transport.loop_region.0.0,
                            post_state.transport.loop_region.1.0,
                            post_state.transport.loop_enabled,
                        )
                    {
                        warn!("Failed to sync intent loop region with audio driver: {err}");
                    }
                    if (post_state.transport.playhead.0 - pre_state.transport.playhead.0).abs()
                        > LOOP_BOUND_EPSILON_BEATS
                    {
                        let target = post_state.transport.playhead.0.max(0.0);
                        SCHEDULED_SEQUENCE.with(|cell| {
                            let mut seq = cell.borrow_mut();
                            silence_all_driver_voices_and_samplers(
                                &mut seq,
                                live_state,
                                audio_driver,
                            );
                        });
                        if let Err(err) = audio_driver.seek_beat(target) {
                            warn!("Failed to sync intent seek_beat with audio driver: {err}");
                        }
                        let sample_anchor = audio_driver.telemetry_snapshot().playhead_sample;
                        let last_disp = if target <= LOOP_BOUND_EPSILON_BEATS {
                            -LOOP_BOUND_EPSILON_BEATS
                        } else {
                            target
                        };
                        SCHEDULED_SEQUENCE.with(|cell| {
                            let mut seq = cell.borrow_mut();
                            anchor_sequence_clock(&mut seq, target, sample_anchor, last_disp);
                            if post_state.transport.is_playing {
                                retrigger_spanning_events_on_live_seek(
                                    &mut seq,
                                    target,
                                    audio_driver,
                                );
                            }
                        });
                    } else if !pre_state.transport.is_playing && post_state.transport.is_playing {
                        let start_beat = post_state.transport.playhead.0.max(0.0);
                        let sample_anchor = audio_driver.telemetry_snapshot().playhead_sample;
                        let last_disp = if start_beat <= LOOP_BOUND_EPSILON_BEATS {
                            -LOOP_BOUND_EPSILON_BEATS
                        } else {
                            start_beat
                        };
                        SCHEDULED_SEQUENCE.with(|cell| {
                            let mut seq = cell.borrow_mut();
                            anchor_sequence_clock(&mut seq, start_beat, sample_anchor, last_disp);
                        });
                    }
                    persistence.record_applied_intent(&pre_state, &post_state, intent);
                    let handled_live =
                        apply_live_intent_to_driver(&post_state, intent, audio_driver);
                    if pre_state.code_text != post_state.code_text && !handled_live {
                        sync_compiled_graph_to_driver(
                            studio_core,
                            persistence.project_root(),
                            audio_driver,
                            false,
                            calibration_control,
                        );
                    }
                    delta.last_applied_client_seq = Some(envelope.client_seq);
                    push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
                    if is_code_edit {
                        let diagnostics = ServerEnvelope::CompileDiagnostics {
                            rev: studio_core.state().revision,
                            diagnostics: collect_workspace_diagnostics(studio_core),
                        };
                        push_server_envelope(&diagnostics, callback_slot);
                    }
                }
                Err(reject) => {
                    let reject_env = ServerEnvelope::Reject {
                        client_seq: envelope.client_seq,
                        code: reject.code,
                        reason: reject.reason,
                    };
                    push_server_envelope(&reject_env, callback_slot);
                }
            }
        }
        StudioCommand::Undo => {
            if let Some(mut delta) = studio_core.undo() {
                persistence.record_undo_or_redo(studio_core, true);
                sync_restored_transport_and_graph(
                    studio_core,
                    persistence.project_root(),
                    audio_driver,
                    calibration_control,
                );
                delta.last_applied_client_seq = Some(envelope.client_seq);
                push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
            } else {
                let reject_env = ServerEnvelope::Reject {
                    client_seq: envelope.client_seq,
                    code: REJECT_CODE_BAD_REQUEST,
                    reason: String::from("Nothing to undo"),
                };
                push_server_envelope(&reject_env, callback_slot);
            }
        }
        StudioCommand::Redo => {
            if let Some(mut delta) = studio_core.redo() {
                persistence.record_undo_or_redo(studio_core, false);
                sync_restored_transport_and_graph(
                    studio_core,
                    persistence.project_root(),
                    audio_driver,
                    calibration_control,
                );
                delta.last_applied_client_seq = Some(envelope.client_seq);
                push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
            } else {
                let reject_env = ServerEnvelope::Reject {
                    client_seq: envelope.client_seq,
                    code: REJECT_CODE_BAD_REQUEST,
                    reason: String::from("Nothing to redo"),
                };
                push_server_envelope(&reject_env, callback_slot);
            }
        }
        StudioCommand::Transport(transport_cmd) => {
            handle_transport(
                studio_core,
                persistence,
                live_state,
                (envelope.client_seq, transport_cmd),
                callback_slot,
                audio_driver,
                calibration_control,
            );
        }
        StudioCommand::UpdatePreferences { preferences_json } => {
            handle_update_preferences(
                studio_core,
                persistence,
                envelope.client_seq,
                preferences_json,
                callback_slot,
                audio_driver,
                calibration_control,
            );
        }
        StudioCommand::BindShortcut {
            action,
            key_combination,
        } => {
            handle_bind_shortcut(
                studio_core,
                persistence,
                envelope.client_seq,
                action,
                key_combination,
                callback_slot,
            );
        }
        StudioCommand::SaveProject { path, .. } => {
            let status = persistence.save_project(studio_core, path.as_deref());
            push_server_envelope(&ServerEnvelope::SaveStatusChanged { status }, callback_slot);
        }
        StudioCommand::OpenProject { path } => {
            let status = persistence.open_project(studio_core, path);
            sync_restored_transport_and_graph(
                studio_core,
                persistence.project_root(),
                audio_driver,
                calibration_control,
            );
            studio_core.state_mut().bump_revision();
            let all_slices = extract_all_slices(studio_core.state());
            let delta = StateDelta::new_slices(
                studio_core.state().revision,
                Some(envelope.client_seq),
                all_slices,
            );
            push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
            push_server_envelope(&ServerEnvelope::SaveStatusChanged { status }, callback_slot);
        }
        StudioCommand::ExportFile {
            format,
            output_path,
            sample_rate,
        } => {
            handle_export_file(
                studio_core,
                persistence,
                envelope.client_seq,
                format,
                output_path,
                *sample_rate,
                callback_slot,
            );
        }
        StudioCommand::AgentChat(agent_cmd) => {
            handle_agent_chat_command(
                studio_core,
                persistence,
                envelope.client_seq,
                agent_cmd,
                callback_slot,
                audio_driver,
                calibration_control,
            );
        }
        StudioCommand::Collab(collab_cmd) => {
            let maybe_status = persistence.handle_collab(studio_core, collab_cmd);
            studio_core.state_mut().bump_revision();
            studio_core.state_mut().slice_versions.bump_collab();
            let slice = extract_collab_slice(studio_core.state());
            let delta = StateDelta::new_slices(
                studio_core.state().revision,
                Some(envelope.client_seq),
                vec![StudioSlice::Collab(slice)],
            );
            push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
            if let Some(status) = maybe_status {
                push_server_envelope(&ServerEnvelope::SaveStatusChanged { status }, callback_slot);
            }
        }
    }
}

/// Applies a transport command and pushes the resulting delta.
fn handle_transport(
    studio_core: &mut StudioCore,
    persistence: &mut WorkerPersistence,
    live_state: &mut NativeLiveAuditionAndMeters,
    (client_seq, cmd): (ClientSeq, &TransportCommand),
    callback_slot: &Arc<RwLock<Option<EventCallback>>>,
    audio_driver: &RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    match cmd {
        TransportCommand::Play => {
            studio_core.state_mut().transport.is_playing = true;
            live_state.paused_tail_until = None;
            let start_beat = studio_core.state().transport.playhead.0.max(0.0);
            let sample_anchor = audio_driver.telemetry_snapshot().playhead_sample;
            let init_disp = if start_beat <= LOOP_BOUND_EPSILON_BEATS {
                -LOOP_BOUND_EPSILON_BEATS
            } else {
                start_beat
            };
            SCHEDULED_SEQUENCE.with(|cell| {
                let mut seq = cell.borrow_mut();
                anchor_sequence_clock(&mut seq, start_beat, sample_anchor, init_disp);
            });
            sync_compiled_graph_to_driver(
                studio_core,
                persistence.project_root(),
                audio_driver,
                false,
                calibration_control,
            );
            if let Err(err) = audio_driver.play() {
                warn!("RealtimeAudioDriver play error: {err}");
            }
        }
        TransportCommand::Pause => {
            studio_core.state_mut().transport.is_playing = false;
            SCHEDULED_SEQUENCE.with(|cell| {
                let mut seq = cell.borrow_mut();
                seq.last_playhead_sample = None;
                silence_all_driver_voices_and_samplers(&mut seq, live_state, audio_driver);
            });
            if !calibration_control.is_enabled()
                && let Err(err) = audio_driver.stop()
            {
                warn!("RealtimeAudioDriver pause error: {err}");
            }
        }
        TransportCommand::Stop => {
            studio_core.state_mut().transport.is_playing = false;
            studio_core.state_mut().transport.playhead = Beat(0.0);
            SCHEDULED_SEQUENCE.with(|cell| {
                let mut seq = cell.borrow_mut();
                silence_all_driver_voices_and_samplers(&mut seq, live_state, audio_driver);
            });
            if let Err(err) = audio_driver.seek_beat(0.0) {
                warn!("RealtimeAudioDriver stop seek_beat(0.0) error: {err}");
            }
            let sample_anchor = audio_driver.telemetry_snapshot().playhead_sample;
            SCHEDULED_SEQUENCE.with(|cell| {
                let mut seq = cell.borrow_mut();
                anchor_sequence_clock(&mut seq, 0.0, sample_anchor, -LOOP_BOUND_EPSILON_BEATS);
            });
            if !calibration_control.is_enabled()
                && let Err(err) = audio_driver.stop()
            {
                warn!("RealtimeAudioDriver stop error: {err}");
            }
        }
        TransportCommand::TogglePlay => {
            let next_playing = !studio_core.state().transport.is_playing;
            studio_core.state_mut().transport.is_playing = next_playing;
            let res = if next_playing {
                live_state.paused_tail_until = None;
                let start_beat = studio_core.state().transport.playhead.0.max(0.0);
                let sample_anchor = audio_driver.telemetry_snapshot().playhead_sample;
                let init_disp = if start_beat <= LOOP_BOUND_EPSILON_BEATS {
                    -LOOP_BOUND_EPSILON_BEATS
                } else {
                    start_beat
                };
                SCHEDULED_SEQUENCE.with(|cell| {
                    let mut seq = cell.borrow_mut();
                    anchor_sequence_clock(&mut seq, start_beat, sample_anchor, init_disp);
                });
                sync_compiled_graph_to_driver(
                    studio_core,
                    persistence.project_root(),
                    audio_driver,
                    false,
                    calibration_control,
                );
                audio_driver.play()
            } else {
                SCHEDULED_SEQUENCE.with(|cell| {
                    let mut seq = cell.borrow_mut();
                    seq.last_playhead_sample = None;
                    silence_all_driver_voices_and_samplers(&mut seq, live_state, audio_driver);
                });
                if calibration_control.is_enabled() {
                    Ok(())
                } else {
                    audio_driver.stop()
                }
            };
            if let Err(err) = res {
                warn!("RealtimeAudioDriver toggle play error: {err}");
            }
        }
        TransportCommand::Seek { position } => {
            let target = position.0.max(0.0);
            let is_playing = studio_core.state().transport.is_playing;
            studio_core.state_mut().transport.playhead = Beat(target);
            SCHEDULED_SEQUENCE.with(|cell| {
                let mut seq = cell.borrow_mut();
                silence_all_driver_voices_and_samplers(&mut seq, live_state, audio_driver);
            });
            if let Err(err) = audio_driver.seek_beat(target) {
                warn!("RealtimeAudioDriver seek error: {err}");
            }
            let sample_anchor = audio_driver.telemetry_snapshot().playhead_sample;
            let init_disp = if target <= LOOP_BOUND_EPSILON_BEATS {
                -LOOP_BOUND_EPSILON_BEATS
            } else {
                target
            };
            SCHEDULED_SEQUENCE.with(|cell| {
                let mut seq = cell.borrow_mut();
                anchor_sequence_clock(&mut seq, target, sample_anchor, init_disp);
                if is_playing {
                    retrigger_spanning_events_on_live_seek(&mut seq, target, audio_driver);
                }
            });
        }
        TransportCommand::SetLoop {
            start,
            end,
            enabled,
        } => {
            studio_core.state_mut().transport.loop_region = (*start, *end);
            studio_core.state_mut().transport.loop_enabled = *enabled;
            if let Err(err) = audio_driver.set_loop(start.0, end.0, *enabled) {
                warn!("RealtimeAudioDriver set_loop error: {err}");
            }
        }
        TransportCommand::ToggleLoop => {
            let next_enabled = !studio_core.state().transport.loop_enabled;
            studio_core.state_mut().transport.loop_enabled = next_enabled;
            let (start, end) = studio_core.state().transport.loop_region;
            if let Err(err) = audio_driver.set_loop(start.0, end.0, next_enabled) {
                warn!("RealtimeAudioDriver toggle loop error: {err}");
            }
        }
        TransportCommand::SetBpm { bpm } => {
            studio_core.state_mut().transport.bpm = *bpm;
            if let Err(err) = audio_driver.set_bpm(*bpm) {
                warn!("RealtimeAudioDriver set_bpm error: {err}");
            }
        }
        TransportCommand::SetRecording { enabled } => {
            studio_core.state_mut().transport.is_recording = *enabled;
            if *enabled {
                audio_prefs::sync_recording_input_routes(studio_core, audio_driver);
                let punch_in_beat = studio_core.state().transport.playhead.0;
                audio_driver.start_input_recording(punch_in_beat);
            } else {
                let end_beat = studio_core.state().transport.playhead.0;
                let bpm = studio_core.state().transport.bpm;
                let takes = audio_driver.stop_input_recording(end_beat, bpm);
                info!("Stopped input recording; finalized {} take(s)", takes.len());
                if !takes.is_empty() {
                    persistence.commit_recorded_takes(studio_core, &takes, bpm);
                    sync_compiled_graph_to_driver(
                        studio_core,
                        persistence.project_root(),
                        audio_driver,
                        false,
                        calibration_control,
                    );
                }
            }
        }
    }

    studio_core.state_mut().bump_revision();
    studio_core.state_mut().slice_versions.bump_transport();
    let mut slices = vec![StudioSlice::Transport(extract_transport_slice(
        studio_core.state(),
    ))];
    if matches!(cmd, TransportCommand::SetRecording { enabled: false }) {
        studio_core.state_mut().slice_versions.bump_arrangement();
        studio_core.state_mut().slice_versions.bump_workspace();
        slices.push(StudioSlice::Arrangement(extract_arrangement_slice(
            studio_core.state(),
        )));
        slices.push(StudioSlice::Workspace(extract_workspace_slice(
            studio_core.state(),
        )));
    }
    let delta = StateDelta::new_slices(studio_core.state().revision, Some(client_seq), slices);
    push_server_envelope(&ServerEnvelope::StateDelta(delta), callback_slot);
}

fn sync_restored_transport_and_graph(
    studio_core: &StudioCore,
    project_root: Option<&std::path::Path>,
    audio_driver: &RealtimeAudioDriver,
    calibration_control: &Arc<CalibrationTestToneControl>,
) {
    sync_compiled_graph_to_driver(
        studio_core,
        project_root,
        audio_driver,
        false,
        calibration_control,
    );
    let bpm = studio_core.state().transport.bpm;
    if let Err(err) = audio_driver.set_bpm(bpm) {
        warn!("Failed to sync restored BPM with audio driver: {err}");
    }
    let (loop_start, loop_end) = studio_core.state().transport.loop_region;
    let loop_enabled = studio_core.state().transport.loop_enabled;
    if let Err(err) = audio_driver.set_loop(loop_start.0, loop_end.0, loop_enabled) {
        warn!("Failed to sync restored loop region with audio driver: {err}");
    }
}

#[cfg(test)]
mod tests;
