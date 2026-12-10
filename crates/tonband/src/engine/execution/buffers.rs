use alloc::{vec, vec::Vec};

use crate::{
    DataValue,
    engine::state::AudioThreadState,
    status::{StatusDeliveryPriority, StatusUpdate},
    telemetry::{
        AsTrackAudio, AudioTelemetryAnalyzer, DEFAULT_ENGINE_TELEMETRY_TRACKS,
        MeterTelemetrySnapshot, ModulationTelemetrySnapshot, POST_STOP_METER_DECAY_SECONDS,
        STATUS_TELEMETRY_THROTTLE_HZ, TELEMETRY_LUFS_FLOOR, TELEMETRY_SILENCE_FLOOR_DB,
        TELEMETRY_SPECTRUM_BINS, TrackAudioSlice, TrackMeterReading, TransportSnapshot,
        compute_buffer_budget_ns, compute_cpu_load_percent, linear_to_dbfs,
    },
    triple_buffer::{TripleBufferConsumer, TripleBufferProducer, triple_buffer},
};

const MASTER_CLIP_KNEE: f32 = 0.98;
const MASTER_CLIP_RANGE: f32 = 0.02;
const NANOS_PER_MICROSECOND: u64 = 1_000;
const DECAY_START_MIN_LINEAR: f32 = 1.0e-6;
const DB_TO_LINEAR_SCALE: f32 = 0.05;
const FALLBACK_SAMPLE_RATE_HZ: f32 = 48_000.0;

#[inline]
fn db_to_linear_safe(db: f32) -> f32 {
    if db <= TELEMETRY_SILENCE_FLOOR_DB {
        0.0
    } else {
        libm::powf(10.0, db * DB_TO_LINEAR_SCALE)
    }
}

/// Inline, `Copy` snapshot of linear meter amplitudes captured for zero-allocation post-stop decay.
#[derive(Debug, Clone, Copy)]
struct MeterLinearLevels {
    master_peak_lin: [f32; 2],
    master_rms_lin: [f32; 2],
    combined_peak_lin: f32,
    combined_rms_lin: f32,
    short_term_lufs: f32,
    momentary_lufs: f32,
    integrated_lufs: f32,
    spectrum_lin: [f32; TELEMETRY_SPECTRUM_BINS],
    active_track_count: usize,
    track_peak_lin: [f32; DEFAULT_ENGINE_TELEMETRY_TRACKS],
    track_rms_lin: [f32; DEFAULT_ENGINE_TELEMETRY_TRACKS],
    track_stereo_peak_lin: [[f32; 2]; DEFAULT_ENGINE_TELEMETRY_TRACKS],
    track_stereo_rms_lin: [[f32; 2]; DEFAULT_ENGINE_TELEMETRY_TRACKS],
}

impl MeterLinearLevels {
    const fn silent() -> Self {
        Self {
            master_peak_lin: [0.0; 2],
            master_rms_lin: [0.0; 2],
            combined_peak_lin: 0.0,
            combined_rms_lin: 0.0,
            short_term_lufs: TELEMETRY_LUFS_FLOOR,
            momentary_lufs: TELEMETRY_LUFS_FLOOR,
            integrated_lufs: TELEMETRY_LUFS_FLOOR,
            spectrum_lin: [0.0; TELEMETRY_SPECTRUM_BINS],
            active_track_count: 0,
            track_peak_lin: [0.0; DEFAULT_ENGINE_TELEMETRY_TRACKS],
            track_rms_lin: [0.0; DEFAULT_ENGINE_TELEMETRY_TRACKS],
            track_stereo_peak_lin: [[0.0; 2]; DEFAULT_ENGINE_TELEMETRY_TRACKS],
            track_stereo_rms_lin: [[0.0; 2]; DEFAULT_ENGINE_TELEMETRY_TRACKS],
        }
    }

    fn capture_from_frame(&mut self, frame: &crate::telemetry::RealtimeTelemetryFrame) {
        self.master_peak_lin = [
            db_to_linear_safe(frame.master_peak_db[0]),
            db_to_linear_safe(frame.master_peak_db[1]),
        ];
        self.master_rms_lin = [
            db_to_linear_safe(frame.master_rms_db[0]),
            db_to_linear_safe(frame.master_rms_db[1]),
        ];
        self.combined_peak_lin = db_to_linear_safe(frame.peak_db);
        self.combined_rms_lin = db_to_linear_safe(frame.rms_db);
        self.short_term_lufs = frame.short_term_lufs;
        self.momentary_lufs = frame.momentary_lufs;
        self.integrated_lufs = frame.integrated_lufs;
        for (dst, &src_db) in self.spectrum_lin.iter_mut().zip(frame.spectrum_db.iter()) {
            *dst = db_to_linear_safe(src_db);
        }
        let track_count = frame
            .active_track_count
            .min(frame.track_meters.len())
            .min(DEFAULT_ENGINE_TELEMETRY_TRACKS);
        self.active_track_count = track_count;
        for idx in 0..track_count {
            let tm = frame.track_meters[idx];
            self.track_peak_lin[idx] = db_to_linear_safe(tm.peak_db);
            self.track_rms_lin[idx] = db_to_linear_safe(tm.rms_db);
            self.track_stereo_peak_lin[idx] = [
                db_to_linear_safe(tm.stereo_peak_db[0]),
                db_to_linear_safe(tm.stereo_peak_db[1]),
            ];
            self.track_stereo_rms_lin[idx] = [
                db_to_linear_safe(tm.stereo_rms_db[0]),
                db_to_linear_safe(tm.stereo_rms_db[1]),
            ];
        }
    }

