//! Lock-free real-time audio callback context and telemetry state (`M1.1` / Wave 5A).
//!
//! Wires full-duplex hardware input, `AudioRouteManager` 64-sample declick transitions,
//! atomic telemetry, and off-thread garbage collection queues.

use alloc::{boxed::Box, string::String, sync::Arc, vec, vec::Vec};
use core::{
    mem::MaybeUninit,
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};

use crossbeam_queue::ArrayQueue;

use super::{
    DEFAULT_INITIAL_BPM, DEFAULT_METER_DENOMINATOR, DEFAULT_METER_NUMERATOR,
    DEFAULT_METRONOME_GAIN_DB, DEFAULT_STEREO_CHANNELS, DEFAULT_SYNTH_FREQ_HZ, DEFAULT_SYNTH_GAIN,
    MAX_BUFFER_SIZE_FRAMES, REALTIME_COMMAND_QUEUE_CAPACITY, RealtimeAudioCommand,
    SECONDS_PER_MINUTE,
};
use crate::{
    AudioCommand, AudioThreadState, MetronomeClickGenerator, NodeId, TripleBufferConsumer,
    data_model::arranger::{ArrangerState, AutomationCurve},
    dsp::{
        DelayLine,
        simd::convert::{deinterleave_stereo, interleave_stereo},
    },
    engine::{
        rt_os::{
            AudioRouteManager, AudioRouteTransportState, ROUTE_DECLICK_SAMPLES, RouteChangeEvent,
            ScopedAudioHotLoopGuard, promote_current_audio_thread_with_outcome,
        },
        state::DEFAULT_GC_QUEUE_CAPACITY,
        types::CommandReceiver,
    },
    graph::{CustomGraphMessage, GraphNode},
    logging::debug,
    modules::oscillator::OscillatorNode,
    plan_builder::{
        CompiledTopologyPlan, DEFAULT_DELAY_GC_QUEUE_CAPACITY, DEFAULT_PLAN_GC_QUEUE_CAPACITY,
    },
    telemetry::{
        MeterTelemetrySnapshot, ModulationTelemetrySnapshot, TELEMETRY_SILENCE_FLOOR_DB,
        TransportSnapshot, compute_buffer_budget_ns, compute_cpu_load_percent, linear_to_dbfs,
    },
};

struct PreDrainedReceiver;
impl CommandReceiver for PreDrainedReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

/// Lock-free garbage collection queues for reclaiming retired heap objects off the RT thread.
///
/// Reclaims retired `GraphNode`, `AudioCommand` box shells, `ArrangerState`,
/// `CustomGraphMessage`, `CompiledTopologyPlan`, `DelayLine`, and automation curves on the host.
#[derive(Debug, Clone)]
pub struct RealtimeGarbageCollector {
    pub node_gc: Arc<ArrayQueue<Box<dyn GraphNode>>>,
    pub custom_msg_gc: Arc<ArrayQueue<Arc<dyn CustomGraphMessage>>>,
    pub arranger_gc: Arc<ArrayQueue<Box<ArrangerState>>>,
    pub cmd_box_gc: Arc<ArrayQueue<Box<MaybeUninit<AudioCommand>>>>,
    pub plan_gc: Arc<ArrayQueue<Box<CompiledTopologyPlan>>>,
    pub delay_gc: Arc<ArrayQueue<DelayLine>>,
    pub automation_gc: Arc<ArrayQueue<Vec<AutomationCurve>>>,
}

impl RealtimeGarbageCollector {
    #[must_use]
    pub fn new() -> Self {
        Self {
            node_gc: Arc::new(ArrayQueue::new(DEFAULT_GC_QUEUE_CAPACITY)),
            custom_msg_gc: Arc::new(ArrayQueue::new(DEFAULT_GC_QUEUE_CAPACITY)),
            arranger_gc: Arc::new(ArrayQueue::new(DEFAULT_GC_QUEUE_CAPACITY)),
            cmd_box_gc: Arc::new(ArrayQueue::new(REALTIME_COMMAND_QUEUE_CAPACITY)),
            plan_gc: Arc::new(ArrayQueue::new(DEFAULT_PLAN_GC_QUEUE_CAPACITY)),
            delay_gc: Arc::new(ArrayQueue::new(DEFAULT_DELAY_GC_QUEUE_CAPACITY)),
            automation_gc: Arc::new(ArrayQueue::new(DEFAULT_GC_QUEUE_CAPACITY)),
        }
    }

