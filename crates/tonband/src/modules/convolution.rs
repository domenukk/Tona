use alloc::{string::ToString, vec, vec::Vec};

use audio_engine_macros::audio_node;
use num_complex::Complex;
use serde::{Deserialize, Serialize};

use crate::{
    dsp::microfft_wrapper::{Fft1024, FftImpl},
    graph::{AudioBufferPool, ProcessContext},
};

/// `ConvolutionState` struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConvolutionState {
    /// The `mix`.
    pub mix: f32,
    /// The `ir_path`.
    pub ir_path: Option<alloc::string::String>,
}

impl Default for ConvolutionState {
    fn default() -> Self {
        Self {
            mix: 0.5,
            ir_path: None,
        }
    }
}

/// Partitioned Convolution Engine.
/// Uses overlap-save partitioned FFT convolution with a fixed 512-sample block latency,
/// delaying the dry path by 512 samples so dry and wet remain sample-aligned.
pub const CONV_FFT_SIZE: usize = Fft1024::SIZE;
pub const CONV_BLOCK_SIZE: usize = CONV_FFT_SIZE / 2;
pub const MAX_IR_LEN: usize = if cfg!(any(target_os = "none", not(feature = "std"))) {
    4096
} else {
    147_456
};
pub const MAX_PARTITIONS: usize = MAX_IR_LEN.div_ceil(CONV_BLOCK_SIZE);
const MAX_CHANNELS: usize = if cfg!(any(target_os = "none", not(feature = "std"))) {
    2
} else {
    8
};
const RETAINED_SAMPLE_ARCS: usize = 8;

#[audio_node]
#[node(
    name = "Convolution",
    doc = "docs/modules/convolution.md",
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Mono/Stereo Input"),
    mix(
        Control,
        label = "Mix",
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Wet/Dry Mix"
    )
)]
#[outputs(out(Audio, required, doc = "Stereo Output"))]
#[derive(Debug)]
pub struct ConvolutionNode {
    /// Wet/dry mix: 0.0 = fully dry, 1.0 = fully wet.
    pub mix: f32,
    /// First-stage smoothed wet/dry mix for 2-pole C1-continuous parameter slewing.
    pub smoothed_mix_stage1: f32,
    /// Per-sample smoothed wet/dry mix to prevent zipper noise on block changes.
    pub smoothed_mix: f32,
    pub smoother_initialized: bool,
    /// Per-channel FFT convolution state.
    channel_states: Vec<ConvolutionFftState>,
    /// Pre-computed frequency-domain IR partitions (shared across channels).
    ir_partitions: Vec<[Complex<f32>; CONV_FFT_SIZE]>,
    /// Number of IR partitions.
    num_ir_partitions: usize,
    /// Retained sample Arcs so `LoadSample` never drops an `Arc<Vec<f32>>` on the audio thread.
    retained_sample_arcs: [Option<alloc::sync::Arc<Vec<f32>>>; RETAINED_SAMPLE_ARCS],
    retained_arc_cursor: usize,
}

/// Per-channel overlap-save convolution state.
#[derive(Debug, Clone)]
struct ConvolutionFftState {
    input_history: Vec<[Complex<f32>; CONV_FFT_SIZE]>,
    overlap_buffer: Vec<f32>,
    scratch_block: Vec<Complex<f32>>,
    scratch_acc: Vec<Complex<f32>>,
    input_buffer: Vec<f32>,
    dry_delay: Vec<f32>,
    input_pos: usize,
    history_pos: usize,
}

impl ConvolutionFftState {
    /// Create a fresh per-channel state for a given number of IR partitions,
    /// pre-allocating capacity for `MAX_PARTITIONS` so `set_ir` never allocates on the audio thread.
    fn new(num_partitions: usize) -> Self {
        let cap = num_partitions.max(MAX_PARTITIONS);
        let mut input_history = Vec::with_capacity(cap);
        input_history.resize(num_partitions, [Complex::ZERO; CONV_FFT_SIZE]);
        Self {
            input_history,
            overlap_buffer: vec![0.0; CONV_FFT_SIZE],
            scratch_block: vec![Complex::ZERO; CONV_FFT_SIZE],
            scratch_acc: vec![Complex::ZERO; CONV_FFT_SIZE],
            input_buffer: vec![0.0; CONV_BLOCK_SIZE],
            dry_delay: vec![0.0; CONV_BLOCK_SIZE],
            input_pos: 0,
            history_pos: 0,
        }
    }

