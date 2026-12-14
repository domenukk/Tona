use alloc::vec::Vec;

use audio_engine_macros::audio_node;
#[cfg(all(feature = "std", feature = "time-stretch"))]
use num_complex::Complex;
use serde::{Deserialize, Serialize};

#[cfg(all(feature = "std", feature = "time-stretch"))]
use crate::dsp::microfft_wrapper::{Fft1024, FftImpl};
use crate::{
    dsp::{loudness_meter::LoudnessMeter, true_peak::TruePeakInterpolator},
    fast_math::{FastMathExt, fast_linear_to_db},
    graph::{AudioBuffer, AudioBufferPool, DataValue, ProcessContext},
};

/// Reading reported while a LUFS window holds no audible block (the BS.1770 absolute gate).
pub const LUFS_METER_FLOOR: f32 = -70.0;

/// Reading (dBTP) the true-peak meter reports before any non-silent sample arrives.
pub const TRUE_PEAK_METER_FLOOR_DBTP: f32 = -120.0;

/// Default pre-allocated channel count for real-time zero-allocation metering.
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
const PREALLOC_METER_CHANNELS: usize = 2;
/// Default pre-allocated channel count for real-time zero-allocation metering.
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const PREALLOC_METER_CHANNELS: usize = 8;
/// Default stereo channel count used by [`LufsMeterNode::activate_impl`].
const DEFAULT_LUFS_CHANNELS: usize = 2;
///
/// Modulation inputs ([`crate::graph::Param`]) read one value per frame, so control outputs
/// carry a single channel.
pub const CONTROL_OUTPUT_CHANNELS: usize = 1;

/// A mono control buffer of `frames` frames holding `value` everywhere.
pub(crate) fn constant_control_buffer(
    pool: &mut AudioBufferPool,
    frames: usize,
    value: f32,
) -> AudioBuffer {
    let mut control = pool.get_audio_buffer(frames, CONTROL_OUTPUT_CHANNELS);
    control.fill(value);
    control
}

/// Maximum finite callback budget (`1 s`) distinguishing real-time callbacks from `u64::MAX` offline tests.
#[cfg(feature = "std")]
const MAX_REALTIME_BUDGET_MICROS: u64 = 1_000_000;

/// Returns `true` when metering control outputs can be emitted as zero-allocation
/// scalar [`DataValue::Control`] values instead of pooled `frames`-sample buffers.
#[cfg(feature = "std")]
#[inline]
fn should_emit_scalar_control(ctx: &ProcessContext<'_>) -> bool {
    ctx.realtime_safety_checks
        && (crate::safety::is_in_real_time_context()
            || (ctx.budget_micros > 0 && ctx.budget_micros <= MAX_REALTIME_BUDGET_MICROS))
}

/// Returns `true` when metering control outputs can be emitted as zero-allocation
/// scalar [`DataValue::Control`] values instead of pooled `frames`-sample buffers.
#[cfg(not(feature = "std"))]
#[inline]
const fn should_emit_scalar_control(ctx: &ProcessContext<'_>) -> bool {
    ctx.realtime_safety_checks && ctx.budget_micros > 0 && ctx.budget_micros <= 1_000_000
}

/// Holds `value` on a mono control buffer from `start_frame` to its end.
fn hold_from(control: &mut AudioBuffer, start_frame: usize, value: f32) {
    if let Some(tail) = control.as_raw_mut().get_mut(start_frame..) {
        tail.fill(value);
    }
}

/// `20·log10(linear)` in dB, never below `floor_db` (silence maps to the floor).
pub(crate) fn linear_to_db_floored(linear: f32, floor_db: f32) -> f32 {
    if linear > 0.0 {
        fast_linear_to_db(linear).max(floor_db)
    } else {
        floor_db
    }
}

/// A LUFS reading as a control value: the LUFS figure, or [`LUFS_METER_FLOOR`] before the
/// first gated block.
pub(crate) fn lufs_control_value(lufs: Option<f64>) -> f32 {
    lufs.map_or(LUFS_METER_FLOOR, |value| value as f32)
}

/// A single-precision LUFS reading as a control value (`0` `f64` conversions).
#[inline]
#[must_use]
pub(crate) fn lufs_control_value_f32(lufs: Option<f32>) -> f32 {
    lufs.unwrap_or(LUFS_METER_FLOOR)
}