    /// Reclaims all retired objects on the calling non-realtime thread.
    pub fn drain(&self) {
        while let Some(node) = self.node_gc.pop() {
            drop(node);
        }
        while let Some(msg) = self.custom_msg_gc.pop() {
            drop(msg);
        }
        while let Some(arr) = self.arranger_gc.pop() {
            drop(arr);
        }
        while let Some(cmd_box) = self.cmd_box_gc.pop() {
            drop(cmd_box);
        }
        while let Some(plan) = self.plan_gc.pop() {
            drop(plan);
        }
        while let Some(delay) = self.delay_gc.pop() {
            drop(delay);
        }
        while let Some(curves) = self.automation_gc.pop() {
            drop(curves);
        }
    }
}

#[derive(Debug)]
pub struct RealtimeTelemetryState {
    pub underrun_counter: AtomicU64,
    pub input_overruns: AtomicU64,
    pub hw_sample_counter: AtomicU64,
    pub playhead_sample: AtomicU64,
    pub output_latency_frames: AtomicU64,
    pub peak_db_bits: AtomicU32,
    pub rms_db_bits: AtomicU32,
    pub cpu_load_bits: AtomicU32,
    pub is_playing: AtomicBool,
    pub is_recording_input: AtomicBool,
    pub route_paused_by_unplug: AtomicBool,
    pub bpm_bits: AtomicU64,
    pub loop_enabled: AtomicBool,
    pub loop_start_sample: AtomicU64,
    pub loop_end_sample: AtomicU64,
}

impl RealtimeTelemetryState {
    #[must_use]
    pub const fn new(initial_bpm: f64) -> Self {
        Self {
            underrun_counter: AtomicU64::new(0),
            input_overruns: AtomicU64::new(0),
            hw_sample_counter: AtomicU64::new(0),
            playhead_sample: AtomicU64::new(0),
            output_latency_frames: AtomicU64::new(0),
            peak_db_bits: AtomicU32::new(TELEMETRY_SILENCE_FLOOR_DB.to_bits()),
            rms_db_bits: AtomicU32::new(TELEMETRY_SILENCE_FLOOR_DB.to_bits()),
            cpu_load_bits: AtomicU32::new(0.0_f32.to_bits()),
            is_playing: AtomicBool::new(false),
            is_recording_input: AtomicBool::new(false),
            route_paused_by_unplug: AtomicBool::new(false),
            bpm_bits: AtomicU64::new(initial_bpm.to_bits()),
            loop_enabled: AtomicBool::new(false),
            loop_start_sample: AtomicU64::new(0),
            loop_end_sample: AtomicU64::new(0),
        }
    }
}

#[inline]
pub fn push_samples_into_ring_lock_free(
    producer: &mut rtrb::Producer<f32>,
    telemetry: &RealtimeTelemetryState,
    samples: &[f32],
) -> usize {
    if samples.is_empty() {
        return 0;
    }
    let to_write = samples.len().min(producer.slots());
    let dropped = samples.len() - to_write;
    if dropped > 0 {
        telemetry
            .input_overruns
            .fetch_add(dropped as u64, Ordering::Relaxed);
    }
    if to_write > 0
        && let Ok(mut chunk) = producer.write_chunk(to_write)
    {
        let (first, second) = chunk.as_mut_slices();
        let first_len = first.len();
        if first_len >= to_write {
            first[..to_write].copy_from_slice(&samples[..to_write]);
        } else {
            first.copy_from_slice(&samples[..first_len]);
            second[..to_write - first_len].copy_from_slice(&samples[first_len..to_write]);
        }
        chunk.commit_all();
        return to_write;
    }
    0
}

