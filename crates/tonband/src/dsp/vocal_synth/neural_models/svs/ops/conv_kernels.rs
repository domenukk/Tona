//! Parallel SIMD-tiled 1D convolution and transposed convolution kernels for SVS, supporting
//! dynamic L1/L2 block sizing, fused per-block `LeakyReLU`, and zero-copy residual accumulation.

use alloc::{sync::Arc, vec, vec::Vec};

#[cfg(not(target_arch = "wasm32"))]
pub use super::conv_pool::svs_worker_spawn_count;
use super::{
    SvsTensorView,
    simd_kernels::{
        PACKED_OC_TILE, PackedDualQuadSweep, PackedQuadSweep, apply_leaky_relu_slice, dot_simd,
        matmul_add_1x_rem, matmul_add_1x16_packed, sweep_quads_16_packed, sweep_quads_32_packed,
    },
};

/// Target L1/L2 output elements divided by `c_out` to select 4-frame quads per weight-panel sweep.
const T_BLOCK_TARGET_ELEMS: usize = 4_096;
/// Minimum 4-frame output quads (`64` frames) swept per weight panel (used when `c_out >= 256`).
const MIN_T_BLOCK_QUADS: usize = 16;
/// Maximum 4-frame output quads (`256` frames) swept per weight panel (used when `c_out <= 64`).
const MAX_T_BLOCK_QUADS: usize = 64;

/// Returns `0` on `wasm32`, where SVS convolutions execute inline on the calling thread.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub const fn svs_worker_spawn_count() -> usize {
    0
}

#[inline]
fn t_block_quads_for_channels(c_out: usize) -> usize {
    (T_BLOCK_TARGET_ELEMS / c_out.max(1)).clamp(MIN_T_BLOCK_QUADS, MAX_T_BLOCK_QUADS)
}

#[derive(Debug)]
pub(super) struct Conv1dKernel {
    /// Cache-set-conflict-free packed tiles: `[k_size, c_out / 16, c_in, 16]`.
    w_packed_16: Vec<f32>,
    /// Optional trailing output channels (`c_out % 16`): `[k_size, c_in, oc_rem]`.
    w_rem: Vec<f32>,
    bias: Option<Vec<f32>>,
}

impl Conv1dKernel {
    fn from_packed(
        k_size: usize,
        c_in: usize,
        c_out: usize,
        bias: Option<Vec<f32>>,
        get_w: impl Fn(usize, usize, usize) -> f32,
    ) -> Self {
        let oc_tiles = c_out / PACKED_OC_TILE;
        let oc_rem = c_out % PACKED_OC_TILE;
        let mut w_packed_16 = vec![0.0_f32; k_size * oc_tiles * c_in * PACKED_OC_TILE];
        for k in 0..k_size {
            for tile in 0..oc_tiles {
                let panel_base = (k * oc_tiles + tile) * c_in * PACKED_OC_TILE;
                let oc0 = tile * PACKED_OC_TILE;
                for ic in 0..c_in {
                    let row_base = panel_base + ic * PACKED_OC_TILE;
                    for lane in 0..PACKED_OC_TILE {
                        w_packed_16[row_base + lane] = get_w(k, ic, oc0 + lane);
                    }
                }
            }
        }
        let mut w_rem = vec![0.0_f32; k_size * c_in * oc_rem];
        if oc_rem > 0 {
            let oc0 = oc_tiles * PACKED_OC_TILE;
            for k in 0..k_size {
                for ic in 0..c_in {
                    let row_base = (k * c_in + ic) * oc_rem;
                    for lane in 0..oc_rem {
                        w_rem[row_base + lane] = get_w(k, ic, oc0 + lane);
                    }
                }
            }
        }
        Self {
            w_packed_16,
            w_rem,
            bias,
        }
    }

    #[inline]
    fn tile_panel(&self, k: usize, tile: usize, oc_tiles: usize, c_in: usize) -> &[f32] {
        let panel_len = c_in * PACKED_OC_TILE;
        let start = (k * oc_tiles + tile) * panel_len;
        &self.w_packed_16[start..start + panel_len]
    }

    #[inline]
    fn rem_panel(&self, k: usize, c_in: usize, oc_rem: usize) -> &[f32] {
        let panel_len = c_in * oc_rem;
        let start = k * panel_len;
        &self.w_rem[start..start + panel_len]
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum SvsConvOp {
    Conv1d { dilation: usize },
    ConvTranspose1d,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ConvEpilogue {
    pub post_leaky_relu: Option<f32>,
    pub accumulate: bool,
}

pub(super) struct ConvSliceArgs<'a> {
    pub op: SvsConvOp,
    pub epilogue: ConvEpilogue,
    pub x: &'a [f32],
    pub kernel: &'a Conv1dKernel,
    pub c_in: usize,
    pub c_out: usize,
    pub k_size: usize,
    pub t_in: usize,
    pub stride: usize,
    pub padding: usize,
    pub to_start: usize,
}

pub(super) struct ParallelDispatchArgs<'a> {
    pub op: SvsConvOp,
    pub epilogue: ConvEpilogue,
    pub kernel: &'a Arc<Conv1dKernel>,
    pub x: &'a [f32],
    pub c_in: usize,
    pub c_out: usize,
    pub k_size: usize,
    pub t_in: usize,
    pub t_out: usize,
    pub stride: usize,
    pub padding: usize,
}

impl<'a> ParallelDispatchArgs<'a> {
    #[inline]
    pub(super) fn slice_args(&self, to_start: usize) -> ConvSliceArgs<'a> {
        ConvSliceArgs {
            op: self.op,
            epilogue: self.epilogue,
            x: self.x,
            kernel: self.kernel,
            c_in: self.c_in,
            c_out: self.c_out,
            k_size: self.k_size,
            t_in: self.t_in,
            stride: self.stride,
            padding: self.padding,
            to_start,
        }
    }
}