/// Professional LUFS (EBU R128) loudness meter.
///
/// Wraps the shared [`LoudnessMeter`]: sliding 400 ms momentary and 3 s short-term windows
/// refreshed every 100 ms, and the BS.1770 gated integrated loudness of the programme.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "LUFS Meter",
    doc = "docs/modules/metering.md",
    manual_state,
    cannot_cluster
)]
#[inputs(r#in(Audio, required, doc = "Audio Input"))]
#[outputs(
    out(Audio, required, doc = "Audio Output"),
    momentary_lufs(
        Audio,
        Control,
        doc = "Momentary (400 ms) loudness in LUFS, held between 100 ms hops"
    ),
    short_term_lufs(
        Audio,
        Control,
        doc = "Short-term (3 s) loudness in LUFS, held between 100 ms hops"
    ),
    integrated_lufs(
        Audio,
        Control,
        doc = "Gated integrated programme loudness in LUFS, held between 100 ms hops"
    )
)]
pub struct LufsMeterNode {
    /// Gated programme loudness (LUFS).
    pub integrated_lufs: f32,
    /// Latest 400 ms loudness (LUFS).
    pub momentary_lufs: f32,
    /// Latest 3 s loudness (LUFS).
    pub short_term_lufs: f32,
    pub is_bypassed: bool,
    /// Created for the first buffer's channel layout.
    meter: Option<LoudnessMeter>,
}

/// The three LUFS control outputs of a [`LufsMeterNode`] for one block.
struct LufsControlBuffers {
    momentary: AudioBuffer,
    short_term: AudioBuffer,
    integrated: AudioBuffer,
}

impl LufsControlBuffers {
    /// Buffers holding `node`'s current readings for all `frames`.
    fn holding(node: &LufsMeterNode, pool: &mut AudioBufferPool, frames: usize) -> Self {
        Self {
            momentary: constant_control_buffer(pool, frames, node.momentary_lufs),
            short_term: constant_control_buffer(pool, frames, node.short_term_lufs),
            integrated: constant_control_buffer(pool, frames, node.integrated_lufs),
        }
    }

    /// Holds `node`'s readings from `frame` to the end of the block.
    fn hold_from(&mut self, node: &LufsMeterNode, frame: usize) {
        hold_from(&mut self.momentary, frame, node.momentary_lufs);
        hold_from(&mut self.short_term, frame, node.short_term_lufs);
        hold_from(&mut self.integrated, frame, node.integrated_lufs);
    }
}