#[inline]
pub fn push_input_samples_lock_free(
    producer: &mut rtrb::Producer<f32>,
    telemetry: &RealtimeTelemetryState,
    samples: &[f32],
) {
    if !telemetry.is_recording_input.load(Ordering::Relaxed) || samples.is_empty() {
        return;
    }
    let _written = push_samples_into_ring_lock_free(producer, telemetry, samples);
}

fn deinterleave_prefix(
    interleaved: &[f32],
    frames: usize,
    channels: usize,
    left: &mut [f32],
    right: &mut [f32],
) -> usize {
    let ramp_frames = frames.min(left.len()).min(right.len());
    if ramp_frames == 0 || channels == 0 {
        return 0;
    }
    if channels == DEFAULT_STEREO_CHANNELS {
        deinterleave_stereo(
            &interleaved[..ramp_frames * DEFAULT_STEREO_CHANNELS],
            &mut left[..ramp_frames],
            &mut right[..ramp_frames],
        );
    } else if channels == 1 {
        left[..ramp_frames].copy_from_slice(&interleaved[..ramp_frames]);
        right[..ramp_frames].copy_from_slice(&interleaved[..ramp_frames]);
    } else {
        for f in 0..ramp_frames {
            let base = f * channels;
            left[f] = interleaved[base];
            right[f] = interleaved[base + 1];
        }
    }
    ramp_frames
}

fn reinterleave_prefix(
    left: &[f32],
    right: &[f32],
    ramp_frames: usize,
    channels: usize,
    interleaved: &mut [f32],
    zero_tail: bool,
) {
    if ramp_frames == 0 || channels == 0 {
        return;
    }
    if channels == DEFAULT_STEREO_CHANNELS {
        interleave_stereo(
            &left[..ramp_frames],
            &right[..ramp_frames],
            &mut interleaved[..ramp_frames * DEFAULT_STEREO_CHANNELS],
        );
    } else if channels == 1 {
        interleaved[..ramp_frames].copy_from_slice(&left[..ramp_frames]);
    } else {
        let denom = 2.0 * (ROUTE_DECLICK_SAMPLES as f32);
        for f in 0..ramp_frames {
            let base = f * channels;
            interleaved[base] = left[f];
            interleaved[base + 1] = right[f];
            if zero_tail {
                let gain = if f < ROUTE_DECLICK_SAMPLES {
                    let c = libm::cosf((core::f32::consts::PI * (f as f32)) / denom);
                    c * c
                } else {
                    0.0
                };
                for ch in 2..channels {
                    interleaved[base + ch] *= gain;
                }
            }
        }
    }
    if zero_tail {
        let tail_start = ramp_frames * channels;
        if tail_start < interleaved.len() {
            interleaved[tail_start..].fill(0.0);
        }
    }
}

pub struct AudioThreadContext {
    command_rx: rtrb::Consumer<RealtimeAudioCommand>,
    live_input_rx: rtrb::Consumer<f32>,
    pub telemetry: Arc<RealtimeTelemetryState>,
    gc: RealtimeGarbageCollector,
    engine_state: AudioThreadState,
    default_synth_id: NodeId,
    fallback_synth_node: Option<Box<dyn GraphNode>>,
    metronome: MetronomeClickGenerator,
    route_manager: AudioRouteManager,
    pending_route_event: Option<RouteChangeEvent>,
    pending_route_fade_in: bool,
    rt_promoted: AtomicBool,
    click_scratch: Vec<f32>,
    stereo_scratch: Vec<f32>,
    live_input_scratch: Vec<f32>,
    route_fade_l: Vec<f32>,
    route_fade_r: Vec<f32>,
    sample_rate: f64,
    channels: usize,
    is_playing: bool,
    bpm: f64,
    playhead_sample: u64,
    loop_enabled: bool,
    loop_start_sample: u64,
    loop_end_sample: u64,
}