pub(super) fn compute_op_slice(args: &ConvSliceArgs<'_>, out_slice: &mut [f32]) {
    match args.op {
        SvsConvOp::Conv1d { dilation } => compute_conv1d_slice(args, dilation, out_slice),
        SvsConvOp::ConvTranspose1d => compute_conv_transpose1d_slice(args, out_slice),
    }
}

#[inline]
fn init_output_rows(out_slice: &mut [f32], c_out: usize, bias: Option<&[f32]>, accumulate: bool) {
    if accumulate {
        if let Some(b) = bias {
            for row in out_slice.chunks_exact_mut(c_out) {
                for (dst, &bv) in row.iter_mut().zip(b) {
                    *dst += bv;
                }
            }
        }
        return;
    }
    if let Some(b) = bias {
        for row in out_slice.chunks_exact_mut(c_out) {
            row.copy_from_slice(b);
        }
    } else {
        out_slice.fill(0.0);
    }
}

#[inline]
fn finish_output_rows(out_slice: &mut [f32], post_leaky_relu: Option<f32>) {
    if let Some(neg_slope) = post_leaky_relu {
        apply_leaky_relu_slice(out_slice, neg_slope);
    }
}

#[inline]
fn sweep_packed_tiles(
    out_blk: &mut [f32],
    kernel: &Conv1dKernel,
    k: usize,
    oc_tiles: usize,
    c_in: usize,
    x_base: &[f32],
    (out_frame_stride, in_frame_stride, q_count): (usize, usize, usize),
) {
    let mut tile = 0usize;
    while tile + 2 <= oc_tiles {
        let w_panel0 = kernel.tile_panel(k, tile, oc_tiles, c_in);
        let w_panel1 = kernel.tile_panel(k, tile + 1, oc_tiles, c_in);
        sweep_quads_32_packed(
            out_blk,
            &PackedDualQuadSweep {
                out_oc_offset: tile * PACKED_OC_TILE,
                out_frame_stride,
                x_base,
                in_frame_stride,
                w_panel0,
                w_panel1,
                c_in,
                q_count,
            },
        );
        tile += 2;
    }
    if tile < oc_tiles {
        let w_panel = kernel.tile_panel(k, tile, oc_tiles, c_in);
        sweep_quads_16_packed(
            out_blk,
            &PackedQuadSweep {
                out_oc_offset: tile * PACKED_OC_TILE,
                out_frame_stride,
                x_base,
                in_frame_stride,
                w_panel,
                c_in,
                q_count,
            },
        );
    }
}

#[inline]
fn accumulate_single_frame_packed(
    kernel: &Conv1dKernel,
    k: usize,
    x_row: &[f32],
    out_row: &mut [f32],
    c_in: usize,
    c_out: usize,
) {
    let oc_tiles = c_out / PACKED_OC_TILE;
    let oc_rem = c_out % PACKED_OC_TILE;
    for tile in 0..oc_tiles {
        let oc0 = tile * PACKED_OC_TILE;
        let w_panel = kernel.tile_panel(k, tile, oc_tiles, c_in);
        matmul_add_1x16_packed(
            &mut out_row[oc0..oc0 + PACKED_OC_TILE],
            x_row,
            w_panel,
            c_in,
        );
    }
    if oc_rem > 0 {
        let oc0 = oc_tiles * PACKED_OC_TILE;
        let w_rem = kernel.rem_panel(k, c_in, oc_rem);
        matmul_add_1x_rem(&mut out_row[oc0..c_out], x_row, w_rem, c_in, oc_rem);
    }
}

fn compute_conv1d_single_frame(
    args: &ConvSliceArgs<'_>,
    dilation: usize,
    to: usize,
    out_row: &mut [f32],
) {
    let c_in = args.c_in;
    let c_out = args.c_out;
    let base_in = to * args.stride;
    for k in 0..args.k_size {
        let idx_p = base_in + k * dilation;
        if idx_p >= args.padding && idx_p < args.padding + args.t_in {
            let ti = idx_p - args.padding;
            let x_row = &args.x[ti * c_in..(ti + 1) * c_in];
            accumulate_single_frame_packed(args.kernel, k, x_row, out_row, c_in, c_out);
        }
    }
}

