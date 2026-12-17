//! Planar channel-major `PlanarRing`, causal `Conv1d`, `Conv1x1`, and `FiLM` primitives.
//!
//! Vectorizes across contiguous frame lanes with `wide::f32x8` (zero cross-lane reductions)
//! and supports O(1) steady-state prewarm ring caching.

use alloc::{format, vec, vec::Vec};

use wide::f32x8;

use super::schema::{NamError, NamWeightCursor};

const SIMD_LANES: usize = 8;

/// Borrowed channel-major planar audio buffer view (`channels × stride`).
#[derive(Debug, Clone, Copy)]
pub struct PlanarSlice<'a> {
    /// Flat channel-major sample storage.
    pub data: &'a [f32],
    /// Per-channel frame stride.
    pub stride: usize,
}

/// Mutably borrowed channel-major planar audio buffer view (`channels × stride`).
#[derive(Debug)]
pub struct PlanarSliceMut<'a> {
    /// Flat channel-major sample storage.
    pub data: &'a mut [f32],
    /// Per-channel frame stride.
    pub stride: usize,
}

/// Structural parameters for constructing a causal grouped [`NamConv1d`].
#[derive(Debug, Clone, Copy)]
pub struct Conv1dConfig {
    /// Input channel count.
    pub in_channels: usize,
    /// Output channel count.
    pub out_channels: usize,
    /// Convolution kernel tap count.
    pub kernel_size: usize,
    /// Whether a per-output-channel bias vector follows the kernel weights.
    pub has_bias: bool,
    /// Causal tap dilation stride.
    pub dilation: usize,
    /// Grouped convolution group count.
    pub groups: usize,
}

/// Channel-major linear+memmove history ring buffer (`channels × stride`).
///
/// Layout per channel: `[history (lookback) | current block (frames) | spare headroom]`.
/// Compacts only when `write_pos + frames > stride`, amortizing `memmove` over many blocks.
#[derive(Debug, Clone)]
pub struct PlanarRing {
    channels: usize,
    lookback: usize,
    stride: usize,
    write_pos: usize,
    data: Vec<f32>,
    cached_col: Option<Vec<f32>>,
}

impl PlanarRing {
    /// Creates a zero-initialized ring for `channels`, `lookback`, and `max_block`.
    #[must_use]
    pub fn new(channels: usize, lookback: usize, max_block: usize) -> Self {
        let block = max_block.max(1);
        let stride = (lookback.saturating_mul(2) + block.saturating_mul(2)).max(lookback + block);
        Self {
            channels,
            lookback,
            stride,
            write_pos: lookback,
            data: vec![0.0_f32; channels * stride],
            cached_col: None,
        }
    }

    /// Re-sizes only if `max_block` exceeds current capacity and clears state.
    pub fn prepare(&mut self, max_block: usize) {
        let needed = self.lookback + max_block.max(1);
        if self.stride < needed {
            let block = max_block.max(1);
            self.stride = self.lookback.saturating_mul(2) + block.saturating_mul(2);
            self.data.resize(self.channels * self.stride, 0.0);
        }
        self.reset();
    }

    /// Zeros history and resets `write_pos = lookback`.
    pub fn reset(&mut self) {
        self.data.fill(0.0);
        self.write_pos = self.lookback;
    }

    /// Ensures space for `frames` new samples without reallocating.
    #[inline]
    pub fn ensure_write_space(&mut self, frames: usize) {
        if self.write_pos + frames > self.stride {
            let src_start = self.write_pos - self.lookback;
            if self.lookback > 0 {
                for ch in 0..self.channels {
                    let base = ch * self.stride;
                    self.data
                        .copy_within(base + src_start..base + self.write_pos, base);
                }
            }
            self.write_pos = self.lookback;
        }
    }

    /// Copies planar `input` (`channels × in_stride`) into the write window.
    #[inline]
    pub fn push_planar(&mut self, input: &[f32], in_stride: usize, frames: usize) {
        self.ensure_write_space(frames);
        let wp = self.write_pos;
        for ch in 0..self.channels {
            let src = &input[ch * in_stride..ch * in_stride + frames];
            let dst = &mut self.data[ch * self.stride + wp..ch * self.stride + wp + frames];
            dst.copy_from_slice(src);
        }
    }