pub struct AudioThreadContextInit {
    pub command_rx: rtrb::Consumer<RealtimeAudioCommand>,
    pub live_input_rx: rtrb::Consumer<f32>,
    pub telemetry: Arc<RealtimeTelemetryState>,
    pub gc: RealtimeGarbageCollector,
    pub sample_rate: f64,
    pub buffer_frames: u32,
    pub channels: usize,
    pub initial_bpm: f64,
    pub default_synth_id: NodeId,
    pub output_device_label: String,
}

impl AudioThreadContext {
    pub fn new(init: AudioThreadContextInit) -> Self {
        let AudioThreadContextInit {
            command_rx,
            live_input_rx,
            telemetry,
            gc,
            sample_rate,
            buffer_frames,
            channels,
            initial_bpm,
            default_synth_id,
            output_device_label,
        } = init;
        let valid_channels = channels.max(DEFAULT_STEREO_CHANNELS);
        let mut engine_state = AudioThreadState::new(valid_channels, sample_rate);
        engine_state.parallel_enabled = false;
        engine_state.realtime_safety_checks = false;
        engine_state.node_gc_queue = Some(Arc::clone(&gc.node_gc));
        engine_state.custom_msg_gc_queue = Some(Arc::clone(&gc.custom_msg_gc));
        engine_state.arranger_gc_queue = Some(Arc::clone(&gc.arranger_gc));
        engine_state.plan_gc_queue = Some(Arc::clone(&gc.plan_gc));
        engine_state.delay_gc_queue = Some(Arc::clone(&gc.delay_gc));
        engine_state.automation_gc_queue = Some(Arc::clone(&gc.automation_gc));
        engine_state
            .set_output_latency_frames(telemetry.output_latency_frames.load(Ordering::Relaxed));

        engine_state.handle_command(AudioCommand::SetTransportTempo(initial_bpm as f32));
        engine_state.ensure_allocations(MAX_BUFFER_SIZE_FRAMES as usize, true);

        let mut osc = OscillatorNode::default();
        osc.freq = DEFAULT_SYNTH_FREQ_HZ;
        let fallback_synth_node: Option<Box<dyn GraphNode>> = Some(Box::new(osc));

        let metronome = MetronomeClickGenerator::with_config(
            sample_rate as f32,
            initial_bpm,
            DEFAULT_METER_NUMERATOR,
            DEFAULT_METER_DENOMINATOR,
            DEFAULT_METRONOME_GAIN_DB,
            true,
            0,
        );
        let route_manager = AudioRouteManager::new(
            output_device_label,
            sample_rate as u32,
            buffer_frames,
            valid_channels,
        );
        let max_frames = (MAX_BUFFER_SIZE_FRAMES as usize).max(buffer_frames as usize);
        Self {
            command_rx,
            live_input_rx,
            telemetry,
            gc,
            engine_state,
            default_synth_id,
            fallback_synth_node,
            metronome,
            route_manager,
            pending_route_event: None,
            pending_route_fade_in: false,
            rt_promoted: AtomicBool::new(false),
            click_scratch: vec![0.0_f32; max_frames],
            stereo_scratch: vec![0.0_f32; max_frames * valid_channels],
            live_input_scratch: vec![0.0_f32; max_frames * valid_channels],
            route_fade_l: vec![0.0_f32; max_frames],
            route_fade_r: vec![0.0_f32; max_frames],
            sample_rate,
            channels,
            is_playing: false,
            bpm: initial_bpm,
            playhead_sample: 0,
            loop_enabled: false,
            loop_start_sample: 0,
            loop_end_sample: 0,
        }
    }

    /// Takes the lock-free triple-buffer meter snapshot consumer from the underlying engine state.
    #[must_use]
    pub fn take_meter_snapshot_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<MeterTelemetrySnapshot>> {
        self.engine_state.take_meter_snapshot_consumer()
    }

    /// Takes the lock-free triple-buffer transport snapshot consumer from the underlying engine state.
    #[must_use]
    pub fn take_transport_snapshot_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<TransportSnapshot>> {
        self.engine_state.take_transport_snapshot_consumer()
    }