    /// Reset all DSP state in-place and rebuild for a new partition count without heap allocation.
    fn reset_for_partitions(&mut self, num_partitions: usize) {
        self.input_history
            .resize(num_partitions, [Complex::ZERO; CONV_FFT_SIZE]);
        for hist in &mut self.input_history {
            hist.fill(Complex::ZERO);
        }
        self.overlap_buffer.fill(0.0);
        self.scratch_block.fill(Complex::ZERO);
        self.scratch_acc.fill(Complex::ZERO);
        self.input_buffer.fill(0.0);
        self.dry_delay.fill(0.0);
        self.input_pos = 0;
        self.history_pos = 0;
    }
}

impl Default for ConvolutionNode {
    fn default() -> Self {
        Self::new()
    }
}

impl ConvolutionNode {
    #[must_use]
    pub fn new() -> Self {
        Self {
            mix: 0.5,
            smoothed_mix_stage1: 0.5,
            smoothed_mix: 0.5,
            smoother_initialized: false,
            channel_states: Vec::new(),
            ir_partitions: Vec::new(),
            num_ir_partitions: 0,
            retained_sample_arcs: core::array::from_fn(|_| None),
            retained_arc_cursor: 0,
        }
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.num_ir_partitions > 0 {
            CONV_BLOCK_SIZE as u32
        } else {
            0
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {
        if self.ir_partitions.capacity() < MAX_PARTITIONS {
            self.ir_partitions
                .reserve(MAX_PARTITIONS - self.ir_partitions.len());
        }
        self.ensure_channel_states(MAX_CHANNELS);
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::Custom(state_any) => {
                if let Some(state) = state_any.as_any().downcast_ref::<ConvolutionState>() {
                    self.mix = state.mix;
                }
            }
            crate::graph::GraphMessage::LoadSample { data, channels, .. } => {
                let ch = channels.unwrap_or(1).max(1);
                if ch == 1 {
                    self.set_ir(&data);
                } else {
                    let frame_count = data.len() / ch;
                    let inv_ch = 1.0 / (ch as f32);
                    let mut mono = Vec::with_capacity(frame_count);
                    for frame in 0..frame_count {
                        let base = frame * ch;
                        let mut sum = 0.0f32;
                        for c in 0..ch {
                            sum += data[base + c];
                        }
                        mono.push(sum * inv_ch);
                    }
                    self.set_ir(&mono);
                }
                self.retained_sample_arcs[self.retained_arc_cursor] = Some(data);
                self.retained_arc_cursor = (self.retained_arc_cursor + 1) % RETAINED_SAMPLE_ARCS;
            }
            _ => {}
        }
    }

    /// Create a convolution node pre-loaded with an impulse response.
    #[must_use]
    pub fn new_with_ir(ir: &[f32]) -> Self {
        let num_partitions = ir.len().div_ceil(CONV_BLOCK_SIZE);
        let mut ir_partitions = Vec::with_capacity(num_partitions.max(MAX_PARTITIONS));
        let channel_states = (0..MAX_CHANNELS)
            .map(|_| ConvolutionFftState::new(num_partitions))
            .collect();
        let mut node = Self {
            mix: 0.5,
            smoothed_mix_stage1: 0.5,
            smoothed_mix: 0.5,
            smoother_initialized: false,
            channel_states,
            ir_partitions: {
                ir_partitions.resize(num_partitions, [Complex::ZERO; CONV_FFT_SIZE]);
                ir_partitions
            },
            num_ir_partitions: num_partitions,
            retained_sample_arcs: core::array::from_fn(|_| None),
            retained_arc_cursor: 0,
        };
        node.set_ir(ir);
        node
    }

    /// Replace the current impulse response in-place without real-time heap allocations.
    pub fn set_ir(&mut self, ir: &[f32]) {
        let num_partitions = ir.len().div_ceil(CONV_BLOCK_SIZE);
        self.ir_partitions
            .resize(num_partitions, [Complex::ZERO; CONV_FFT_SIZE]);
        for (i, partition) in self
            .ir_partitions
            .iter_mut()
            .enumerate()
            .take(num_partitions)
        {
            let start = i * CONV_BLOCK_SIZE;
            let end = (start + CONV_BLOCK_SIZE).min(ir.len());
            partition.fill(Complex::ZERO);
            for (j, &s) in ir[start..end].iter().enumerate() {
                partition[j] = Complex::new(s, 0.0);
            }
            Fft1024::forward(&mut partition[..]);
        }
        self.num_ir_partitions = num_partitions;
        for state in &mut self.channel_states {
            state.reset_for_partitions(num_partitions);
        }
    }

    /// Ensure we have at least `n` per-channel states.
    fn ensure_channel_states(&mut self, n: usize) {
        while self.channel_states.len() < n {
            self.channel_states
                .push(ConvolutionFftState::new(self.num_ir_partitions));
        }
    }

    /// Process a single channel's sample through its FFT state, returning the
    /// latency-aligned mixed output sample.
    fn process_channel_sample(
        state: &mut ConvolutionFftState,
        ir_partitions: &[[Complex<f32>; CONV_FFT_SIZE]],
        num_partitions: usize,
        input_sample: f32,
        mix: f32,
    ) -> f32 {
        let block_size = CONV_BLOCK_SIZE;

        let dry = state.dry_delay[state.input_pos];
        state.dry_delay[state.input_pos] = input_sample;
        state.input_buffer[state.input_pos] = input_sample;

        let output_sample = state.overlap_buffer[state.input_pos];
        state.overlap_buffer[state.input_pos] = 0.0;

        let wet = output_sample;
        let final_val = dry * (1.0 - mix) + wet * mix;

        state.input_pos += 1;

        if state.input_pos >= block_size {
            state.input_pos = 0;

            let freq_block = &mut state.scratch_block;
            freq_block.fill(Complex::ZERO);
            for (j, &s) in state.input_buffer.iter().enumerate() {
                freq_block[j] = Complex::new(s, 0.0);
            }
            Fft1024::forward(&mut freq_block[..]);

            state.input_history[state.history_pos].copy_from_slice(freq_block);

            let accumulator = &mut state.scratch_acc;
            accumulator.fill(Complex::ZERO);
            for (p, ir_f) in ir_partitions.iter().enumerate().take(num_partitions) {
                let h_idx = (state.history_pos + num_partitions - p) % num_partitions;
                let input_f = &state.input_history[h_idx];

                for k in 0..CONV_FFT_SIZE {
                    accumulator[k] += input_f[k] * ir_f[k];
                }
            }

            Fft1024::inverse(&mut accumulator[..]);

            for k in 0..block_size {
                let head = accumulator[k].re;
                let tail = accumulator[k + block_size].re;

                state.overlap_buffer[k] = state.overlap_buffer[k + block_size] + head;
                state.overlap_buffer[k + block_size] = tail;
            }

            state.history_pos = (state.history_pos + 1) % num_partitions;
        }

        final_val
    }

    /// Returns the tail length in samples, which equals the full IR length.
    #[must_use]
    pub const fn tail_samples_impl(&self) -> u32 {
        (self.num_ir_partitions * CONV_BLOCK_SIZE) as u32
    }

    /// Resets all internal DSP state (channel overlap buffers, input histories, dry delay)
    /// without changing the loaded impulse response or mix parameter.
    pub fn reset_impl(&mut self) {
        for state in &mut self.channel_states {
            state.input_buffer.fill(0.0);
            state.dry_delay.fill(0.0);
            state.input_pos = 0;
            state.overlap_buffer.fill(0.0);
            for hist in &mut state.input_history {
                hist.fill(Complex::ZERO);
            }
            state.scratch_block.fill(Complex::ZERO);
            state.scratch_acc.fill(Complex::ZERO);
            state.history_pos = 0;
        }
        self.smoother_initialized = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: ConvolutionNodeInputs,
        outputs: &mut ConvolutionNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        let mut audio_in = if let Some(mut inp) = inputs.r#in {
            inp.bake_gain();
            inp
        } else {
            pool.get_audio_buffer_zeroed(frames, 2)
        };

        let _guard = crate::dsp::ScopedFlushDenormal::new();

        self.mix = inputs.mix.base().clamp(0.0, 1.0);
        let target_mix = self.mix;
        if !self.smoother_initialized {
            self.smoothed_mix_stage1 = target_mix;
            self.smoothed_mix = target_mix;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 0.012_f32;

        let chan_count = audio_in.channels;

        if self.num_ir_partitions > 0 {
            // Fallback lazy init if activate_impl wasn't called (tests, hot-reload).
            if self.channel_states.len() < chan_count {
                crate::logging::warn!(
                    "WARNING: RT allocation in process(): had {} channel states but need {chan_count}. activate_impl() should pre-allocate enough.",
                    self.channel_states.len()
                );
                self.ensure_channel_states(chan_count);
            }
            let available_channels = chan_count.min(self.channel_states.len());

            let raw = audio_in.as_raw_mut();

            for i in 0..frames {
                self.smoothed_mix_stage1 += smooth_alpha * (target_mix - self.smoothed_mix_stage1);
                self.smoothed_mix += smooth_alpha * (self.smoothed_mix_stage1 - self.smoothed_mix);
                let mix = self.smoothed_mix;
                for c in 0..available_channels {
                    let idx = i * chan_count + c;
                    let input_sample = raw[idx];
                    raw[idx] = Self::process_channel_sample(
                        &mut self.channel_states[c],
                        &self.ir_partitions,
                        self.num_ir_partitions,
                        input_sample,
                        mix,
                    );
                }
            }
        } else {
            // No IR loaded: dry pass-through scaled by (1 - mix)
            let raw = audio_in.as_raw_mut();
            for i in 0..frames {
                self.smoothed_mix_stage1 += smooth_alpha * (target_mix - self.smoothed_mix_stage1);
                self.smoothed_mix += smooth_alpha * (self.smoothed_mix_stage1 - self.smoothed_mix);
                let dry_gain = 1.0 - self.smoothed_mix;
                for c in 0..chan_count {
                    let idx = i * chan_count + c;
                    if idx < raw.len() {
                        raw[idx] *= dry_gain;
                    }
                }
            }
        }

        outputs.set_out(audio_in, pool);
    }
}

crate::impl_node_state!(ConvolutionState, "Convolution", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        if name == "mix" { Some(0) } else { None }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if idx == 0 {
            self.mix = value;
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        if idx == 0 { Some(self.mix) } else { None }
    }
    fn set_string_parameter(&mut self, name: &str, value: &str) {
        if name == "ir_path" {
            self.ir_path = if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            };
        }
    }
    fn get_string_parameter(&self, name: &str) -> Option<alloc::string::String> {
        if name == "ir_path" {
            self.ir_path.clone()
        } else {
            None
        }
    }
    fn get_external_assets(&self) -> alloc::vec::Vec<alloc::string::String> {
        let mut assets = alloc::vec::Vec::new();
        if let Some(path) = &self.ir_path
            && !path.is_empty()
        {
            assets.push(path.clone());
        }
        assets
    }
    fn set_external_asset(&mut self, old_path: &str, new_path: &str) {
        if let Some(path) = &mut self.ir_path
            && path == old_path
        {
            *path = new_path.to_string();
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_convolution_default_state() {
        use crate::data_model::NodeState as _;
        let mut node = ConvolutionNode::default();
        assert_eq!(node.mix, 0.5);
        assert_eq!(node.ir_partitions.len(), 0);
        assert_eq!(node.num_ir_partitions, 0);
        assert_eq!(
            node.channel_states.len(),
            0,
            "default() defers channel FFT allocations until activate_impl()"
        );
        node.activate_impl(48_000.0, 256);
        assert_eq!(node.channel_states.len(), MAX_CHANNELS);

        let mut st = ConvolutionState::default();
        st.set_string_parameter("ir_path", "assets/ir/hall.wav");
        assert_eq!(
            st.get_string_parameter("ir_path").as_deref(),
            Some("assets/ir/hall.wav")
        );
    }

    #[test]
    fn test_convolution_new_with_short_ir() {
        // A very short impulse response (just a single-sample unit impulse)
        let ir = vec![1.0];
        let node = ConvolutionNode::new_with_ir(&ir);
        assert_eq!(node.num_ir_partitions, 1);
        assert_eq!(node.ir_partitions.len(), 1);
        assert_eq!(node.mix, 0.5);
    }

    #[test]
    fn test_convolution_set_ir_replaces_partitions() {
        let mut node = ConvolutionNode::new_with_ir(&[1.0; 512]);
        assert_eq!(node.num_ir_partitions, 1);

        // Replace with a longer IR
        let long_ir = vec![0.5; 2048];
        node.set_ir(&long_ir);
        // 2048 samples / 512 block_size = 4 partitions
        assert_eq!(node.num_ir_partitions, 4);
        assert_eq!(node.ir_partitions.len(), 4);
        // Channel states should be preserved (reset in-place, not cleared)
        assert_eq!(node.channel_states.len(), MAX_CHANNELS);
        // All states should be reset (input_pos == 0)
        for state in &node.channel_states {
            assert_eq!(state.input_pos, 0);
            assert_eq!(state.history_pos, 0);
            // input_history should have been resized to new partition count
            assert_eq!(state.input_history.len(), 4);
        }
    }

    #[test]
    fn test_convolution_empty_ir_passthrough() {
        let node = ConvolutionNode::default();
        assert_eq!(node.num_ir_partitions, 0, "no IR loaded means passthrough");
    }

    #[test]
    fn test_convolution_state_default() {
        let state = ConvolutionState::default();
        assert_eq!(state.mix, 0.5);
        assert!(state.ir_path.is_none());
    }

    #[test]
    fn test_convolution_unit_impulse_ir_passthrough() {
        // Unit impulse IR should reproduce input after overlap-save settling.
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let block_size = 512; // Fft1024::SIZE / 2
        let mut ir = vec![0.0_f32; block_size];
        ir[0] = 1.0; // unit impulse

        let mut node = ConvolutionNode::new_with_ir(&ir);
        node.mix = 1.0; // 100% wet
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        // Feed a constant signal for several blocks to fill the overlap-save buffer
        let num_blocks = 4;
        let mut last_output = vec![0.0_f32; block_size];
        for block_idx in 0..num_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 1);
            in_buf.as_raw_mut().fill(0.5);
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(1.0), // mix = 1.0
            ]);
            let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
            if let Some(DataValue::Audio(b)) = out.get(0) {
                last_output = b.as_raw().to_vec();
            }
            // After the first block, the overlap-save should start producing output.
            if block_idx >= 2 {
                // After settling, output should be near 0.5 (the input)
                let avg: f32 = last_output.iter().sum::<f32>() / last_output.len() as f32;
                assert!(
                    (avg - 0.5).abs() < 0.1,
                    "Unit impulse IR should reproduce input after settling, block {block_idx}, avg={avg}"
                );
            }
        }
    }

    #[test]
    fn test_convolution_empty_ir_attenuates_by_mix() {
        // With no IR loaded, the node should pass through dry signal scaled by (1 - mix).
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let mut node = ConvolutionNode {
            mix: 0.5,
            ..ConvolutionNode::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let mut in_buf = pool.get_audio_buffer(64, 1);
        in_buf.as_raw_mut().fill(1.0);
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(0.5)]);
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        // With mix=0.5 and no IR: output = input * (1 - 0.5) = 0.5
        for &s in out_buf.as_raw() {
            assert!(
                (s - 0.5).abs() < 0.01,
                "Empty IR with mix=0.5 should output 0.5, got {s}"
            );
        }
    }

    #[test]
    fn test_convolution_ir_longer_than_one_partition() {
        // An IR spanning multiple partitions should still work correctly
        let ir = vec![0.5_f32; 1024]; // 2 partitions for FFT-1024 (block=512)
        let node = ConvolutionNode::new_with_ir(&ir);
        assert_eq!(node.num_ir_partitions, 2);
        assert_eq!(node.ir_partitions.len(), 2);
    }

    #[test]
    fn test_convolution_tail_samples_matches_ir_length() {
        let block_size = Fft1024::SIZE / 2;
        // IR that spans exactly 2 partitions
        let ir = vec![0.1; block_size + 10];
        let node = ConvolutionNode::new_with_ir(&ir);
        let tail = node.tail_samples_impl();
        // Should be num_partitions * block_size
        let expected = (node.num_ir_partitions * block_size) as u32;
        assert_eq!(tail, expected);
    }

    #[test]
    fn test_convolution_tail_samples_empty_ir() {
        let node = ConvolutionNode::default();
        assert_eq!(
            node.tail_samples_impl(),
            0,
            "No IR loaded should report zero tail"
        );
    }

    #[test]
    fn test_convolution_reset_clears_channel_state() {
        let ir = vec![1.0; 100];
        let mut node = ConvolutionNode::new_with_ir(&ir);
        // Manually create a channel state
        node.ensure_channel_states(2);
        // Pollute state
        node.channel_states[0].input_pos = 42;
        node.channel_states[0].overlap_buffer[0] = 1.0;

        node.reset_impl();

        assert_eq!(node.channel_states[0].input_pos, 0);
        assert_eq!(node.channel_states[0].overlap_buffer[0], 0.0);
        assert_eq!(node.channel_states[0].history_pos, 0);
        // IR should be preserved
        assert_eq!(node.num_ir_partitions, 1);
    }

    #[test]
    fn test_convolution_no_rt_allocation_multichannel() {
        // After activate_impl, channel_states should have MAX_CHANNELS entries,
        // so process() never needs to allocate for up to 8 channels.
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let ir = vec![1.0_f32; 512];
        let mut node = ConvolutionNode::new_with_ir(&ir);
        node.activate_impl(44100.0, 512);

        // Verify pre-allocation
        assert_eq!(
            node.channel_states.len(),
            MAX_CHANNELS,
            "activate_impl should pre-allocate MAX_CHANNELS states"
        );

        let mut pool = AudioBufferPool::new();

        // Test with various channel counts from 1 up to MAX_CHANNELS
        for num_channels in 1..=MAX_CHANNELS {
            let ctx = ProcessContext {
                channels: num_channels,
                sample_rate: 44100.0,
                ..ProcessContext::default()
            };

            let frames = 64;
            let mut in_buf = pool.get_audio_buffer(frames, num_channels);
            in_buf.as_raw_mut().fill(0.1);
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.5), // mix
            ]);
            node.process_buffer(batch, frames, &mut pool, &ctx);

            // Channel states should still be exactly MAX_CHANNELS (no growth)
            assert_eq!(
                node.channel_states.len(),
                MAX_CHANNELS,
                "process() should not allocate new channel states for {num_channels} channels"
            );
        }
    }

    #[test]
    fn test_convolution_long_ir_2_seconds_48khz() {
        // 2-second IR at 48kHz = 96000 samples.
        // Partition count = ceil(96000 / 512) = 188.
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let ir_len: usize = 96_000;
        let block_size = Fft1024::SIZE / 2; // 512
        let expected_partitions = ir_len.div_ceil(block_size);
        assert_eq!(expected_partitions, 188);

        // Build an IR that decays exponentially (a realistic reverb-like shape).
        let ir: Vec<f32> = (0..ir_len)
            .map(|i| (-3.0 * i as f32 / ir_len as f32).exp() * 0.5)
            .collect();

        let node = ConvolutionNode::new_with_ir(&ir);
        assert_eq!(node.num_ir_partitions, expected_partitions);
        assert_eq!(node.ir_partitions.len(), expected_partitions);

        // Process several blocks through the node to ensure no panic.
        let mut node = node;
        node.mix = 1.0;
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48000.0,
            ..ProcessContext::default()
        };

        let frames = block_size;
        for _ in 0..10 {
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            in_buf.as_raw_mut().fill(0.1);
            let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
            let out = node.process_buffer(batch, frames, &mut pool, &ctx);
            // Verify we get audio output without panic.
            assert!(out.get(0).is_some(), "Expected audio output from long IR");
        }
    }

    #[test]
    fn test_convolution_fft_matches_direct() {
        // Compare FFT convolution output to naive time-domain convolution
        // for a short, non-trivial IR.
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let block_size = Fft1024::SIZE / 2; // 512

        // Non-trivial IR: 32 samples with decaying values.
        let ir_len = 32;
        let ir: Vec<f32> = (0..ir_len).map(|i| 0.5_f32.powi(i as i32)).collect();

        // Input signal: a few blocks of a simple pattern (impulse + ramp).
        let num_blocks = 6;
        let total_samples = num_blocks * block_size;
        let input_signal: Vec<f32> = (0..total_samples)
            .map(|i| {
                if i == 0 {
                    1.0
                } else if i < 100 {
                    0.01 * (i as f32)
                } else {
                    0.0
                }
            })
            .collect();

        // --- Naive direct convolution (reference) ---
        let mut direct_output = vec![0.0_f32; total_samples];
        for n in 0..total_samples {
            let mut sum = 0.0_f32;
            for k in 0..ir_len {
                if n >= k {
                    sum += input_signal[n - k] * ir[k];
                }
            }
            direct_output[n] = sum;
        }

        // --- FFT convolution via the node ---
        let mut node = ConvolutionNode::new_with_ir(&ir);
        node.mix = 1.0;
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let mut fft_output = Vec::with_capacity(total_samples);
        for block_idx in 0..num_blocks {
            let start = block_idx * block_size;
            let mut in_buf = pool.get_audio_buffer(block_size, 1);
            in_buf.as_raw_mut()[..block_size]
                .copy_from_slice(&input_signal[start..start + block_size]);
            let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
            let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
            if let Some(DataValue::Audio(b)) = out.get(0) {
                fft_output.extend_from_slice(b.as_raw());
            }
        }

        // The overlap-save algorithm introduces exactly one block of latency:
        // output at sample i corresponds to direct convolution at sample
        // (i - block_size).  Skip the first block (all zeros) and compare
        // with the latency offset.
        let tolerance = 1e-3;
        for (i, (fft_val, direct_val)) in fft_output[block_size..]
            .iter()
            .zip(direct_output.iter())
            .enumerate()
        {
            let sample_idx = i + block_size;
            let diff = (fft_val - direct_val).abs();
            assert!(
                diff < tolerance,
                "FFT vs direct mismatch at sample {sample_idx}: fft={fft_val}, direct[{i}]={direct_val}, diff={diff}",
            );
        }
    }

    #[test]
    fn test_convolution_delay_ir() {
        // Create a "delay" IR: zeros with a single 1.0 at sample N.
        // Verify the output is the input delayed by N samples (after settling).
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let block_size = Fft1024::SIZE / 2; // 512
        let delay_samples = 100;

        // Build delay IR: zeros with a 1.0 at position `delay_samples`.
        let ir_len = delay_samples + 1;
        let mut ir = vec![0.0_f32; ir_len];
        ir[delay_samples] = 1.0;

        let mut node = ConvolutionNode::new_with_ir(&ir);
        node.mix = 1.0;
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        // Feed a known signal: block of 1.0 followed by blocks of 0.0.
        let num_blocks = 6;
        let mut all_input = vec![0.0_f32; num_blocks * block_size];
        // Fill first block_size samples with 1.0.
        for s in all_input.iter_mut().take(block_size) {
            *s = 1.0;
        }

        let mut all_output = Vec::with_capacity(num_blocks * block_size);
        for block_idx in 0..num_blocks {
            let start = block_idx * block_size;
            let mut in_buf = pool.get_audio_buffer(block_size, 1);
            in_buf.as_raw_mut()[..block_size]
                .copy_from_slice(&all_input[start..start + block_size]);
            let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
            let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
            if let Some(DataValue::Audio(b)) = out.get(0) {
                all_output.extend_from_slice(b.as_raw());
            }
        }

        // The overlap-save algorithm introduces one block of latency.
        // Output at sample i corresponds to the convolution result for input
        // sample (i - block_size).  The total observed delay is therefore
        // block_size (algorithmic latency) + delay_samples (IR delay).
        let total_delay = block_size + delay_samples;
        let check_start = block_size;
        let check_end = (num_blocks * block_size).min(all_output.len());
        let tolerance = 1e-3;
        for i in check_start..check_end {
            let expected = if i >= total_delay {
                all_input[i - total_delay]
            } else {
                0.0
            };
            let diff = (all_output[i] - expected).abs();
            assert!(
                diff < tolerance,
                "Delay IR mismatch at sample {i}: output={}, expected={expected}, diff={diff}",
                all_output[i],
            );
        }
    }

    #[test]
    fn test_convolution_5_second_ir() {
        // 5-second IR at 48kHz = 240000 samples.
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let ir_len: usize = 240_000;
        let block_size = Fft1024::SIZE / 2;
        let expected_partitions = ir_len.div_ceil(block_size);

        // Build a decaying IR.
        let ir: Vec<f32> = (0..ir_len)
            .map(|i| (-5.0 * i as f32 / ir_len as f32).exp() * 0.3)
            .collect();

        let node = ConvolutionNode::new_with_ir(&ir);
        assert_eq!(
            node.num_ir_partitions, expected_partitions,
            "5s IR at 48kHz should have {expected_partitions} partitions"
        );
        assert_eq!(node.ir_partitions.len(), expected_partitions);

        // Verify tail length.
        let tail = node.tail_samples_impl();
        assert_eq!(tail, (expected_partitions * block_size) as u32);

        // Process a few blocks to confirm basic processing works.
        let mut node = node;
        node.mix = 1.0;
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48000.0,
            ..ProcessContext::default()
        };
        for _ in 0..5 {
            let mut in_buf = pool.get_audio_buffer(block_size, 1);
            in_buf.as_raw_mut().fill(0.05);
            let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
            let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
            assert!(out.get(0).is_some(), "Expected audio output from 5s IR");
        }
    }

    #[test]
    fn test_convolution_known_filter_response() {
        // Create a simple low-pass filter IR (sinc-based).
        // Process a signal that mixes low-frequency and high-frequency components.
        // Verify the high-frequency component is attenuated relative to the
        // low-frequency one.
        use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

        let block_size = Fft1024::SIZE / 2; // 512
        let sample_rate = 44100.0_f32;

        // Build a simple windowed-sinc low-pass IR.
        // Cutoff around 2000 Hz.
        let ir_len = 128;
        let cutoff = 2000.0 / sample_rate; // normalized cutoff
        let mid = (ir_len / 2) as f32;
        let ir: Vec<f32> = (0..ir_len)
            .map(|i| {
                let n = i as f32 - mid;
                // sinc
                let sinc = if n.abs() < 1e-6 {
                    2.0 * core::f32::consts::PI * cutoff
                } else {
                    (2.0 * core::f32::consts::PI * cutoff * n).sin() / n
                };
                // Hann window
                let window =
                    0.5 * (1.0 - (2.0 * core::f32::consts::PI * i as f32 / ir_len as f32).cos());
                sinc * window
            })
            .collect();

        // Normalize IR so passband gain ≈ 1.
        let ir_sum: f32 = ir.iter().sum();
        let ir: Vec<f32> = ir.iter().map(|&x| x / ir_sum).collect();

        let mut node = ConvolutionNode::new_with_ir(&ir);
        node.mix = 1.0;
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: sample_rate as f64,
            ..ProcessContext::default()
        };

        // Generate test signal: sum of 200 Hz sine (low) and 10000 Hz sine (high).
        let num_blocks = 20;
        let total_samples = num_blocks * block_size;
        let low_freq = 200.0_f32;
        let high_freq = 10000.0_f32;

        let input_signal: Vec<f32> = (0..total_samples)
            .map(|i| {
                let t = i as f32 / sample_rate;
                (2.0 * core::f32::consts::PI * low_freq * t).sin()
                    + (2.0 * core::f32::consts::PI * high_freq * t).sin()
            })
            .collect();

        let mut output_signal = Vec::with_capacity(total_samples);
        for block_idx in 0..num_blocks {
            let start = block_idx * block_size;
            let mut in_buf = pool.get_audio_buffer(block_size, 1);
            in_buf.as_raw_mut()[..block_size]
                .copy_from_slice(&input_signal[start..start + block_size]);
            let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Control(1.0)]);
            let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
            if let Some(DataValue::Audio(b)) = out.get(0) {
                output_signal.extend_from_slice(b.as_raw());
            }
        }

        // Measure energy of the output in two frequency bands.
        // Use the last portion of the output (after filter settling).
        let analysis_start = 10 * block_size;
        let analysis_end = total_samples.min(output_signal.len());
        let analysis_len = analysis_end - analysis_start;

        // Compute energy by correlating with low-freq and high-freq sinusoids.
        let mut low_energy = 0.0_f32;
        let mut high_energy = 0.0_f32;
        for i in 0..analysis_len {
            let t = (analysis_start + i) as f32 / sample_rate;
            let sample = output_signal[analysis_start + i];

            // Correlate with low frequency.
            let low_sin = (2.0 * core::f32::consts::PI * low_freq * t).sin();
            let low_cos = (2.0 * core::f32::consts::PI * low_freq * t).cos();
            low_energy += sample * low_sin;
            low_energy += sample * low_cos;

            // Correlate with high frequency.
            let high_sin = (2.0 * core::f32::consts::PI * high_freq * t).sin();
            let high_cos = (2.0 * core::f32::consts::PI * high_freq * t).cos();
            high_energy += sample * high_sin;
            high_energy += sample * high_cos;
        }

        low_energy = low_energy.abs() / analysis_len as f32;
        high_energy = high_energy.abs() / analysis_len as f32;

        // The low-pass filter should make low_energy >> high_energy.
        assert!(
            low_energy > high_energy * 5.0,
            "Low-pass filter should attenuate high frequencies: low_energy={low_energy}, \
             high_energy={high_energy}, ratio={}",
            low_energy / high_energy.max(1e-12),
        );
    }

    #[test]
    fn test_convolution_load_sample_preserves_ir_amplitude_across_short_and_long_tails() {
        use crate::graph::{GraphMessage, GraphNode};

        let mut short_ir = vec![0.0_f32; 512];
        short_ir[0] = 1.0;
        let mut long_ir = vec![0.0_f32; 4096];
        long_ir[0] = 1.0;
        for (i, sample) in long_ir.iter_mut().enumerate().skip(1) {
            *sample = 0.5 * (-3.0 * (i as f32) / 4096.0).exp();
        }

        let mut short_node = ConvolutionNode::default();
        short_node.handle_message(GraphMessage::LoadSample {
            layer: 0,
            note: 60,
            data: short_ir.into(),
            sample_rate: Some(48_000.0),
            channels: Some(1),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
        });

        let mut long_node = ConvolutionNode::default();
        long_node.handle_message(GraphMessage::LoadSample {
            layer: 0,
            note: 60,
            data: long_ir.into(),
            sample_rate: Some(48_000.0),
            channels: Some(1),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
        });

        assert_eq!(short_node.num_ir_partitions, 1);
        assert_eq!(long_node.num_ir_partitions, 8);
        // The first partition of long_node must not be attenuated relative to short_node
        let short_dc = short_node.ir_partitions[0][0].norm();
        let long_dc = long_node.ir_partitions[0][0].norm();
        assert!(
            long_dc > short_dc,
            "Long reverb IR loaded via LoadSample must retain its full tail energy without L2 attenuation (short_dc={short_dc}, long_dc={long_dc})"
        );
    }
}
