//! Hardware-accelerated, cache-set-conflict-free SIMD GEMM/Conv kernels for pure-Rust
//! `TechSinger` + `HifiGAN_NSF` neural singing synthesis.
//!
//! Weight panels are pre-packed as `[c_in, 16]` (`64 B` cache-line stride per input channel),
//! eliminating power-of-2 L1D cache-set conflicts (`c_out = 128/256/512`). Sweeps pairs of
//! adjacent tiles as `8 × 32` on `AVX-512F` (`16` `zmm` accumulators + `2` `zmm` weights = `1.60`
//! FMA/load), `6 × 16` on `x86_64 AVX2+FMA` (`12` `ymm` accumulators + `2` `ymm` weights = `1.50`
//! FMA/load), and full `4 × 16` on `AArch64 NEON` (`16` `v` accumulators + `4` `v` weights).

#[cfg(target_arch = "x86_64")]
use super::simd_avx512::sweep_quads_32_packed_avx512;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
use super::simd_avx512::{
    apply_leaky_relu_avx2, apply_leaky_relu_avx512, copy_leaky_relu_avx2, copy_leaky_relu_avx512,
    dot_simd_avx512, matmul_add_1x16_packed_avx512, sweep_quads_16_packed_avx512,
};

pub(super) const PACKED_OC_TILE: usize = 16;
pub(super) const DUAL_OC_TILE: usize = 2 * PACKED_OC_TILE;
const SIMD_LANES: usize = 8;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
const TILE_OC_32: usize = 32;

/// Descriptor for sweeping `q_count` 4-frame output quads against one L1-resident `[c_in, 16]` panel.
pub(super) struct PackedQuadSweep<'a> {
    pub out_oc_offset: usize,
    pub out_frame_stride: usize,
    pub x_base: &'a [f32],
    pub in_frame_stride: usize,
    pub w_panel: &'a [f32],
    pub c_in: usize,
    pub q_count: usize,
}

/// Descriptor for sweeping `q_count` 4-frame output quads against two adjacent `[c_in, 16]` panels
/// (`32` contiguous output channels `out_oc_offset..out_oc_offset + 32`).
pub(super) struct PackedDualQuadSweep<'a> {
    pub out_oc_offset: usize,
    pub out_frame_stride: usize,
    pub x_base: &'a [f32],
    pub in_frame_stride: usize,
    pub w_panel0: &'a [f32],
    pub w_panel1: &'a [f32],
    pub c_in: usize,
    pub q_count: usize,
}

/// Applies `LeakyReLU(neg_slope)` in-place across `buf` via `AVX-512F`, `AVX2`, or `wide::f32x8`.
#[inline]
pub(in super::super) fn apply_leaky_relu_slice(buf: &mut [f32], neg_slope: f32) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if std::is_x86_feature_detected!("avx512f") {
            // SAFETY: Runtime feature detection verified `avx512f`.
            unsafe {
                apply_leaky_relu_avx512(buf, neg_slope);
            }
            return;
        }
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: Runtime feature detection verified `avx2`.
            unsafe {
                apply_leaky_relu_avx2(buf, neg_slope);
            }
            return;
        }
    }
    #[cfg(feature = "simd")]
    {
        let zero = wide::f32x8::ZERO;
        let slope = wide::f32x8::splat(neg_slope);
        let (chunks, rem) = buf.as_chunks_mut::<SIMD_LANES>();
        for chunk in chunks {
            let v = wide::f32x8::from_array(*chunk);
            *chunk = v.simd_lt(zero).select(v * slope, v).to_array();
        }
        for v in rem {
            if *v < 0.0 {
                *v *= neg_slope;
            }
        }
    }
    #[cfg(not(feature = "simd"))]
    {
        for v in buf {
            if *v < 0.0 {
                *v *= neg_slope;
            }
        }
    }
}

/// Evaluates `dst[i] = LeakyReLU(src[i], neg_slope)` via `AVX-512F`, `AVX2`, or `wide::f32x8`.
#[inline]
pub(in super::super) fn copy_leaky_relu_slice(src: &[f32], dst: &mut [f32], neg_slope: f32) {
    let n = src.len().min(dst.len());
    let src = &src[..n];
    let dst = &mut dst[..n];
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if std::is_x86_feature_detected!("avx512f") {
            // SAFETY: Runtime feature detection verified `avx512f`.
            unsafe {
                copy_leaky_relu_avx512(src, dst, neg_slope);
            }
            return;
        }
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: Runtime feature detection verified `avx2`.
            unsafe {
                copy_leaky_relu_avx2(src, dst, neg_slope);
            }
            return;
        }
    }
    #[cfg(feature = "simd")]
    {
        let zero = wide::f32x8::ZERO;
        let slope = wide::f32x8::splat(neg_slope);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_LANES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
        for (&sc, dc) in s_chunks.iter().zip(d_chunks) {
            let v = wide::f32x8::from_array(sc);
            *dc = v.simd_lt(zero).select(v * slope, v).to_array();
        }
        for (&sv, dv) in s_rem.iter().zip(d_rem) {
            *dv = if sv < 0.0 { sv * neg_slope } else { sv };
        }
    }
    #[cfg(not(feature = "simd"))]
    {
        for (&sv, dv) in src.iter().zip(dst) {
            *dv = if sv < 0.0 { sv * neg_slope } else { sv };
        }
    }
}

