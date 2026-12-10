use alloc::{string::ToString, sync::Arc, vec, vec::Vec};

use audio_engine_macros::audio_node;
use num_complex::Complex;
use serde::{Deserialize, Serialize};

pub use crate::dsp::convolution_ir::{
    CONV_BLOCK_SIZE, CONV_FFT_SIZE, ConvolutionSwapRequest, DEFAULT_IR_SWAP_CROSSFADE_SAMPLES,
    MAX_IR_LEN, MAX_PARTITIONS, PartitionedIr, RoomIrSpec, simd_complex_mac,
};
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
    /// Pre-computed frequency-domain IR partitions (used by `set_ir`).
    ir_partitions: Vec<[Complex<f32>; CONV_FFT_SIZE]>,
    /// Number of active IR partitions.
    num_ir_partitions: usize,
    /// Active off-thread pre-FFT'd IR swapped in with zero audio-thread FFTs or allocations.
    active_ir: Option<Arc<PartitionedIr>>,
    /// Outgoing IR rendered from the shared input history ring during equal-power crossfades.
    prev_ir: Option<Arc<PartitionedIr>>,
    /// Equal-power crossfade progress counters (`crossfade_pos < crossfade_len` while active).
    crossfade_pos: usize,
    crossfade_len: usize,
    /// FFT block boundaries remaining to warm `active_ir`'s overlap-add state before ramping.
    crossfade_warmup_blocks: u8,
    /// Optional lock-free bounded queue for runtime IR swap requests (`Send + Sync`, `no_std`).
    swap_rx: Option<Arc<crossbeam_queue::ArrayQueue<ConvolutionSwapRequest>>>,
    /// Optional lock-free bounded queue returning retired IR `Arc`s off the audio thread.
    retire_tx: Option<Arc<crossbeam_queue::ArrayQueue<Arc<PartitionedIr>>>>,
    /// Retained sample/IR `Arc`s preventing audio-thread deallocation when no retire queue is attached.
    retained_sample_arcs: [Option<Arc<Vec<f32>>>; RETAINED_SAMPLE_ARCS],
    retained_arc_cursor: usize,
    retained_ir_arcs: [Option<Arc<PartitionedIr>>; RETAINED_SAMPLE_ARCS],
    retained_ir_cursor: usize,
}

/// Per-channel overlap-save convolution state.
#[derive(Debug, Clone)]
struct ConvolutionFftState {
    input_history: Vec<[Complex<f32>; CONV_FFT_SIZE]>,
    overlap_buffer: Vec<f32>,
    prev_overlap_buffer: Vec<f32>,
    scratch_block: Vec<Complex<f32>>,
    scratch_acc: Vec<Complex<f32>>,
    input_buffer: Vec<f32>,
    dry_delay: Vec<f32>,
    input_pos: usize,
    history_pos: usize,
}

impl ConvolutionFftState {
    fn new(num_partitions: usize) -> Self {
        let cap = num_partitions.max(MAX_PARTITIONS);
        let mut input_history = Vec::with_capacity(cap);
        input_history.resize(num_partitions, [Complex::ZERO; CONV_FFT_SIZE]);
        Self {
            input_history,
            overlap_buffer: vec![0.0; CONV_FFT_SIZE],
            prev_overlap_buffer: vec![0.0; CONV_FFT_SIZE],
            scratch_block: vec![Complex::ZERO; CONV_FFT_SIZE],
            scratch_acc: vec![Complex::ZERO; CONV_FFT_SIZE],
            input_buffer: vec![0.0; CONV_BLOCK_SIZE],
            dry_delay: vec![0.0; CONV_BLOCK_SIZE],
            input_pos: 0,
            history_pos: 0,
        }
    }

    fn reset_for_partitions(&mut self, num_partitions: usize) {
        self.input_history
            .resize(num_partitions, [Complex::ZERO; CONV_FFT_SIZE]);
        for hist in &mut self.input_history {
            hist.fill(Complex::ZERO);
        }
        self.overlap_buffer.fill(0.0);
        self.prev_overlap_buffer.fill(0.0);
        self.scratch_block.fill(Complex::ZERO);
        self.scratch_acc.fill(Complex::ZERO);
        self.input_buffer.fill(0.0);
        self.dry_delay.fill(0.0);
        self.input_pos = 0;
        self.history_pos = 0;
    }