    /// Takes the lock-free triple-buffer modulation snapshot consumer from the underlying engine state.
    #[must_use]
    pub fn take_modulation_snapshot_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<ModulationTelemetrySnapshot>> {
        self.engine_state.take_modulation_snapshot_consumer()
    }

    /// Updates the output latency in frames used for audible playhead computation.
    pub fn set_output_latency_frames(&mut self, frames: u64) {
        self.telemetry
            .output_latency_frames
            .store(frames, Ordering::Relaxed);
        self.engine_state.set_output_latency_frames(frames);
    }

    /// Returns the active [`AudioRouteManager`] transport state.
    #[must_use]
    pub const fn route_transport_state(&self) -> AudioRouteTransportState {
        self.route_manager.transport_state
    }

    #[inline]
    fn beat_to_sample(&self, beat: f64) -> u64 {
        let bpm = if self.bpm > 0.0 {
            self.bpm
        } else {
            DEFAULT_INITIAL_BPM
        };
        ((beat.max(0.0) / (bpm / SECONDS_PER_MINUTE)) * self.sample_rate) as u64
    }

    fn promote_audio_thread_once(&self) {
        if !self.rt_promoted.swap(true, Ordering::AcqRel) {
            let outcome = promote_current_audio_thread_with_outcome(&self.route_manager.rt_config);
            if let Some(diag) = outcome.diagnostic {
                debug!("RealtimeAudioDriver thread RT promotion note: {diag}");
            }
        }
    }

    pub fn process_buffer(&mut self, output: &mut [f32]) {
        self.process_buffer_with_input(output, None);
    }

    pub fn process_buffer_with_input(&mut self, output: &mut [f32], direct_input: Option<&[f32]>) {
        self.promote_audio_thread_once();
        let _denormal_guard = ScopedAudioHotLoopGuard::new();

        let start_instant = std::time::Instant::now();
        self.drain_commands();
        self.engine_state.set_output_latency_frames(
            self.telemetry.output_latency_frames.load(Ordering::Relaxed),
        );

        let channels = self.channels.max(1);
        let frames = output.len() / channels;
        self.telemetry
            .hw_sample_counter
            .fetch_add(frames as u64, Ordering::Relaxed);

        if self.is_playing {
            self.render_playing_frames(output, direct_input, frames, channels);
        } else {
            if let Some(event) = self.pending_route_event.take() {
                let new_state = self
                    .route_manager
                    .handle_route_event(event, &mut [], &mut []);
                self.telemetry.route_paused_by_unplug.store(
                    new_state == AudioRouteTransportState::PausedByHeadphoneUnplug,
                    Ordering::Relaxed,
                );
            }
            output.fill(0.0);
            self.engine_state.publish_stopped_telemetry(frames);
            let floor_bits = TELEMETRY_SILENCE_FLOOR_DB.to_bits();
            self.telemetry
                .peak_db_bits
                .store(floor_bits, Ordering::Relaxed);
            self.telemetry
                .rms_db_bits
                .store(floor_bits, Ordering::Relaxed);
            self.telemetry
                .playhead_sample
                .store(self.playhead_sample, Ordering::Relaxed);
        }

        let elapsed_ns = start_instant.elapsed().as_nanos() as u64;
        let budget_ns = compute_buffer_budget_ns(frames, self.sample_rate as f32);
        let ratio = (compute_cpu_load_percent(elapsed_ns, budget_ns) / 100.0).clamp(0.0, 1.0);
        self.telemetry
            .cpu_load_bits
            .store(ratio.to_bits(), Ordering::Relaxed);
    }