impl LufsMeterNode {
    /// `new()` function.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            integrated_lufs: LUFS_METER_FLOOR,
            momentary_lufs: LUFS_METER_FLOOR,
            short_term_lufs: LUFS_METER_FLOOR,
            is_bypassed: false,
            meter: None,
        }
    }

    /// Pre-allocates the BS.1770 loudness meter state for stereo input at `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).max(1.0);
        match &mut self.meter {
            Some(meter) if meter.channels() == DEFAULT_LUFS_CHANNELS => meter.set_sample_rate(sr),
            _ => self.meter = Some(LoudnessMeter::new(sr, DEFAULT_LUFS_CHANNELS)),
        }
    }

    pub fn process(
        &mut self,
        inputs: LufsMeterNodeInputs,
        outputs: &mut LufsMeterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let emit_scalar = should_emit_scalar_control(ctx);
        let mut controls = (!emit_scalar).then(|| LufsControlBuffers::holding(self, pool, frames));
        if let Some(buf) = inputs.r#in {
            if !self.is_bypassed && buf.channels() > 0 && frames > 0 {
                self.measure(
                    &buf,
                    frames,
                    crate::fast_math::sample_rate_f32(ctx.sample_rate),
                    controls.as_mut(),
                );
            }
            outputs.set_out(buf, pool);
        }
        if let Some(controls) = controls {
            outputs.set_momentary_lufs(controls.momentary, pool);
            outputs.set_short_term_lufs(controls.short_term, pool);
            outputs.set_integrated_lufs(controls.integrated, pool);
        } else {
            outputs.set_momentary_lufs(DataValue::Control(self.momentary_lufs), pool);
            outputs.set_short_term_lufs(DataValue::Control(self.short_term_lufs), pool);
            outputs.set_integrated_lufs(DataValue::Control(self.integrated_lufs), pool);
        }
    }

    /// Feeds `frames` of `buf` to the meter, refreshing the readings (and holding them on
    /// `controls` when audio-rate control buffers are active) at every completed 100 ms hop.
    fn measure(
        &mut self,
        buf: &AudioBuffer,
        frames: usize,
        sample_rate: f32,
        mut controls: Option<&mut LufsControlBuffers>,
    ) {
        let channels = buf.channels();
        let gain = buf.gain();
        let mut meter = match self.meter.take() {
            Some(meter) if meter.channels() == channels => meter,
            _ => {
                self.reset_readings();
                if let Some(ctrl) = controls.as_deref_mut() {
                    ctrl.hold_from(self, 0);
                }
                LoudnessMeter::new(sample_rate, channels)
            }
        };
        meter.set_sample_rate(sample_rate);
        if buf.is_silent() || gain == 0.0 {
            let avail_frames = (buf.as_raw().len() / channels.max(1)).min(frames);
            meter.push_silent_frames_with_callback(avail_frames, |m, frame_index| {
                self.momentary_lufs = lufs_control_value_f32(m.momentary_lufs_f32());
                self.short_term_lufs = lufs_control_value_f32(m.short_term_lufs_f32());
                self.integrated_lufs = lufs_control_value_f32(m.integrated_lufs_f32());
                if let Some(ctrl) = controls.as_deref_mut() {
                    ctrl.hold_from(self, frame_index);
                }
            });
        } else {
            meter.push_scaled_block_with_callback(buf.as_raw(), frames, gain, |m, frame_index| {
                self.momentary_lufs = lufs_control_value_f32(m.momentary_lufs_f32());
                self.short_term_lufs = lufs_control_value_f32(m.short_term_lufs_f32());
                self.integrated_lufs = lufs_control_value_f32(m.integrated_lufs_f32());
                if let Some(ctrl) = controls.as_deref_mut() {
                    ctrl.hold_from(self, frame_index);
                }
            });
        }
        self.meter = Some(meter);
    }

    /// Starts a new programme measurement.
    pub fn reset_impl(&mut self) {
        if let Some(meter) = &mut self.meter {
            meter.reset();
        }
        self.reset_readings();
    }

    /// Returns every reading to [`LUFS_METER_FLOOR`].
    const fn reset_readings(&mut self) {
        self.integrated_lufs = LUFS_METER_FLOOR;
        self.momentary_lufs = LUFS_METER_FLOOR;
        self.short_term_lufs = LUFS_METER_FLOOR;
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        Some(crate::status::StatusUpdate::Lufs {
            node_id: crate::graph::NodeId::new(), // Overwritten by engine
            integrated: self.integrated_lufs,
            momentary: self.momentary_lufs,
            short_term: self.short_term_lufs,
        })
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::UiTelemetrySink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }
}

impl Default for LufsMeterNode {
    fn default() -> Self {
        Self::new()
    }
}

/// Professional True Peak (Inter-Sample) Meter.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "True Peak Meter",
    doc = "docs/modules/true_peak_meter.md",
    manual_state,
    cannot_cluster
)]
#[inputs(r#in(Audio, required, doc = "Audio Input"))]
#[outputs(
    out(Audio, required, doc = "Audio Output"),
    true_peak_db(
        Audio,
        Control,
        doc = "Running maximum true peak in dBTP since the last reset, held between new peaks"
    )
)]
pub struct TruePeakMeterNode {
    /// True peak of the latest block (linear), for UI telemetry.
    pub true_peak: f32,
    pub is_bypassed: bool,
    /// Largest true peak since the last reset (linear).
    max_true_peak: f32,
    /// [`Self::max_true_peak`] in dBTP, floored at [`TRUE_PEAK_METER_FLOOR_DBTP`].
    max_true_peak_db: f32,
    /// Per-channel 4× interpolators, continuous across blocks so no inter-sample peak at a
    /// block edge is missed.
    detectors: Vec<TruePeakInterpolator>,
}

impl Default for TruePeakMeterNode {
    fn default() -> Self {
        Self {
            true_peak: 0.0,
            is_bypassed: false,
            max_true_peak: 0.0,
            max_true_peak_db: TRUE_PEAK_METER_FLOOR_DBTP,
            detectors: alloc::vec![TruePeakInterpolator::new(); PREALLOC_METER_CHANNELS],
        }
    }
}

impl TruePeakMeterNode {
    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Largest true peak since the last reset, in dBTP.
    #[must_use]
    pub const fn max_true_peak_db(&self) -> f32 {
        self.max_true_peak_db
    }

    /// Pre-allocates 4× polyphase true-peak detectors up to `PREALLOC_METER_CHANNELS`.
    pub fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {
        if self.detectors.len() < PREALLOC_METER_CHANNELS {
            self.detectors
                .resize(PREALLOC_METER_CHANNELS, TruePeakInterpolator::new());
        }
    }