    fn write_decayed_snapshot(
        &self,
        remaining: f32,
        process_duration_ns: u64,
        budget_ns: u64,
        dst: &mut MeterTelemetrySnapshot,
    ) {
        dst.frame.master_peak_db = [
            linear_to_dbfs(self.master_peak_lin[0] * remaining),
            linear_to_dbfs(self.master_peak_lin[1] * remaining),
        ];
        dst.frame.master_rms_db = [
            linear_to_dbfs(self.master_rms_lin[0] * remaining),
            linear_to_dbfs(self.master_rms_lin[1] * remaining),
        ];
        dst.frame.peak_db = linear_to_dbfs(self.combined_peak_lin * remaining);
        dst.frame.rms_db = linear_to_dbfs(self.combined_rms_lin * remaining);
        dst.frame.short_term_lufs = (TELEMETRY_LUFS_FLOOR
            + (self.short_term_lufs - TELEMETRY_LUFS_FLOOR) * remaining)
            .max(TELEMETRY_LUFS_FLOOR);
        dst.frame.momentary_lufs = (TELEMETRY_LUFS_FLOOR
            + (self.momentary_lufs - TELEMETRY_LUFS_FLOOR) * remaining)
            .max(TELEMETRY_LUFS_FLOOR);
        dst.frame.integrated_lufs = (TELEMETRY_LUFS_FLOOR
            + (self.integrated_lufs - TELEMETRY_LUFS_FLOOR) * remaining)
            .max(TELEMETRY_LUFS_FLOOR);
        for (dst_db, &src_lin) in dst
            .frame
            .spectrum_db
            .iter_mut()
            .zip(self.spectrum_lin.iter())
        {
            *dst_db = linear_to_dbfs(src_lin * remaining);
        }
        let max_slots = dst.frame.track_meters.len();
        let active = self.active_track_count.min(max_slots);
        dst.frame.active_track_count = active;
        for idx in 0..active {
            dst.frame.track_meters[idx] = TrackMeterReading {
                track_index: idx,
                peak_db: linear_to_dbfs(self.track_peak_lin[idx] * remaining),
                rms_db: linear_to_dbfs(self.track_rms_lin[idx] * remaining),
                stereo_peak_db: [
                    linear_to_dbfs(self.track_stereo_peak_lin[idx][0] * remaining),
                    linear_to_dbfs(self.track_stereo_peak_lin[idx][1] * remaining),
                ],
                stereo_rms_db: [
                    linear_to_dbfs(self.track_stereo_rms_lin[idx][0] * remaining),
                    linear_to_dbfs(self.track_stereo_rms_lin[idx][1] * remaining),
                ],
            };
        }
        for (idx, meter) in dst
            .frame
            .track_meters
            .iter_mut()
            .enumerate()
            .take(max_slots)
            .skip(active)
        {
            *meter = TrackMeterReading::silent(idx);
        }
        dst.frame.process_duration_ns = process_duration_ns;
        dst.frame.buffer_budget_ns = budget_ns;
        dst.frame.cpu_load_percent = compute_cpu_load_percent(process_duration_ns, budget_ns);
        dst.decaying_after_stop = true;
    }
}

/// Heavy FFT, LUFS, scratch, and triple-buffer allocations owned lazily by [`EngineTelemetryHub`].
///
/// On embedded targets (`target_os = "none"` or `feature = "embedded-dsp"`), this structure is
/// not allocated unless a caller explicitly requests a telemetry consumer (`take_*_consumer`),
/// reclaiming `~115 KiB` of PSRAM and keeping `Arc<Inner<...>>` triple-buffer atomics off external memory.
#[derive(Debug)]
struct EngineTelemetryBuffers {
    analyzer: AudioTelemetryAnalyzer,
    master_left_scratch: Vec<f32>,
    master_right_scratch: Vec<f32>,
    meter_producer: TripleBufferProducer<MeterTelemetrySnapshot>,
    meter_consumer: Option<TripleBufferConsumer<MeterTelemetrySnapshot>>,
    transport_producer: TripleBufferProducer<TransportSnapshot>,
    transport_consumer: Option<TripleBufferConsumer<TransportSnapshot>>,
    modulation_producer: TripleBufferProducer<ModulationTelemetrySnapshot>,
    modulation_consumer: Option<TripleBufferConsumer<ModulationTelemetrySnapshot>>,
    last_playing_levels: MeterLinearLevels,
    decay_start_levels: MeterLinearLevels,
}

impl EngineTelemetryBuffers {
    fn new(valid_sr: f32) -> Self {
        let scratch_len = crate::buffer_pool::MAX_FRAMES.max(64);
        let (meter_producer, meter_consumer) = triple_buffer(
            MeterTelemetrySnapshot::new_preallocated(DEFAULT_ENGINE_TELEMETRY_TRACKS),
        );
        let (transport_producer, transport_consumer) = triple_buffer(TransportSnapshot::default());
        let (modulation_producer, modulation_consumer) =
            triple_buffer(ModulationTelemetrySnapshot::default());
        Self {
            analyzer: AudioTelemetryAnalyzer::new(valid_sr, DEFAULT_ENGINE_TELEMETRY_TRACKS),
            master_left_scratch: vec![0.0_f32; scratch_len],
            master_right_scratch: vec![0.0_f32; scratch_len],
            meter_producer,
            meter_consumer: Some(meter_consumer),
            transport_producer,
            transport_consumer: Some(transport_consumer),
            modulation_producer,
            modulation_consumer: Some(modulation_consumer),
            last_playing_levels: MeterLinearLevels::silent(),
            decay_start_levels: MeterLinearLevels::silent(),
        }
    }
}