    fn drain_commands(&mut self) {
        while let Ok(cmd) = self.command_rx.pop() {
            match cmd {
                RealtimeAudioCommand::Play => {
                    let resuming_from_unplug = self.route_manager.transport_state
                        == AudioRouteTransportState::PausedByHeadphoneUnplug;
                    self.is_playing = true;
                    self.route_manager.transport_state = AudioRouteTransportState::Playing;
                    self.route_manager.status_banner = None;
                    if resuming_from_unplug {
                        self.pending_route_fade_in = true;
                    }
                    self.engine_state
                        .handle_command(AudioCommand::SetTransportPlaying(true));
                    self.telemetry.is_playing.store(true, Ordering::Relaxed);
                    self.telemetry
                        .route_paused_by_unplug
                        .store(false, Ordering::Relaxed);
                }
                RealtimeAudioCommand::Stop => {
                    self.is_playing = false;
                    self.playhead_sample = 0;
                    self.pending_route_fade_in = false;
                    self.route_manager.transport_state = AudioRouteTransportState::PausedByUser;
                    self.metronome.reset();
                    self.engine_state
                        .handle_command(AudioCommand::SetTransportPlaying(false));
                    self.engine_state.transport.position = 0.0;
                    self.engine_state.transport.position_samples = 0;
                    self.telemetry.is_playing.store(false, Ordering::Relaxed);
                    self.telemetry
                        .route_paused_by_unplug
                        .store(false, Ordering::Relaxed);
                    self.telemetry.playhead_sample.store(0, Ordering::Relaxed);
                }
                RealtimeAudioCommand::SeekBeat(beat) => {
                    let clamped_beat = beat.max(0.0);
                    self.playhead_sample = self.beat_to_sample(clamped_beat);
                    self.metronome.seek_sample(self.playhead_sample);
                    self.engine_state.transport.position = clamped_beat;
                    self.engine_state.transport.position_samples = self.playhead_sample as i64;
                    self.telemetry
                        .playhead_sample
                        .store(self.playhead_sample, Ordering::Relaxed);
                }
                RealtimeAudioCommand::SetLoop {
                    start,
                    end,
                    enabled,
                } => {
                    let start_beat = start.max(0.0);
                    let end_beat = end.max(start_beat);
                    self.loop_enabled = enabled;
                    self.loop_start_sample = self.beat_to_sample(start_beat);
                    self.loop_end_sample = self.beat_to_sample(end_beat);
                    self.engine_state.transport.loop_enabled = enabled;
                    self.engine_state.transport.loop_start = start_beat;
                    self.engine_state.transport.loop_end = end_beat;
                    self.telemetry
                        .loop_enabled
                        .store(enabled, Ordering::Relaxed);
                    self.telemetry
                        .loop_start_sample
                        .store(self.loop_start_sample, Ordering::Relaxed);
                    self.telemetry
                        .loop_end_sample
                        .store(self.loop_end_sample, Ordering::Relaxed);
                }
                RealtimeAudioCommand::SetBpm(bpm) => {
                    if bpm > 0.0 {
                        self.bpm = bpm;
                        self.metronome.set_bpm(bpm);
                        self.engine_state
                            .handle_command(AudioCommand::SetTransportTempo(bpm as f32));
                        self.telemetry
                            .bpm_bits
                            .store(bpm.to_bits(), Ordering::Relaxed);
                    }
                }
                RealtimeAudioCommand::SetMetronomeEnabled(enabled) => {
                    self.metronome.set_enabled(enabled);
                }
                RealtimeAudioCommand::SetMetronomeGainDb(gain_db) => {
                    self.metronome.set_gain_db(gain_db);
                }
                RealtimeAudioCommand::NotifyAudioRouteChange(event) => {
                    self.pending_route_event = Some(event);
                }
                RealtimeAudioCommand::GraphCommand(graph_cmd) => {
                    self.handle_graph_command(graph_cmd);
                }
            }
        }
    }