    /// Returns a mutable write slice for channel `ch` of length `frames` after `ensure_write_space`.
    #[inline]
    pub fn write_plane_mut(&mut self, ch: usize, frames: usize) -> &mut [f32] {
        let start = ch * self.stride + self.write_pos;
        &mut self.data[start..start + frames]
    }

    /// Returns a read slice for channel `ch` lagged by `lag` samples (`lag <= lookback`).
    #[inline]
    #[must_use]
    pub fn read_lagged_plane(&self, ch: usize, lag: usize, frames: usize) -> &[f32] {
        let start = ch * self.stride + (self.write_pos - lag);
        &self.data[start..start + frames]
    }

    /// Advances `write_pos` after processing `frames` samples.
    #[inline]
    pub const fn advance(&mut self, frames: usize) {
        self.write_pos += frames;
    }

    /// Saves the most recently written column for O(1) steady-state prewarm restoration.
    pub fn cache_last_column(&mut self) {
        if self.lookback == 0 || self.write_pos == 0 {
            return;
        }
        let col_idx = self.write_pos - 1;
        let mut col = Vec::with_capacity(self.channels);
        for ch in 0..self.channels {
            col.push(self.data[ch * self.stride + col_idx]);
        }
        self.cached_col = Some(col);
    }

    /// Restores the steady-state prewarm column across `[0..lookback)` if cached.
    #[must_use]
    pub fn restore_cached_column(&mut self) -> bool {
        let Some(col) = &self.cached_col else {
            return false;
        };
        for (ch, &val) in col.iter().enumerate() {
            let base = ch * self.stride;
            self.data[base..base + self.lookback].fill(val);
        }
        self.write_pos = self.lookback;
        true
    }
}

/// Fused SIMD multiply-accumulate: `dst[t] += weight * src[t]` across contiguous frame slices.
#[inline]
pub fn simd_mac_plane(dst: &mut [f32], src: &[f32], weight: f32) {
    let w = f32x8::splat(weight);
    let (dst_chunks, dst_rem) = dst.as_chunks_mut::<SIMD_LANES>();
    let (src_chunks, src_rem) = src.as_chunks::<SIMD_LANES>();
    for (d, &s) in dst_chunks.iter_mut().zip(src_chunks) {
        let out = f32x8::from(*d) + f32x8::from(s) * w;
        *d = out.to_array();
    }
    for (d, &s) in dst_rem.iter_mut().zip(src_rem) {
        *d += s * weight;
    }
}

/// Causal grouped 1D convolution matching `NeuralAmpModelerCore/NAM/conv1d.cpp`.
///
/// Flat weights are stored tap-major `k = 0..kernel_size` (`k = 0` oldest, `k = K - 1` newest)
/// with per-group row-major `(out_per_group, in_per_group)` blocks for fast sequential MACs.
#[derive(Debug, Clone)]
pub struct NamConv1d {
    in_channels: usize,
    out_channels: usize,
    kernel_size: usize,
    dilation: usize,
    groups: usize,
    /// Tap-major weights indexed as `[k][g][out_in_g][in_in_g]`.
    weights_tap_major: Vec<f32>,
    bias: Option<Vec<f32>>,
    ring: PlanarRing,
}