/// Consolidated zero-allocation triple-buffer telemetry, audible-playhead, post-stop decay,
/// and best-effort status throttling hub owned by [`AudioThreadState`].
#[derive(Debug)]
pub(crate) struct EngineTelemetryHub {
    sample_rate: f32,
    inner: Option<alloc::boxed::Box<EngineTelemetryBuffers>>,
    meter_consumer_taken: bool,
    transport_consumer_taken: bool,
    modulation_consumer_taken: bool,
    output_latency_frames: u64,
    was_playing: bool,
    decay_active: bool,
    decay_elapsed_samples: usize,
    decay_total_samples: usize,
    status_throttle_accum: usize,
    #[cfg(feature = "std")]
    block_start: Option<instant::Instant>,
}

pub(crate) struct WarmupTelemetryGuard {
    inner: Option<alloc::boxed::Box<EngineTelemetryBuffers>>,
    was_playing: bool,
    decay_active: bool,
    decay_elapsed_samples: usize,
    status_throttle_accum: usize,
}

impl EngineTelemetryHub {
    pub(crate) const fn suspend_for_warmup(&mut self) -> WarmupTelemetryGuard {
        let guard = WarmupTelemetryGuard {
            inner: self.inner.take(),
            was_playing: self.was_playing,
            decay_active: self.decay_active,
            decay_elapsed_samples: self.decay_elapsed_samples,
            status_throttle_accum: self.status_throttle_accum,
        };
        self.was_playing = false;
        self.decay_active = false;
        self.decay_elapsed_samples = 0;
        self.status_throttle_accum = 0;
        guard
    }