/// Fast hardware-SIMD dot-product path for `c_out == 1` layers (e.g. 48 kHz `hg.conv_post`
/// `[1, 32, 7]` and `s1.pitch_flownet.output_projection`), sweeping all `k_size * c_in` taps as a
/// single contiguous `dot_simd` per interior sample when `dilation == 1`.
fn compute_conv1d_single_oc_slice(
    args: &ConvSliceArgs<'_>,
    dilation: usize,
    out_slice: &mut [f32],
) {
    let c_in = args.c_in;
    let s = args.stride;
    let k_size = args.k_size;
    let w_flat = &args.kernel.w_rem;
    let bias0 = args.kernel.bias.as_deref().map_or(0.0, |b| b[0]);
    let acc_mode = args.epilogue.accumulate;
    let max_k_off = (k_size - 1) * dilation;
    let span_len = k_size * c_in;

    for (local_t, slot) in out_slice.iter_mut().enumerate() {
        let base_p = (args.to_start + local_t) * s;
        let mut sum = if acc_mode { *slot + bias0 } else { bias0 };
        if dilation == 1 && base_p >= args.padding && base_p + max_k_off < args.padding + args.t_in
        {
            let x_start = (base_p - args.padding) * c_in;
            sum += dot_simd(&args.x[x_start..x_start + span_len], w_flat);
        } else {
            for k in 0..k_size {
                let idx_p = base_p + k * dilation;
                if idx_p >= args.padding && idx_p < args.padding + args.t_in {
                    let ti = idx_p - args.padding;
                    sum += dot_simd(
                        &args.x[ti * c_in..(ti + 1) * c_in],
                        &w_flat[k * c_in..(k + 1) * c_in],
                    );
                }
            }
        }
        *slot = sum;
    }
    finish_output_rows(out_slice, args.epilogue.post_leaky_relu);
}

fn compute_conv1d_slice(args: &ConvSliceArgs<'_>, dilation: usize, out_slice: &mut [f32]) {
    let c_out = args.c_out;
    if c_out == 1 {
        compute_conv1d_single_oc_slice(args, dilation, out_slice);
        return;
    }
    let c_in = args.c_in;
    let oc_tiles = c_out / PACKED_OC_TILE;
    let oc_rem = c_out % PACKED_OC_TILE;
    let chunk_frames = out_slice.len() / c_out;
    let bias = args.kernel.bias.as_deref();
    let max_k_off = (args.k_size - 1) * dilation;
    let s = args.stride;
    let t_block_quads = t_block_quads_for_channels(c_out);

    let mut local_t = 0usize;
    while local_t < chunk_frames {
        let to0 = args.to_start + local_t;
        if to0 * s >= args.padding && to0 * s + max_k_off < args.padding + args.t_in {
            break;
        }
        let out_row = &mut out_slice[local_t * c_out..(local_t + 1) * c_out];
        init_output_rows(out_row, c_out, bias, args.epilogue.accumulate);
        compute_conv1d_single_frame(args, dilation, to0, out_row);
        finish_output_rows(out_row, args.epilogue.post_leaky_relu);
        local_t += 1;
    }

    let mut interior_end = local_t;
    while interior_end < chunk_frames {
        let to = args.to_start + interior_end;
        if to * s + max_k_off >= args.padding + args.t_in {
            break;
        }
        interior_end += 1;
    }

    // Initialize, accumulate, and activate each L1/L2-resident output block in a single cache stay.
    let mut t_blk = local_t;
    while t_blk + 4 <= interior_end {
        let blk_quads = ((interior_end - t_blk) / 4).min(t_block_quads);
        let blk_frames = blk_quads * 4;
        let to0 = args.to_start + t_blk;
        let base0 = to0 * s - args.padding;
        let out_blk = &mut out_slice[t_blk * c_out..(t_blk + blk_frames) * c_out];
        init_output_rows(out_blk, c_out, bias, args.epilogue.accumulate);

        for k in 0..args.k_size {
            let ti0 = base0 + k * dilation;
            let x_base = &args.x[ti0 * c_in..];
            sweep_packed_tiles(
                out_blk,
                args.kernel,
                k,
                oc_tiles,
                c_in,
                x_base,
                (c_out, s * c_in, blk_quads),
            );
            if oc_rem > 0 {
                let oc0 = oc_tiles * PACKED_OC_TILE;
                let w_rem = args.kernel.rem_panel(k, c_in, oc_rem);
                for f in 0..blk_frames {
                    let x_row = &x_base[f * s * c_in..f * s * c_in + c_in];
                    let dst_rem = &mut out_blk[f * c_out + oc0..(f + 1) * c_out];
                    matmul_add_1x_rem(dst_rem, x_row, w_rem, c_in, oc_rem);
                }
            }
        }
        finish_output_rows(out_blk, args.epilogue.post_leaky_relu);
        t_blk += blk_frames;
    }

    for tail_t in t_blk..chunk_frames {
        let out_row = &mut out_slice[tail_t * c_out..(tail_t + 1) * c_out];
        init_output_rows(out_row, c_out, bias, args.epilogue.accumulate);
        compute_conv1d_single_frame(args, dilation, args.to_start + tail_t, out_row);
        finish_output_rows(out_row, args.epilogue.post_leaky_relu);
    }
}

