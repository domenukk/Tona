//! Real-time-safe `440 Hz` calibration test tone generator and `GraphNode` (`M25.3`).
//!
//! Designed for zero heap allocations inside the `cpal` real-time audio callback:
//! all control parameters cross thread boundaries via lock-free atomics, and all
//! audio buffers are mutated in place or acquired from the pre-allocated [`AudioBufferPool`].

use std::{
    f64::consts::TAU,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
};

use audio_engine::{
    NodeId,
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition,
        PortType, ProcessContext,
    },
    impl_graph_node_as_any,
};

/// Canonical calibration reference frequency (`440.0 Hz`, A4).
pub const CALIBRATION_TEST_TONE_HZ: f32 = 440.0;

/// Safe calibration reference amplitude (`0.125`, `-18.06 dBFS`).
pub const CALIBRATION_TEST_TONE_AMPLITUDE: f32 = 0.125;

/// Safe calibration ceiling amplitude (`0.5`, `-6.02 dBFS`) preventing accidental speaker overload.
const MAX_SAFE_CALIBRATION_AMPLITUDE: f32 = 0.5;

/// Minimum audible frequency (`20.0 Hz`).
const MIN_CALIBRATION_HZ: f32 = 20.0;

/// Maximum audible frequency (`20_000.0 Hz`).
const MAX_CALIBRATION_HZ: f32 = 20_000.0;

/// Click-suppression linear fade ramp length in frames (`64` samples, ~1.3 ms at 48 kHz).
const ENVELOPE_RAMP_FRAMES: f32 = 64.0;

/// Returns the reserved post-master [`NodeId`] for the native calibration test tone stage.
pub(super) fn calibration_tone_node_id() -> NodeId {
    static NODE_ID: OnceLock<NodeId> = OnceLock::new();
    *NODE_ID.get_or_init(NodeId::new)
}

/// Converts a calibration level in dBFS to a clamped safe linear amplitude.
#[must_use]
pub fn db_to_safe_calibration_amplitude(level_db: f32) -> f32 {
    if !level_db.is_finite() || level_db <= -96.0 {
        return 0.0;
    }
    if (level_db - (-18.0)).abs() < 0.1 {
        return CALIBRATION_TEST_TONE_AMPLITUDE;
    }
    (10.0_f32.powf(level_db / 20.0)).clamp(0.0, MAX_SAFE_CALIBRATION_AMPLITUDE)
}

/// Lock-free atomic control block shared between `StudioWorkerHandle` and `CalibrationTestToneNode`.
#[derive(Debug)]
pub struct CalibrationTestToneControl {
    enabled: AtomicBool,
    frequency_hz_bits: AtomicU32,
    amplitude_bits: AtomicU32,
    rendered_frames: AtomicU64,
}

impl Default for CalibrationTestToneControl {
    fn default() -> Self {
        Self::new()
    }
}

impl CalibrationTestToneControl {
    /// Creates a disabled control block pre-configured to `440 Hz` at `-18 dBFS` (`0.125`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            frequency_hz_bits: AtomicU32::new(CALIBRATION_TEST_TONE_HZ.to_bits()),
            amplitude_bits: AtomicU32::new(CALIBRATION_TEST_TONE_AMPLITUDE.to_bits()),
            rendered_frames: AtomicU64::new(0),
        }
    }

    /// Enables or disables the calibration test tone, optionally updating frequency and level.
    pub fn configure(&self, enabled: bool, frequency_hz: Option<f32>, level_db: Option<f32>) {
        if let Some(freq) = frequency_hz
            && freq.is_finite()
        {
            let clamped = freq.clamp(MIN_CALIBRATION_HZ, MAX_CALIBRATION_HZ);
            self.frequency_hz_bits
                .store(clamped.to_bits(), Ordering::Relaxed);
        }
        if let Some(db) = level_db {
            let amp = db_to_safe_calibration_amplitude(db);
            self.amplitude_bits.store(amp.to_bits(), Ordering::Relaxed);
        } else if enabled && self.amplitude() <= 0.0 {
            self.amplitude_bits
                .store(CALIBRATION_TEST_TONE_AMPLITUDE.to_bits(), Ordering::Relaxed);
        }
        self.enabled.store(enabled, Ordering::Release);
    }

    /// Sets the enabled flag directly.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    /// Returns `true` when the calibration test tone is currently enabled.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// Returns the active oscillator frequency in Hz.
    #[must_use]
    pub fn frequency_hz(&self) -> f32 {
        f32::from_bits(self.frequency_hz_bits.load(Ordering::Relaxed))
    }

    /// Returns the active linear peak amplitude (`0.125` = `-18 dBFS` by default).
    #[must_use]
    pub fn amplitude(&self) -> f32 {
        f32::from_bits(self.amplitude_bits.load(Ordering::Relaxed))
    }

    /// Returns the cumulative number of active calibration tone frames rendered by the DSP node.
    #[must_use]
    pub fn rendered_frames(&self) -> u64 {
        self.rendered_frames.load(Ordering::Relaxed)
    }

    pub(super) fn record_rendered_frames(&self, frames: u64) {
        self.rendered_frames.fetch_add(frames, Ordering::Relaxed);
    }
}