    pub(crate) fn restore_after_warmup(&mut self, guard: WarmupTelemetryGuard) {
        self.inner = guard.inner;
        self.was_playing = guard.was_playing;
        self.decay_active = guard.decay_active;
        self.decay_elapsed_samples = guard.decay_elapsed_samples;
        self.status_throttle_accum = guard.status_throttle_accum;
    }
    #[must_use]
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self::new_with_mode(
            sample_rate,
            !cfg!(any(target_os = "none", feature = "embedded-dsp")),
        )
    }

    #[must_use]
    pub(crate) fn new_lazy(sample_rate: f32) -> Self {
        Self::new_with_mode(sample_rate, false)
    }

    #[must_use]
    fn new_with_mode(sample_rate: f32, eager_allocate: bool) -> Self {
        let valid_sr = if sample_rate > 0.0 {
            sample_rate
        } else {
            FALLBACK_SAMPLE_RATE_HZ
        };
        let inner =
            eager_allocate.then(|| alloc::boxed::Box::new(EngineTelemetryBuffers::new(valid_sr)));
        Self {
            sample_rate: valid_sr,
            inner,
            meter_consumer_taken: false,
            transport_consumer_taken: false,
            modulation_consumer_taken: false,
            output_latency_frames: 0,
            was_playing: false,
            decay_active: false,
            decay_elapsed_samples: 0,
            decay_total_samples: ((POST_STOP_METER_DECAY_SECONDS * valid_sr) as usize).max(1),
            status_throttle_accum: 0,
            #[cfg(feature = "std")]
            block_start: None,
        }
    }

    fn ensure_inner(&mut self) -> &mut EngineTelemetryBuffers {
        let sr = self.sample_rate;
        self.inner
            .get_or_insert_with(|| alloc::boxed::Box::new(EngineTelemetryBuffers::new(sr)))
    }

    pub(crate) fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate <= 0.0 {
            return;
        }
        self.sample_rate = sample_rate;
        if let Some(inner) = &mut self.inner {
            inner.analyzer.set_sample_rate(sample_rate);
        }
        self.decay_total_samples = ((POST_STOP_METER_DECAY_SECONDS * sample_rate) as usize).max(1);
    }

    #[cfg(feature = "std")]
    #[inline]
    pub(crate) fn mark_block_start(&mut self) {
        if self.meter_consumer_taken {
            self.block_start = Some(crate::instant_now());
        } else {
            self.block_start = None;
        }
    }

    #[inline]
    #[must_use]
    pub(crate) const fn is_meter_consumer_taken(&self) -> bool {
        self.meter_consumer_taken
    }

    #[inline]
    #[must_use]
    pub(crate) const fn is_transport_consumer_taken(&self) -> bool {
        self.transport_consumer_taken
    }

    #[cfg(feature = "std")]
    #[inline]
    fn elapsed_block_ns(&self, fallback_us: u32) -> u64 {
        if let Some(start) = self.block_start {
            return start.elapsed().as_nanos() as u64;
        }
        Self::fallback_block_ns(fallback_us)
    }

    #[inline]
    const fn fallback_block_ns(fallback_us: u32) -> u64 {
        (fallback_us as u64).saturating_mul(NANOS_PER_MICROSECOND)
    }

    #[inline]
    pub(crate) const fn set_output_latency_frames(&mut self, frames: u64) {
        self.output_latency_frames = frames;
    }

    #[inline]
    #[must_use]
    pub(crate) const fn output_latency_frames(&self) -> u64 {
        self.output_latency_frames
    }

    #[must_use]
    pub(crate) fn take_meter_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<MeterTelemetrySnapshot>> {
        let consumer = self.ensure_inner().meter_consumer.take()?;
        self.meter_consumer_taken = true;
        Some(consumer)
    }

    #[must_use]
    pub(crate) fn take_transport_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<TransportSnapshot>> {
        let consumer = self.ensure_inner().transport_consumer.take()?;
        self.transport_consumer_taken = true;
        Some(consumer)
    }

    #[must_use]
    pub(crate) fn take_modulation_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<ModulationTelemetrySnapshot>> {
        let consumer = self.ensure_inner().modulation_consumer.take()?;
        self.modulation_consumer_taken = true;
        Some(consumer)
    }

    #[inline]
    #[must_use]
    fn should_push_best_effort_status(&mut self, frames: usize) -> bool {
        if !self.meter_consumer_taken && !self.transport_consumer_taken {
            return true;
        }
        let interval = ((self.sample_rate / STATUS_TELEMETRY_THROTTLE_HZ) as usize).max(1);
        self.status_throttle_accum = self.status_throttle_accum.saturating_add(frames);
        if self.status_throttle_accum >= interval {
            self.status_throttle_accum %= interval;
            true
        } else {
            false
        }
    }

    fn update_play_transition(&mut self, playing: bool) {
        if playing {
            self.decay_active = false;
            self.decay_elapsed_samples = 0;
        } else if self.was_playing {
            let combined_peak = self
                .inner
                .as_ref()
                .map_or(0.0, |b| b.last_playing_levels.combined_peak_lin);
            if combined_peak > DECAY_START_MIN_LINEAR {
                if let Some(inner) = &mut self.inner {
                    inner.decay_start_levels = inner.last_playing_levels;
                }
                self.decay_elapsed_samples = 0;
                self.decay_total_samples =
                    ((POST_STOP_METER_DECAY_SECONDS * self.sample_rate) as usize).max(1);
                self.decay_active = true;
            } else {
                self.decay_active = false;
            }
        }
        self.was_playing = playing;
    }

    fn publish_meters_for_block(
        &mut self,
        output: &[f32],
        hw_channels: usize,
        tracks: &[TrackAudioSlice<'_>],
        playing: bool,
        fallback_duration_us: u32,
    ) {
        if !self.meter_consumer_taken {
            return;
        }
        let ch = hw_channels.max(1);
        let frames = output.len() / ch;
        #[cfg(feature = "std")]
        let process_duration_ns = self.elapsed_block_ns(fallback_duration_us);
        #[cfg(not(feature = "std"))]
        let process_duration_ns = Self::fallback_block_ns(fallback_duration_us);
        let budget_ns = compute_buffer_budget_ns(frames, self.sample_rate);

        self.update_play_transition(playing);

        if !playing && self.decay_active {
            self.step_post_stop_decay(frames, process_duration_ns, budget_ns);
            return;
        }

        let Some(inner) = &mut self.inner else {
            return;
        };

        if frames == 0 {
            let frame = inner.analyzer.analyze_block_with_budget(
                tracks,
                &[],
                &[],
                process_duration_ns,
                budget_ns,
            );
            inner
                .meter_producer
                .write_buffer()
                .copy_from_frame(frame, false);
            inner.meter_producer.publish();
            return;
        }

        let max_chunk = inner.master_left_scratch.len();
        let mut frame_offset = 0usize;
        while frame_offset < frames {
            let chunk = (frames - frame_offset).min(max_chunk);
            for i in 0..chunk {
                let base = (frame_offset + i) * ch;
                let left = output[base];
                let right = if ch > 1 { output[base + 1] } else { left };
                inner.master_left_scratch[i] = left;
                inner.master_right_scratch[i] = right;
            }
            let _frame = inner.analyzer.analyze_block_with_budget(
                tracks,
                &inner.master_left_scratch[..chunk],
                &inner.master_right_scratch[..chunk],
                process_duration_ns,
                budget_ns,
            );
            frame_offset += chunk;
        }

        let latest = inner.analyzer.latest_frame();
        if playing {
            inner.last_playing_levels.capture_from_frame(latest);
        }
        inner
            .meter_producer
            .write_buffer()
            .copy_from_frame(latest, false);
        inner.meter_producer.publish();
    }

    fn step_post_stop_decay(&mut self, frames: usize, process_duration_ns: u64, budget_ns: u64) {
        self.decay_elapsed_samples = self.decay_elapsed_samples.saturating_add(frames);
        let Some(inner) = &mut self.inner else {
            self.decay_active = false;
            return;
        };
        if self.decay_elapsed_samples >= self.decay_total_samples {
            self.decay_active = false;
            inner.analyzer.reset();
            inner.last_playing_levels = MeterLinearLevels::silent();
            let dst = inner.meter_producer.write_buffer();
            dst.reset_to_silence();
            dst.frame.process_duration_ns = process_duration_ns;
            dst.frame.buffer_budget_ns = budget_ns;
            dst.frame.cpu_load_percent = compute_cpu_load_percent(process_duration_ns, budget_ns);
            inner.meter_producer.publish();
            return;
        }
        let remaining = 1.0 - (self.decay_elapsed_samples as f32 / self.decay_total_samples as f32);
        let dst = inner.meter_producer.write_buffer();
        inner.decay_start_levels.write_decayed_snapshot(
            remaining.clamp(0.0, 1.0),
            process_duration_ns,
            budget_ns,
            dst,
        );
        inner.meter_producer.publish();
    }

    fn publish_stopped_block(&mut self, frames: usize, fallback_duration_us: u32) {
        if !self.meter_consumer_taken {
            return;
        }
        #[cfg(feature = "std")]
        let process_duration_ns = self.elapsed_block_ns(fallback_duration_us);
        #[cfg(not(feature = "std"))]
        let process_duration_ns = Self::fallback_block_ns(fallback_duration_us);
        let budget_ns = compute_buffer_budget_ns(frames, self.sample_rate);
        self.update_play_transition(false);
        if self.decay_active {
            self.step_post_stop_decay(frames, process_duration_ns, budget_ns);
        } else if let Some(inner) = &mut self.inner {
            let dst = inner.meter_producer.write_buffer();
            dst.reset_to_silence();
            dst.frame.process_duration_ns = process_duration_ns;
            dst.frame.buffer_budget_ns = budget_ns;
            dst.frame.cpu_load_percent = compute_cpu_load_percent(process_duration_ns, budget_ns);
            inner.meter_producer.publish();
        }
    }

    fn publish_modulation(&mut self, entries: &[crate::modulation::ModArcTelemetry]) {
        if !self.modulation_consumer_taken {
            return;
        }
        if let Some(inner) = &mut self.inner {
            inner
                .modulation_producer
                .write_buffer()
                .copy_from_slice(entries);
            inner.modulation_producer.publish();
        }
    }
}