fn compute_conv_transpose1d_single_frame(
    args: &ConvSliceArgs<'_>,
    r: usize,
    p0: usize,
    out_row: &mut [f32],
) {
    let c_in = args.c_in;
    let c_out = args.c_out;
    let stride = args.stride.max(1);
    let mut k = r;
    while k < args.k_size {
        if p0 >= k {
            let ti = (p0 - k) / stride;
            if ti < args.t_in {
                let x_row = &args.x[ti * c_in..(ti + 1) * c_in];
                accumulate_single_frame_packed(args.kernel, k, x_row, out_row, c_in, c_out);
            }
        }
        k += stride;
    }
}

fn compute_conv_transpose1d_slice(args: &ConvSliceArgs<'_>, out_slice: &mut [f32]) {
    let c_out = args.c_out;
    let c_in = args.c_in;
    let oc_tiles = c_out / PACKED_OC_TILE;
    let oc_rem = c_out % PACKED_OC_TILE;
    let stride = args.stride.max(1);
    let padding = args.padding;
    let chunk_frames = out_slice.len() / c_out;
    let t_block_quads = t_block_quads_for_channels(c_out);
    init_output_rows(
        out_slice,
        c_out,
        args.kernel.bias.as_deref(),
        args.epilogue.accumulate,
    );

    for r in 0..stride.min(args.k_size) {
        let start_p = args.to_start.saturating_add(padding);
        let rem = start_p % stride;
        let mut local_t = if rem <= r {
            r - rem
        } else {
            stride - (rem - r)
        };

        while local_t < chunk_frames {
            let p0 = args
                .to_start
                .saturating_add(local_t)
                .saturating_add(padding);
            if p0 >= args.k_size && (p0 - r) / stride < args.t_in {
                break;
            }
            let out_row = &mut out_slice[local_t * c_out..(local_t + 1) * c_out];
            compute_conv_transpose1d_single_frame(args, r, p0, out_row);
            local_t = local_t.saturating_add(stride);
        }

        let mut interior_steps = 0usize;
        while let Some(step_off) = interior_steps.checked_mul(stride)
            && let Some(t_pos) = local_t.checked_add(step_off)
            && t_pos < chunk_frames
        {
            let p = args.to_start.saturating_add(t_pos).saturating_add(padding);
            if (p - r) / stride >= args.t_in {
                break;
            }
            interior_steps += 1;
        }

        let mut step_done = 0usize;
        while step_done + 4 <= interior_steps {
            let blk_quads = ((interior_steps - step_done) / 4).min(t_block_quads);
            let blk_steps = blk_quads * 4;
            let t_blk = local_t + step_done * stride;
            let p0 = args.to_start + t_blk + padding;
            let out_blk_end = ((t_blk + (blk_steps - 1) * stride) + 1) * c_out;
            let out_blk = &mut out_slice[t_blk * c_out..out_blk_end];

            let mut k = r;
            while k < args.k_size {
                let ti0 = (p0 - k) / stride;
                let x_base = &args.x[ti0 * c_in..];
                sweep_packed_tiles(
                    out_blk,
                    args.kernel,
                    k,
                    oc_tiles,
                    c_in,
                    x_base,
                    (stride * c_out, c_in, blk_quads),
                );
                if oc_rem > 0 {
                    let oc0 = oc_tiles * PACKED_OC_TILE;
                    let w_rem = args.kernel.rem_panel(k, c_in, oc_rem);
                    for f in 0..blk_steps {
                        let x_row = &x_base[f * c_in..(f + 1) * c_in];
                        let dst_off = f * stride * c_out + oc0;
                        matmul_add_1x_rem(
                            &mut out_blk[dst_off..dst_off + oc_rem],
                            x_row,
                            w_rem,
                            c_in,
                            oc_rem,
                        );
                    }
                }
                k = k.saturating_add(stride);
            }
            step_done += blk_steps;
        }

        local_t = local_t.saturating_add(step_done.saturating_mul(stride));
        while local_t < chunk_frames {
            let p0 = args
                .to_start
                .saturating_add(local_t)
                .saturating_add(padding);
            let out_row = &mut out_slice[local_t * c_out..(local_t + 1) * c_out];
            compute_conv_transpose1d_single_frame(args, r, p0, out_row);
            local_t = local_t.saturating_add(stride);
        }
    }
    finish_output_rows(out_slice, args.epilogue.post_leaky_relu);
}

#[inline]
fn resize_output_exact(out: &mut Vec<f32>, needed: usize) {
    if out.len() >= needed {
        out.truncate(needed);
    } else {
        out.resize(needed, 0.0);
    }
}

fn dispatch_conv_slice(args: &ParallelDispatchArgs<'_>, out_slice: &mut [f32]) {
    #[cfg(not(target_arch = "wasm32"))]
    if super::conv_pool::try_dispatch_parallel(args, out_slice) {
        return;
    }
    compute_op_slice(&args.slice_args(0), out_slice);
}