/// Sweeps `q_count` quads (`4 * q_count` output frames) against two adjacent `[c_in, 16]`
/// packed panels (`32` contiguous output channels), using an `8 × 32` dual-panel register tile
/// on `x86_64 AVX-512F` (sharing every broadcast across both panels, 0 ULP bit-exact) and falling
/// back to two L1-resident `sweep_quads_16_packed` sweeps elsewhere.
#[inline]
pub(super) fn sweep_quads_32_packed(out_base: &mut [f32], p: &PackedDualQuadSweep<'_>) {
    if p.c_in == 0 || p.q_count == 0 || p.out_frame_stride < DUAL_OC_TILE {
        return;
    }
    let Some(last_f) = p.q_count.checked_mul(4).and_then(|n| n.checked_sub(1)) else {
        return;
    };
    let Some(out_req) = last_f
        .checked_mul(p.out_frame_stride)
        .and_then(|n| n.checked_add(p.out_oc_offset))
        .and_then(|n| n.checked_add(DUAL_OC_TILE))
    else {
        return;
    };
    let Some(x_req) = last_f
        .checked_mul(p.in_frame_stride)
        .and_then(|n| n.checked_add(p.c_in))
    else {
        return;
    };
    let Some(w_req) = p.c_in.checked_mul(PACKED_OC_TILE) else {
        return;
    };
    if out_base.len() < out_req
        || p.x_base.len() < x_req
        || p.w_panel0.len() < w_req
        || p.w_panel1.len() < w_req
    {
        return;
    }

    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx512f") {
        // SAFETY: Runtime feature detection verified `avx512f` on `x86_64` (32 `zmm` registers),
        // and slice bounds for all `4 * q_count` frames, `+32` output channels, and both
        // `c_in * 16` weight panels were verified above.
        unsafe {
            sweep_quads_32_packed_avx512(out_base, p);
        }
        return;
    }

    sweep_quads_16_packed(
        out_base,
        &PackedQuadSweep {
            out_oc_offset: p.out_oc_offset,
            out_frame_stride: p.out_frame_stride,
            x_base: p.x_base,
            in_frame_stride: p.in_frame_stride,
            w_panel: p.w_panel0,
            c_in: p.c_in,
            q_count: p.q_count,
        },
    );
    sweep_quads_16_packed(
        out_base,
        &PackedQuadSweep {
            out_oc_offset: p.out_oc_offset + PACKED_OC_TILE,
            out_frame_stride: p.out_frame_stride,
            x_base: p.x_base,
            in_frame_stride: p.in_frame_stride,
            w_panel: p.w_panel1,
            c_in: p.c_in,
            q_count: p.q_count,
        },
    );
}

/// Sweeps `q_count` quads (`4 * q_count` output frames) against one L1-resident `[c_in, 16]`
/// packed weight panel `w_panel`, accumulating into `out_base[f * out_frame_stride + out_oc_offset..+16]`.
#[inline]
pub(super) fn sweep_quads_16_packed(out_base: &mut [f32], p: &PackedQuadSweep<'_>) {
    if p.c_in == 0 || p.q_count == 0 || p.out_frame_stride < PACKED_OC_TILE {
        return;
    }
    let Some(last_f) = p.q_count.checked_mul(4).and_then(|n| n.checked_sub(1)) else {
        return;
    };
    let Some(out_req) = last_f
        .checked_mul(p.out_frame_stride)
        .and_then(|n| n.checked_add(p.out_oc_offset))
        .and_then(|n| n.checked_add(PACKED_OC_TILE))
    else {
        return;
    };
    let Some(x_req) = last_f
        .checked_mul(p.in_frame_stride)
        .and_then(|n| n.checked_add(p.c_in))
    else {
        return;
    };
    let Some(w_req) = p.c_in.checked_mul(PACKED_OC_TILE) else {
        return;
    };
    if out_base.len() < out_req || p.x_base.len() < x_req || p.w_panel.len() < w_req {
        return;
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx512f") {
        // SAFETY: Runtime feature detection verified `avx512f` on this CPU, and slice lengths
        // for all `4 * q_count` frames and `c_in * 16` weights were verified above.
        unsafe {
            sweep_quads_16_packed_avx512(out_base, p);
        }
        return;
    }

    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
        // SAFETY: Runtime feature detection verified `avx2` + `fma` on `x86_64` (16 `ymm` regs),
        // and slice bounds for all `4 * q_count` frames and `c_in * 16` weights were verified.
        unsafe {
            sweep_quads_16_packed_avx2_x64(out_base, p);
        }
        return;
    }

    #[cfg(target_arch = "x86")]
    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
        // SAFETY: Runtime feature detection verified `avx2` + `fma` on `x86`, and bounds hold.
        unsafe {
            sweep_quads_16_packed_avx2_x86(out_base, p);
        }
        return;
    }

    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: Runtime feature detection verified `neon`, and slice bounds were verified above.
        unsafe {
            sweep_quads_16_packed_neon(out_base, p);
        }
        return;
    }

    sweep_quads_16_packed_portable(out_base, p);
}

/// Accumulates one `[c_in, 16]` packed panel into a single 16-channel output slice `dst16`.
#[inline]
pub(super) fn matmul_add_1x16_packed(dst16: &mut [f32], src: &[f32], w_panel: &[f32], c_in: usize) {
    if c_in == 0 {
        return;
    }
    let Some(w_req) = c_in.checked_mul(PACKED_OC_TILE) else {
        return;
    };
    if dst16.len() < PACKED_OC_TILE || src.len() < c_in || w_panel.len() < w_req {
        return;
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx512f") {
        // SAFETY: Runtime feature detection verified `avx512f` and slice bounds were verified.
        unsafe {
            matmul_add_1x16_packed_avx512(dst16, src, w_panel, c_in);
        }
        return;
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
        // SAFETY: Runtime feature detection verified `avx2` + `fma` and slice bounds were verified.
        unsafe {
            matmul_add_1x16_packed_avx2(dst16, src, w_panel, c_in);
        }
        return;
    }

    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: Runtime feature detection verified `neon` and slice bounds were verified.
        unsafe {
            matmul_add_1x16_packed_neon(dst16, src, w_panel, c_in);
        }
        return;
    }

    let mut a0 = load_f32x8(dst16, 0);
    let mut a1 = load_f32x8(dst16, SIMD_LANES);
    for (ic, &xv) in src.iter().enumerate().take(c_in) {
        let s = wide::f32x8::splat(xv);
        let w_off = ic * PACKED_OC_TILE;
        a0 = s.mul_add(load_f32x8(w_panel, w_off), a0);
        a1 = s.mul_add(load_f32x8(w_panel, w_off + SIMD_LANES), a1);
    }
    store_f32x8(dst16, 0, a0);
    store_f32x8(dst16, SIMD_LANES, a1);
}

