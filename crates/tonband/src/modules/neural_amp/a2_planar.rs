//! Dedicated SIMD planar `WaveNet` kernel for A2-Lite (`C=3`, 1,871 weights) and
//! A2-Full (`C=8`, 12,146 weights).
//!
//! Matches `NeuralAmpModelerCore/NAM/wavenet/a2_fast.*` and `a2_planar.*`:
//! - Channel-major `PlanarRing` vectorized across 8 contiguous frames with `wide::f32x8`.
//! - Writes each layer's residual directly into `layers[li + 1]`'s `PlanarRing` (zero copies).
//! - Overwrites `head_ring` write window on layer 0 (eliminating per-block `memset`).
//! - Skips `layer1x1` residual computation on the final layer (`li == 22`).
//! - Caches steady-state 1-column ring state after initial silence prewarm for O(1) reset.

use alloc::{format, vec, vec::Vec};

use wide::f32x8;

use super::{
    layers::PlanarRing,
    schema::{
        ActivationConfigJson, DEFAULT_LEAKY_SLOPE, FilmConfigJson, NamError, NamWeightCursor,
        ScalarOrVec, WaveNetConfigJson,
    },
};

/// Fixed number of layers in an A2 `WaveNet` array.
pub const A2_NUM_LAYERS: usize = 23;
/// Channel count for A2-Lite.
pub const A2_LITE_CHANNELS: usize = 3;
/// Channel count for A2-Full.
pub const A2_FULL_CHANNELS: usize = 8;
/// Head rechannel kernel size in A2 `WaveNet`.
pub const A2_HEAD_KERNEL_SIZE: usize = 16;
/// Tolerance for verifying A2 `LeakyReLU(0.01)` negative slope.
const A2_SLOPE_EPS: f32 = 1.0e-7;
const SIMD_LANES: usize = 8;
const PREWARM_CHUNK: usize = 64;

/// Fixed per-layer kernel sizes shared by A2-Lite and A2-Full.
pub const A2_KERNEL_SIZES: [usize; A2_NUM_LAYERS] = [
    6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 15, 15, 6, 6, 6, 6, 6, 6, 6,
];

/// Fixed per-layer dilations shared by A2-Lite and A2-Full.
pub const A2_DILATIONS: [usize; A2_NUM_LAYERS] = [
    1, 3, 7, 17, 41, 101, 239, 1, 3, 7, 17, 41, 101, 239, 1, 13, 1, 3, 7, 17, 41, 101, 239,
];

const fn compute_a2_prewarm_samples() -> usize {
    let mut sum = 1 + (A2_HEAD_KERNEL_SIZE - 1);
    let mut i = 0;
    while i < A2_NUM_LAYERS {
        sum += (A2_KERNEL_SIZES[i] - 1) * A2_DILATIONS[i];
        i += 1;
    }
    sum
}

/// Exact prewarm sample count for A2 `WaveNet` (`1 + sum((k - 1) * d) + 15 = 6347`).
pub const A2_PREWARM_SAMPLES: usize = compute_a2_prewarm_samples();

fn is_a2_leaky_relu(act: &ActivationConfigJson) -> bool {
    match act {
        ActivationConfigJson::Name(s) => s.trim() == "LeakyReLU",
        ActivationConfigJson::Object(obj) => {
            obj.kind.trim() == "LeakyReLU"
                && (obj.negative_slope.unwrap_or(DEFAULT_LEAKY_SLOPE) - DEFAULT_LEAKY_SLOPE).abs()
                    <= A2_SLOPE_EPS
        }
    }
}

const fn is_film_inactive(opt: Option<&FilmConfigJson>) -> bool {
    match opt {
        None | Some(FilmConfigJson::Flag(false)) => true,
        Some(FilmConfigJson::Flag(true)) => false,
        Some(FilmConfigJson::Object(obj)) => !obj.active,
    }
}