    fn handle_graph_command(&mut self, graph_cmd: Box<AudioCommand>) {
        let raw = Box::into_raw(graph_cmd);
        // SAFETY: `raw` is a valid owned Box<AudioCommand>; we move the inner
        // AudioCommand out via `ptr::read` without dropping the allocation.
        let cmd_val = unsafe { raw.read() };
        // SAFETY: `raw` came from `Box::into_raw` with identical size and alignment
        // to `MaybeUninit<AudioCommand>`; wrapping in `MaybeUninit` prevents double-drop
        // of the moved `AudioCommand` when the box shell is reclaimed on `cmd_box_gc`.
        let uninit_shell = unsafe { Box::from_raw(raw.cast::<MaybeUninit<AudioCommand>>()) };
        if let Some(evicted) = self.gc.cmd_box_gc.force_push(uninit_shell) {
            core::mem::forget(evicted);
        }
        if let AudioCommand::UpdateParam(node_id, ..) = &cmd_val
            && *node_id == self.default_synth_id
            && !self.engine_state.node_id_to_dense.contains_key(node_id)
            && let Some(fallback_node) = self.fallback_synth_node.take()
        {
            self.engine_state.handle_command(AudioCommand::SpawnNode(
                self.default_synth_id,
                fallback_node,
            ));
            if self.engine_state.master_output_node.is_none()
                && self.engine_state.pending_master_output_node.is_none()
            {
                self.engine_state
                    .handle_command(AudioCommand::SetMasterOutput(Some(self.default_synth_id)));
            }
            self.engine_state.pending_rebuild = true;
        }
        if self.engine_state.handle_command(cmd_val) {
            self.engine_state.pending_rebuild = true;
        }
    }

    fn fill_live_input_scratch(&mut self, direct_input: Option<&[f32]>, needed: usize) -> usize {
        if needed == 0 || self.live_input_scratch.is_empty() {
            return 0;
        }
        let target = needed.min(self.live_input_scratch.len());
        if let Some(inp) = direct_input
            && !inp.is_empty()
        {
            let copy_len = inp.len().min(target);
            self.live_input_scratch[..copy_len].copy_from_slice(&inp[..copy_len]);
            if copy_len < target {
                self.live_input_scratch[copy_len..target].fill(0.0);
            }
            return target;
        }
        let avail = self.live_input_rx.slots();
        if avail == 0 {
            return 0;
        }
        let to_read = avail.min(target);
        match self.live_input_rx.read_chunk(to_read) {
            Ok(chunk) => {
                let (first, second) = chunk.as_slices();
                let first_len = first.len();
                if first_len >= to_read {
                    self.live_input_scratch[..to_read].copy_from_slice(&first[..to_read]);
                } else {
                    self.live_input_scratch[..first_len].copy_from_slice(first);
                    self.live_input_scratch[first_len..to_read]
                        .copy_from_slice(&second[..to_read - first_len]);
                }
                chunk.commit_all();
                if to_read < target {
                    self.live_input_scratch[to_read..target].fill(0.0);
                }
                target
            }
            Err(err) => {
                debug!("Live input ring read_chunk skipped: {err}");
                0
            }
        }
    }

    fn apply_route_fade_in(&mut self, output: &mut [f32], frames: usize, channels: usize) {
        let ramp_frames = deinterleave_prefix(
            output,
            frames,
            channels,
            &mut self.route_fade_l,
            &mut self.route_fade_r,
        );
        AudioRouteManager::apply_fade_in_64(
            &mut self.route_fade_l[..ramp_frames],
            &mut self.route_fade_r[..ramp_frames],
        );
        reinterleave_prefix(
            &self.route_fade_l,
            &self.route_fade_r,
            ramp_frames,
            channels,
            output,
            false,
        );
    }

    fn apply_pending_route_event(
        &mut self,
        event: RouteChangeEvent,
        output: &mut [f32],
        frames: usize,
        channels: usize,
    ) {
        let is_user_switch = matches!(event, RouteChangeEvent::UserSelectedDevice { .. });
        let is_unplug = matches!(event, RouteChangeEvent::OldDeviceUnavailable { .. });
        let ramp_frames = deinterleave_prefix(
            output,
            frames,
            channels,
            &mut self.route_fade_l,
            &mut self.route_fade_r,
        );
        let new_state = self.route_manager.handle_route_event(
            event,
            &mut self.route_fade_l[..ramp_frames],
            &mut self.route_fade_r[..ramp_frames],
        );
        let faded_out = is_user_switch
            || (is_unplug && new_state == AudioRouteTransportState::PausedByHeadphoneUnplug);
        if faded_out {
            reinterleave_prefix(
                &self.route_fade_l,
                &self.route_fade_r,
                ramp_frames,
                channels,
                output,
                true,
            );
        }
        if new_state == AudioRouteTransportState::PausedByHeadphoneUnplug {
            self.is_playing = false;
            self.engine_state
                .handle_command(AudioCommand::SetTransportPlaying(false));
            self.telemetry.is_playing.store(false, Ordering::Relaxed);
            self.telemetry
                .route_paused_by_unplug
                .store(true, Ordering::Relaxed);
        } else if is_user_switch {
            self.pending_route_fade_in = true;
        }
    }