impl AudioThreadState {
    /// Takes ownership of the paired wait-free [`MeterTelemetrySnapshot`] consumer.
    ///
    /// Enabling this consumer activates full `AudioTelemetryAnalyzer` metering, 1-second
    /// post-stop meter decay, and `BestEffort` throttling on `StatusQueue`.
    #[must_use]
    pub fn take_meter_snapshot_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<MeterTelemetrySnapshot>> {
        self.telemetry_hub.take_meter_consumer()
    }

    /// Takes ownership of the paired wait-free [`TransportSnapshot`] consumer.
    #[must_use]
    pub fn take_transport_snapshot_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<TransportSnapshot>> {
        self.telemetry_hub.take_transport_consumer()
    }

    /// Takes ownership of the paired wait-free [`ModulationTelemetrySnapshot`] consumer.
    #[must_use]
    pub fn take_modulation_snapshot_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<ModulationTelemetrySnapshot>> {
        self.telemetry_hub.take_modulation_consumer()
    }

    /// Configures the output path latency in frames subtracted from `render_sample`
    /// when publishing [`TransportSnapshot::audible_sample`].
    pub const fn set_output_latency_frames(&mut self, frames: u64) {
        self.telemetry_hub.set_output_latency_frames(frames);
    }

    /// Returns the configured output path latency in frames.
    #[inline]
    #[must_use]
    pub const fn output_latency_frames(&self) -> u64 {
        self.telemetry_hub.output_latency_frames()
    }

    /// Returns the audible playhead sample position (`render_sample.saturating_sub(output_latency_frames)`).
    #[inline]
    #[must_use]
    pub fn audible_transport_sample(&self) -> u64 {
        let render_sample = self.transport.position_samples.max(0) as u64;
        render_sample.saturating_sub(self.telemetry_hub.output_latency_frames())
    }

    /// Publishes the latest [`TransportSnapshot`] into the lock-free triple buffer.
    pub fn publish_transport_snapshot(&mut self) {
        if !self.telemetry_hub.is_transport_consumer_taken() {
            return;
        }
        let output_latency_frames = self.telemetry_hub.output_latency_frames();
        let render_sample = self.transport.position_samples.max(0) as u64;
        let audible_sample = render_sample.saturating_sub(output_latency_frames);
        let (time_sig_num, time_sig_den) =
            self.transport.get_time_signature(self.transport.position);
        let bar_beat = if crate::fast_math::f64_eq_soft_free(self.transport.bar_beat, 0.0) {
            self.transport.position
        } else {
            self.transport.bar_beat
        };
        let playing = self.transport.playing;
        let recording = self.transport.recording;
        let bpm = self.transport.bpm;
        let loop_enabled = self.transport.loop_enabled;
        let loop_start = self.transport.loop_start;
        let loop_end = self.transport.loop_end;
        let Some(inner) = &mut self.telemetry_hub.inner else {
            return;
        };
        let slot = inner.transport_producer.write_buffer();
        slot.playing = playing;
        slot.recording = recording;
        slot.render_sample = render_sample;
        slot.audible_sample = audible_sample;
        slot.output_latency_frames = output_latency_frames;
        slot.bar_beat = bar_beat;
        slot.bpm = bpm;
        slot.time_sig_num = time_sig_num;
        slot.time_sig_den = time_sig_den;
        slot.loop_enabled = loop_enabled;
        slot.loop_start_beat = loop_start;
        slot.loop_end_beat = loop_end;
        inner.transport_producer.publish();
    }

    /// Advances post-stop meter decay and publishes stopped meter + transport snapshots
    /// when the real-time driver outputs silence without running the full DSP graph.
    pub fn publish_stopped_telemetry(&mut self, frames: usize) {
        self.telemetry_hub
            .publish_stopped_block(frames, self.last_process_duration_us);
        self.publish_transport_snapshot();
    }

    fn count_dropped_video_frames(&self) -> u64 {
        if (self.subsystem_mask.0 & crate::graph::RenderSubsystemMask::VIDEO_OUT.0) == 0 {
            return 0;
        }
        let mut dropped_video_frames = 0u64;
        if self.video_sink_index_valid && self.video_sink_scanned_len == self.nodes.len() {
            for &dense_id in &self.video_sink_nodes {
                if let Some(Some(node)) = self.nodes.get(dense_id)
                    && let Some(video_node) = node
                        .as_any()
                        .downcast_ref::<crate::modules::video_out::VideoOutNode>()
                {
                    dropped_video_frames =
                        dropped_video_frames.saturating_add(video_node.dropped_frames());
                }
            }
        } else {
            for node in self.nodes.iter().flatten() {
                if let Some(video_node) = node
                    .as_any()
                    .downcast_ref::<crate::modules::video_out::VideoOutNode>()
                {
                    dropped_video_frames =
                        dropped_video_frames.saturating_add(video_node.dropped_frames());
                }
            }
        }
        dropped_video_frames
    }

    /// Computes a live zero-allocation [`GraphTelemetry`](crate::graph::GraphTelemetry) snapshot
    /// including dropped visualizer IPC status frames and dropped `VideoOutNode` preview frames.
    #[must_use]
    pub fn graph_telemetry(&self) -> crate::graph::GraphTelemetry {
        crate::graph::GraphTelemetry {
            dropped_visualizer_status_count: crate::graph::VisualizerOutput::dropped_status_count(),
            dropped_video_frames: self.count_dropped_video_frames(),
            topology_rebuild_count: self.topology_rebuild_count,
            last_process_duration_us: self.last_process_duration_us,
            auto_bypass_active: self.auto_bypass_active,
        }
    }