/// Accumulates a small remainder output slice (`oc_rem < 16`) for one frame.
#[inline]
pub(super) fn matmul_add_1x_rem(
    dst_rem: &mut [f32],
    src: &[f32],
    w_rem: &[f32],
    c_in: usize,
    oc_rem: usize,
) {
    if c_in == 0 || oc_rem == 0 {
        return;
    }
    for (ic, &xv) in src.iter().enumerate().take(c_in) {
        if xv == 0.0 {
            continue;
        }
        let w_row = &w_rem[ic * oc_rem..(ic + 1) * oc_rem];
        for (d, &w) in dst_rem[..oc_rem].iter_mut().zip(w_row) {
            *d = xv.mul_add(w, *d);
        }
    }
}

/// Computes the dot product `sum_i a[i] * b[i]` using hardware AVX-512F / AVX2+FMA / NEON when available.
#[inline]
#[must_use]
pub fn dot_simd(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let a = &a[..n];
    let b = &b[..n];

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx512f") {
        // SAFETY: Runtime feature detection verified `avx512f` on this CPU.
        return unsafe { dot_simd_avx512(a, b) };
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
        // SAFETY: Runtime feature detection verified both `avx2` and `fma` on this CPU.
        return unsafe { dot_simd_avx2(a, b) };
    }

    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: Runtime feature detection verified `neon` on this aarch64 CPU.
        return unsafe { dot_simd_neon(a, b) };
    }

    dot_simd_portable(a, b)
}

pub(super) fn sweep_quads_16_packed_portable(out_base: &mut [f32], p: &PackedQuadSweep<'_>) {
    for q in 0..p.q_count {
        let f0 = 4 * q;
        let o0 = f0 * p.out_frame_stride + p.out_oc_offset;
        let o1 = (f0 + 1) * p.out_frame_stride + p.out_oc_offset;
        let o2 = (f0 + 2) * p.out_frame_stride + p.out_oc_offset;
        let o3 = (f0 + 3) * p.out_frame_stride + p.out_oc_offset;

        let x0 = &p.x_base[f0 * p.in_frame_stride..f0 * p.in_frame_stride + p.c_in];
        let x1 = &p.x_base[(f0 + 1) * p.in_frame_stride..(f0 + 1) * p.in_frame_stride + p.c_in];
        let x2 = &p.x_base[(f0 + 2) * p.in_frame_stride..(f0 + 2) * p.in_frame_stride + p.c_in];
        let x3 = &p.x_base[(f0 + 3) * p.in_frame_stride..(f0 + 3) * p.in_frame_stride + p.c_in];

        let mut a00 = load_f32x8(out_base, o0);
        let mut a01 = load_f32x8(out_base, o0 + SIMD_LANES);
        let mut a10 = load_f32x8(out_base, o1);
        let mut a11 = load_f32x8(out_base, o1 + SIMD_LANES);
        let mut a20 = load_f32x8(out_base, o2);
        let mut a21 = load_f32x8(out_base, o2 + SIMD_LANES);
        let mut a30 = load_f32x8(out_base, o3);
        let mut a31 = load_f32x8(out_base, o3 + SIMD_LANES);

        for ic in 0..p.c_in {
            let w_off = ic * PACKED_OC_TILE;
            let w0 = load_f32x8(p.w_panel, w_off);
            let w1 = load_f32x8(p.w_panel, w_off + SIMD_LANES);
            let s0 = wide::f32x8::splat(x0[ic]);
            let s1 = wide::f32x8::splat(x1[ic]);
            let s2 = wide::f32x8::splat(x2[ic]);
            let s3 = wide::f32x8::splat(x3[ic]);
            a00 = s0.mul_add(w0, a00);
            a01 = s0.mul_add(w1, a01);
            a10 = s1.mul_add(w0, a10);
            a11 = s1.mul_add(w1, a11);
            a20 = s2.mul_add(w0, a20);
            a21 = s2.mul_add(w1, a21);
            a30 = s3.mul_add(w0, a30);
            a31 = s3.mul_add(w1, a31);
        }

        store_f32x8(out_base, o0, a00);
        store_f32x8(out_base, o0 + SIMD_LANES, a01);
        store_f32x8(out_base, o1, a10);
        store_f32x8(out_base, o1 + SIMD_LANES, a11);
        store_f32x8(out_base, o2, a20);
        store_f32x8(out_base, o2 + SIMD_LANES, a21);
        store_f32x8(out_base, o3, a30);
        store_f32x8(out_base, o3 + SIMD_LANES, a31);
    }
}

#[must_use]
fn dot_simd_portable(a: &[f32], b: &[f32]) -> f32 {
    let (ac, ar) = a.as_chunks::<SIMD_LANES>();
    let (bc, br) = b.as_chunks::<SIMD_LANES>();
    let mut acc = wide::f32x8::ZERO;
    for (&av, &bv) in ac.iter().zip(bc) {
        acc = wide::f32x8::from(av).mul_add(wide::f32x8::from(bv), acc);
    }
    let mut sum = acc.reduce_add();
    for (&x, &y) in ar.iter().zip(br) {
        sum = x.mul_add(y, sum);
    }
    sum
}

#[inline(always)]
fn load_f32x8(slice: &[f32], offset: usize) -> wide::f32x8 {
    let mut arr = [0.0_f32; SIMD_LANES];
    arr.copy_from_slice(&slice[offset..offset + SIMD_LANES]);
    wide::f32x8::from(arr)
}

#[inline(always)]
fn store_f32x8(slice: &mut [f32], offset: usize, v: wide::f32x8) {
    slice[offset..offset + SIMD_LANES].copy_from_slice(&v.to_array());
}

