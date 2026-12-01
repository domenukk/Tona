use alloc::{boxed::Box, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    graph::{AudioBuffer, AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    resample::{Downsampler, OversampleMode as ResamplePhaseMode, Upsampler},
};

/// `OversampleFactor` enum (`#2x | #4x | #8x`).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, audio_engine_macros::ParamEnum)]
pub enum OversampleFactor {
    #[default]
    #[param_enum(tag = "2x", aliases = ["x2"])]
    X2 = 0,
    #[param_enum(tag = "4x", aliases = ["x4"])]
    X4 = 1,
    #[param_enum(tag = "8x", aliases = ["x8"])]
    X8 = 2,
}

impl OversampleFactor {
    /// `to_usize(self)` function.
    #[must_use]
    pub const fn to_usize(self) -> usize {
        match self {
            Self::X2 => 2,
            Self::X4 => 4,
            Self::X8 => 8,
        }
    }

    /// `to_u32(self)` function.
    #[must_use]
    pub const fn to_u32(self) -> u32 {
        match self {
            Self::X2 => 2,
            Self::X4 => 4,
            Self::X8 => 8,
        }
    }

    /// `stages(self)` function.
    #[must_use]
    pub const fn stages(self) -> usize {
        match self {
            Self::X2 => 1,
            Self::X4 => 2,
            Self::X8 => 3,
        }
    }
}

/// Phase response mode for multi-stage half-band oversampling (`#iir | #fir`).
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
    audio_engine_macros::ParamEnum,
)]
pub enum OversampleMode {
    /// Minimum-phase 2-branch parallel allpass polyphase IIR (HIIR) cascade.
    #[default]
    #[param_enum(tag = "iir", aliases = ["min_phase", "minimum_phase", "hiir"])]
    MinimumPhaseIir = 0,
    /// Symmetric linear-phase half-band FIR cascade.
    #[param_enum(tag = "fir", aliases = ["linear_phase", "linear"])]
    LinearPhaseFir = 1,
}

impl OversampleMode {
    /// Converts into the underlying `crate::resample::OversampleMode`.
    #[inline]
    #[must_use]
    pub const fn to_resample_mode(self) -> ResamplePhaseMode {
        match self {
            Self::MinimumPhaseIir => ResamplePhaseMode::MinimumPhaseIir,
            Self::LinearPhaseFir => ResamplePhaseMode::LinearPhaseFir,
        }
    }

    /// Returns the integer group-delay latency in base-rate samples for `factor` (`2, 4, 8`).
    #[inline]
    #[must_use]
    pub const fn latency_samples(self, factor: usize) -> u32 {
        self.to_resample_mode().latency_samples(factor)
    }
}

/// A node that oversamples its inner node by a variable factor.
///
/// It upsamples inputs, processes them with the inner node at the higher sample rate,
/// and then downsamples the outputs. This is useful for reducing aliasing in non-linear
/// processes like distortion or waveshaping.
#[audio_node]
#[node(
    name = "Oversample",
    doc = "docs/modules/oversample.md",
    transparent_wrapper = "inner"
)]
#[derive(Debug)]
pub struct OversampleNode {
    inner: Box<dyn GraphNode>,
    factor: OversampleFactor,
    mode: OversampleMode,
    #[parameter(label = "Oversample Mode", enum_type = OversampleMode, default = 0.0)]
    pub oversample_mode: f32,
    #[parameter(label = "Factor", enum_type = OversampleFactor, default = 0.0)]
    pub factor_param: f32,
    /// Per-input, per-channel upsamplers.
    /// Index: [Input Index][Channel Index][Stage]
    input_upsamplers: Vec<Vec<Vec<Upsampler>>>,
    /// Per-output, per-channel downsamplers.
    /// Index: [Output Index][Channel Index][Stage]
    output_downsamplers: Vec<Vec<Vec<Downsampler>>>,
}

impl OversampleNode {
    /// `new(inner` function.
    #[must_use]
    pub fn new(inner: Box<dyn GraphNode>) -> Self {
        Self::new_with_factor(inner, OversampleFactor::X2)
    }