    pub(crate) fn process_prepare_buffers(&mut self, input: Option<&[f32]>) {
        if let Some(old_hw_in) = self.hardware_input.take() {
            self.pool.return_audio_buffer(old_hw_in);
        }
        if let Some(in_data) = input {
            let hw_ch = self.hardware_channels.max(1);
            let in_frames = in_data.len() / hw_ch;
            let mut buf = self.pool.get_audio_buffer(in_frames, hw_ch);
            let dst = buf.as_raw_mut();
            let copy_len = dst.len().min(in_data.len());
            dst[..copy_len].copy_from_slice(&in_data[..copy_len]);
            self.hardware_input = Some(buf);
        }

        for val in &mut self.control_vars {
            match val {
                Some(DataValue::Control(v)) => *v = 0.0,
                _ => *val = Some(DataValue::Control(0.0)),
            }
        }

        for val in &mut self.buffers {
            if let Some(v) = val.take() {
                v.recycle(&mut self.pool);
            }
        }
        for val in &mut self.midi_buffers {
            if let Some(v) = val.take() {
                v.recycle(&mut self.pool);
            }
        }
    }

    pub(crate) fn commit_feedback_buffers(&mut self) {
        for &idx in &self.feedback_buffer_indices {
            if idx < self.buffers.len()
                && let Some(DataValue::Audio(buf)) = &self.buffers[idx]
            {
                if let Some(DataValue::Audio(storage)) = self.feedback_storage.get_mut(&idx) {
                    if storage.frames() == buf.frames() && storage.channels() == buf.channels() {
                        storage.as_raw_mut().copy_from_slice(buf.as_raw());
                        storage.gain = buf.gain;
                        storage.pan = buf.pan;
                        storage.silent = buf.silent;
                    } else {
                        let old = self
                            .feedback_storage
                            .insert(idx, DataValue::Audio(buf.clone_with_pool(&mut self.pool)));
                        if let Some(DataValue::Audio(old_buf)) = old {
                            self.pool.return_audio_buffer(old_buf);
                        }
                    }
                } else {
                    self.feedback_storage
                        .insert(idx, DataValue::Audio(buf.clone_with_pool(&mut self.pool)));
                }
            }
        }
    }