fn dispatch_conv_into(args: &ParallelDispatchArgs<'_>, out: &mut Vec<f32>) {
    let Some(needed) = args.t_out.checked_mul(args.c_out) else {
        out.clear();
        return;
    };
    resize_output_exact(out, needed);
    dispatch_conv_slice(args, &mut out[..needed]);
}

/// Pre-transposed 1D convolution layer (`[k_size, c_out / 16, c_in, 16]` packed layout for SIMD FMA).
#[derive(Debug, Clone)]
pub struct Conv1dLayer {
    /// Output channels.
    pub c_out: usize,
    /// Input channels.
    pub c_in: usize,
    /// Kernel width.
    pub k_size: usize,
    kernel: Arc<Conv1dKernel>,
}

impl Conv1dLayer {
    /// Builds a pre-transposed [`Conv1dLayer`] directly from zero-copy `[c_out, c_in, k_size]` bytes.
    #[must_use]
    pub fn from_tensors(
        weight: &SvsTensorView<'_>,
        bias: Option<&SvsTensorView<'_>>,
    ) -> Option<Self> {
        if weight.shape.len() != 3 {
            return None;
        }
        let c_out = weight.shape[0];
        let c_in = weight.shape[1];
        let k_size = weight.shape[2];
        let expected_len = c_out
            .checked_mul(c_in)
            .and_then(|n| n.checked_mul(k_size))?;
        if c_out == 0 || c_in == 0 || k_size == 0 || weight.len() != expected_len {
            return None;
        }
        let bias_vec = match bias {
            Some(b) => {
                if b.len() != c_out {
                    return None;
                }
                Some(b.to_vec())
            }
            None => None,
        };
        let kernel = Conv1dKernel::from_packed(k_size, c_in, c_out, bias_vec, |k, ic, oc| {
            weight.read_f32((oc * c_in + ic) * k_size + k)
        });
        Some(Self {
            c_out,
            c_in,
            k_size,
            kernel: Arc::new(kernel),
        })
    }

    #[inline]
    fn checked_output_shape(
        &self,
        x_len: usize,
        t_in: usize,
        stride: usize,
        padding: usize,
        dilation: usize,
    ) -> Option<(usize, usize)> {
        let eff_k = self
            .k_size
            .saturating_sub(1)
            .checked_mul(dilation)
            .and_then(|v| v.checked_add(1))?;
        let padded_len = padding.checked_mul(2).and_then(|p| t_in.checked_add(p))?;
        let min_x = t_in.checked_mul(self.c_in)?;
        if t_in == 0 || padded_len < eff_k || x_len < min_x {
            return None;
        }
        let t_out = (padded_len - eff_k) / stride + 1;
        let needed = t_out.checked_mul(self.c_out)?;
        Some((t_out, needed))
    }

    fn forward_with_epilogue_into(
        &self,
        x: &[f32],
        t_in: usize,
        (stride, padding, dilation): (usize, usize, usize),
        epilogue: ConvEpilogue,
        out: &mut Vec<f32>,
    ) -> usize {
        let stride = stride.max(1);
        let dilation = dilation.max(1);
        let Some((t_out, _)) = self.checked_output_shape(x.len(), t_in, stride, padding, dilation)
        else {
            out.clear();
            return 0;
        };
        dispatch_conv_into(
            &ParallelDispatchArgs {
                op: SvsConvOp::Conv1d { dilation },
                epilogue,
                kernel: &self.kernel,
                x,
                c_in: self.c_in,
                c_out: self.c_out,
                k_size: self.k_size,
                t_in,
                t_out,
                stride,
                padding,
            },
            out,
        );
        t_out
    }

    /// Forward 1D convolution writing into `out_pool[..t_out * c_out]` without shrinking `out_pool`
    /// below its initialized high-water mark (eliminating repeated zero-fill overhead across stages).
    pub(in super::super) fn forward_into_pool(
        &self,
        x: &[f32],
        t_in: usize,
        (stride, padding, dilation): (usize, usize, usize),
        post_leaky_relu: Option<f32>,
        out_pool: &mut Vec<f32>,
    ) -> usize {
        let stride = stride.max(1);
        let dilation = dilation.max(1);
        let Some((t_out, needed)) =
            self.checked_output_shape(x.len(), t_in, stride, padding, dilation)
        else {
            return 0;
        };
        if out_pool.len() < needed {
            out_pool.resize(needed, 0.0);
        }
        dispatch_conv_slice(
            &ParallelDispatchArgs {
                op: SvsConvOp::Conv1d { dilation },
                epilogue: ConvEpilogue {
                    post_leaky_relu,
                    accumulate: false,
                },
                kernel: &self.kernel,
                x,
                c_in: self.c_in,
                c_out: self.c_out,
                k_size: self.k_size,
                t_in,
                t_out,
                stride,
                padding,
            },
            &mut out_pool[..needed],
        );
        t_out
    }