/// Real-time-safe (`0` heap allocations) phase-continuous sine wave generator.
#[derive(Debug, Clone)]
pub struct CalibrationTestToneGenerator {
    phase: f64,
    sample_rate: f64,
    envelope: f32,
}

impl CalibrationTestToneGenerator {
    /// Creates a new generator configured for `sample_rate` Hz.
    #[must_use]
    pub const fn new(sample_rate: f64) -> Self {
        Self {
            phase: 0.0,
            sample_rate: sample_rate.max(8_000.0),
            envelope: 0.0,
        }
    }

    /// Updates the sample rate without resetting oscillator phase.
    pub fn set_sample_rate(&mut self, sample_rate: f64) {
        if sample_rate.is_finite() && sample_rate > 0.0 {
            self.sample_rate = sample_rate;
        }
    }

    /// Resets oscillator phase and fade envelope to zero.
    pub const fn reset(&mut self) {
        self.phase = 0.0;
        self.envelope = 0.0;
    }

    /// Returns `true` if the click-free release ramp is still decaying toward zero.
    #[must_use]
    pub fn is_active(&self, enabled: bool) -> bool {
        enabled || self.envelope > 1e-6
    }

    /// Mixes (adds) the calibration sine wave into `interleaved_pcm` (`0` heap allocations).
    ///
    /// Returns the number of non-zero tone frames mixed into `interleaved_pcm`.
    pub fn mix_into_interleaved(
        &mut self,
        enabled: bool,
        frequency_hz: f32,
        amplitude: f32,
        channels: usize,
        interleaved_pcm: &mut [f32],
    ) -> usize {
        if channels == 0 || interleaved_pcm.is_empty() || (!enabled && self.envelope <= 1e-6) {
            if !enabled {
                self.envelope = 0.0;
                self.phase = 0.0;
            }
            return 0;
        }

        let freq = f64::from(frequency_hz.clamp(MIN_CALIBRATION_HZ, MAX_CALIBRATION_HZ));
        let amp = amplitude.clamp(0.0, MAX_SAFE_CALIBRATION_AMPLITUDE);
        let phase_inc = (TAU * freq) / self.sample_rate;
        let ramp_step = 1.0 / ENVELOPE_RAMP_FRAMES;
        let mut active_frames = 0usize;

        for frame in interleaved_pcm.chunks_mut(channels) {
            if enabled {
                self.envelope = (self.envelope + ramp_step).min(1.0);
            } else {
                self.envelope = (self.envelope - ramp_step).max(0.0);
            }
            if self.envelope <= 1e-6 && !enabled {
                self.envelope = 0.0;
                self.phase = 0.0;
                break;
            }

            let sample = (self.phase.sin() as f32) * amp * self.envelope;
            self.phase += phase_inc;
            if self.phase >= TAU {
                self.phase -= TAU;
            }
            for ch_sample in frame.iter_mut() {
                *ch_sample += sample;
            }
            active_frames += 1;
        }

        active_frames
    }