    pub(crate) fn process_finish(&mut self, output: &mut [f32]) {
        let mut total_voices = 0;
        for node in self.nodes.iter().flatten() {
            total_voices += node.active_voices();
        }
        self.last_graph_telemetry = crate::graph::GraphTelemetry {
            dropped_visualizer_status_count: crate::graph::VisualizerOutput::dropped_status_count(),
            dropped_video_frames: self.count_dropped_video_frames(),
            topology_rebuild_count: self.topology_rebuild_count,
            last_process_duration_us: self.last_process_duration_us,
            auto_bypass_active: self.auto_bypass_active,
        };
        crate::stats::set_voices(total_voices);

        // Track deferred kills per node slot so nodes whose `KillLowestPriorityVoice`
        // handler defers voice deactivation until the next `process_buffer` do not
        // receive every kill message in a single loop.
        let mut deferred_kills = [0u32; 256];
        while total_voices > self.max_global_voices as u32 {
            let mut best_slot: Option<(usize, u32)> = None;
            for (idx, node) in self.nodes.iter().enumerate() {
                if let Some(n) = node {
                    let deferred = deferred_kills.get(idx).map_or(0, |&count| count);
                    let effective = n.active_voices().saturating_sub(deferred);
                    if effective > 0
                        && best_slot.is_none_or(|(_, best_v)| {
                            (effective > 1, effective) > (best_v > 1, best_v)
                        })
                    {
                        best_slot = Some((idx, effective));
                    }
                }
            }

            if let Some((idx, _)) = best_slot
                && let Some(Some(node)) = self.nodes.get_mut(idx)
            {
                let before = node.active_voices();
                node.handle_message(crate::graph::GraphMessage::KillLowestPriorityVoice);
                let after = node.active_voices();
                if after >= before
                    && let Some(slot) = deferred_kills.get_mut(idx)
                {
                    *slot = slot.saturating_add(1);
                }
                total_voices = total_voices.saturating_sub(1);
            } else {
                break;
            }
        }

        self.commit_feedback_buffers();
        self.link_sync.sync_transport(&mut self.transport);

        let hw_ch = self.hardware_channels.max(1);
        let frames = output.len() / hw_ch;
        if self.master_output_node.is_none()
            && self.master_disconnect_fade_remaining > 0
            && frames > 0
        {
            let total = self.master_disconnect_fade_total.max(1) as f32;
            let fade_frames = frames.min(self.master_disconnect_fade_remaining);
            for frame in 0..fade_frames {
                let rem = self.master_disconnect_fade_remaining.saturating_sub(frame);
                let progress = 1.0 - (rem as f32 / total);
                let gain = f32::midpoint(
                    1.0,
                    crate::fast_math::cos_exact_f32(core::f32::consts::PI * progress),
                );
                let base = frame * hw_ch;
                for ch in 0..hw_ch.min(self.last_output_samples.len()) {
                    output[base + ch] += self.last_output_samples[ch] * gain;
                }
            }
            self.master_disconnect_fade_remaining = self
                .master_disconnect_fade_remaining
                .saturating_sub(fade_frames);
            if self.master_disconnect_fade_remaining == 0 {
                self.last_output_samples.fill(0.0);
            }
        }

        // Fused pass: compute master peak and apply soft-clip in one iteration
        // to halve memory bandwidth on the output buffer.
        let mut master_peak = 0.0f32;
        for sample in output.iter_mut() {
            if sample.is_finite() {
                let s = *sample;
                let abs_s = crate::fast_math::ieee754::fast_absf(s);
                if abs_s > MASTER_CLIP_KNEE {
                    let over = abs_s - MASTER_CLIP_KNEE;
                    let limited = MASTER_CLIP_KNEE
                        + MASTER_CLIP_RANGE * crate::fast_math::fast_tanh(over / MASTER_CLIP_RANGE);
                    *sample = if s >= 0.0 { limited } else { -limited };
                }
            } else {
                *sample = 0.0;
            }
            let abs_s = crate::fast_math::ieee754::fast_absf(*sample);
            if abs_s > master_peak {
                master_peak = abs_s;
            }
        }

        if self.master_output_node.is_some() && frames > 0 {
            let last_base = (frames - 1) * hw_ch;
            let copy_ch = hw_ch.min(self.last_output_samples.len());
            self.last_output_samples[..copy_ch]
                .copy_from_slice(&output[last_base..last_base + copy_ch]);
        }

        crate::cycle_trace::mark(crate::cycle_trace::TracePoint::OutputMixEnd);

        // Publish consolidated wait-free TripleBuffer telemetry before recycling buffers.
        if self.telemetry_hub.is_meter_consumer_taken() {
            let mut track_slices = [TrackAudioSlice::mono(&[]); DEFAULT_ENGINE_TELEMETRY_TRACKS];
            let mut active_tracks = 0usize;
            for (track_id, dense_opt) in self.track_output_dense_ids
                [..self.active_telemetry_track_limit]
                .iter()
                .enumerate()
            {
                if let Some(dense_id) = *dense_opt
                    && let Some(Some(alloc)) = self.node_allocations.get(dense_id)
                {
                    for out_ref in &alloc.outputs {
                        if let crate::engine::types::BufferRef::Audio(idx) = *out_ref
                            && let Some(Some(DataValue::Audio(buf))) = self.buffers.get(idx)
                        {
                            track_slices[track_id] = buf.as_track_audio();
                            active_tracks = track_id + 1;
                            break;
                        }
                    }
                }
            }
            self.telemetry_hub.publish_meters_for_block(
                output,
                hw_ch,
                &track_slices[..active_tracks],
                self.transport.playing,
                self.last_process_duration_us,
            );
        }
        self.telemetry_hub
            .publish_modulation(&self.last_modulation_telemetry[..self.last_modulation_count]);
        self.publish_transport_snapshot();

        let allow_best_effort = self.telemetry_hub.should_push_best_effort_status(frames);

        if let Some(status_queue) = &self.status_queue {
            if allow_best_effort {
                status_queue.push(StatusUpdate::MasterPeak(master_peak));
            }

            for node in self.nodes.iter_mut().flatten() {
                if let Some(events) = node.get_midi_output() {
                    for &event in &events {
                        crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(
                            &mut self.all_midi_scratch,
                            event,
                        );
                    }
                    self.pool
                        .return_midi_buffer(crate::buffer_pool::PooledBuffer::new(events));
                }
            }
            if !self.all_midi_scratch.is_empty() {
                for event in self.all_midi_scratch.drain(..) {
                    status_queue.push(StatusUpdate::MidiEvent(event));
                }
            }

            let mut active_sequencer_step: Option<usize> = None;
            for (dense_id, node_opt) in self.nodes.iter_mut().enumerate() {
                if let Some(node) = node_opt {
                    if active_sequencer_step.is_none() {
                        let is_faulty =
                            dense_id < self.faulty_nodes.len() && self.faulty_nodes[dense_id];
                        let is_active = self
                            .active_nodes
                            .as_ref()
                            .is_none_or(|active| dense_id < active.len() && active[dense_id]);
                        if !is_faulty
                            && is_active
                            && !node.is_bypassed()
                            && let Some(seq) = node
                                .as_any()
                                .downcast_ref::<crate::modules::sequencer::SequencerNode>()
                            && seq.current_step != usize::MAX
                        {
                            active_sequencer_step = Some(seq.current_step);
                        }
                    }
                    let node_id = &self.dense_to_id[dense_id];
                    if let Some(mut status) = node.poll_status() {
                        let is_slices_batch = matches!(status, StatusUpdate::SlicesUpdated { .. });
                        match &mut status {
                            StatusUpdate::Lufs { node_id: id, .. }
                            | StatusUpdate::TruePeak(id, _)
                            | StatusUpdate::GainReduction(id, _)
                            | StatusUpdate::DiskWriterStatus { node_id: id, .. }
                            | StatusUpdate::SlicesUpdated { node_id: id, .. }
                            | StatusUpdate::SpectrumData(id, _)
                            | StatusUpdate::Correlation(id, _) => *id = *node_id,
                            StatusUpdate::ClipLauncherStatus(data) => {
                                data.node_id = *node_id;
                            }
                            _ => {}
                        }
                        if allow_best_effort
                            || status.delivery_priority() == StatusDeliveryPriority::Guaranteed
                        {
                            status_queue.push(status);
                        } else {
                            status_queue.defer_drop(status);
                        }
                        if is_slices_batch {
                            for _ in 1..crate::status::MAX_SLICES {
                                let Some(mut next_status) = node.poll_status() else {
                                    break;
                                };
                                if let StatusUpdate::SlicesUpdated { node_id: id, .. } =
                                    &mut next_status
                                {
                                    *id = *node_id;
                                }
                                status_queue.push(next_status);
                            }
                        }
                    }
                }
            }

            if allow_best_effort {
                let current_step = active_sequencer_step.unwrap_or_else(|| {
                    (crate::fast_math::f64_to_i64_q32_32_soft_free(self.transport.position).max(0)
                        >> (crate::fast_math::Q32_SHIFT - 2)) as usize
                });
                status_queue.push(StatusUpdate::TransportPosition {
                    current_step,
                    position_samples: self.transport.position_samples,
                    position_beats: self.transport.position,
                    bpm: self.transport.bpm,
                    playing: self.transport.playing,
                    loop_enabled: self.transport.loop_enabled,
                    loop_start: self.transport.loop_start,
                    loop_end: self.transport.loop_end,
                });
            }
        }
        self.unified_event_queue.clear();

        if let Some(buf) = self.hardware_input.take() {
            self.pool.return_audio_buffer(buf);
        }

        // Clean up all node buffers to recycle their allocations before the next process block
        for val in &mut self.buffers {
            if let Some(v) = val.take() {
                v.recycle(&mut self.pool);
            }
        }
        for val in &mut self.midi_buffers {
            if let Some(v) = val.take() {
                v.recycle(&mut self.pool);
            }
        }

        crate::cycle_trace::mark(crate::cycle_trace::TracePoint::CallbackEnd);
    }
}