    /// Forward 1D convolution accumulating `bias + W * x` directly onto `out_slice[..t_out * c_out]`.
    pub(in super::super) fn forward_accumulate_slice(
        &self,
        x: &[f32],
        t_in: usize,
        (stride, padding, dilation): (usize, usize, usize),
        out_slice: &mut [f32],
    ) -> usize {
        let stride = stride.max(1);
        let dilation = dilation.max(1);
        let Some((t_out, needed)) =
            self.checked_output_shape(x.len(), t_in, stride, padding, dilation)
        else {
            return 0;
        };
        if out_slice.len() < needed {
            return 0;
        }
        dispatch_conv_slice(
            &ParallelDispatchArgs {
                op: SvsConvOp::Conv1d { dilation },
                epilogue: ConvEpilogue {
                    post_leaky_relu: None,
                    accumulate: true,
                },
                kernel: &self.kernel,
                x,
                c_in: self.c_in,
                c_out: self.c_out,
                k_size: self.k_size,
                t_in,
                t_out,
                stride,
                padding,
            },
            &mut out_slice[..needed],
        );
        t_out
    }

    /// Forward 1D convolution on time-major `[t_in, c_in]` -> `(Vec<f32>, t_out)` `[t_out, c_out]`.
    #[must_use]
    pub fn forward(
        &self,
        x: &[f32],
        t_in: usize,
        stride: usize,
        padding: usize,
        dilation: usize,
    ) -> (Vec<f32>, usize) {
        let mut out = Vec::new();
        let t_out = self.forward_into(x, t_in, stride, padding, dilation, &mut out);
        (out, t_out)
    }

    /// Forward 1D convolution writing directly into a reusable output buffer `out`.
    pub fn forward_into(
        &self,
        x: &[f32],
        t_in: usize,
        stride: usize,
        padding: usize,
        dilation: usize,
        out: &mut Vec<f32>,
    ) -> usize {
        self.forward_with_epilogue_into(
            x,
            t_in,
            (stride, padding, dilation),
            ConvEpilogue::default(),
            out,
        )
    }

    /// Forward 1D convolution fusing `LeakyReLU(neg_slope)` per L1-resident output block.
    #[cfg(test)]
    pub fn forward_leaky_relu_into(
        &self,
        x: &[f32],
        t_in: usize,
        (stride, padding, dilation): (usize, usize, usize),
        neg_slope: f32,
        out: &mut Vec<f32>,
    ) -> usize {
        self.forward_with_epilogue_into(
            x,
            t_in,
            (stride, padding, dilation),
            ConvEpilogue {
                post_leaky_relu: Some(neg_slope),
                accumulate: false,
            },
            out,
        )
    }

    /// Forward 1D convolution adding `bias + W * x` directly onto existing residual buffer `out`.
    pub fn forward_accumulate_into(
        &self,
        x: &[f32],
        t_in: usize,
        stride: usize,
        padding: usize,
        dilation: usize,
        out: &mut Vec<f32>,
    ) -> usize {
        self.forward_with_epilogue_into(
            x,
            t_in,
            (stride, padding, dilation),
            ConvEpilogue {
                post_leaky_relu: None,
                accumulate: true,
            },
            out,
        )
    }
}

/// Pre-transposed 1D transposed convolution layer (`[k_size, c_out / 16, c_in, 16]` packed layout
/// for gather-mode parallel SIMD execution).
#[derive(Debug, Clone)]
pub struct ConvTranspose1dLayer {
    /// Input channels.
    pub c_in: usize,
    /// Output channels.
    pub c_out: usize,
    /// Kernel width.
    pub k_size: usize,
    kernel: Arc<Conv1dKernel>,
}

impl ConvTranspose1dLayer {
    /// Builds a pre-transposed [`ConvTranspose1dLayer`] directly from zero-copy `[c_in, c_out, k_size]` bytes.
    #[must_use]
    pub fn from_tensors(weight: &SvsTensorView<'_>, bias: &SvsTensorView<'_>) -> Option<Self> {
        if weight.shape.len() != 3 {
            return None;
        }
        let c_in = weight.shape[0];
        let c_out = weight.shape[1];
        let k_size = weight.shape[2];
        let expected_len = c_in
            .checked_mul(c_out)
            .and_then(|n| n.checked_mul(k_size))?;
        if c_in == 0
            || c_out == 0
            || k_size == 0
            || weight.len() != expected_len
            || bias.len() != c_out
        {
            return None;
        }
        let kernel =
            Conv1dKernel::from_packed(k_size, c_in, c_out, Some(bias.to_vec()), |k, ic, oc| {
                weight.read_f32((ic * c_out + oc) * k_size + k)
            });
        Some(Self {
            c_in,
            c_out,
            k_size,
            kernel: Arc::new(kernel),
        })
    }

    #[inline]
    fn checked_output_shape(
        &self,
        x_len: usize,
        t_in: usize,
        stride: usize,
        padding: usize,
    ) -> Option<(usize, usize)> {
        let min_x = t_in.checked_mul(self.c_in)?;
        if t_in == 0 || x_len < min_x {
            return None;
        }
        let full_len = (t_in - 1)
            .checked_mul(stride)
            .and_then(|v| v.checked_add(self.k_size))?;
        let pad2 = padding.checked_mul(2)?;
        let t_out = full_len.saturating_sub(pad2);
        if t_out == 0 {
            return None;
        }
        let needed = t_out.checked_mul(self.c_out)?;
        Some((t_out, needed))
    }