/// Sweeps consecutive frame runs on `x86_64 AVX2+FMA` with a `6 × 16` main register tile
/// (`12` `ymm` accumulators + `2` `ymm` weights + `1` `ymm` broadcast = `15/16` `ymm` registers,
/// `1.50 FMA/load`) followed by exact `4 × 16` and `2 × 16` tails.
///
/// # Safety
/// Caller must ensure `avx2` and `fma` CPU features are enabled and all `4 * p.q_count` frames
/// and `c_in * 16` weights are in-bounds.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sweep_quads_16_packed_avx2_x64(out_base: &mut [f32], p: &PackedQuadSweep<'_>) {
    use core::arch::x86_64::{_mm256_fmadd_ps, _mm256_loadu_ps, _mm256_set1_ps, _mm256_storeu_ps};

    const AVX2_MAIN_STEP: usize = 6;
    const AVX2_QUAD_STEP: usize = 4;
    const AVX2_PAIR_STEP: usize = 2;

    let p_out_root = out_base.as_mut_ptr();
    let p_x_root = p.x_base.as_ptr();
    let p_w_root = p.w_panel.as_ptr();
    let out_stride = p.out_frame_stride;
    let in_stride = p.in_frame_stride;
    let c_in = p.c_in;
    let total_frames = 4 * p.q_count;
    let mut f = 0usize;

    while f + AVX2_MAIN_STEP <= total_frames {
        // SAFETY: `f + 5 < total_frames` and `c_in * 16 <= w_panel.len()`.
        unsafe {
            let p_o0 = p_out_root.add(f * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_o2 = p_o1.add(out_stride);
            let p_o3 = p_o2.add(out_stride);
            let p_o4 = p_o3.add(out_stride);
            let p_o5 = p_o4.add(out_stride);

            let p_x0 = p_x_root.add(f * in_stride);
            let p_x1 = p_x0.add(in_stride);
            let p_x2 = p_x1.add(in_stride);
            let p_x3 = p_x2.add(in_stride);
            let p_x4 = p_x3.add(in_stride);
            let p_x5 = p_x4.add(in_stride);

            let mut a00 = _mm256_loadu_ps(p_o0);
            let mut a01 = _mm256_loadu_ps(p_o0.add(SIMD_LANES));
            let mut a10 = _mm256_loadu_ps(p_o1);
            let mut a11 = _mm256_loadu_ps(p_o1.add(SIMD_LANES));
            let mut a20 = _mm256_loadu_ps(p_o2);
            let mut a21 = _mm256_loadu_ps(p_o2.add(SIMD_LANES));
            let mut a30 = _mm256_loadu_ps(p_o3);
            let mut a31 = _mm256_loadu_ps(p_o3.add(SIMD_LANES));
            let mut a40 = _mm256_loadu_ps(p_o4);
            let mut a41 = _mm256_loadu_ps(p_o4.add(SIMD_LANES));
            let mut a50 = _mm256_loadu_ps(p_o5);
            let mut a51 = _mm256_loadu_ps(p_o5.add(SIMD_LANES));

            let mut w_ptr = p_w_root;
            for ic in 0..c_in {
                let w0 = _mm256_loadu_ps(w_ptr);
                let w1 = _mm256_loadu_ps(w_ptr.add(SIMD_LANES));
                w_ptr = w_ptr.add(PACKED_OC_TILE);

                let s0 = _mm256_set1_ps(*p_x0.add(ic));
                a00 = _mm256_fmadd_ps(s0, w0, a00);
                a01 = _mm256_fmadd_ps(s0, w1, a01);

                let s1 = _mm256_set1_ps(*p_x1.add(ic));
                a10 = _mm256_fmadd_ps(s1, w0, a10);
                a11 = _mm256_fmadd_ps(s1, w1, a11);

                let s2 = _mm256_set1_ps(*p_x2.add(ic));
                a20 = _mm256_fmadd_ps(s2, w0, a20);
                a21 = _mm256_fmadd_ps(s2, w1, a21);

                let s3 = _mm256_set1_ps(*p_x3.add(ic));
                a30 = _mm256_fmadd_ps(s3, w0, a30);
                a31 = _mm256_fmadd_ps(s3, w1, a31);

                let s4 = _mm256_set1_ps(*p_x4.add(ic));
                a40 = _mm256_fmadd_ps(s4, w0, a40);
                a41 = _mm256_fmadd_ps(s4, w1, a41);

                let s5 = _mm256_set1_ps(*p_x5.add(ic));
                a50 = _mm256_fmadd_ps(s5, w0, a50);
                a51 = _mm256_fmadd_ps(s5, w1, a51);
            }

            _mm256_storeu_ps(p_o0, a00);
            _mm256_storeu_ps(p_o0.add(SIMD_LANES), a01);
            _mm256_storeu_ps(p_o1, a10);
            _mm256_storeu_ps(p_o1.add(SIMD_LANES), a11);
            _mm256_storeu_ps(p_o2, a20);
            _mm256_storeu_ps(p_o2.add(SIMD_LANES), a21);
            _mm256_storeu_ps(p_o3, a30);
            _mm256_storeu_ps(p_o3.add(SIMD_LANES), a31);
            _mm256_storeu_ps(p_o4, a40);
            _mm256_storeu_ps(p_o4.add(SIMD_LANES), a41);
            _mm256_storeu_ps(p_o5, a50);
            _mm256_storeu_ps(p_o5.add(SIMD_LANES), a51);
        }
        f += AVX2_MAIN_STEP;
    }

    if f + AVX2_QUAD_STEP <= total_frames {
        // SAFETY: `f + 3 < total_frames` and `c_in * 16 <= w_panel.len()`.
        unsafe {
            let p_o0 = p_out_root.add(f * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_o2 = p_o1.add(out_stride);
            let p_o3 = p_o2.add(out_stride);

            let p_x0 = p_x_root.add(f * in_stride);
            let p_x1 = p_x0.add(in_stride);
            let p_x2 = p_x1.add(in_stride);
            let p_x3 = p_x2.add(in_stride);

            let mut a00 = _mm256_loadu_ps(p_o0);
            let mut a01 = _mm256_loadu_ps(p_o0.add(SIMD_LANES));
            let mut a10 = _mm256_loadu_ps(p_o1);
            let mut a11 = _mm256_loadu_ps(p_o1.add(SIMD_LANES));
            let mut a20 = _mm256_loadu_ps(p_o2);
            let mut a21 = _mm256_loadu_ps(p_o2.add(SIMD_LANES));
            let mut a30 = _mm256_loadu_ps(p_o3);
            let mut a31 = _mm256_loadu_ps(p_o3.add(SIMD_LANES));

            let mut w_ptr = p_w_root;
            for ic in 0..c_in {
                let w0 = _mm256_loadu_ps(w_ptr);
                let w1 = _mm256_loadu_ps(w_ptr.add(SIMD_LANES));
                w_ptr = w_ptr.add(PACKED_OC_TILE);

                let s0 = _mm256_set1_ps(*p_x0.add(ic));
                a00 = _mm256_fmadd_ps(s0, w0, a00);
                a01 = _mm256_fmadd_ps(s0, w1, a01);

                let s1 = _mm256_set1_ps(*p_x1.add(ic));
                a10 = _mm256_fmadd_ps(s1, w0, a10);
                a11 = _mm256_fmadd_ps(s1, w1, a11);

                let s2 = _mm256_set1_ps(*p_x2.add(ic));
                a20 = _mm256_fmadd_ps(s2, w0, a20);
                a21 = _mm256_fmadd_ps(s2, w1, a21);

                let s3 = _mm256_set1_ps(*p_x3.add(ic));
                a30 = _mm256_fmadd_ps(s3, w0, a30);
                a31 = _mm256_fmadd_ps(s3, w1, a31);
            }

            _mm256_storeu_ps(p_o0, a00);
            _mm256_storeu_ps(p_o0.add(SIMD_LANES), a01);
            _mm256_storeu_ps(p_o1, a10);
            _mm256_storeu_ps(p_o1.add(SIMD_LANES), a11);
            _mm256_storeu_ps(p_o2, a20);
            _mm256_storeu_ps(p_o2.add(SIMD_LANES), a21);
            _mm256_storeu_ps(p_o3, a30);
            _mm256_storeu_ps(p_o3.add(SIMD_LANES), a31);
        }
        f += AVX2_QUAD_STEP;
    }

    if f + AVX2_PAIR_STEP <= total_frames {
        // SAFETY: `f + 1 < total_frames` and `c_in * 16 <= w_panel.len()`.
        unsafe {
            let p_o0 = p_out_root.add(f * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_x0 = p_x_root.add(f * in_stride);
            let p_x1 = p_x0.add(in_stride);

            let mut a00 = _mm256_loadu_ps(p_o0);
            let mut a01 = _mm256_loadu_ps(p_o0.add(SIMD_LANES));
            let mut a10 = _mm256_loadu_ps(p_o1);
            let mut a11 = _mm256_loadu_ps(p_o1.add(SIMD_LANES));

            let mut w_ptr = p_w_root;
            for ic in 0..c_in {
                let w0 = _mm256_loadu_ps(w_ptr);
                let w1 = _mm256_loadu_ps(w_ptr.add(SIMD_LANES));
                w_ptr = w_ptr.add(PACKED_OC_TILE);

                let s0 = _mm256_set1_ps(*p_x0.add(ic));
                a00 = _mm256_fmadd_ps(s0, w0, a00);
                a01 = _mm256_fmadd_ps(s0, w1, a01);

                let s1 = _mm256_set1_ps(*p_x1.add(ic));
                a10 = _mm256_fmadd_ps(s1, w0, a10);
                a11 = _mm256_fmadd_ps(s1, w1, a11);
            }

            _mm256_storeu_ps(p_o0, a00);
            _mm256_storeu_ps(p_o0.add(SIMD_LANES), a01);
            _mm256_storeu_ps(p_o1, a10);
            _mm256_storeu_ps(p_o1.add(SIMD_LANES), a11);
        }
        f += AVX2_PAIR_STEP;
    }
    debug_assert_eq!(f, total_frames);
}

/// # Safety
/// Caller must ensure `avx2` and `fma` CPU features are enabled on 32-bit `x86` and bounds hold.
#[cfg(target_arch = "x86")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sweep_quads_16_packed_avx2_x86(out_base: &mut [f32], p: &PackedQuadSweep<'_>) {
    use core::arch::x86::{_mm256_fmadd_ps, _mm256_loadu_ps, _mm256_set1_ps, _mm256_storeu_ps};

    let p_out_root = out_base.as_mut_ptr();
    let p_x_root = p.x_base.as_ptr();
    let p_w_root = p.w_panel.as_ptr();
    let out_stride = p.out_frame_stride;
    let in_stride = p.in_frame_stride;
    let c_in = p.c_in;
    let total_frames = 4 * p.q_count;
    let mut f = 0usize;
    while f + 2 <= total_frames {
        // SAFETY: `f + 1 < total_frames` and `c_in * 16 <= w_panel.len()`.
        unsafe {
            let p_o0 = p_out_root.add(f * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_x0 = p_x_root.add(f * in_stride);
            let p_x1 = p_x0.add(in_stride);
            let mut a00 = _mm256_loadu_ps(p_o0);
            let mut a01 = _mm256_loadu_ps(p_o0.add(SIMD_LANES));
            let mut a10 = _mm256_loadu_ps(p_o1);
            let mut a11 = _mm256_loadu_ps(p_o1.add(SIMD_LANES));
            let mut w_ptr = p_w_root;
            for ic in 0..c_in {
                let w0 = _mm256_loadu_ps(w_ptr);
                let w1 = _mm256_loadu_ps(w_ptr.add(SIMD_LANES));
                w_ptr = w_ptr.add(PACKED_OC_TILE);
                let s0 = _mm256_set1_ps(*p_x0.add(ic));
                a00 = _mm256_fmadd_ps(s0, w0, a00);
                a01 = _mm256_fmadd_ps(s0, w1, a01);
                let s1 = _mm256_set1_ps(*p_x1.add(ic));
                a10 = _mm256_fmadd_ps(s1, w0, a10);
                a11 = _mm256_fmadd_ps(s1, w1, a11);
            }
            _mm256_storeu_ps(p_o0, a00);
            _mm256_storeu_ps(p_o0.add(SIMD_LANES), a01);
            _mm256_storeu_ps(p_o1, a10);
            _mm256_storeu_ps(p_o1.add(SIMD_LANES), a11);
        }
        f += 2;
    }
}

/// # Safety
/// Caller must ensure `avx2` and `fma` are available and `dst16.len() >= 16`, `src.len() >= c_in`,
/// `w_panel.len() >= c_in * 16`.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
unsafe fn matmul_add_1x16_packed_avx2(
    dst16: &mut [f32],
    src: &[f32],
    w_panel: &[f32],
    c_in: usize,
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{_mm256_fmadd_ps, _mm256_loadu_ps, _mm256_set1_ps, _mm256_storeu_ps};
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{_mm256_fmadd_ps, _mm256_loadu_ps, _mm256_set1_ps, _mm256_storeu_ps};

    let p_d = dst16.as_mut_ptr();
    let p_x = src.as_ptr();
    let mut w_ptr = w_panel.as_ptr();
    // SAFETY: Caller verified `dst16.len() >= 16`, `src.len() >= c_in`, `w_panel.len() >= c_in * 16`.
    unsafe {
        let mut a0 = _mm256_loadu_ps(p_d);
        let mut a1 = _mm256_loadu_ps(p_d.add(SIMD_LANES));
        for ic in 0..c_in {
            let s = _mm256_set1_ps(*p_x.add(ic));
            a0 = _mm256_fmadd_ps(s, _mm256_loadu_ps(w_ptr), a0);
            a1 = _mm256_fmadd_ps(s, _mm256_loadu_ps(w_ptr.add(SIMD_LANES)), a1);
            w_ptr = w_ptr.add(PACKED_OC_TILE);
        }
        _mm256_storeu_ps(p_d, a0);
        _mm256_storeu_ps(p_d.add(SIMD_LANES), a1);
    }
}

/// # Safety
/// Caller must ensure `avx2` and `fma` CPU features are available on the current processor.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_simd_avx2(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm_add_ps, _mm_add_ss, _mm_cvtss_f32, _mm_movehl_ps, _mm_shuffle_ps, _mm256_add_ps,
        _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_fmadd_ps, _mm256_loadu_ps,
        _mm256_setzero_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm_add_ps, _mm_add_ss, _mm_cvtss_f32, _mm_movehl_ps, _mm_shuffle_ps, _mm256_add_ps,
        _mm256_castps256_ps128, _mm256_extractf128_ps, _mm256_fmadd_ps, _mm256_loadu_ps,
        _mm256_setzero_ps,
    };

    let n = a.len().min(b.len());
    let pa = a.as_ptr();
    let pb = b.as_ptr();
    let mut i = 0usize;
    // SAFETY: Every pointer offset is bounded by `i + 32 <= n` or `i + 8 <= n`.
    let mut sum = unsafe {
        let mut acc0 = _mm256_setzero_ps();
        let mut acc1 = _mm256_setzero_ps();
        let mut acc2 = _mm256_setzero_ps();
        let mut acc3 = _mm256_setzero_ps();
        while i + TILE_OC_32 <= n {
            acc0 = _mm256_fmadd_ps(_mm256_loadu_ps(pa.add(i)), _mm256_loadu_ps(pb.add(i)), acc0);
            acc1 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + SIMD_LANES)),
                _mm256_loadu_ps(pb.add(i + SIMD_LANES)),
                acc1,
            );
            acc2 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + 2 * SIMD_LANES)),
                _mm256_loadu_ps(pb.add(i + 2 * SIMD_LANES)),
                acc2,
            );
            acc3 = _mm256_fmadd_ps(
                _mm256_loadu_ps(pa.add(i + 3 * SIMD_LANES)),
                _mm256_loadu_ps(pb.add(i + 3 * SIMD_LANES)),
                acc3,
            );
            i += TILE_OC_32;
        }
        let mut acc = _mm256_add_ps(_mm256_add_ps(acc0, acc1), _mm256_add_ps(acc2, acc3));
        while i + SIMD_LANES <= n {
            acc = _mm256_fmadd_ps(_mm256_loadu_ps(pa.add(i)), _mm256_loadu_ps(pb.add(i)), acc);
            i += SIMD_LANES;
        }
        let lo = _mm256_castps256_ps128(acc);
        let hi = _mm256_extractf128_ps::<1>(acc);
        let s4 = _mm_add_ps(lo, hi);
        let s2 = _mm_add_ps(s4, _mm_movehl_ps(s4, s4));
        let s1 = _mm_add_ss(s2, _mm_shuffle_ps::<0x55>(s2, s2));
        _mm_cvtss_f32(s1)
    };
    while i < n {
        sum = a[i].mul_add(b[i], sum);
        i += 1;
    }
    sum
}