    fn render_playing_frames(
        &mut self,
        output: &mut [f32],
        direct_input: Option<&[f32]>,
        frames: usize,
        channels: usize,
    ) {
        let hw_ch = self.engine_state.hardware_channels.max(1);
        let receiver = PreDrainedReceiver;

        if channels == hw_ch {
            let live_len = self.fill_live_input_scratch(direct_input, frames * hw_ch);
            let live_input_opt = (live_len > 0).then_some(&self.live_input_scratch[..live_len]);
            self.engine_state.process(output, live_input_opt, &receiver);
        } else {
            let scratch_frames = frames.min(self.stereo_scratch.len() / hw_ch);
            let live_len = self.fill_live_input_scratch(direct_input, scratch_frames * hw_ch);
            let live_input_opt = (live_len > 0).then_some(&self.live_input_scratch[..live_len]);
            self.engine_state.process(
                &mut self.stereo_scratch[..scratch_frames * hw_ch],
                live_input_opt,
                &receiver,
            );
            for f in 0..frames {
                let src = f.min(scratch_frames.saturating_sub(1)) * hw_ch;
                let l = self.stereo_scratch.get(src).copied().unwrap_or(0.0);
                let r = self
                    .stereo_scratch
                    .get(src + 1.min(hw_ch - 1))
                    .copied()
                    .unwrap_or(l);
                if channels == 1 {
                    output[f] = f32::midpoint(l, r);
                } else {
                    let dst = f * channels;
                    output[dst] = l;
                    output[dst + 1] = r;
                    output[dst + 2..dst + channels].fill(0.0);
                }
            }
        }

        let click_frames = frames.min(self.click_scratch.len());
        self.metronome.render_block(
            self.playhead_sample,
            &mut self.click_scratch[..click_frames],
        );

        for f in 0..frames {
            if self.loop_enabled
                && self.loop_end_sample > self.loop_start_sample
                && self.playhead_sample >= self.loop_end_sample
            {
                let loop_len = self.loop_end_sample - self.loop_start_sample;
                self.playhead_sample = self.loop_start_sample
                    + ((self.playhead_sample - self.loop_start_sample) % loop_len);
            }
            let click_val = self.click_scratch.get(f).copied().unwrap_or(0.0);
            let base = f * channels;
            for c in 0..channels {
                output[base + c] = (output[base + c] * DEFAULT_SYNTH_GAIN) + click_val;
            }
            self.playhead_sample = self.playhead_sample.saturating_add(1);
        }

        if self.pending_route_fade_in {
            self.apply_route_fade_in(output, frames, channels);
            self.pending_route_fade_in = false;
        }
        if let Some(event) = self.pending_route_event.take() {
            self.apply_pending_route_event(event, output, frames, channels);
        }

        let mut peak: f32 = 0.0;
        let mut sum_sq: f32 = 0.0;
        for &s in output.iter() {
            peak = peak.max(s.abs());
            sum_sq += s * s;
        }

        self.engine_state.transport.position_samples = self.playhead_sample as i64;
        self.engine_state.publish_transport_snapshot();
        self.telemetry
            .playhead_sample
            .store(self.playhead_sample, Ordering::Relaxed);
        let rms = if output.is_empty() {
            0.0
        } else {
            libm::sqrtf(sum_sq / output.len() as f32)
        };
        self.telemetry
            .peak_db_bits
            .store(linear_to_dbfs(peak).to_bits(), Ordering::Relaxed);
        self.telemetry
            .rms_db_bits
            .store(linear_to_dbfs(rms).to_bits(), Ordering::Relaxed);
    }
}