    /// Forward 1D transposed convolution writing into `out_pool[..t_out * c_out]` without shrinking
    /// `out_pool` below its initialized high-water mark.
    pub(in super::super) fn forward_into_pool(
        &self,
        x: &[f32],
        t_in: usize,
        stride: usize,
        padding: usize,
        out_pool: &mut Vec<f32>,
    ) -> usize {
        let stride = stride.max(1);
        let Some((t_out, needed)) = self.checked_output_shape(x.len(), t_in, stride, padding)
        else {
            return 0;
        };
        if out_pool.len() < needed {
            out_pool.resize(needed, 0.0);
        }
        dispatch_conv_slice(
            &ParallelDispatchArgs {
                op: SvsConvOp::ConvTranspose1d,
                epilogue: ConvEpilogue::default(),
                kernel: &self.kernel,
                x,
                c_in: self.c_in,
                c_out: self.c_out,
                k_size: self.k_size,
                t_in,
                t_out,
                stride,
                padding,
            },
            &mut out_pool[..needed],
        );
        t_out
    }

    /// Forward 1D transposed convolution on `[t_in, c_in]` -> `(Vec<f32>, t_out)` `[t_out, c_out]`.
    #[cfg(test)]
    #[must_use]
    pub fn forward(
        &self,
        x: &[f32],
        t_in: usize,
        stride: usize,
        padding: usize,
    ) -> (Vec<f32>, usize) {
        let mut out = Vec::new();
        let t_out = self.forward_into(x, t_in, stride, padding, &mut out);
        (out, t_out)
    }