/// Returns `Some(3)` (A2-Lite) or `Some(8)` (A2-Full) iff `cfg` strictly matches the A2 signature.
#[must_use]
pub fn detect_a2_channels(cfg: &WaveNetConfigJson) -> Option<usize> {
    if cfg.in_channels != 1
        || cfg.condition_dsp.is_some()
        || cfg.head.is_some()
        || cfg.layers.len() != 1
    {
        return None;
    }
    let layer = &cfg.layers[0];
    if layer.slimmable.is_some()
        || layer.input_size != 1
        || layer.condition_size != 1
        || layer.groups_input != 1
        || layer.groups_input_mixin != 1
    {
        return None;
    }
    let channels = layer.channels;
    if channels != A2_LITE_CHANNELS && channels != A2_FULL_CHANNELS {
        return None;
    }
    if layer.bottleneck.unwrap_or(channels) != channels {
        return None;
    }
    if layer.dilations.as_slice() != A2_DILATIONS {
        return None;
    }
    if layer.kernel_size.is_some() {
        return None;
    }
    let ks = layer.kernel_sizes.as_deref()?;
    if ks != A2_KERNEL_SIZES {
        return None;
    }
    match &layer.activation {
        ScalarOrVec::Scalar(a) => {
            if !is_a2_leaky_relu(a) {
                return None;
            }
        }
        ScalarOrVec::Vec(items) => {
            if items.len() != A2_NUM_LAYERS || !items.iter().all(is_a2_leaky_relu) {
                return None;
            }
        }
    }
    if layer.gated == Some(true) {
        return None;
    }
    if let Some(gm) = &layer.gating_mode {
        let none_only = |s: &alloc::string::String| {
            let trimmed = s.trim();
            trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none")
        };
        match gm {
            ScalarOrVec::Scalar(s) => {
                if !none_only(s) {
                    return None;
                }
            }
            ScalarOrVec::Vec(items) => {
                if items.len() != A2_NUM_LAYERS || !items.iter().all(none_only) {
                    return None;
                }
            }
        }
    }
    if let Some(sec) = &layer.secondary_activation {
        let is_absent = |item: &Option<ActivationConfigJson>| match item {
            None => true,
            Some(ActivationConfigJson::Name(s)) => s.trim().is_empty(),
            Some(ActivationConfigJson::Object(_)) => false,
        };
        match sec {
            ScalarOrVec::Scalar(item) => {
                if !is_absent(item) {
                    return None;
                }
            }
            ScalarOrVec::Vec(items) => {
                if items.len() != A2_NUM_LAYERS || !items.iter().all(is_absent) {
                    return None;
                }
            }
        }
    }
    if let Some(l1) = &layer.layer1x1
        && (!l1.active || l1.groups != 1)
    {
        return None;
    }
    if let Some(h1) = &layer.head1x1
        && h1.active
    {
        return None;
    }
    let head = layer.head.as_ref()?;
    if head.out_channels != 1
        || head.kernel_size != A2_HEAD_KERNEL_SIZE
        || head.head_dilation != 1
        || !head.bias
    {
        return None;
    }
    let films = [
        layer.conv_pre_film.as_ref(),
        layer.conv_post_film.as_ref(),
        layer.input_mixin_pre_film.as_ref(),
        layer.input_mixin_post_film.as_ref(),
        layer.activation_pre_film.as_ref(),
        layer.activation_post_film.as_ref(),
        layer.layer1x1_post_film.as_ref(),
        layer.head1x1_post_film.as_ref(),
    ];
    if !films.into_iter().all(is_film_inactive) {
        return None;
    }
    Some(channels)
}

#[derive(Debug, Clone)]
struct A2Layer<const C: usize> {
    kernel_size: usize,
    dilation: usize,
    /// Tap-major weights `[k][out][in]` stored flat.
    conv_weights: Vec<f32>,
    conv_bias: [f32; C],
    mixin_weights: [f32; C],
    layer1x1_weights: [[f32; C]; C],
    layer1x1_bias: [f32; C],
    ring: PlanarRing,
}

/// Const-generic planar SIMD A2 `WaveNet` (`C = 3` Lite or `C = 8` Full).
#[derive(Debug, Clone)]
pub struct A2PlanarWaveNet<const C: usize> {
    rechannel: [f32; C],
    layers: Vec<A2Layer<C>>,
    head_weights: [[f32; C]; A2_HEAD_KERNEL_SIZE],
    head_bias: f32,
    head_scale: f32,
    head_ring: PlanarRing,
    z_scratch: Vec<f32>,
    z_stride: usize,
    prewarm_cached: bool,
}

