use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
use rtrb::Producer;
use serde::{Deserialize, Serialize};

use crate::{
    fast_math::ext::MissingFloatExt,
    graph::{AudioBufferPool, DataValue, NodeSubsystemRole, ProcessContext, SendProducer},
    io::external_worker::ExternalSignalEvent,
};

/// Clone-safe wrapper around an optional lock-free [`SendProducer<ExternalSignalEvent>`].
#[derive(Debug, Default)]
pub struct CloneableSignalProducer(pub Option<SendProducer<ExternalSignalEvent>>);

// SAFETY: `SendProducer` is only accessed via `&mut self` on the audio thread.
unsafe impl Sync for CloneableSignalProducer {}

impl Clone for CloneableSignalProducer {
    fn clone(&self) -> Self {
        Self(None)
    }
}

/// Modes for Control Voltage output mapping.
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Default,
    audio_engine_macros::ParamEnum,
)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum CvOutMode {
    #[default]
    /// Linear mapping from 0.0-1.0 to min-max voltage.
    #[param_enum(tag = "linear", aliases = ["bipolar", "unipolar", "raw"])]
    Linear = 0,
    /// Input is assumed to be pitch (0.0-1.0 mapping to 0-10 octaves),
    /// output voltage is proportional to frequency (Hz/Volt).
    #[param_enum(tag = "hz_volt", aliases = ["hz_v", "pitch_to_hz_volt"])]
    PitchToHzVolt = 1,
    /// Input is assumed to be frequency (0.0-1.0 mapping to 0-20kHz),
    /// output voltage is proportional to log frequency (Volt/Octave).
    #[param_enum(tag = "v_oct", aliases = ["volt_oct", "1v_oct", "freq_to_volt_oct", "frequency_to_volt_oct"])]
    FrequencyToVoltOct = 2,
}

/// Backwards-compatible alias for [`CvOutMode`].
pub type CvMappingMode = CvOutMode;

impl From<f32> for CvOutMode {
    fn from(v: f32) -> Self {
        match v as usize {
            1 => Self::PitchToHzVolt,
            2 => Self::FrequencyToVoltOct,
            _ => Self::Linear,
        }
    }
}

/// A node that maps internal modulation buffers to physical CV ranges.
#[audio_node]
#[node(name = "CV Out", doc = "docs/modules/cv_out.md")]
#[inputs(r#in(
    Control,
    Audio,
    Automation,
    required,
    doc = "Modulation input (0.0 to 1.0)."
))]
#[outputs(out(Audio, required, doc = "CV Audio output."))]
#[derive(Debug, Clone)]
pub struct ControlVoltageOutNode {
    #[parameter(label = "Min Voltage", default = 0.0, min = -10.0, max = 10.0)]
    pub min_voltage: f32,
    #[parameter(label = "Max Voltage", default = 5.0, min = -10.0, max = 10.0)]
    pub max_voltage: f32,
    #[parameter(label = "Interface Max Voltage", default = 10.0, min = 0.1, max = 20.0)]
    pub interface_max_voltage: f32,
    #[parameter(label = "Base Frequency", default = 440.0, min = 1.0, max = 20000.0)]
    pub base_frequency: f32,
    #[parameter(label = "Mode", enum_type = CvOutMode, default = 0.0)]
    pub mode: f32,
    #[parameter(label = "Channel", default = 1.0, min = 1.0, max = 32.0)]
    pub channel: f32,
    pub in_samples: Vec<f32>,
    /// Registered endpoint index in [`crate::io::external_worker::ExternalEndpointRegistry`].
    pub endpoint_id: u16,
    /// 1-based hardware CV output channel.
    pub hardware_channel: u8,
    /// Manual bypass flag.
    pub is_bypassed: bool,
    /// Optional lock-free SPSC ring buffer producer to `crate::io::external_worker::ExternalIoWorker`.
    pub producer: CloneableSignalProducer,
}