    /// `new_with_factor(inner` function.
    #[must_use]
    pub fn new_with_factor(inner: Box<dyn GraphNode>, factor: OversampleFactor) -> Self {
        Self::new_with_factor_and_mode(inner, factor, OversampleMode::MinimumPhaseIir)
    }

    /// Creates an `OversampleNode` with an explicit [`OversampleFactor`] and [`OversampleMode`].
    #[must_use]
    pub fn new_with_factor_and_mode(
        mut inner: Box<dyn GraphNode>,
        factor: OversampleFactor,
        mode: OversampleMode,
    ) -> Self {
        inner.set_parameter("oversample", DataValue::Control(0.0));
        let def = inner.definition();
        let num_in = def.inputs.len().max(4);
        let num_out = def.outputs.len().max(4);
        let mut node = Self {
            inner,
            factor,
            mode,
            oversample_mode: mode as u8 as f32,
            factor_param: factor as u8 as f32,
            input_upsamplers: Vec::with_capacity(num_in),
            output_downsamplers: Vec::with_capacity(num_out),
        };
        for in_idx in 0..num_in {
            node.ensure_input_upsamplers(in_idx, 8);
        }
        for out_idx in 0..num_out {
            node.ensure_output_downsamplers(out_idx, 8);
        }
        node
    }

    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        let factor = self.factor.to_usize();
        self.inner
            .activate(sample_rate * (factor as f64), max_frames * factor);
        let def = self.inner.definition();
        let num_in = def.inputs.len().max(4);
        let num_out = def.outputs.len().max(4);
        for in_idx in 0..num_in {
            self.ensure_input_upsamplers(in_idx, 8);
        }
        for out_idx in 0..num_out {
            self.ensure_output_downsamplers(out_idx, 8);
        }
    }

    /// Returns the active [`OversampleMode`].
    #[must_use]
    pub const fn mode(&self) -> OversampleMode {
        self.mode
    }

    /// Updates the [`OversampleMode`] across all stage upsamplers and downsamplers.
    pub fn set_mode(&mut self, mode: OversampleMode) {
        self.mode = mode;
        self.oversample_mode = mode as u8 as f32;
        let rs_mode = mode.to_resample_mode();
        for port in &mut self.input_upsamplers {
            for ch in port {
                for up in ch {
                    up.set_mode(rs_mode);
                }
            }
        }
        for port in &mut self.output_downsamplers {
            for ch in port {
                for down in ch {
                    down.set_mode(rs_mode);
                }
            }
        }
    }

    fn sync_active_mode(&mut self) {
        let target_mode = self.oversample_mode_enum();
        if target_mode != self.mode {
            self.mode = target_mode;
            let rs_mode = target_mode.to_resample_mode();
            for port in &mut self.input_upsamplers {
                for ch in port {
                    for up in ch {
                        up.set_mode(rs_mode);
                    }
                }
            }
            for port in &mut self.output_downsamplers {
                for ch in port {
                    for down in ch {
                        down.set_mode(rs_mode);
                    }
                }
            }
        }
    }

    fn sync_active_factor(&mut self) {
        let target_factor = self.factor_param_enum();
        if target_factor != self.factor {
            self.factor = target_factor;
            self.reset_impl();
        }
    }

    /// Synchronizes `self.mode` and `self.factor` with `oversample_mode` and `factor_param`
    /// without overwriting the underlying `#[parameter]` fields (avoiding per-block reset
    /// thrashing when wrapper parameters are continuously modulated).
    fn sync_active_mode_and_factor(&mut self) {
        self.sync_active_mode();
        self.sync_active_factor();
    }

    /// Synchronizes `mode` or `factor` strictly for the modified wrapper `#[parameter]`.
    pub fn set_parameter_impl(&mut self, name: &str, _value: DataValue) {
        match name {
            Self::PARAM_OVERSAMPLE_MODE => self.sync_active_mode(),
            Self::PARAM_FACTOR_PARAM => self.sync_active_factor(),
            _ => {}
        }
    }

    /// Resets the inner node and all stage upsamplers and downsamplers.
    pub fn reset_impl(&mut self) {
        self.inner.reset();
        for port in &mut self.input_upsamplers {
            for ch in port {
                for up in ch {
                    up.reset();
                }
            }
        }
        for port in &mut self.output_downsamplers {
            for ch in port {
                for down in ch {
                    down.reset();
                }
            }
        }
    }

    /// Resets the inner node and all stage upsamplers and downsamplers.
    pub fn reset(&mut self) {
        self.reset_impl();
    }

    fn ensure_input_upsamplers(&mut self, input_idx: usize, channels: usize) {
        if self.input_upsamplers.len() <= input_idx {
            self.input_upsamplers.resize(input_idx + 1, Vec::new());
        }
        let channel_upsamplers = &mut self.input_upsamplers[input_idx];
        if channel_upsamplers.len() < channels {
            channel_upsamplers.resize(channels, Vec::new());
        }
        let max_stages = OversampleFactor::X8.stages();
        let rs_mode = self.mode.to_resample_mode();
        for upsamplers in channel_upsamplers.iter_mut().take(channels) {
            if upsamplers.len() < max_stages {
                upsamplers.resize_with(max_stages, || Upsampler::new_with_mode(rs_mode));
            }
            for up in upsamplers.iter_mut() {
                up.set_mode(rs_mode);
            }
        }
    }

    fn ensure_output_downsamplers(&mut self, output_idx: usize, channels: usize) {
        if self.output_downsamplers.len() <= output_idx {
            self.output_downsamplers.resize(output_idx + 1, Vec::new());
        }
        let channel_downsamplers = &mut self.output_downsamplers[output_idx];
        if channel_downsamplers.len() < channels {
            channel_downsamplers.resize(channels, Vec::new());
        }
        let max_stages = OversampleFactor::X8.stages();
        let rs_mode = self.mode.to_resample_mode();
        for downsamplers in channel_downsamplers.iter_mut().take(channels) {
            if downsamplers.len() < max_stages {
                downsamplers.resize_with(max_stages, || Downsampler::new_with_mode(rs_mode));
            }
            for down in downsamplers.iter_mut() {
                down.set_mode(rs_mode);
            }
        }
    }
}
impl OversampleNode {
    #[must_use]
    pub const fn is_heavy_impl(&self) -> bool {
        // Oversampling makes it strictly heavier + inner heavy
        true
    }