impl<const C: usize> A2PlanarWaveNet<C> {
    /// Parses exact A2 weights from `weights` and initializes rings for `max_block`.
    ///
    /// # Errors
    ///
    /// Returns [`NamError::NonFiniteWeight`] if any weight is non-finite, or
    /// [`NamError::WeightCountMismatch`] if `weights` does not match the exact A2 layout.
    pub fn from_weights(weights: &[f32], max_block: usize) -> Result<Self, NamError> {
        let mut cursor = NamWeightCursor::new(weights)?;
        let rechannel_slice = cursor.take_slice(C, "a2.rechannel")?;
        let mut rechannel = [0.0_f32; C];
        rechannel.copy_from_slice(rechannel_slice);

        let mut layers = Vec::with_capacity(A2_NUM_LAYERS);
        for li in 0..A2_NUM_LAYERS {
            let k_size = A2_KERNEL_SIZES[li];
            let dilation = A2_DILATIONS[li];
            let mut conv_weights = vec![0.0_f32; k_size * C * C];
            for co in 0..C {
                for ci in 0..C {
                    let taps = cursor.take_slice(k_size, "a2.conv")?;
                    for (k, &w) in taps.iter().enumerate() {
                        conv_weights[k * C * C + co * C + ci] = w;
                    }
                }
            }
            let mut conv_bias = [0.0_f32; C];
            conv_bias.copy_from_slice(cursor.take_slice(C, "a2.conv_bias")?);

            let mut mixin_weights = [0.0_f32; C];
            mixin_weights.copy_from_slice(cursor.take_slice(C, "a2.mixin")?);

            let mut layer1x1_weights = [[0.0_f32; C]; C];
            for row in &mut layer1x1_weights {
                row.copy_from_slice(cursor.take_slice(C, "a2.layer1x1")?);
            }
            let mut layer1x1_bias = [0.0_f32; C];
            layer1x1_bias.copy_from_slice(cursor.take_slice(C, "a2.layer1x1_bias")?);

            let lookback = (k_size - 1) * dilation;
            layers.push(A2Layer {
                kernel_size: k_size,
                dilation,
                conv_weights,
                conv_bias,
                mixin_weights,
                layer1x1_weights,
                layer1x1_bias,
                ring: PlanarRing::new(C, lookback, max_block),
            });
        }

        let mut head_weights = [[0.0_f32; C]; A2_HEAD_KERNEL_SIZE];
        let head_taps = cursor.take_slice(C * A2_HEAD_KERNEL_SIZE, "a2.head")?;
        for (k, dst_row) in head_weights.iter_mut().enumerate() {
            for (ci, dst) in dst_row.iter_mut().enumerate() {
                *dst = head_taps[ci * A2_HEAD_KERNEL_SIZE + k];
            }
        }
        let head_bias = cursor.next_f32("a2.head_bias")?;
        let head_scale = cursor.next_f32("a2.head_scale")?;
        cursor.finish(&format!("a2_planar(C={C})"))?;

        let z_stride = max_block.max(1);
        Ok(Self {
            rechannel,
            layers,
            head_weights,
            head_bias,
            head_scale,
            head_ring: PlanarRing::new(C, A2_HEAD_KERNEL_SIZE - 1, max_block),
            z_scratch: vec![0.0_f32; C * z_stride],
            z_stride,
            prewarm_cached: false,
        })
    }

    /// Ensures internal rings and scratch hold at least `max_block` frames and prewarms.
    pub fn prepare_and_prewarm(&mut self, max_block: usize) {
        let block = max_block.max(1);
        if self.z_stride < block {
            self.z_stride = block;
            self.z_scratch.resize(C * self.z_stride, 0.0);
        }
        for layer in &mut self.layers {
            layer.ring.prepare(block);
        }
        self.head_ring.prepare(block);
        self.prewarm();
    }

    /// Resets delay rings using the O(1) steady-state cache (or runs silence on first call).
    pub fn prewarm(&mut self) {
        if self.prewarm_cached {
            let mut all_ok = self.head_ring.restore_cached_column();
            for layer in &mut self.layers {
                all_ok &= layer.ring.restore_cached_column();
            }
            if all_ok {
                return;
            }
        }
        for layer in &mut self.layers {
            layer.ring.reset();
        }
        self.head_ring.reset();

        let zeros = [0.0_f32; PREWARM_CHUNK];
        let mut sink = [0.0_f32; PREWARM_CHUNK];
        let chunk_max = PREWARM_CHUNK.min(self.z_stride);
        let mut remaining = A2_PREWARM_SAMPLES;
        while remaining > 0 {
            let n = remaining.min(chunk_max);
            self.process_mono(&zeros[..n], &mut sink[..n]);
            remaining -= n;
        }
        for layer in &mut self.layers {
            layer.ring.cache_last_column();
        }
        self.head_ring.cache_last_column();
        self.prewarm_cached = true;
    }