/// Full `4 × 16` `AArch64` NEON register-tiled sweep (`16` `float32x4_t` accumulators + `4` weight
/// vectors held simultaneously across all `32` NEON registers with zero `x` reload).
///
/// # Safety
/// Caller must ensure `neon` is available and all `4 * p.q_count` frames and `c_in * 16` weights
/// are in-bounds.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn sweep_quads_16_packed_neon(out_base: &mut [f32], p: &PackedQuadSweep<'_>) {
    use core::arch::aarch64::{vdupq_n_f32, vfmaq_f32, vld1q_f32, vst1q_f32};

    const NEON_LANES: usize = 4;
    let p_out_root = out_base.as_mut_ptr();
    let p_x_root = p.x_base.as_ptr();
    let p_w_root = p.w_panel.as_ptr();
    let out_stride = p.out_frame_stride;
    let in_stride = p.in_frame_stride;
    let c_in = p.c_in;

    for q in 0..p.q_count {
        let f0 = 4 * q;
        // SAFETY: Caller verified all `4 * q_count` frames (`+16` lanes) and `c_in * 16` weights.
        unsafe {
            let p_o0 = p_out_root.add(f0 * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_o2 = p_o1.add(out_stride);
            let p_o3 = p_o2.add(out_stride);

            let p_x0 = p_x_root.add(f0 * in_stride);
            let p_x1 = p_x0.add(in_stride);
            let p_x2 = p_x1.add(in_stride);
            let p_x3 = p_x2.add(in_stride);

            let mut a00 = vld1q_f32(p_o0);
            let mut a01 = vld1q_f32(p_o0.add(NEON_LANES));
            let mut a02 = vld1q_f32(p_o0.add(2 * NEON_LANES));
            let mut a03 = vld1q_f32(p_o0.add(3 * NEON_LANES));

            let mut a10 = vld1q_f32(p_o1);
            let mut a11 = vld1q_f32(p_o1.add(NEON_LANES));
            let mut a12 = vld1q_f32(p_o1.add(2 * NEON_LANES));
            let mut a13 = vld1q_f32(p_o1.add(3 * NEON_LANES));

            let mut a20 = vld1q_f32(p_o2);
            let mut a21 = vld1q_f32(p_o2.add(NEON_LANES));
            let mut a22 = vld1q_f32(p_o2.add(2 * NEON_LANES));
            let mut a23 = vld1q_f32(p_o2.add(3 * NEON_LANES));

            let mut a30 = vld1q_f32(p_o3);
            let mut a31 = vld1q_f32(p_o3.add(NEON_LANES));
            let mut a32 = vld1q_f32(p_o3.add(2 * NEON_LANES));
            let mut a33 = vld1q_f32(p_o3.add(3 * NEON_LANES));

            let mut w_ptr = p_w_root;
            for ic in 0..c_in {
                let w0 = vld1q_f32(w_ptr);
                let w1 = vld1q_f32(w_ptr.add(NEON_LANES));
                let w2 = vld1q_f32(w_ptr.add(2 * NEON_LANES));
                let w3 = vld1q_f32(w_ptr.add(3 * NEON_LANES));
                w_ptr = w_ptr.add(PACKED_OC_TILE);

                let s0 = vdupq_n_f32(*p_x0.add(ic));
                a00 = vfmaq_f32(a00, s0, w0);
                a01 = vfmaq_f32(a01, s0, w1);
                a02 = vfmaq_f32(a02, s0, w2);
                a03 = vfmaq_f32(a03, s0, w3);

                let s1 = vdupq_n_f32(*p_x1.add(ic));
                a10 = vfmaq_f32(a10, s1, w0);
                a11 = vfmaq_f32(a11, s1, w1);
                a12 = vfmaq_f32(a12, s1, w2);
                a13 = vfmaq_f32(a13, s1, w3);

                let s2 = vdupq_n_f32(*p_x2.add(ic));
                a20 = vfmaq_f32(a20, s2, w0);
                a21 = vfmaq_f32(a21, s2, w1);
                a22 = vfmaq_f32(a22, s2, w2);
                a23 = vfmaq_f32(a23, s2, w3);

                let s3 = vdupq_n_f32(*p_x3.add(ic));
                a30 = vfmaq_f32(a30, s3, w0);
                a31 = vfmaq_f32(a31, s3, w1);
                a32 = vfmaq_f32(a32, s3, w2);
                a33 = vfmaq_f32(a33, s3, w3);
            }

            vst1q_f32(p_o0, a00);
            vst1q_f32(p_o0.add(NEON_LANES), a01);
            vst1q_f32(p_o0.add(2 * NEON_LANES), a02);
            vst1q_f32(p_o0.add(3 * NEON_LANES), a03);

            vst1q_f32(p_o1, a10);
            vst1q_f32(p_o1.add(NEON_LANES), a11);
            vst1q_f32(p_o1.add(2 * NEON_LANES), a12);
            vst1q_f32(p_o1.add(3 * NEON_LANES), a13);

            vst1q_f32(p_o2, a20);
            vst1q_f32(p_o2.add(NEON_LANES), a21);
            vst1q_f32(p_o2.add(2 * NEON_LANES), a22);
            vst1q_f32(p_o2.add(3 * NEON_LANES), a23);

            vst1q_f32(p_o3, a30);
            vst1q_f32(p_o3.add(NEON_LANES), a31);
            vst1q_f32(p_o3.add(2 * NEON_LANES), a32);
            vst1q_f32(p_o3.add(3 * NEON_LANES), a33);
        }
    }
}