impl NamConv1d {
    /// Parses a grouped causal `Conv1d` from the flat `.nam` weight cursor.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::InvalidConfig`] when any dimension is zero or not divisible by
    /// `groups`, or [`NamError::WeightCountMismatch`] if `cursor` runs out of weights.
    pub fn from_cursor(
        cfg: Conv1dConfig,
        max_block: usize,
        cursor: &mut NamWeightCursor<'_>,
        context: &str,
    ) -> Result<Self, NamError> {
        let Conv1dConfig {
            in_channels,
            out_channels,
            kernel_size,
            has_bias,
            dilation,
            groups,
        } = cfg;
        if in_channels == 0 || out_channels == 0 || kernel_size == 0 || dilation == 0 || groups == 0
        {
            return Err(NamError::InvalidConfig(format!(
                "{context}: invalid Conv1d dimensions in={in_channels} out={out_channels} k={kernel_size} d={dilation} g={groups}"
            )));
        }
        if !in_channels.is_multiple_of(groups) || !out_channels.is_multiple_of(groups) {
            return Err(NamError::InvalidConfig(format!(
                "{context}: in={in_channels} and out={out_channels} must be divisible by groups={groups}"
            )));
        }
        let in_per_g = in_channels / groups;
        let out_per_g = out_channels / groups;
        let tap_stride = groups * out_per_g * in_per_g;
        let mut weights_tap_major = vec![0.0_f32; kernel_size * tap_stride];

        for g in 0..groups {
            for i in 0..out_per_g {
                for j in 0..in_per_g {
                    let taps = cursor.take_slice(kernel_size, context)?;
                    for (k, &w) in taps.iter().enumerate() {
                        let dst_idx = k * tap_stride + (g * out_per_g + i) * in_per_g + j;
                        weights_tap_major[dst_idx] = w;
                    }
                }
            }
        }
        let bias = if has_bias {
            Some(cursor.take_slice(out_channels, context)?.to_vec())
        } else {
            None
        };
        let lookback = (kernel_size - 1) * dilation;
        Ok(Self {
            in_channels,
            out_channels,
            kernel_size,
            dilation,
            groups,
            weights_tap_major,
            bias,
            ring: PlanarRing::new(in_channels, lookback, max_block),
        })
    }

    /// Receptive-field history lookback `(kernel_size - 1) * dilation`.
    #[inline]
    #[must_use]
    pub const fn lookback(&self) -> usize {
        (self.kernel_size - 1) * self.dilation
    }

    /// Returns `(in_channels, out_channels, kernel_size, dilation, groups, has_bias)`.
    #[inline]
    #[must_use]
    pub const fn out_channels(&self) -> usize {
        self.out_channels
    }

    /// Prepares internal ring capacity for blocks up to `max_block` and resets history.
    pub fn prepare(&mut self, max_block: usize) {
        self.ring.prepare(max_block);
    }

    /// Resets ring buffer history to zero.
    pub fn reset(&mut self) {
        self.ring.reset();
    }

    /// Caches steady-state ring column after initial silence prewarm.
    pub fn cache_prewarm_state(&mut self) {
        self.ring.cache_last_column();
    }

    /// Restores cached steady-state ring column if available.
    #[must_use]
    pub fn restore_prewarm_state(&mut self) -> bool {
        self.ring.restore_cached_column()
    }

    /// Processes planar `input` (`in_channels × in_stride`) into `output` (`out_channels × out_stride`).
    pub fn process(
        &mut self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        self.ring.push_planar(input, in_stride, frames);
        let in_per_g = self.in_channels / self.groups;
        let out_per_g = self.out_channels / self.groups;
        let tap_stride = self.groups * out_per_g * in_per_g;

        for g in 0..self.groups {
            let in_g_base = g * in_per_g;
            let out_g_base = g * out_per_g;
            for i in 0..out_per_g {
                let co = out_g_base + i;
                let init_bias = self.bias.as_ref().map_or(0.0, |b| b[co]);
                let bias_v = f32x8::splat(init_bias);
                let dst = &mut output[co * out_stride..co * out_stride + frames];
                let mut t = 0;
                while t + SIMD_LANES <= frames {
                    let mut acc = bias_v;
                    for k in 0..self.kernel_size {
                        let lag = (self.kernel_size - 1 - k) * self.dilation;
                        let w_row = &self.weights_tap_major
                            [k * tap_stride + co * in_per_g..k * tap_stride + (co + 1) * in_per_g];
                        for (j, &w) in w_row.iter().enumerate() {
                            let src = self.ring.read_lagged_plane(in_g_base + j, lag, frames);
                            let x_v = f32x8::from_array([
                                src[t],
                                src[t + 1],
                                src[t + 2],
                                src[t + 3],
                                src[t + 4],
                                src[t + 5],
                                src[t + 6],
                                src[t + 7],
                            ]);
                            acc += x_v * f32x8::splat(w);
                        }
                    }
                    dst[t..t + SIMD_LANES].copy_from_slice(&acc.to_array());
                    t += SIMD_LANES;
                }
                while t < frames {
                    let mut acc = init_bias;
                    for k in 0..self.kernel_size {
                        let lag = (self.kernel_size - 1 - k) * self.dilation;
                        let w_row = &self.weights_tap_major
                            [k * tap_stride + co * in_per_g..k * tap_stride + (co + 1) * in_per_g];
                        for (j, &w) in w_row.iter().enumerate() {
                            acc += self.ring.read_lagged_plane(in_g_base + j, lag, frames)[t] * w;
                        }
                    }
                    dst[t] = acc;
                    t += 1;
                }
            }
        }
        self.ring.advance(frames);
    }
}