    pub fn process(
        &mut self,
        inputs: TruePeakMeterNodeInputs,
        outputs: &mut TruePeakMeterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        if !self.max_true_peak.is_finite() {
            self.max_true_peak = 0.0;
        }
        if !self.max_true_peak_db.is_finite() {
            self.max_true_peak_db = TRUE_PEAK_METER_FLOOR_DBTP;
        }
        let emit_scalar = should_emit_scalar_control(ctx);
        let mut true_peak_db =
            (!emit_scalar).then(|| constant_control_buffer(pool, frames, self.max_true_peak_db));
        if let Some(mut buf) = inputs.r#in {
            if !buf.is_silent() && buf.as_raw().iter().any(|s| !s.is_finite()) {
                for s in buf.as_raw_mut() {
                    if !s.is_finite() {
                        *s = 0.0;
                    }
                }
            }
            if !self.is_bypassed {
                self.true_peak = self.track_block(&buf, frames, true_peak_db.as_mut());
            }
            outputs.set_out(buf, pool);
        }
        if let Some(true_peak_db) = true_peak_db {
            outputs.set_true_peak_db(true_peak_db, pool);
        } else {
            outputs.set_true_peak_db(DataValue::Control(self.max_true_peak_db), pool);
        }
    }

    /// True peak of `buf`, continuing the per-channel interpolators from the previous block.
    ///
    /// Every frame that raises the running maximum holds the new dBTP reading on
    /// `true_peak_db` (when present) from that frame on.
    fn track_block(
        &mut self,
        buf: &AudioBuffer,
        frames: usize,
        mut true_peak_db: Option<&mut AudioBuffer>,
    ) -> f32 {
        if buf.is_silent() || buf.channels() == 0 {
            return 0.0;
        }
        if self.detectors.len() < buf.channels() {
            self.detectors
                .resize(buf.channels(), TruePeakInterpolator::new());
        }
        let raw_gain = buf.gain();
        let gain = if raw_gain.is_finite() {
            raw_gain.abs()
        } else {
            0.0
        };
        if gain == 0.0 {
            return 0.0;
        }
        let mut raw_block_peak = 0.0_f32;
        let mut block_peak = 0.0_f32;
        for (frame_index, frame) in buf
            .as_raw()
            .chunks_exact(buf.channels())
            .take(frames)
            .enumerate()
        {
            let mut frame_raw_peak = 0.0_f32;
            for (&sample, detector) in frame.iter().zip(&mut self.detectors) {
                let clean = if sample.is_finite() { sample } else { 0.0 };
                let p = detector.push_with_threshold(clean, raw_block_peak);
                if p.is_finite() {
                    frame_raw_peak = frame_raw_peak.max(p);
                    raw_block_peak = raw_block_peak.max(p);
                } else {
                    detector.reset();
                }
            }
            let frame_peak = frame_raw_peak * gain;
            if !frame_peak.is_finite() {
                continue;
            }
            block_peak = block_peak.max(frame_peak);
            if frame_peak > self.max_true_peak {
                let cand_db = linear_to_db_floored(frame_peak, TRUE_PEAK_METER_FLOOR_DBTP);
                if cand_db.is_finite() {
                    self.max_true_peak = frame_peak;
                    self.max_true_peak_db = cand_db;
                    if let Some(ctrl) = true_peak_db.as_deref_mut() {
                        hold_from(ctrl, frame_index, self.max_true_peak_db);
                    }
                }
            }
        }
        block_peak
    }

    /// Clears the interpolator history and the running maximum.
    pub fn reset_impl(&mut self) {
        for detector in &mut self.detectors {
            detector.reset();
        }
        self.true_peak = 0.0;
        self.max_true_peak = 0.0;
        self.max_true_peak_db = TRUE_PEAK_METER_FLOOR_DBTP;
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        Some(crate::status::StatusUpdate::TruePeak(
            crate::graph::NodeId::new(),
            self.true_peak,
        ))
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::UiTelemetrySink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }
}

/// Real-time Spectrum Analyzer using FFT.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "Spectrum Analyzer",
    doc = "docs/modules/metering.md",
    manual_state,
    cannot_cluster
)]
#[inputs(r#in(Audio, required, doc = "Audio Input"))]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct SpectrumAnalyzerNode {
    pub bands: [f32; 32],
    #[cfg(all(feature = "std", feature = "time-stretch"))]
    fft_state: Option<SpectrumFftState>,
    pub is_bypassed: bool,
}