    /// Returns the total PDC latency in base-rate samples.
    #[must_use]
    pub fn get_latency(&self) -> u32 {
        self.latency_samples_impl()
    }

    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        let factor = self.factor.to_u32();
        let inner_lat = self.inner.latency_samples() / factor;
        inner_lat.saturating_add(self.mode.latency_samples(self.factor.to_usize()))
    }
    pub fn process_buffer_impl(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) -> DataBatch {
        self.sync_active_mode_and_factor();
        let factor = self.factor.to_usize();
        let upsampled_frames = frames * factor;

        // 1. Upsample inputs
        let upsampled_inputs = self.upsample_inputs(&mut inputs, frames, pool);
        inputs.return_to_pool(pool);

        // 2. Process inner node at upsampled rate
        let mut inner_context = *context;
        inner_context.sample_rate *= factor as f64;
        inner_context.delta_time /= factor as f32;
        let node_batch = DataBatch::new(upsampled_inputs);
        let mut inner_outputs =
            self.inner
                .process_buffer(node_batch, upsampled_frames, pool, &inner_context);

        // 3. Downsample outputs
        let final_outputs =
            self.downsample_outputs(&mut inner_outputs, frames, upsampled_frames, pool);
        inner_outputs.return_to_pool(pool);
        DataBatch::new(final_outputs)
    }

    /// Upsamples all input values, applying multi-stage resampling for audio.
    fn upsample_inputs(
        &mut self,
        inputs: &mut DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
    ) -> alloc::vec::Vec<DataValue> {
        let factor = self.factor.to_usize();
        let factor_u32 = self.factor.to_u32();
        let upsampled_frames = frames * factor;
        let mut upsampled = pool.get_data_value_vec(inputs.len());

        for (i, input) in inputs.drain_all().enumerate() {
            match input {
                DataValue::Audio(buf) => {
                    let channels = buf.channels();
                    if channels == 0 {
                        upsampled
                            .push(DataValue::Audio(pool.get_audio_buffer(upsampled_frames, 0)));
                        pool.return_audio_buffer(buf);
                        continue;
                    }
                    self.ensure_input_upsamplers(i, channels);
                    let result = self.resample_audio_stages(buf, frames, channels, true, i, pool);
                    upsampled.push(DataValue::Audio(result));
                }
                DataValue::Midi(events) => {
                    upsampled.push(DataValue::Midi(Self::scale_midi_timing(
                        events, factor_u32, true, pool,
                    )));
                }
                DataValue::Control(val) => upsampled.push(DataValue::Control(val)),
                DataValue::Asset(a) => upsampled.push(DataValue::Asset(a)),
                DataValue::MemoryBuffer(b) => upsampled.push(DataValue::MemoryBuffer(b)),
                DataValue::Automation(buf) => {
                    let mut up_audio = pool.get_audio_buffer(upsampled_frames, 1);
                    let src = buf.as_raw();
                    let src_len = src.len().min(frames);
                    let dst = up_audio.as_raw_mut();
                    if src_len == 0 {
                        dst.fill(0.0);
                    } else {
                        let inv_factor = 1.0 / (factor as f32);
                        for f in 0..frames {
                            let v0 = src[f.min(src_len - 1)];
                            let v1 = src[(f + 1).min(src_len - 1)];
                            let dv = (v1 - v0) * inv_factor;
                            let base = f * factor;
                            for s in 0..factor {
                                dst[base + s] = v0 + dv * (s as f32);
                            }
                        }
                    }
                    buf.recycle(pool);
                    upsampled.push(DataValue::Automation(crate::graph::AutomationBuffer {
                        audio: up_audio,
                    }));
                }
                DataValue::None => upsampled.push(DataValue::None),
            }
        }
        upsampled
    }

    /// Downsamples all output values back to original sample rate.
    fn downsample_outputs(
        &mut self,
        outputs: &mut DataBatch,
        frames: usize,
        upsampled_frames: usize,
        pool: &mut AudioBufferPool,
    ) -> alloc::vec::Vec<DataValue> {
        let factor = self.factor.to_usize();
        let factor_u32 = self.factor.to_u32();
        let mut final_outputs = pool.get_data_value_vec(outputs.len());

        for (i, output) in outputs.drain_all().enumerate() {
            match output {
                DataValue::Audio(buf) => {
                    let channels = buf.channels();
                    if channels == 0 {
                        final_outputs.push(DataValue::Audio(pool.get_audio_buffer(frames, 0)));
                        pool.return_audio_buffer(buf);
                        continue;
                    }
                    self.ensure_output_downsamplers(i, channels);
                    let result =
                        self.resample_audio_stages(buf, upsampled_frames, channels, false, i, pool);
                    final_outputs.push(DataValue::Audio(result));
                }
                DataValue::Midi(events) => {
                    final_outputs.push(DataValue::Midi(Self::scale_midi_timing(
                        events, factor_u32, false, pool,
                    )));
                }
                DataValue::Automation(buf) => {
                    let mut down_audio = pool.get_audio_buffer(frames, 1);
                    let src = buf.as_raw();
                    let dst = down_audio.as_raw_mut();
                    if src.is_empty() {
                        dst.fill(0.0);
                    } else {
                        for (f, slot) in dst.iter_mut().enumerate().take(frames) {
                            *slot = src[(f * factor).min(src.len() - 1)];
                        }
                    }
                    buf.recycle(pool);
                    final_outputs.push(DataValue::Automation(crate::graph::AutomationBuffer {
                        audio: down_audio,
                    }));
                }
                output @ (DataValue::Control(_)
                | DataValue::Asset(_)
                | DataValue::MemoryBuffer(_)
                | DataValue::None) => {
                    final_outputs.push(output);
                }
            }
        }
        final_outputs
    }

    /// Applies multi-stage resampling (upsample or downsample) to an audio buffer.
    fn resample_audio_stages(
        &mut self,
        buf: AudioBuffer,
        start_frames: usize,
        channels: usize,
        upsample: bool,
        port_idx: usize,
        pool: &mut AudioBufferPool,
    ) -> AudioBuffer {
        let mut current_buf = buf;
        let mut current_frames = start_frames;
        let stages = self.factor.stages();
        let mut stage_buf = [0usize; 4];
        let stage_count = stages;
        if upsample {
            for (i, slot) in stage_buf.iter_mut().enumerate().take(stage_count) {
                *slot = i;
            }
        } else {
            for (i, slot) in stage_buf.iter_mut().enumerate().take(stage_count) {
                *slot = stage_count - 1 - i;
            }
        }

        for &stage in &stage_buf[..stage_count] {
            let next_frames = if upsample {
                current_frames * 2
            } else {
                current_frames / 2
            };
            let mut next_buf = pool.get_audio_buffer(next_frames, channels);

            if current_frames <= 2048 && next_frames <= 2048 {
                let mut scratch_in = [0.0f32; 2048];
                let mut scratch_out = [0.0f32; 2048];
                let cur_raw = current_buf.as_raw();
                let next_raw = next_buf.as_raw_mut();

                for ch in 0..channels {
                    for f in 0..current_frames {
                        scratch_in[f] = cur_raw[f * channels + ch];
                    }

                    if upsample {
                        self.input_upsamplers[port_idx][ch][stage].process_block(
                            &scratch_in[..current_frames],
                            &mut scratch_out[..next_frames],
                        );
                    } else {
                        self.output_downsamplers[port_idx][ch][stage].process_block(
                            &scratch_in[..current_frames],
                            &mut scratch_out[..next_frames],
                        );
                    }

                    for f in 0..next_frames {
                        next_raw[f * channels + ch] = scratch_out[f];
                    }
                }
            } else {
                for ch in 0..channels {
                    let mut scratch_in = pool.get_audio_buffer(current_frames, 1);
                    let mut scratch_out = pool.get_audio_buffer(next_frames, 1);

                    for f in 0..current_frames {
                        if let Err(e) = scratch_in.set(f, 0, current_buf.get(f, ch).unwrap_or(0.0))
                        {
                            crate::logging::debug!("Oversample scratch_in set failed: {e:?}");
                        }
                    }

                    if upsample {
                        self.input_upsamplers[port_idx][ch][stage]
                            .process_block(scratch_in.as_raw(), scratch_out.as_raw_mut());
                    } else {
                        self.output_downsamplers[port_idx][ch][stage]
                            .process_block(scratch_in.as_raw(), scratch_out.as_raw_mut());
                    }

                    for f in 0..next_frames {
                        if let Err(e) = next_buf.set(f, ch, scratch_out.get(f, 0).unwrap_or(0.0)) {
                            crate::logging::debug!("Oversample next_buf set failed: {e:?}");
                        }
                    }

                    pool.return_audio_buffer(scratch_in);
                    pool.return_audio_buffer(scratch_out);
                }
            }

            pool.return_audio_buffer(current_buf);
            current_buf = next_buf;
            current_frames = next_frames;
        }
        current_buf
    }

    /// Scales MIDI event timing for oversampling (multiply) or downsampling (divide).
    fn scale_midi_timing(
        events: crate::events::midi::MidiBuffer,
        factor: u32,
        upsample: bool,
        pool: &mut AudioBufferPool,
    ) -> crate::events::midi::MidiBuffer {
        let mut scaled = pool.get_midi_buffer();
        for event in events.as_vec() {
            let mut new_event = *event;
            if upsample {
                new_event.timing *= factor;
            } else {
                new_event.timing /= factor;
            }
            scaled.as_vec_mut().push(new_event);
        }
        pool.return_midi_buffer(events);
        scaled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_oversample_factor_to_usize() {
        assert_eq!(OversampleFactor::X2.to_usize(), 2);
        assert_eq!(OversampleFactor::X4.to_usize(), 4);
        assert_eq!(OversampleFactor::X8.to_usize(), 8);
    }

    #[test]
    fn test_oversample_factor_to_u32() {
        assert_eq!(OversampleFactor::X2.to_u32(), 2);
        assert_eq!(OversampleFactor::X4.to_u32(), 4);
        assert_eq!(OversampleFactor::X8.to_u32(), 8);
    }

    #[test]
    fn test_oversample_factor_stages() {
        assert_eq!(OversampleFactor::X2.stages(), 1);
        assert_eq!(OversampleFactor::X4.stages(), 2);
        assert_eq!(OversampleFactor::X8.stages(), 3);
    }

    #[test]
    fn test_oversample_latency_calculation() {
        let inner: Box<dyn GraphNode> = Box::new(crate::modules::noise::NoiseNode::default());
        let node_x2 = OversampleNode::new_with_factor(inner, OversampleFactor::X2);
        assert_eq!(
            node_x2.get_latency(),
            2,
            "X2 MinimumPhaseIir oversample latency with inner latency 0 should be 2"
        );

        let inner4: Box<dyn GraphNode> = Box::new(crate::modules::noise::NoiseNode::default());
        let node_x4 = OversampleNode::new_with_factor(inner4, OversampleFactor::X4);
        assert_eq!(
            node_x4.get_latency(),
            3,
            "X4 MinimumPhaseIir oversample latency with inner latency 0 should be 3"
        );

        let inner8: Box<dyn GraphNode> = Box::new(crate::modules::noise::NoiseNode::default());
        let node_x8 = OversampleNode::new_with_factor(inner8, OversampleFactor::X8);
        assert_eq!(
            node_x8.get_latency(),
            4,
            "X8 MinimumPhaseIir oversample latency with inner latency 0 should be 4"
        );

        let inner_fir2: Box<dyn GraphNode> = Box::new(crate::modules::noise::NoiseNode::default());
        let node_fir_x2 = OversampleNode::new_with_factor_and_mode(
            inner_fir2,
            OversampleFactor::X2,
            OversampleMode::LinearPhaseFir,
        );
        assert_eq!(node_fir_x2.get_latency(), 8);

        let inner_fir4: Box<dyn GraphNode> = Box::new(crate::modules::noise::NoiseNode::default());
        let node_fir_x4 = OversampleNode::new_with_factor_and_mode(
            inner_fir4,
            OversampleFactor::X4,
            OversampleMode::LinearPhaseFir,
        );
        assert_eq!(node_fir_x4.get_latency(), 12);

        let inner_fir8: Box<dyn GraphNode> = Box::new(crate::modules::noise::NoiseNode::default());
        let node_fir_x8 = OversampleNode::new_with_factor_and_mode(
            inner_fir8,
            OversampleFactor::X8,
            OversampleMode::LinearPhaseFir,
        );
        assert_eq!(node_fir_x8.get_latency(), 14);
    }

    #[test]
    fn test_oversample_is_heavy() {
        let inner: Box<dyn GraphNode> = Box::new(crate::modules::noise::NoiseNode::default());
        let node = OversampleNode::new(inner);
        assert!(
            node.is_heavy_impl(),
            "OversampleNode should always be heavy"
        );
    }

    #[test]
    fn test_oversample_reset_clears_filter_and_inner_state() {
        const TEST_SAMPLE_RATE: f32 = 48_000.0;
        const TEST_CHANNELS: usize = 2;
        const TEST_FRAMES: usize = 32;
        const TEST_GAIN_CONTROL: f32 = 1.0;
        const EXCITED_MIN_AMP: f32 = 0.1;

        let inner: Box<dyn GraphNode> =
            Box::new(crate::modules::amplifier::AmplifierNode::default());
        let mut node = OversampleNode::new_with_factor(inner, OversampleFactor::X4);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(TEST_SAMPLE_RATE, TEST_CHANNELS, 0);

        let mut excited_in = pool.get_audio_buffer(TEST_FRAMES, TEST_CHANNELS);
        excited_in.as_raw_mut().fill(TEST_GAIN_CONTROL);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(excited_in),
            DataValue::Control(TEST_GAIN_CONTROL)
        ]);
        let excited_out = node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
        assert!(
            excited_out[0]
                .as_audio()
                .expect("expected audio")
                .as_raw()
                .iter()
                .any(|&s| s.abs() > EXCITED_MIN_AMP)
        );

        node.reset();

        let silent_in = pool.get_audio_buffer_zeroed(TEST_FRAMES, TEST_CHANNELS);
        let silent_batch = DataBatch::new(alloc::vec![
            DataValue::Audio(silent_in),
            DataValue::Control(TEST_GAIN_CONTROL)
        ]);
        let silent_out = node.process_buffer(silent_batch, TEST_FRAMES, &mut pool, &ctx);
        let silent_raw = silent_out[0].as_audio().expect("expected audio").as_raw();
        assert!(
            silent_raw.iter().all(|&s| s.abs() < f32::EPSILON),
            "After reset, zero input must produce exact zero output without filter tail"
        );
    }

    #[test]
    fn test_oversample_steady_modulation_does_not_reset_every_block() {
        use alloc::sync::Arc;
        use core::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Debug)]
        struct ResetCountingNode {
            resets: Arc<AtomicUsize>,
        }
        impl GraphNode for ResetCountingNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition {
                    name: "ResetCounter".into(),
                    inputs: alloc::vec![],
                    outputs: alloc::vec![],
                }
            }
            fn process_buffer(
                &mut self,
                inputs: DataBatch,
                _frames: usize,
                pool: &mut AudioBufferPool,
                _ctx: &ProcessContext<'_>,
            ) -> DataBatch {
                inputs.return_to_pool(pool);
                DataBatch::default()
            }
            fn reset(&mut self) {
                self.resets.fetch_add(1, Ordering::SeqCst);
            }
        }

        let resets = Arc::new(AtomicUsize::new(0));
        let mut node = OversampleNode::new_with_factor(
            Box::new(ResetCountingNode {
                resets: Arc::clone(&resets),
            }),
            OversampleFactor::X2,
        );
        let mut pool = AudioBufferPool::new();
        // Modulate `factor_param` (`idx = 1`, min=0, max=2, base=0) by +0.5 => +1.0 (`X4`)
        let factor_mod = [0.5_f32; 8];
        let mut slices: [Option<&[f32]>; crate::graph::context::MAX_NODE_PARAMS] =
            [None; crate::graph::context::MAX_NODE_PARAMS];
        slices[1] = Some(&factor_mod);
        let mirrored: [(usize, &[f32]); 1] = [(1, &factor_mod)];
        let mod_ctx = ProcessContext {
            sample_rate: 48_000.0,
            channels: 2,
            param_slices: &slices,
            parameters: &mirrored,
            ..Default::default()
        };

        for block_idx in 0..4 {
            if block_idx == 2 {
                node.set_parameter("inner_cutoff", DataValue::Control(0.5));
                node.set_parameter_fast(OversampleNode::PARAM_IDX_OVERSAMPLE_MODE, 1.0);
            }
            let out = node.process_buffer(DataBatch::default(), 8, &mut pool, &mod_ctx);
            out.return_to_pool(&mut pool);
        }
        assert_eq!(resets.load(Ordering::SeqCst), 1);
        assert_eq!(node.get_parameter_fast(1), Some(0.0));

        // Returning to unmodulated base (`X2`) resets cleanly once
        let idle_ctx = ProcessContext::new(48_000.0, 2, 0);
        let out = node.process_buffer(DataBatch::default(), 8, &mut pool, &idle_ctx);
        out.return_to_pool(&mut pool);
        assert_eq!(resets.load(Ordering::SeqCst), 2);
    }
}