/// Grouped 1×1 convolution matching `NeuralAmpModelerCore/NAM/dsp.cpp:363-398`.
#[derive(Debug, Clone)]
pub struct NamConv1x1 {
    in_channels: usize,
    out_channels: usize,
    groups: usize,
    weights: Vec<f32>,
    bias: Option<Vec<f32>>,
}

impl NamConv1x1 {
    /// Parses a grouped `Conv1x1` from the flat `.nam` weight cursor.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::InvalidConfig`] when channel/group dimensions are invalid, or
    /// [`NamError::WeightCountMismatch`] if `cursor` does not contain enough weights.
    pub fn from_cursor(
        in_channels: usize,
        out_channels: usize,
        has_bias: bool,
        groups: usize,
        cursor: &mut NamWeightCursor<'_>,
        context: &str,
    ) -> Result<Self, NamError> {
        if in_channels == 0 || out_channels == 0 || groups == 0 {
            return Err(NamError::InvalidConfig(format!(
                "{context}: invalid Conv1x1 dimensions in={in_channels} out={out_channels} g={groups}"
            )));
        }
        if !in_channels.is_multiple_of(groups) || !out_channels.is_multiple_of(groups) {
            return Err(NamError::InvalidConfig(format!(
                "{context}: in={in_channels} and out={out_channels} must be divisible by groups={groups}"
            )));
        }
        let in_per_g = in_channels / groups;
        let out_per_g = out_channels / groups;
        let weights = cursor
            .take_slice(groups * out_per_g * in_per_g, context)?
            .to_vec();
        let bias = if has_bias {
            Some(cursor.take_slice(out_channels, context)?.to_vec())
        } else {
            None
        };
        Ok(Self {
            in_channels,
            out_channels,
            groups,
            weights,
            bias,
        })
    }

    /// Output channel count.
    #[inline]
    #[must_use]
    pub const fn out_channels(&self) -> usize {
        self.out_channels
    }

    /// Overwrites `output` with `W * input + bias`.
    pub fn process(
        &self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        if let Some(bias) = &self.bias {
            for (co, &b) in bias.iter().enumerate() {
                output[co * out_stride..co * out_stride + frames].fill(b);
            }
        } else {
            for co in 0..self.out_channels {
                output[co * out_stride..co * out_stride + frames].fill(0.0);
            }
        }
        self.accumulate_weights(input, in_stride, output, out_stride, frames);
    }

    /// Adds `W * input + bias` into `output`.
    pub fn process_accumulate(
        &self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        if let Some(bias) = &self.bias {
            for (co, &b) in bias.iter().enumerate() {
                for v in &mut output[co * out_stride..co * out_stride + frames] {
                    *v += b;
                }
            }
        }
        self.accumulate_weights(input, in_stride, output, out_stride, frames);
    }

    #[inline]
    fn accumulate_weights(
        &self,
        input: &[f32],
        in_stride: usize,
        output: &mut [f32],
        out_stride: usize,
        frames: usize,
    ) {
        let in_per_g = self.in_channels / self.groups;
        let out_per_g = self.out_channels / self.groups;
        for g in 0..self.groups {
            let in_g_base = g * in_per_g;
            let out_g_base = g * out_per_g;
            for i in 0..out_per_g {
                let co = out_g_base + i;
                let w_row = &self.weights[co * in_per_g..(co + 1) * in_per_g];
                let dst = &mut output[co * out_stride..co * out_stride + frames];
                for (j, &w) in w_row.iter().enumerate() {
                    let src =
                        &input[(in_g_base + j) * in_stride..(in_g_base + j) * in_stride + frames];
                    simd_mac_plane(dst, src, w);
                }
            }
        }
    }
}