#[cfg(test)]
mod feedback_buffer_tests {
    use super::*;

    #[test]
    fn test_commit_feedback_buffers_preserves_gain_pan_and_silent_metadata() {
        const FRAMES: usize = 32;
        const CHANNELS: usize = 2;

        let mut state = AudioThreadState::new(CHANNELS, 44_100.0);
        state.feedback_buffer_indices.push(0);

        // First commit populates feedback_storage slot 0.
        let mut buf1 = state.pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        buf1.as_raw_mut().fill(0.5);
        buf1.set_gain(1.0);
        buf1.set_pan(0.0);
        state.buffers.push(Some(DataValue::Audio(buf1)));
        state.commit_feedback_buffers();

        // Second commit overwrites matching-dimension storage with distinct gain/pan/silent metadata.
        let mut buf2 = state.pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        buf2.as_raw_mut().fill(0.25);
        buf2.set_gain(0.4);
        buf2.set_pan(-0.6);
        buf2.silent = true;
        if let Some(old) = state.buffers[0].replace(DataValue::Audio(buf2)) {
            old.recycle(&mut state.pool);
        }
        state.commit_feedback_buffers();

        let Some(DataValue::Audio(stored)) = state.feedback_storage.get(&0) else {
            panic!("Expected committed audio buffer in feedback_storage");
        };
        assert!((stored.gain - 0.4).abs() < 1e-6, "gain={}", stored.gain);
        assert!((stored.pan - (-0.6)).abs() < 1e-6, "pan={}", stored.pan);
        assert!(stored.silent, "silent metadata must be preserved");
        assert!((stored.as_raw()[0] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn test_e1a_transport_position_status_uses_authoritative_sequencer_step_and_fallback() {
        use alloc::{boxed::Box, sync::Arc};

        const CHANNELS: usize = 2;
        const FRAMES: usize = 64;
        const SAMPLE_RATE: f64 = 44_100.0;
        const AUTHORITATIVE_STEP: usize = 7;

        let mut state = AudioThreadState::new(CHANNELS, SAMPLE_RATE);
        let status_queue = Arc::new(crate::queues::StatusQueue::with_capacity(64));
        state.status_queue = Some(Arc::clone(&status_queue));
        state.transport.playing = true;
        state.transport.bpm = 120.0;
        // Raw transport beat 5.5 -> fallback floor(5.5 * 4.0) == 22.
        state.transport.position = 5.5;
        state.transport.position_samples = 121_275;

        // 1. Without a SequencerNode in the graph, TransportPosition falls back to floor(beats * 4).
        let mut out = [0.0_f32; FRAMES * CHANNELS];
        state.process_finish(&mut out);
        let mut fallback_step = None;
        while let Some(status) = status_queue.try_receive() {
            if let StatusUpdate::TransportPosition { current_step, .. } = status {
                fallback_step = Some(current_step);
            }
        }
        assert_eq!(fallback_step, Some(22));

        // 2. With an active SequencerNode whose current_step == 7 (e.g. 8-step pattern / reverse / song mode),
        // TransportPosition must report the authoritative SequencerNode::current_step (7, not 22).
        let mut seq = crate::modules::sequencer::SequencerNode::default();
        seq.current_step = AUTHORITATIVE_STEP;
        let node_id = crate::graph::NodeId::new();
        state.nodes.push(Some(Box::new(seq)));
        state.dense_to_id.push(node_id);
        state.node_id_to_dense.insert(node_id, 0);

        // Advance telemetry best-effort throttle enough frames to emit next TransportPosition.
        let mut big_out = alloc::vec![0.0_f32; 4096 * CHANNELS];
        state.process_finish(&mut big_out);
        let mut synced_step = None;
        while let Some(status) = status_queue.try_receive() {
            if let StatusUpdate::TransportPosition { current_step, .. } = status {
                synced_step = Some(current_step);
            }
        }
        assert_eq!(
            synced_step,
            Some(AUTHORITATIVE_STEP),
            "TransportPosition must report active SequencerNode::current_step instead of raw floor(beats * 4)"
        );

        // 3. When SequencerNode::current_step == usize::MAX (stopped), fall back to floor(beats * 4).
        if let Some(Some(node)) = state.nodes.get_mut(0)
            && let Some(seq_mut) = node
                .as_any_mut()
                .downcast_mut::<crate::modules::sequencer::SequencerNode>()
        {
            seq_mut.current_step = usize::MAX;
        }
        state.process_finish(&mut big_out);
        let mut stopped_fallback_step = None;
        while let Some(status) = status_queue.try_receive() {
            if let StatusUpdate::TransportPosition { current_step, .. } = status {
                stopped_fallback_step = Some(current_step);
            }
        }
        assert_eq!(stopped_fallback_step, Some(22));
    }
}