    /// Forward 1D transposed convolution writing directly into a reusable output buffer `out`.
    #[cfg(test)]
    pub fn forward_into(
        &self,
        x: &[f32],
        t_in: usize,
        stride: usize,
        padding: usize,
        out: &mut Vec<f32>,
    ) -> usize {
        let stride = stride.max(1);
        let Some((t_out, _)) = self.checked_output_shape(x.len(), t_in, stride, padding) else {
            out.clear();
            return 0;
        };
        dispatch_conv_into(
            &ParallelDispatchArgs {
                op: SvsConvOp::ConvTranspose1d,
                epilogue: ConvEpilogue::default(),
                kernel: &self.kernel,
                x,
                c_in: self.c_in,
                c_out: self.c_out,
                k_size: self.k_size,
                t_in,
                t_out,
                stride,
                padding,
            },
            out,
        );
        t_out
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::{Conv1dLayer, ConvTranspose1dLayer, SvsTensorView};

    fn det_data(len: usize, salt: f32) -> Vec<f32> {
        (0..len)
            .map(|i| libm::sinf((i as f32) * 0.173 + salt) * 0.5)
            .collect()
    }

    fn to_le_bytes(vals: &[f32]) -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn naive_conv1d(
        x: &[f32],
        w: &[f32],
        bias: &[f32],
        (t_in, c_in, c_out, k_size): (usize, usize, usize, usize),
        (stride, padding, dilation): (usize, usize, usize),
    ) -> (Vec<f32>, usize) {
        let eff_k = (k_size - 1) * dilation + 1;
        let t_out = (t_in + 2 * padding - eff_k) / stride + 1;
        let mut out = vec![0.0_f32; t_out * c_out];
        for to in 0..t_out {
            for oc in 0..c_out {
                let mut acc = bias[oc];
                for k in 0..k_size {
                    let idx_p = to * stride + k * dilation;
                    if idx_p >= padding && idx_p < padding + t_in {
                        let ti = idx_p - padding;
                        for ic in 0..c_in {
                            acc += x[ti * c_in + ic] * w[(oc * c_in + ic) * k_size + k];
                        }
                    }
                }
                out[to * c_out + oc] = acc;
            }
        }
        (out, t_out)
    }

    fn naive_conv_transpose1d(
        x: &[f32],
        w: &[f32],
        bias: &[f32],
        (t_in, c_in, c_out, k_size): (usize, usize, usize, usize),
        (stride, padding): (usize, usize),
    ) -> (Vec<f32>, usize) {
        let full_len = (t_in - 1) * stride + k_size;
        let t_out = full_len - 2 * padding;
        let mut full = vec![0.0_f32; full_len * c_out];
        for ti in 0..t_in {
            for ic in 0..c_in {
                let xv = x[ti * c_in + ic];
                for oc in 0..c_out {
                    for k in 0..k_size {
                        full[(ti * stride + k) * c_out + oc] +=
                            xv * w[(ic * c_out + oc) * k_size + k];
                    }
                }
            }
        }
        let mut out = full[padding * c_out..(padding + t_out) * c_out].to_vec();
        for row in out.chunks_exact_mut(c_out) {
            for (v, &b) in row.iter_mut().zip(bias) {
                *v += b;
            }
        }
        (out, t_out)
    }

    #[test]
    fn tiled_fused_conv1d_and_parallel_conv_transpose1d_match_naive_reference() {
        const LRELU_SLOPE: f32 = 0.1;
        for (t_in, c_in, c_out, k_size, stride, padding, dilation) in [
            (257usize, 32usize, 1usize, 7usize, 1usize, 3usize, 1usize),
            (65, 24, 1, 3, 2, 2, 2),
            (19, 13, 17, 3, 1, 1, 1),
            (27, 16, 24, 3, 1, 4, 4),
            (31, 12, 16, 7, 1, 15, 5),
            (64, 16, 32, 8, 4, 2, 1),
            (300, 32, 64, 3, 1, 2, 2),
            // Exceeds PARALLEL_CONV_FLOP_THRESHOLD (12M) with odd t_out, dual tiles + odd tile + rem:
            (1305, 64, 52, 3, 1, 1, 1),
        ] {
            let x = det_data(t_in * c_in, 0.3);
            let w_data = det_data(c_out * c_in * k_size, 1.1);
            let b_data = det_data(c_out, 2.7);
            let (w_le, b_le) = (to_le_bytes(&w_data), to_le_bytes(&b_data));
            let w_view = SvsTensorView::from_le_bytes(vec![c_out, c_in, k_size], &w_le).expect("w");
            let b_view = SvsTensorView::from_le_bytes(vec![c_out], &b_le).expect("b");
            let layer = Conv1dLayer::from_tensors(&w_view, Some(&b_view)).expect("conv1d");
            let (got, t_got) = layer.forward(&x, t_in, stride, padding, dilation);
            let mut got_into = vec![99.0_f32; 7];
            let t_into = layer.forward_into(&x, t_in, stride, padding, dilation, &mut got_into);
            let mut got_lrelu = vec![-42.0_f32; got.len() + 19];
            let t_lrelu = layer.forward_leaky_relu_into(
                &x,
                t_in,
                (stride, padding, dilation),
                LRELU_SLOPE,
                &mut got_lrelu,
            );
            let residual = det_data(got.len(), 0.9);
            let mut got_acc = residual.clone();
            let t_acc =
                layer.forward_accumulate_into(&x, t_in, stride, padding, dilation, &mut got_acc);
            let (exp, t_exp) = naive_conv1d(
                &x,
                &w_data,
                &b_data,
                (t_in, c_in, c_out, k_size),
                (stride, padding, dilation),
            );
            assert_eq!(t_got, t_exp);
            assert_eq!(t_into, t_exp);
            assert_eq!(t_lrelu, t_exp);
            assert_eq!(t_acc, t_exp);
            assert_eq!(got, got_into);
            for (i, (&g, &e)) in got.iter().zip(&exp).enumerate() {
                assert!(
                    (g - e).abs() < 1.0e-4,
                    "Conv1d mismatch at {i}: got={g} exp={e}"
                );
                let exp_lr = if g < 0.0 { g * LRELU_SLOPE } else { g };
                assert_eq!(got_lrelu[i], exp_lr);
                assert!(
                    (got_acc[i] - (residual[i] + e)).abs() < 1.0e-4,
                    "Conv1d accumulate mismatch at {i}: got={} exp={}",
                    got_acc[i],
                    residual[i] + e
                );
            }
        }

        for (t_in, c_in, c_out, k_size, stride, padding) in [
            (7usize, 11usize, 13usize, 4usize, 2usize, 1usize),
            (15, 16, 24, 8, 4, 2),
            (13, 16, 32, 16, 8, 4),
            // Exceeds PARALLEL_CONV_FLOP_THRESHOLD (12M) with dual tile + c_out % 16 != 0:
            (365, 64, 36, 16, 8, 4),
        ] {
            let x = det_data(t_in * c_in, 0.7);
            let w_data = det_data(c_in * c_out * k_size, 1.9);
            let b_data = det_data(c_out, 3.1);
            let (w_le, b_le) = (to_le_bytes(&w_data), to_le_bytes(&b_data));
            let w_view = SvsTensorView::from_le_bytes(vec![c_in, c_out, k_size], &w_le).expect("w");
            let b_view = SvsTensorView::from_le_bytes(vec![c_out], &b_le).expect("b");
            let layer = ConvTranspose1dLayer::from_tensors(&w_view, &b_view).expect("conv_tr1d");
            let (got, t_got) = layer.forward(&x, t_in, stride, padding);
            let mut got_into = vec![-77.0_f32; got.len() + 31];
            let t_into = layer.forward_into(&x, t_in, stride, padding, &mut got_into);
            let (exp, t_exp) = naive_conv_transpose1d(
                &x,
                &w_data,
                &b_data,
                (t_in, c_in, c_out, k_size),
                (stride, padding),
            );
            assert_eq!(t_got, t_exp);
            assert_eq!(t_into, t_exp);
            assert_eq!(got, got_into);
            let max_diff = got
                .iter()
                .zip(&exp)
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_diff < 1.0e-4,
                "ConvTranspose1d mismatch for ({t_in},{c_in},{c_out},k={k_size},s={stride},p={padding}): {max_diff}"
            );
        }
    }
}