/// Feature-wise Linear Modulation (`FiLM`) matching `NeuralAmpModelerCore/NAM/film.h`.
#[derive(Debug, Clone)]
pub struct NamFilm {
    input_dim: usize,
    shift: bool,
    conv: NamConv1x1,
    scratch: Vec<f32>,
    scratch_stride: usize,
}

impl NamFilm {
    /// Parses a `FiLM` layer from the flat `.nam` weight cursor.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::InvalidConfig`] for invalid dimensions/groups or
    /// [`NamError::WeightCountMismatch`] if `cursor` runs out of weights.
    pub fn from_cursor(
        condition_dim: usize,
        input_dim: usize,
        shift: bool,
        groups: usize,
        max_block: usize,
        cursor: &mut NamWeightCursor<'_>,
        context: &str,
    ) -> Result<Self, NamError> {
        let out_dim = if shift { input_dim * 2 } else { input_dim };
        let conv = NamConv1x1::from_cursor(condition_dim, out_dim, true, groups, cursor, context)?;
        let stride = max_block.max(1);
        Ok(Self {
            input_dim,
            shift,
            conv,
            scratch: vec![0.0_f32; out_dim * stride],
            scratch_stride: stride,
        })
    }

    /// Ensures internal scratch accommodates `max_block` frames.
    pub fn prepare(&mut self, max_block: usize) {
        let stride = max_block.max(1);
        if self.scratch_stride < stride {
            self.scratch_stride = stride;
            self.scratch
                .resize(self.conv.out_channels() * self.scratch_stride, 0.0);
        }
    }

    /// Modulates `input` into `output` using `condition` (`output` and `input` may be distinct).
    pub fn process_out_of_place(
        &mut self,
        input: PlanarSlice<'_>,
        condition: PlanarSlice<'_>,
        output: PlanarSliceMut<'_>,
        frames: usize,
    ) {
        let s_stride = self.scratch_stride;
        self.conv.process(
            condition.data,
            condition.stride,
            &mut self.scratch,
            s_stride,
            frames,
        );
        for ch in 0..self.input_dim {
            let x_row = &input.data[ch * input.stride..ch * input.stride + frames];
            let scale_row = &self.scratch[ch * s_stride..ch * s_stride + frames];
            let dst = &mut output.data[ch * output.stride..ch * output.stride + frames];
            if self.shift {
                let shift_row = &self.scratch
                    [(ch + self.input_dim) * s_stride..(ch + self.input_dim) * s_stride + frames];
                for t in 0..frames {
                    dst[t] = x_row[t] * scale_row[t] + shift_row[t];
                }
            } else {
                for t in 0..frames {
                    dst[t] = x_row[t] * scale_row[t];
                }
            }
        }
    }

    /// Modulates `data` in place using `condition`.
    pub fn process_in_place(
        &mut self,
        data: &mut [f32],
        data_stride: usize,
        condition: &[f32],
        cond_stride: usize,
        frames: usize,
    ) {
        let s_stride = self.scratch_stride;
        self.conv
            .process(condition, cond_stride, &mut self.scratch, s_stride, frames);
        for ch in 0..self.input_dim {
            let row = &mut data[ch * data_stride..ch * data_stride + frames];
            let scale_row = &self.scratch[ch * s_stride..ch * s_stride + frames];
            if self.shift {
                let shift_row = &self.scratch
                    [(ch + self.input_dim) * s_stride..(ch + self.input_dim) * s_stride + frames];
                for t in 0..frames {
                    row[t] = row[t] * scale_row[t] + shift_row[t];
                }
            } else {
                for t in 0..frames {
                    row[t] *= scale_row[t];
                }
            }
        }
    }
}