/// # Safety
/// Caller must ensure `neon` is available and `dst16.len() >= 16`, `src.len() >= c_in`,
/// `w_panel.len() >= c_in * 16`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn matmul_add_1x16_packed_neon(
    dst16: &mut [f32],
    src: &[f32],
    w_panel: &[f32],
    c_in: usize,
) {
    use core::arch::aarch64::{vdupq_n_f32, vfmaq_f32, vld1q_f32, vst1q_f32};

    const NEON_LANES: usize = 4;
    let p_d = dst16.as_mut_ptr();
    let p_x = src.as_ptr();
    let mut w_ptr = w_panel.as_ptr();
    // SAFETY: Caller verified `dst16.len() >= 16`, `src.len() >= c_in`, `w_panel.len() >= c_in * 16`.
    unsafe {
        let mut a0 = vld1q_f32(p_d);
        let mut a1 = vld1q_f32(p_d.add(NEON_LANES));
        let mut a2 = vld1q_f32(p_d.add(2 * NEON_LANES));
        let mut a3 = vld1q_f32(p_d.add(3 * NEON_LANES));
        for ic in 0..c_in {
            let s = vdupq_n_f32(*p_x.add(ic));
            a0 = vfmaq_f32(a0, s, vld1q_f32(w_ptr));
            a1 = vfmaq_f32(a1, s, vld1q_f32(w_ptr.add(NEON_LANES)));
            a2 = vfmaq_f32(a2, s, vld1q_f32(w_ptr.add(2 * NEON_LANES)));
            a3 = vfmaq_f32(a3, s, vld1q_f32(w_ptr.add(3 * NEON_LANES)));
            w_ptr = w_ptr.add(PACKED_OC_TILE);
        }
        vst1q_f32(p_d, a0);
        vst1q_f32(p_d.add(NEON_LANES), a1);
        vst1q_f32(p_d.add(2 * NEON_LANES), a2);
        vst1q_f32(p_d.add(3 * NEON_LANES), a3);
    }
}