#[cfg(all(feature = "std", feature = "time-stretch"))]
#[derive(Debug)]
struct SpectrumFftState {
    input_buffer: Vec<f32>,
    window: Vec<f32>,
    scratch: Vec<Complex<f32>>,
    input_pos: usize,
}

impl SpectrumAnalyzerNode {
    /// `new()` function.
    #[cfg(all(feature = "std", feature = "time-stretch"))]
    #[must_use]
    pub fn new() -> Self {
        let fft_size = 1024;
        let mut window = vec![0.0; fft_size];
        for (i, w) in window.iter_mut().enumerate() {
            let val = 0.5
                * (1.0 - (2.0 * core::f32::consts::PI * i as f32 / (fft_size as f32 - 1.0)).cos());
            *w = val;
        }
        Self {
            bands: [0.0; 32],
            fft_state: Some(SpectrumFftState {
                input_buffer: vec![0.0; fft_size],
                window,
                scratch: vec![Complex::ZERO; fft_size],
                input_pos: 0,
            }),
            is_bypassed: false,
        }
    }

    /// `new()` function (no FFT support).
    #[cfg(not(all(feature = "std", feature = "time-stretch")))]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bands: [0.0; 32],
            is_bypassed: false,
        }
    }

    pub fn process(
        &mut self,
        inputs: SpectrumAnalyzerNodeInputs,
        outputs: &mut SpectrumAnalyzerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) {
        #[cfg(not(all(feature = "std", feature = "time-stretch")))]
        if frames == 0 && inputs.r#in.is_none() {
            return;
        }
        if self.is_bypassed {
            if let Some(buf) = inputs.r#in {
                outputs.set_out(buf, pool);
            }
            return;
        }

        if let Some(buf) = inputs.r#in {
            #[cfg(all(feature = "std", feature = "time-stretch"))]
            if let Some(state) = &mut self.fft_state {
                let raw = buf.as_raw();
                let channels = buf.channels();
                if channels == 0 || raw.is_empty() || frames == 0 {
                    outputs.set_out(buf, pool);
                    return;
                }

                let max_frames = frames.min(raw.len() / channels);
                for f in 0..max_frames {
                    // Mono-sum for analysis
                    let mut sum = 0.0;
                    for c in 0..channels {
                        let idx = f * channels + c;
                        if idx < raw.len() {
                            sum += raw[idx];
                        }
                    }
                    state.input_buffer[state.input_pos] = sum / channels as f32;
                    state.input_pos += 1;

                    if state.input_pos >= 1024 {
                        state.input_pos = 0;

                        // Prepare FFT
                        for i in 0..1024 {
                            state.scratch[i] =
                                Complex::new(state.input_buffer[i] * state.window[i], 0.0);
                        }

                        Fft1024::forward(&mut state.scratch);

                        // Bin into 32 bands
                        let mut new_bands = [0.0; 32];
                        let bin_per_band_f32 = 16.0;
                        for (band, item) in new_bands.iter_mut().enumerate() {
                            let mut sum_mag = 0.0;
                            let bin_per_band = 16;
                            for bin in 0..bin_per_band {
                                let idx = band * bin_per_band + bin;
                                sum_mag += state.scratch[idx].norm();
                            }
                            // Scale for UI (0-100)
                            let avg_mag = sum_mag / bin_per_band_f32;
                            let val = (avg_mag * 1000.0).fast_log10() * 20.0;
                            *item = (val + 60.0).clamp(0.0, 100.0);
                        }

                        // Smooth bands
                        for (band, &new_band) in self.bands.iter_mut().zip(new_bands.iter()) {
                            *band = *band * 0.8 + new_band * 0.2;
                        }
                    }
                }
            }
            outputs.set_out(buf, pool);
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        Some(crate::status::StatusUpdate::SpectrumData(
            crate::graph::NodeId::new(),
            self.bands,
        ))
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::UiTelemetrySink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }
}

impl Default for SpectrumAnalyzerNode {
    fn default() -> Self {
        Self::new()
    }
}

/// Stereo Correlation Meter (-1.0 to 1.0).
#[derive(Debug, Default)]
#[audio_node]
#[node(
    name = "Correlation Meter",
    doc = "docs/modules/metering.md",
    manual_state,
    cannot_cluster
)]
#[inputs(r#in(Audio, required, doc = "Audio Input"))]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct CorrelationMeterNode {
    pub correlation: f32,
    pub is_bypassed: bool,
}