/// Initial capacity for the scratch `in_samples` buffer.
const INITIAL_SCRATCH_FRAMES: usize = 8192;

impl Default for ControlVoltageOutNode {
    fn default() -> Self {
        Self {
            min_voltage: 0.0,
            max_voltage: 5.0,
            interface_max_voltage: 10.0,
            base_frequency: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            mode: 0.0,
            channel: 1.0,
            in_samples: vec![0.0; INITIAL_SCRATCH_FRAMES],
            endpoint_id: 0,
            hardware_channel: 1,
            is_bypassed: false,
            producer: CloneableSignalProducer(None),
        }
    }
}

impl ControlVoltageOutNode {
    /// Creates a `ControlVoltageOutNode` bound to `endpoint_id` and an optional lock-free producer.
    #[must_use]
    pub fn new(endpoint_id: u16, producer: Option<Producer<ExternalSignalEvent>>) -> Self {
        Self {
            endpoint_id,
            producer: CloneableSignalProducer(producer.map(SendProducer)),
            ..Self::default()
        }
    }

    /// Attaches or replaces the lock-free `rtrb::Producer<ExternalSignalEvent>`.
    pub fn set_producer(&mut self, producer: Option<Producer<ExternalSignalEvent>>) {
        self.producer = CloneableSignalProducer(producer.map(SendProducer));
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> NodeSubsystemRole {
        NodeSubsystemRole::ExternalSignalSink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }

    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        if self.in_samples.capacity() < max_frames {
            self.in_samples = alloc::vec![0.0; max_frames];
        } else {
            self.in_samples.resize(max_frames, 0.0);
        }
    }
    pub(crate) fn process(
        &mut self,
        inputs: ControlVoltageOutNodeInputs,
        outputs: &mut ControlVoltageOutNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, context.channels);
        let mode = self.mode_enum();
        let safe_frames = frames.min(self.in_samples.len());
        let in_samples = &mut self.in_samples[..safe_frames];