/// # Safety
/// Caller must ensure the `neon` CPU feature is available on the current processor.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_simd_neon(a: &[f32], b: &[f32]) -> f32 {
    use core::arch::aarch64::{vaddq_f32, vaddvq_f32, vdupq_n_f32, vfmaq_f32, vld1q_f32};

    const NEON_LANES: usize = 4;
    const NEON_TILE16: usize = 16;

    let n = a.len().min(b.len());
    let pa = a.as_ptr();
    let pb = b.as_ptr();
    let mut i = 0usize;
    // SAFETY: Every pointer offset is bounded by `i + 16 <= n` or `i + 4 <= n`.
    let mut sum = unsafe {
        let mut acc0 = vdupq_n_f32(0.0);
        let mut acc1 = vdupq_n_f32(0.0);
        let mut acc2 = vdupq_n_f32(0.0);
        let mut acc3 = vdupq_n_f32(0.0);
        while i + NEON_TILE16 <= n {
            acc0 = vfmaq_f32(acc0, vld1q_f32(pa.add(i)), vld1q_f32(pb.add(i)));
            acc1 = vfmaq_f32(
                acc1,
                vld1q_f32(pa.add(i + NEON_LANES)),
                vld1q_f32(pb.add(i + NEON_LANES)),
            );
            acc2 = vfmaq_f32(
                acc2,
                vld1q_f32(pa.add(i + 2 * NEON_LANES)),
                vld1q_f32(pb.add(i + 2 * NEON_LANES)),
            );
            acc3 = vfmaq_f32(
                acc3,
                vld1q_f32(pa.add(i + 3 * NEON_LANES)),
                vld1q_f32(pb.add(i + 3 * NEON_LANES)),
            );
            i += NEON_TILE16;
        }
        let mut acc = vaddq_f32(vaddq_f32(acc0, acc1), vaddq_f32(acc2, acc3));
        while i + NEON_LANES <= n {
            acc = vfmaq_f32(acc, vld1q_f32(pa.add(i)), vld1q_f32(pb.add(i)));
            i += NEON_LANES;
        }
        vaddvq_f32(acc)
    };
    while i < n {
        sum = a[i].mul_add(b[i], sum);
        i += 1;
    }
    sum
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::{
        PACKED_OC_TILE, PackedDualQuadSweep, PackedQuadSweep, dot_simd, dot_simd_portable,
        matmul_add_1x16_packed, sweep_quads_16_packed, sweep_quads_16_packed_portable,
        sweep_quads_32_packed,
    };

    #[test]
    fn packed_quad_and_dual_sweep_and_dot_kernels_match_reference() {
        for &(c_in, c_out, q_count, out_step_mult, in_step_mult) in &[
            (17, 48, 1, 1, 1),
            (17, 48, 2, 1, 1),
            (23, 64, 3, 1, 1),
            (17, 48, 5, 1, 1),
            (64, 128, 8, 2, 1),
            (32, 64, 9, 1, 2),
        ] {
            let w_panel0: Vec<f32> = (0..c_in * PACKED_OC_TILE)
                .map(|i| (((i * 37 + 11) % 29) as f32 - 14.0) * 0.05)
                .collect();
            let w_panel1: Vec<f32> = (0..c_in * PACKED_OC_TILE)
                .map(|i| (((i * 41 + 7) % 31) as f32 - 15.0) * 0.04)
                .collect();
            let frames = 4 * q_count;
            let x_buf: Vec<f32> = (0..frames * in_step_mult * c_in)
                .map(|i| (((i * 19 + 3) % 23) as f32 - 11.0) * 0.1)
                .collect();
            let out_init: Vec<f32> = (0..frames * out_step_mult * c_out)
                .map(|i| (((i * 13 + 5) % 17) as f32 - 8.0) * 0.02)
                .collect();

            let mut out_dual = out_init.clone();
            let mut out_pair = out_init.clone();
            let mut out_ref = out_init;

            sweep_quads_32_packed(
                &mut out_dual,
                &PackedDualQuadSweep {
                    out_oc_offset: PACKED_OC_TILE,
                    out_frame_stride: out_step_mult * c_out,
                    x_base: &x_buf,
                    in_frame_stride: in_step_mult * c_in,
                    w_panel0: &w_panel0,
                    w_panel1: &w_panel1,
                    c_in,
                    q_count,
                },
            );
            for (sub, panel) in [&w_panel0, &w_panel1].into_iter().enumerate() {
                let sweep = PackedQuadSweep {
                    out_oc_offset: (1 + sub) * PACKED_OC_TILE,
                    out_frame_stride: out_step_mult * c_out,
                    x_base: &x_buf,
                    in_frame_stride: in_step_mult * c_in,
                    w_panel: panel,
                    c_in,
                    q_count,
                };
                sweep_quads_16_packed(&mut out_pair, &sweep);
                sweep_quads_16_packed_portable(&mut out_ref, &sweep);
            }
            // Dual-panel `8 x 32` is 0-ULP bit-exact against paired single-panel `sweep_quads_16_packed`.
            assert_eq!(out_dual, out_pair);
            for (idx, (&hv, &rv)) in out_dual.iter().zip(&out_ref).enumerate() {
                assert!(
                    (hv - rv).abs() < 1.0e-4,
                    "sweep mismatch at idx={idx}: hw={hv} ref={rv}"
                );
            }

            let mut d1_hw = vec![0.1_f32; PACKED_OC_TILE];
            let mut d1_ref = d1_hw.clone();
            matmul_add_1x16_packed(&mut d1_hw, &x_buf[..c_in], &w_panel0, c_in);
            for oc in 0..PACKED_OC_TILE {
                for ic in 0..c_in {
                    d1_ref[oc] = x_buf[ic].mul_add(w_panel0[ic * PACKED_OC_TILE + oc], d1_ref[oc]);
                }
                assert!((d1_hw[oc] - d1_ref[oc]).abs() < 1.0e-4);
            }
        }

        for n in [1, 7, 8, 15, 31, 32, 33, 127, 256, 513] {
            let a: Vec<f32> = (0..n).map(|i| ((i % 19) as f32 - 9.0) * 0.1).collect();
            let b: Vec<f32> = (0..n)
                .map(|i| (((i * 7) % 23) as f32 - 11.0) * 0.08)
                .collect();
            let hw = dot_simd(&a, &b);
            let rf = dot_simd_portable(&a, &b);
            assert!(
                (hw - rf).abs() < 1.0e-3,
                "dot_simd mismatch for n={n}: hw={hw} ref={rf}"
            );
        }
    }
}