    /// Processes `input[..frames]` (mono) into `output[..frames]` with zero heap allocations.
    pub fn process_mono(&mut self, input: &[f32], output: &mut [f32]) {
        let total = input.len().min(output.len());
        let mut offset = 0;
        while offset < total {
            let n = (total - offset).min(self.z_stride);
            self.process_chunk(&input[offset..offset + n], &mut output[offset..offset + n]);
            offset += n;
        }
    }

    fn process_chunk(&mut self, cond: &[f32], output: &mut [f32]) {
        let frames = cond.len();
        let z_stride = self.z_stride;
        let zero_v = f32x8::ZERO;
        let slope_v = f32x8::splat(DEFAULT_LEAKY_SLOPE);

        // Rechannel straight into layer 0's ring.
        self.layers[0].ring.ensure_write_space(frames);
        for (ch, &rc_w) in self.rechannel.iter().enumerate() {
            let dst = self.layers[0].ring.write_plane_mut(ch, frames);
            let w_v = f32x8::splat(rc_w);
            let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
            let (c_chunks, c_rem) = cond.as_chunks::<SIMD_LANES>();
            for (d, &c) in d_chunks.iter_mut().zip(c_chunks) {
                *d = (f32x8::from(c) * w_v).to_array();
            }
            for (d, &c) in d_rem.iter_mut().zip(c_rem) {
                *d = c * rc_w;
            }
        }

        self.head_ring.ensure_write_space(frames);

        for li in 0..A2_NUM_LAYERS {
            let (left, right) = self.layers.split_at_mut(li + 1);
            let layer = &mut left[li];
            let k_size = layer.kernel_size;
            let dilation = layer.dilation;

            // Compute tap-major causal convolution across all C output channels simultaneously
            // so each lagged input vector x[ci, t - lag] is loaded once per (k, ci) instead of C times.
            let mut t = 0;
            while t + SIMD_LANES <= frames {
                let mut acc = [f32x8::ZERO; C];
                for k in 0..k_size {
                    let lag = (k_size - 1 - k) * dilation;
                    let mut tap_sum = [f32x8::ZERO; C];
                    let k_base = k * C * C;
                    for ci in 0..C {
                        let src = layer.ring.read_lagged_plane(ci, lag, frames);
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
                        for co in 0..C {
                            tap_sum[co] +=
                                x_v * f32x8::splat(layer.conv_weights[k_base + co * C + ci]);
                        }
                    }
                    for co in 0..C {
                        acc[co] += tap_sum[co];
                    }
                }
                let cond_v = f32x8::from_array([
                    cond[t],
                    cond[t + 1],
                    cond[t + 2],
                    cond[t + 3],
                    cond[t + 4],
                    cond[t + 5],
                    cond[t + 6],
                    cond[t + 7],
                ]);
                for co in 0..C {
                    let z = acc[co]
                        + f32x8::splat(layer.conv_bias[co])
                        + cond_v * f32x8::splat(layer.mixin_weights[co]);
                    let act = z.simd_gt(zero_v).select(z, z * slope_v);
                    let act_arr = act.to_array();
                    let z_dst =
                        &mut self.z_scratch[co * z_stride + t..co * z_stride + t + SIMD_LANES];
                    z_dst.copy_from_slice(&act_arr);
                    let h_dst = &mut self.head_ring.write_plane_mut(co, frames)[t..t + SIMD_LANES];
                    if li == 0 {
                        h_dst.copy_from_slice(&act_arr);
                    } else {
                        let prev_h = f32x8::from_array([
                            h_dst[0], h_dst[1], h_dst[2], h_dst[3], h_dst[4], h_dst[5], h_dst[6],
                            h_dst[7],
                        ]);
                        h_dst.copy_from_slice(&(prev_h + act).to_array());
                    }
                }
                t += SIMD_LANES;
            }
            while t < frames {
                let mut acc = [0.0_f32; C];
                for k in 0..k_size {
                    let lag = (k_size - 1 - k) * dilation;
                    let mut tap_sum = [0.0_f32; C];
                    let k_base = k * C * C;
                    for ci in 0..C {
                        let x_s = layer.ring.read_lagged_plane(ci, lag, frames)[t];
                        for co in 0..C {
                            tap_sum[co] += x_s * layer.conv_weights[k_base + co * C + ci];
                        }
                    }
                    for co in 0..C {
                        acc[co] += tap_sum[co];
                    }
                }
                let c_s = cond[t];
                for co in 0..C {
                    let z = acc[co] + layer.conv_bias[co] + c_s * layer.mixin_weights[co];
                    let act = if z > 0.0 { z } else { z * DEFAULT_LEAKY_SLOPE };
                    self.z_scratch[co * z_stride + t] = act;
                    let h_dst = self.head_ring.write_plane_mut(co, frames);
                    if li == 0 {
                        h_dst[t] = act;
                    } else {
                        h_dst[t] += act;
                    }
                }
                t += 1;
            }

            // Residual projection directly into next layer's ring (skipped on final layer 22).
            if let Some(next_layer) = right.first_mut() {
                next_layer.ring.ensure_write_space(frames);
                let mut t = 0;
                while t + SIMD_LANES <= frames {
                    let mut u = [f32x8::ZERO; C];
                    for ci in 0..C {
                        let zs = &self.z_scratch[ci * z_stride + t..ci * z_stride + t + SIMD_LANES];
                        let z_v = f32x8::from_array([
                            zs[0], zs[1], zs[2], zs[3], zs[4], zs[5], zs[6], zs[7],
                        ]);
                        for co in 0..C {
                            u[co] += z_v * f32x8::splat(layer.layer1x1_weights[co][ci]);
                        }
                    }
                    for co in 0..C {
                        let px = &layer.ring.read_lagged_plane(co, 0, frames)[t..t + SIMD_LANES];
                        let p_v = f32x8::from_array([
                            px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7],
                        ]);
                        let res = (p_v + u[co]) + f32x8::splat(layer.layer1x1_bias[co]);
                        next_layer.ring.write_plane_mut(co, frames)[t..t + SIMD_LANES]
                            .copy_from_slice(&res.to_array());
                    }
                    t += SIMD_LANES;
                }
                while t < frames {
                    let mut u = [0.0_f32; C];
                    for ci in 0..C {
                        let z_s = self.z_scratch[ci * z_stride + t];
                        for co in 0..C {
                            u[co] += z_s * layer.layer1x1_weights[co][ci];
                        }
                    }
                    for co in 0..C {
                        let p_s = layer.ring.read_lagged_plane(co, 0, frames)[t];
                        next_layer.ring.write_plane_mut(co, frames)[t] =
                            (p_s + u[co]) + layer.layer1x1_bias[co];
                    }
                    t += 1;
                }
            }

            layer.ring.advance(frames);
        }