        if let Some(val) = inputs.r#in {
            match &val {
                DataValue::Audio(buf) => {
                    let channels = buf.channels();
                    let raw = buf.as_raw();
                    for (i, sample) in in_samples
                        .iter_mut()
                        .enumerate()
                        .take(frames.min(buf.frames()))
                    {
                        *sample = raw[i * channels] * buf.gain;
                    }
                }
                DataValue::Automation(buf) => {
                    let raw = buf.as_raw();
                    for (i, sample) in in_samples
                        .iter_mut()
                        .enumerate()
                        .take(frames.min(raw.len()))
                    {
                        *sample = raw[i];
                    }
                }
                DataValue::Control(v) => {
                    in_samples.fill(*v);
                }
                _ => {
                    in_samples.fill(0.0);
                }
            }
            val.recycle(pool);
        } else {
            in_samples.fill(0.0);
        }

        let out_raw = out_buf.as_raw_mut();
        let channels = context.channels;
        let mut last_voltage = 0.0_f32;
        let mut last_in = 0.0_f32;

        for i in 0..safe_frames {
            let in_val = in_samples[i].clamp(0.0, 1.0);
            let voltage = match mode {
                CvOutMode::Linear => {
                    self.min_voltage + (self.max_voltage - self.min_voltage) * in_val
                }
                CvOutMode::PitchToHzVolt => {
                    self.min_voltage
                        + (self.max_voltage - self.min_voltage)
                            * (MissingFloatExt::exp2(in_val * 10.0) - 1.0)
                            / 1023.0
                }
                CvOutMode::FrequencyToVoltOct => {
                    let f = 20.0 + in_val * 19980.0;
                    libm::log2f(f / self.base_frequency)
                }
            };

            let v_lo = self.min_voltage.min(self.max_voltage);
            let v_hi = self.min_voltage.max(self.max_voltage);
            let clamped_voltage = voltage.clamp(v_lo, v_hi);
            let digital_sample = clamped_voltage / self.interface_max_voltage;
            let clamped_digital = digital_sample.clamp(-1.0, 1.0);
            last_voltage = clamped_voltage;
            last_in = in_val;

            for ch in 0..channels {
                out_raw[i * channels + ch] = clamped_digital;
            }
        }

        if !self.is_bypassed
            && let Some(prod) = self.producer.0.as_mut()
        {
            let hw_ch = if self.hardware_channel == 1 {
                libm::roundf(self.channel).clamp(1.0, 32.0) as u8
            } else {
                self.hardware_channel
            };
            let ev = ExternalSignalEvent::cv_sample(
                context.transport.position_samples.max(0) as u64,
                self.endpoint_id,
                hw_ch,
                last_voltage,
                if last_in > 0.5 { 5.0 } else { 0.0 },
                last_in,
                0.0,
            );
            let _pushed = crate::io::external_worker::try_push_external_signal(&mut prod.0, ev);
        }

        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_cv_out_process() {
        let mut node = ControlVoltageOutNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let mut batch = pool.get_data_batch(1);
        let mut in_samples = pool.get_audio_buffer_zeroed(128, 1);
        in_samples.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(in_samples));

        let outputs = node.process_buffer(batch, 128, &mut pool, &context);

        let out_buf = outputs[0usize].as_audio().unwrap();
        assert_eq!(out_buf.frames(), 128);
        assert_eq!(out_buf.channels(), 1);

        assert_eq!(out_buf.as_raw()[0], 0.25);
    }

    #[test]
    fn test_cv_out_linear_zero_input_gives_min_voltage() {
        let mut node = ControlVoltageOutNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let mut batch = pool.get_data_batch(1);
        let in_buf = pool.get_audio_buffer_zeroed(64, 1);
        batch.push(DataValue::Audio(in_buf));

        let outputs = node.process_buffer(batch, 64, &mut pool, &context);
        let out_buf = outputs[0usize].as_audio().unwrap();

        // Input 0.0 => voltage = min_voltage (0.0) => digital = 0.0/10.0 = 0.0
        assert!(
            out_buf.as_raw()[0].abs() < f32::EPSILON,
            "Zero input in linear mode should produce ~0.0, got {}",
            out_buf.as_raw()[0]
        );
    }

    #[test]
    fn test_cv_out_linear_full_input_gives_max_voltage() {
        let mut node = ControlVoltageOutNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let mut batch = pool.get_data_batch(1);
        let mut in_buf = pool.get_audio_buffer_zeroed(64, 1);
        in_buf.as_raw_mut().fill(1.0);
        batch.push(DataValue::Audio(in_buf));

        let outputs = node.process_buffer(batch, 64, &mut pool, &context);
        let out_buf = outputs[0usize].as_audio().unwrap();

        // Input 1.0 => voltage = max_voltage (5.0) => digital = 5.0/10.0 = 0.5
        assert!(
            (out_buf.as_raw()[0] - 0.5).abs() < 0.01,
            "Full input in linear mode should produce ~0.5, got {}",
            out_buf.as_raw()[0]
        );
    }

    #[test]
    fn test_cv_out_no_input_produces_zero() {
        let mut node = ControlVoltageOutNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let batch = pool.get_data_batch(0);
        let outputs = node.process_buffer(batch, 64, &mut pool, &context);
        let out_buf = outputs[0usize].as_audio().unwrap();

        for &sample in out_buf.as_raw() {
            assert!(
                sample.abs() < f32::EPSILON,
                "No input should produce zero, got {sample}"
            );
        }
    }

    #[test]
    fn test_cv_out_mapping_mode_from_f32() {
        assert_eq!(CvMappingMode::from(0.0), CvMappingMode::Linear);
        assert_eq!(CvMappingMode::from(1.0), CvMappingMode::PitchToHzVolt);
        assert_eq!(CvMappingMode::from(2.0), CvMappingMode::FrequencyToVoltOct);
        // Out of range defaults to Linear
        assert_eq!(CvMappingMode::from(99.0), CvMappingMode::Linear);
    }
}