impl CorrelationMeterNode {
    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn process(
        &mut self,
        inputs: CorrelationMeterNodeInputs,
        outputs: &mut CorrelationMeterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) {
        if self.is_bypassed {
            if let Some(buf) = inputs.r#in {
                outputs.set_out(buf, pool);
            }
            return;
        }
        if let Some(buf) = inputs.r#in {
            let channels = buf.channels();
            let raw = buf.as_raw();
            if channels >= 2 && !raw.is_empty() && frames > 0 {
                let instant_corr = if buf.is_silent() {
                    1.0
                } else {
                    let mut sum_left_right: f32 = 0.0;
                    let mut sum_left_left: f32 = 0.0;
                    let mut sum_right_right: f32 = 0.0;

                    let max_frames = frames.min(raw.len() / channels);
                    for f in 0..max_frames {
                        let l = raw[f * channels];
                        let r = raw[f * channels + 1];
                        sum_left_right += l * r;
                        sum_left_left += l * l;
                        sum_right_right += r * r;
                    }

                    let denom = (sum_left_left * sum_right_right).fast_sqrt();
                    if denom > 1e-6 {
                        sum_left_right / denom
                    } else {
                        1.0
                    }
                };
                self.correlation = self.correlation * 0.9 + instant_corr * 0.1;
            }
            outputs.set_out(buf, pool);
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        Some(crate::status::StatusUpdate::Correlation(
            crate::graph::NodeId::new(),
            self.correlation,
        ))
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::UiTelemetrySink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }
}

/// High-Resolution VU Meter (RMS + Peak).
#[derive(Debug, Default)]
#[audio_node]
#[node(
    name = "VU Meter",
    doc = "docs/modules/metering.md",
    manual_state,
    cannot_cluster
)]
#[inputs(r#in(Audio, required, doc = "Audio Input"))]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct VuMeterNode {
    pub rms: f32,
    pub peak: f32,
    pub is_bypassed: bool,
    accumulated_sq: f32,
    samples_count: usize,
    update_timer: f32,
    has_new_data: bool,
}

impl VuMeterNode {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn process(
        &mut self,
        inputs: VuMeterNodeInputs,
        outputs: &mut VuMeterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        if self.is_bypassed {
            if let Some(buf) = inputs.r#in {
                outputs.set_out(buf, pool);
            }
            return;
        }

        if let Some(buf) = inputs.r#in {
            let mut peak: f32 = 0.0;
            let mut sq_sum: f32 = 0.0;
            let channels = buf.channels();
            let num_samples = frames * channels;

            if !buf.is_silent() {
                let raw = buf.as_raw();
                for &s in raw.iter().take(num_samples) {
                    peak = peak.max(s.abs());
                    sq_sum += s * s;
                }
            }

            self.peak = self.peak * 0.8 + peak * 0.2; // Smooth peak

            self.accumulated_sq += sq_sum;
            self.samples_count += num_samples;

            // Advance timer based on frames processed
            self.update_timer += frames as f32 / crate::fast_math::sample_rate_f32(ctx.sample_rate);

            // Update RMS and trigger UI message at 60Hz (~0.0166s)
            if self.update_timer >= 1.0 / 60.0 {
                if self.samples_count > 0 {
                    let current_rms = (self.accumulated_sq / self.samples_count as f32).fast_sqrt();
                    self.rms = self.rms * 0.9 + current_rms * 0.1; // Smooth RMS
                    self.accumulated_sq = 0.0;
                    self.samples_count = 0;
                }
                self.update_timer = 0.0;
                self.has_new_data = true;
            }

            outputs.set_out(buf, pool);
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        if self.has_new_data {
            self.has_new_data = false;
            Some(crate::status::StatusUpdate::VuMeter(
                crate::graph::NodeId::new(),
                self.rms,
                self.peak,
            ))
        } else {
            None
        }
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::UiTelemetrySink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }
}

/// Serialized state for the Metering nodes.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MeteringState {
    /// Whether the metering is bypassed.
    pub is_bypassed: bool,
}

crate::impl_node_state!(MeteringState, "Metering", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if name == "bypass"
            && let Some(v) = value.as_control()
        {
            self.is_bypassed = v > 0.5;
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        if name == "bypass" {
            Some(DataValue::Control(if self.is_bypassed { 1.0 } else { 0.0 }))
        } else {
            None
        }
    }
});

#[cfg(test)]
pub(crate) mod control_test_support;
#[cfg(test)]
mod tests;