    /// Fills `interleaved_pcm` exclusively with the calibration sine wave (`0` heap allocations).
    pub fn render_into_interleaved(
        &mut self,
        enabled: bool,
        frequency_hz: f32,
        amplitude: f32,
        channels: usize,
        interleaved_pcm: &mut [f32],
    ) -> usize {
        interleaved_pcm.fill(0.0);
        self.mix_into_interleaved(enabled, frequency_hz, amplitude, channels, interleaved_pcm)
    }
}

/// Post-master [`GraphNode`] injecting the `440 Hz` `-18 dBFS` calibration tone inside the `cpal`
/// audio graph with `0` heap allocations in [`GraphNode::process_buffer`].
#[derive(Debug)]
pub(super) struct CalibrationTestToneNode {
    control: Arc<CalibrationTestToneControl>,
    generator: CalibrationTestToneGenerator,
}

impl CalibrationTestToneNode {
    #[must_use]
    pub(super) const fn new(control: Arc<CalibrationTestToneControl>, sample_rate: f64) -> Self {
        Self {
            control,
            generator: CalibrationTestToneGenerator::new(sample_rate),
        }
    }

    #[must_use]
    pub(super) fn node_definition() -> NodeDefinition {
        NodeDefinition {
            name: String::from("CalibrationTestTone"),
            inputs: vec![PortDefinition {
                name: String::from("In"),
                data_types: vec![DataType::Audio],
                documentation: String::from("Master stereo bus passthrough input"),
                required: PortType::Optional,
                group: None,
                group_index: None,
            }],
            outputs: vec![PortDefinition {
                name: String::from("Out"),
                data_types: vec![DataType::Audio],
                documentation: String::from(
                    "Master stereo output summed with 440 Hz calibration tone",
                ),
                required: PortType::Mandatory,
                group: None,
                group_index: None,
            }],
        }
    }
}

impl GraphNode for CalibrationTestToneNode {
    impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        Self::node_definition()
    }

    fn can_cluster(&self) -> bool {
        false
    }

    fn is_generator(&self) -> bool {
        self.generator.is_active(self.control.is_enabled())
    }

    fn activate(&mut self, sample_rate: f64, _max_frames: usize) {
        self.generator.set_sample_rate(sample_rate);
    }

    fn reset(&mut self) {
        self.generator.reset();
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let enabled = self.control.is_enabled();
        if !self.generator.is_active(enabled) {
            if matches!(inputs.get(0), Some(DataValue::Audio(_))) {
                return inputs;
            }
            inputs.return_to_pool(pool);
            let mut silent_buf = pool.get_audio_buffer(frames, 2);
            silent_buf.make_silent();
            let mut out = pool.get_data_batch(1);
            out.push(DataValue::Audio(silent_buf));
            return out;
        }

        let mut out_buf = match inputs.take(0) {
            Some(DataValue::Audio(mut in_buf))
                if in_buf.channels() > 0 && in_buf.frames() == frames =>
            {
                if in_buf.is_silent() {
                    in_buf.as_raw_mut().fill(0.0);
                } else if (in_buf.gain - 1.0).abs() > 1e-6 {
                    let g = in_buf.gain;
                    for s in in_buf.as_raw_mut() {
                        *s *= g;
                    }
                    in_buf.gain = 1.0;
                }
                in_buf
            }
            Some(DataValue::Audio(other_buf)) => {
                other_buf.recycle(pool);
                let mut fresh = pool.get_audio_buffer(frames, 2);
                fresh.as_raw_mut().fill(0.0);
                fresh
            }
            _ => {
                let mut fresh = pool.get_audio_buffer(frames, 2);
                fresh.as_raw_mut().fill(0.0);
                fresh
            }
        };
        inputs.return_to_pool(pool);

        let channels = out_buf.channels().max(1);
        let freq = self.control.frequency_hz();
        let amp = self.control.amplitude();
        let mixed =
            self.generator
                .mix_into_interleaved(enabled, freq, amp, channels, out_buf.as_raw_mut());
        if mixed > 0 {
            self.control.record_rendered_frames(mixed as u64);
        }

        let mut out = pool.get_data_batch(1);
        out.push(DataValue::Audio(out_buf));
        out
    }
}