    fn ensure_history_len_zero_alloc(&mut self, needed: usize) {
        let target = needed.min(self.input_history.capacity());
        let old_len = self.input_history.len();
        if old_len < target {
            if old_len > 0 {
                // Linearize ring so [0..old_len) runs oldest -> newest before appending zeros.
                if self.history_pos > 0 && self.history_pos < old_len {
                    self.input_history.rotate_left(self.history_pos);
                }
                self.history_pos = old_len;
            }
            self.input_history
                .resize(target, [Complex::ZERO; CONV_FFT_SIZE]);
        }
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
            active_ir: None,
            prev_ir: None,
            crossfade_pos: 0,
            crossfade_len: 0,
            crossfade_warmup_blocks: 0,
            swap_rx: None,
            retire_tx: None,
            retained_sample_arcs: core::array::from_fn(|_| None),
            retained_arc_cursor: 0,
            retained_ir_arcs: core::array::from_fn(|_| None),
            retained_ir_cursor: 0,
        }
    }

    /// Attaches a lock-free bounded queue pair (`Send + Sync`, `no_std`) for swapping pre-computed
    /// [`PartitionedIr`]s from a game/simulation thread and reclaiming retired `Arc<PartitionedIr>`
    /// instances off the RT thread.
    #[must_use]
    pub fn attach_ir_swap_channel(
        &mut self,
        capacity: usize,
    ) -> (
        Arc<crossbeam_queue::ArrayQueue<ConvolutionSwapRequest>>,
        Arc<crossbeam_queue::ArrayQueue<Arc<PartitionedIr>>>,
    ) {
        let cap = capacity.max(2);
        let swap_q = Arc::new(crossbeam_queue::ArrayQueue::new(cap));
        let retire_q = Arc::new(crossbeam_queue::ArrayQueue::new(cap.saturating_mul(2)));
        self.swap_rx = Some(Arc::clone(&swap_q));
        self.retire_tx = Some(Arc::clone(&retire_q));
        (swap_q, retire_q)
    }

    fn retire_ir(&mut self, ir: Arc<PartitionedIr>) {
        if let Some(ref tx) = self.retire_tx {
            match tx.push(ir) {
                Ok(()) => return,
                Err(returned) => {
                    self.retained_ir_arcs[self.retained_ir_cursor] = Some(returned);
                    self.retained_ir_cursor = (self.retained_ir_cursor + 1) % RETAINED_SAMPLE_ARCS;
                    return;
                }
            }
        }
        self.retained_ir_arcs[self.retained_ir_cursor] = Some(ir);
        self.retained_ir_cursor = (self.retained_ir_cursor + 1) % RETAINED_SAMPLE_ARCS;
    }

    /// Releases any retained IR `Arc`s (call off the audio thread).
    pub fn drain_retired_irs(&mut self) {
        self.retained_ir_arcs.fill(None);
    }

    /// Swaps the active impulse response to a pre-FFT'd [`PartitionedIr`] with zero audio-thread
    /// allocations or FFTs and an optional equal-power crossfade over the shared input history.
    pub fn swap_ir_precomputed(&mut self, ir: Arc<PartitionedIr>, crossfade_samples: usize) {
        let next_count = ir.partition_count();
        for st in &mut self.channel_states {
            st.ensure_history_len_zero_alloc(next_count);
        }
        if crossfade_samples > 0 && self.active_ir.is_some() {
            if self.prev_ir.is_some() && self.crossfade_warmup_blocks > 0 {
                // Previous swap had not yet warmed up `active_ir`; keep the clean audible `prev_ir`.
                if let Some(unwarmed) = self.active_ir.replace(ir) {
                    self.retire_ir(unwarmed);
                }
            } else {
                if let Some(old_prev) = self.prev_ir.take() {
                    self.retire_ir(old_prev);
                }
                if let Some(prev) = self.active_ir.replace(ir) {
                    for st in &mut self.channel_states {
                        st.prev_overlap_buffer.copy_from_slice(&st.overlap_buffer);
                    }
                    self.prev_ir = Some(prev);
                }
            }
            // Clear `overlap_buffer` and let 2 overlap-add FFT blocks prime the new IR before
            // starting the equal-power ramp so there is zero +3 dB bump or block-boundary click.
            for st in &mut self.channel_states {
                st.overlap_buffer.fill(0.0);
            }
            self.crossfade_warmup_blocks = 2;
            self.crossfade_pos = 0;
            self.crossfade_len = crossfade_samples;
        } else {
            if let Some(old_prev) = self.prev_ir.take() {
                self.retire_ir(old_prev);
            }
            if let Some(old_active) = self.active_ir.replace(ir) {
                self.retire_ir(old_active);
            }
            self.crossfade_warmup_blocks = 0;
            self.crossfade_pos = 0;
            self.crossfade_len = 0;
        }
        self.num_ir_partitions = next_count;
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
                self.set_ir_interleaved(&data, channels.unwrap_or(1).max(1));
                self.retained_sample_arcs[self.retained_arc_cursor] = Some(data);
                self.retained_arc_cursor = (self.retained_arc_cursor + 1) % RETAINED_SAMPLE_ARCS;
            }
            _ => {}
        }
    }

    /// Create a convolution node pre-loaded with an impulse response.
    #[must_use]
    pub fn new_with_ir(ir: &[f32]) -> Self {
        let mut node = Self::new();
        node.activate_impl(48_000.0, CONV_BLOCK_SIZE);
        node.set_ir(ir);
        node
    }

    /// Create a convolution node backed directly by a pre-FFT'd [`PartitionedIr`].
    #[must_use]
    pub fn new_with_partitioned_ir(ir: Arc<PartitionedIr>) -> Self {
        let mut node = Self::new();
        node.activate_impl(48_000.0, CONV_BLOCK_SIZE);
        node.swap_ir_precomputed(ir, 0);
        node
    }

    /// Replace the current impulse response in-place without real-time heap allocations.
    pub fn set_ir(&mut self, ir: &[f32]) {
        self.set_ir_interleaved(ir, 1);
    }

    /// Downmixes interleaved multi-channel PCM directly into pre-allocated FFT partitions with
    /// zero heap allocations after [`Self::activate_impl`].
    pub fn set_ir_interleaved(&mut self, data: &[f32], channels: usize) {
        if let Some(old) = self.active_ir.take() {
            self.retire_ir(old);
        }
        if let Some(old_prev) = self.prev_ir.take() {
            self.retire_ir(old_prev);
        }
        self.crossfade_warmup_blocks = 0;
        self.crossfade_pos = 0;
        self.crossfade_len = 0;
        let ch = channels.max(1);
        let total_frames = data.len() / ch;
        let num_partitions = total_frames.div_ceil(CONV_BLOCK_SIZE);
        let inv_ch = 1.0_f32 / (ch as f32);
        self.ir_partitions
            .resize(num_partitions, [Complex::ZERO; CONV_FFT_SIZE]);
        for (i, partition) in self
            .ir_partitions
            .iter_mut()
            .enumerate()
            .take(num_partitions)
        {
            let start = i * CONV_BLOCK_SIZE;
            let end = (start + CONV_BLOCK_SIZE).min(total_frames);
            partition.fill(Complex::ZERO);
            for (j, frame_idx) in (start..end).enumerate() {
                let base = frame_idx * ch;
                let mut sum = 0.0_f32;
                for c in 0..ch {
                    let s = data[base + c];
                    if s.is_finite() {
                        sum += s;
                    }
                }
                partition[j] = Complex::new(sum * inv_ch, 0.0);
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

    fn convolve_history_into(
        input_history: &[[Complex<f32>; CONV_FFT_SIZE]],
        history_pos: usize,
        ir_partitions: &[[Complex<f32>; CONV_FFT_SIZE]],
        num_partitions: usize,
        accumulator: &mut [Complex<f32>],
        overlap_buffer: &mut [f32],
    ) {
        // Real input + real IR spectra are Hermitian-symmetric (`X[N-k] = conj(X[k])`), so only
        // bins `0..=CONV_BLOCK_SIZE` need complex multiply-accumulate (~2x faster across long IRs).
        const HALF_BINS: usize = CONV_BLOCK_SIZE + 1;
        let hist_len = input_history.len();
        if hist_len == 0 || num_partitions == 0 {
            overlap_buffer[..CONV_BLOCK_SIZE].fill(0.0);
            return;
        }
        accumulator[..HALF_BINS].fill(Complex::ZERO);
        let active_p = num_partitions.min(ir_partitions.len()).min(hist_len);
        for (p, ir_f) in ir_partitions.iter().enumerate().take(active_p) {
            let h_idx = (history_pos + hist_len - p) % hist_len;
            simd_complex_mac(
                &mut accumulator[..HALF_BINS],
                &input_history[h_idx][..HALF_BINS],
                &ir_f[..HALF_BINS],
            );
        }
        for k in 1..CONV_BLOCK_SIZE {
            accumulator[CONV_FFT_SIZE - k] = accumulator[k].conj();
        }
        Fft1024::inverse(&mut accumulator[..]);
        for k in 0..CONV_BLOCK_SIZE {
            let head = accumulator[k].re;
            let tail = accumulator[k + CONV_BLOCK_SIZE].re;
            overlap_buffer[k] = overlap_buffer[k + CONV_BLOCK_SIZE] + head;
            overlap_buffer[k + CONV_BLOCK_SIZE] = tail;
        }
    }

    fn process_channel_sample(
        state: &mut ConvolutionFftState,
        ir_partitions: &[[Complex<f32>; CONV_FFT_SIZE]],
        prev_ir_partitions: Option<&[[Complex<f32>; CONV_FFT_SIZE]]>,
        fade_in_gain: f32,
        fade_out_gain: f32,
        input_sample: f32,
        mix: f32,
    ) -> f32 {
        let dry = state.dry_delay[state.input_pos];
        state.dry_delay[state.input_pos] = input_sample;
        state.input_buffer[state.input_pos] = input_sample;

        let wet_cur = state.overlap_buffer[state.input_pos];
        state.overlap_buffer[state.input_pos] = 0.0;
        let wet = if prev_ir_partitions.is_some() {
            let wet_prev = state.prev_overlap_buffer[state.input_pos];
            state.prev_overlap_buffer[state.input_pos] = 0.0;
            wet_cur * fade_in_gain + wet_prev * fade_out_gain
        } else {
            wet_cur
        };
        let final_val = dry * (1.0 - mix) + wet * mix;

        state.input_pos += 1;
        if state.input_pos >= CONV_BLOCK_SIZE {
            state.input_pos = 0;
            let freq_block = &mut state.scratch_block;
            freq_block.fill(Complex::ZERO);
            for (j, &s) in state.input_buffer.iter().enumerate() {
                freq_block[j] = Complex::new(s, 0.0);
            }
            Fft1024::forward(&mut freq_block[..]);
            let hist_len = state.input_history.len();
            if hist_len > 0 {
                state.input_history[state.history_pos].copy_from_slice(freq_block);
                Self::convolve_history_into(
                    &state.input_history,
                    state.history_pos,
                    ir_partitions,
                    ir_partitions.len(),
                    &mut state.scratch_acc,
                    &mut state.overlap_buffer,
                );
                if let Some(prev_parts) = prev_ir_partitions {
                    Self::convolve_history_into(
                        &state.input_history,
                        state.history_pos,
                        prev_parts,
                        prev_parts.len(),
                        &mut state.scratch_acc,
                        &mut state.prev_overlap_buffer,
                    );
                }
                state.history_pos = (state.history_pos + 1) % hist_len;
            }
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
            state.prev_overlap_buffer.fill(0.0);
            for hist in &mut state.input_history {
                hist.fill(Complex::ZERO);
            }
            state.scratch_block.fill(Complex::ZERO);
            state.scratch_acc.fill(Complex::ZERO);
            state.history_pos = 0;
        }
        if let Some(old_prev) = self.prev_ir.take() {
            self.retire_ir(old_prev);
        }
        self.crossfade_warmup_blocks = 0;
        self.crossfade_pos = 0;
        self.crossfade_len = 0;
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

        // Drain lock-free runtime IR swap queue (taking the latest pending room IR).
        let mut latest_swap: Option<ConvolutionSwapRequest> = None;
        if let Some(rx) = self.swap_rx.take() {
            while let Some(req) = rx.pop() {
                if let Some(superseded) = latest_swap.replace(req) {
                    self.retire_ir(superseded.ir);
                }
            }
            self.swap_rx = Some(rx);
        }
        if let Some(req) = latest_swap {
            self.swap_ir_precomputed(req.ir, req.crossfade_samples);
        }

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
            if self.channel_states.len() < chan_count {
                crate::logging::warn!(
                    "WARNING: RT allocation in process(): had {} channel states but need {chan_count}. activate_impl() should pre-allocate enough.",
                    self.channel_states.len()
                );
                self.ensure_channel_states(chan_count);
            }
            let available_channels = chan_count.min(self.channel_states.len());
            let raw = audio_in.as_raw_mut();
            let active_slice = self.active_ir.as_deref().map_or_else(
                || &self.ir_partitions[..self.num_ir_partitions.min(self.ir_partitions.len())],
                PartitionedIr::partitions,
            );
            let prev_slice = if self.crossfade_len > 0 && self.crossfade_pos < self.crossfade_len {
                self.prev_ir.as_deref().map(PartitionedIr::partitions)
            } else {
                None
            };

            let inv_fade = 1.0_f32 / (self.crossfade_len.max(1) as f32);
            let (cos_d, sin_d) = if prev_slice.is_some() {
                let d_angle = core::f32::consts::FRAC_PI_2 * inv_fade;
                (libm::cosf(d_angle), libm::sinf(d_angle))
            } else {
                (1.0, 0.0)
            };
            let mut fade_sin = 0.0_f32;
            let mut fade_cos = 1.0_f32;
            let mut osc_initialized = false;

            for i in 0..frames {
                self.smoothed_mix_stage1 += smooth_alpha * (target_mix - self.smoothed_mix_stage1);
                self.smoothed_mix += smooth_alpha * (self.smoothed_mix_stage1 - self.smoothed_mix);
                let mix = self.smoothed_mix;
                let (fade_in, fade_out) = if prev_slice.is_some() {
                    if self.crossfade_warmup_blocks > 0 {
                        (0.0, 1.0)
                    } else if self.crossfade_pos >= self.crossfade_len {
                        (1.0, 0.0)
                    } else {
                        if !osc_initialized {
                            let angle = (self.crossfade_pos as f32 * inv_fade).clamp(0.0, 1.0)
                                * core::f32::consts::FRAC_PI_2;
                            fade_sin = libm::sinf(angle);
                            fade_cos = libm::cosf(angle);
                            osc_initialized = true;
                        }
                        let cur = (fade_sin.clamp(0.0, 1.0), fade_cos.clamp(0.0, 1.0));
                        let next_sin = fade_sin * cos_d + fade_cos * sin_d;
                        let next_cos = fade_cos * cos_d - fade_sin * sin_d;
                        fade_sin = next_sin;
                        fade_cos = next_cos;
                        self.crossfade_pos = self.crossfade_pos.saturating_add(1);
                        cur
                    }
                } else {
                    (1.0, 0.0)
                };
                let mut block_wrapped = false;
                for (c, ch_state) in self
                    .channel_states
                    .iter_mut()
                    .enumerate()
                    .take(available_channels)
                {
                    let idx = i * chan_count + c;
                    let input_sample = raw[idx];
                    raw[idx] = Self::process_channel_sample(
                        ch_state,
                        active_slice,
                        prev_slice,
                        fade_in,
                        fade_out,
                        input_sample,
                        mix,
                    );
                    if c == 0 && ch_state.input_pos == 0 {
                        block_wrapped = true;
                    }
                }
                if block_wrapped && self.crossfade_warmup_blocks > 0 {
                    self.crossfade_warmup_blocks -= 1;
                }
            }
            if self.crossfade_len > 0
                && self.crossfade_warmup_blocks == 0
                && self.crossfade_pos >= self.crossfade_len
                && let Some(finished_prev) = self.prev_ir.take()
            {
                self.crossfade_pos = 0;
                self.crossfade_len = 0;
                self.retire_ir(finished_prev);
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
mod tests;