        // 16-tap head rechannel convolution + bias + head_scale.
        let scale = self.head_scale;
        let h_bias = self.head_bias;
        let scale_v = f32x8::splat(scale);
        let h_bias_v = f32x8::splat(h_bias);
        let mut t = 0;
        while t + SIMD_LANES <= frames {
            let mut acc = h_bias_v;
            for k in 0..A2_HEAD_KERNEL_SIZE {
                let lag = A2_HEAD_KERNEL_SIZE - 1 - k;
                let mut tap_sum = f32x8::ZERO;
                for ci in 0..C {
                    let src = self.head_ring.read_lagged_plane(ci, lag, frames);
                    let mut sa = [0.0_f32; SIMD_LANES];
                    sa.copy_from_slice(&src[t..t + SIMD_LANES]);
                    tap_sum += f32x8::from(sa) * f32x8::splat(self.head_weights[k][ci]);
                }
                acc += tap_sum;
            }
            output[t..t + SIMD_LANES].copy_from_slice(&(acc * scale_v).to_array());
            t += SIMD_LANES;
        }
        while t < frames {
            let mut acc = h_bias;
            for k in 0..A2_HEAD_KERNEL_SIZE {
                let lag = A2_HEAD_KERNEL_SIZE - 1 - k;
                let mut tap_sum = 0.0_f32;
                for ci in 0..C {
                    let src = self.head_ring.read_lagged_plane(ci, lag, frames);
                    tap_sum += src[t] * self.head_weights[k][ci];
                }
                acc += tap_sum;
            }
            output[t] = acc * scale;
            t += 1;
        }

        self.head_ring.advance(frames);
    }
}
