//! `AVX-512F` dual-panel `8 × 32` and single-panel `8 × 16` packed GEMM/Conv microkernels and
//! 64-lane unrolled dot products for SVS acoustic and `HifiGAN_NSF` inference.

use super::simd_kernels::{PACKED_OC_TILE, PackedDualQuadSweep, PackedQuadSweep};

const TILE_OC_64: usize = 64;

/// Dual-panel `8 × 32` `AVX-512F` register sweep (`16` `zmm` accumulators `a00..a71` + `2` `zmm`
/// weights `w0, w1` = `18/32` `zmm` registers, sharing every input broadcast across both panels).
///
/// # Safety
/// Caller must ensure `avx512f` is enabled on `x86_64` and all `4 * p.q_count` frames (`+32`
/// output channels) and both `c_in * 16` weight panels are in-bounds.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
pub(super) unsafe fn sweep_quads_32_packed_avx512(
    out_base: &mut [f32],
    p: &PackedDualQuadSweep<'_>,
) {
    use core::arch::x86_64::{_mm512_fmadd_ps, _mm512_loadu_ps, _mm512_set1_ps, _mm512_storeu_ps};

    let p_out_root = out_base.as_mut_ptr();
    let p_x_root = p.x_base.as_ptr();
    let p_w0_root = p.w_panel0.as_ptr();
    let p_w1_root = p.w_panel1.as_ptr();
    let out_stride = p.out_frame_stride;
    let in_stride = p.in_frame_stride;
    let c_in = p.c_in;

    let mut q = 0usize;
    while q + 2 <= p.q_count {
        let f0 = 4 * q;
        // SAFETY: Caller verified `f0 + 7 < 4 * q_count`, `+32` output lanes, and both panels.
        unsafe {
            let p_o0 = p_out_root.add(f0 * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_o2 = p_o1.add(out_stride);
            let p_o3 = p_o2.add(out_stride);
            let p_o4 = p_o3.add(out_stride);
            let p_o5 = p_o4.add(out_stride);
            let p_o6 = p_o5.add(out_stride);
            let p_o7 = p_o6.add(out_stride);

            let p_x0 = p_x_root.add(f0 * in_stride);
            let p_x1 = p_x0.add(in_stride);
            let p_x2 = p_x1.add(in_stride);
            let p_x3 = p_x2.add(in_stride);
            let p_x4 = p_x3.add(in_stride);
            let p_x5 = p_x4.add(in_stride);
            let p_x6 = p_x5.add(in_stride);
            let p_x7 = p_x6.add(in_stride);

            let mut a00 = _mm512_loadu_ps(p_o0);
            let mut a01 = _mm512_loadu_ps(p_o0.add(PACKED_OC_TILE));
            let mut a10 = _mm512_loadu_ps(p_o1);
            let mut a11 = _mm512_loadu_ps(p_o1.add(PACKED_OC_TILE));
            let mut a20 = _mm512_loadu_ps(p_o2);
            let mut a21 = _mm512_loadu_ps(p_o2.add(PACKED_OC_TILE));
            let mut a30 = _mm512_loadu_ps(p_o3);
            let mut a31 = _mm512_loadu_ps(p_o3.add(PACKED_OC_TILE));
            let mut a40 = _mm512_loadu_ps(p_o4);
            let mut a41 = _mm512_loadu_ps(p_o4.add(PACKED_OC_TILE));
            let mut a50 = _mm512_loadu_ps(p_o5);
            let mut a51 = _mm512_loadu_ps(p_o5.add(PACKED_OC_TILE));
            let mut a60 = _mm512_loadu_ps(p_o6);
            let mut a61 = _mm512_loadu_ps(p_o6.add(PACKED_OC_TILE));
            let mut a70 = _mm512_loadu_ps(p_o7);
            let mut a71 = _mm512_loadu_ps(p_o7.add(PACKED_OC_TILE));

            let mut w0_ptr = p_w0_root;
            let mut w1_ptr = p_w1_root;
            for ic in 0..c_in {
                let w0 = _mm512_loadu_ps(w0_ptr);
                let w1 = _mm512_loadu_ps(w1_ptr);
                w0_ptr = w0_ptr.add(PACKED_OC_TILE);
                w1_ptr = w1_ptr.add(PACKED_OC_TILE);

                let s0 = _mm512_set1_ps(*p_x0.add(ic));
                a00 = _mm512_fmadd_ps(s0, w0, a00);
                a01 = _mm512_fmadd_ps(s0, w1, a01);

                let s1 = _mm512_set1_ps(*p_x1.add(ic));
                a10 = _mm512_fmadd_ps(s1, w0, a10);
                a11 = _mm512_fmadd_ps(s1, w1, a11);

                let s2 = _mm512_set1_ps(*p_x2.add(ic));
                a20 = _mm512_fmadd_ps(s2, w0, a20);
                a21 = _mm512_fmadd_ps(s2, w1, a21);

                let s3 = _mm512_set1_ps(*p_x3.add(ic));
                a30 = _mm512_fmadd_ps(s3, w0, a30);
                a31 = _mm512_fmadd_ps(s3, w1, a31);

                let s4 = _mm512_set1_ps(*p_x4.add(ic));
                a40 = _mm512_fmadd_ps(s4, w0, a40);
                a41 = _mm512_fmadd_ps(s4, w1, a41);

                let s5 = _mm512_set1_ps(*p_x5.add(ic));
                a50 = _mm512_fmadd_ps(s5, w0, a50);
                a51 = _mm512_fmadd_ps(s5, w1, a51);

                let s6 = _mm512_set1_ps(*p_x6.add(ic));
                a60 = _mm512_fmadd_ps(s6, w0, a60);
                a61 = _mm512_fmadd_ps(s6, w1, a61);

                let s7 = _mm512_set1_ps(*p_x7.add(ic));
                a70 = _mm512_fmadd_ps(s7, w0, a70);
                a71 = _mm512_fmadd_ps(s7, w1, a71);
            }

            _mm512_storeu_ps(p_o0, a00);
            _mm512_storeu_ps(p_o0.add(PACKED_OC_TILE), a01);
            _mm512_storeu_ps(p_o1, a10);
            _mm512_storeu_ps(p_o1.add(PACKED_OC_TILE), a11);
            _mm512_storeu_ps(p_o2, a20);
            _mm512_storeu_ps(p_o2.add(PACKED_OC_TILE), a21);
            _mm512_storeu_ps(p_o3, a30);
            _mm512_storeu_ps(p_o3.add(PACKED_OC_TILE), a31);
            _mm512_storeu_ps(p_o4, a40);
            _mm512_storeu_ps(p_o4.add(PACKED_OC_TILE), a41);
            _mm512_storeu_ps(p_o5, a50);
            _mm512_storeu_ps(p_o5.add(PACKED_OC_TILE), a51);
            _mm512_storeu_ps(p_o6, a60);
            _mm512_storeu_ps(p_o6.add(PACKED_OC_TILE), a61);
            _mm512_storeu_ps(p_o7, a70);
            _mm512_storeu_ps(p_o7.add(PACKED_OC_TILE), a71);
        }
        q += 2;
    }

    if q < p.q_count {
        let f0 = 4 * q;
        // SAFETY: Trailing odd quad `f0..f0 + 4` is within verified `4 * q_count` bounds.
        unsafe {
            let p_o0 = p_out_root.add(f0 * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_o2 = p_o1.add(out_stride);
            let p_o3 = p_o2.add(out_stride);

            let p_x0 = p_x_root.add(f0 * in_stride);
            let p_x1 = p_x0.add(in_stride);
            let p_x2 = p_x1.add(in_stride);
            let p_x3 = p_x2.add(in_stride);

            let mut a00 = _mm512_loadu_ps(p_o0);
            let mut a01 = _mm512_loadu_ps(p_o0.add(PACKED_OC_TILE));
            let mut a10 = _mm512_loadu_ps(p_o1);
            let mut a11 = _mm512_loadu_ps(p_o1.add(PACKED_OC_TILE));
            let mut a20 = _mm512_loadu_ps(p_o2);
            let mut a21 = _mm512_loadu_ps(p_o2.add(PACKED_OC_TILE));
            let mut a30 = _mm512_loadu_ps(p_o3);
            let mut a31 = _mm512_loadu_ps(p_o3.add(PACKED_OC_TILE));

            let mut w0_ptr = p_w0_root;
            let mut w1_ptr = p_w1_root;
            for ic in 0..c_in {
                let w0 = _mm512_loadu_ps(w0_ptr);
                let w1 = _mm512_loadu_ps(w1_ptr);
                w0_ptr = w0_ptr.add(PACKED_OC_TILE);
                w1_ptr = w1_ptr.add(PACKED_OC_TILE);

                let s0 = _mm512_set1_ps(*p_x0.add(ic));
                a00 = _mm512_fmadd_ps(s0, w0, a00);
                a01 = _mm512_fmadd_ps(s0, w1, a01);

                let s1 = _mm512_set1_ps(*p_x1.add(ic));
                a10 = _mm512_fmadd_ps(s1, w0, a10);
                a11 = _mm512_fmadd_ps(s1, w1, a11);

                let s2 = _mm512_set1_ps(*p_x2.add(ic));
                a20 = _mm512_fmadd_ps(s2, w0, a20);
                a21 = _mm512_fmadd_ps(s2, w1, a21);

                let s3 = _mm512_set1_ps(*p_x3.add(ic));
                a30 = _mm512_fmadd_ps(s3, w0, a30);
                a31 = _mm512_fmadd_ps(s3, w1, a31);
            }

            _mm512_storeu_ps(p_o0, a00);
            _mm512_storeu_ps(p_o0.add(PACKED_OC_TILE), a01);
            _mm512_storeu_ps(p_o1, a10);
            _mm512_storeu_ps(p_o1.add(PACKED_OC_TILE), a11);
            _mm512_storeu_ps(p_o2, a20);
            _mm512_storeu_ps(p_o2.add(PACKED_OC_TILE), a21);
            _mm512_storeu_ps(p_o3, a30);
            _mm512_storeu_ps(p_o3.add(PACKED_OC_TILE), a31);
        }
    }
}

/// # Safety
/// Caller must ensure `avx512f` is available and that `out_base`, `p.x_base`, and `p.w_panel`
/// satisfy all frame and `[c_in, 16]` panel bounds for `4 * p.q_count` frames.
#[target_feature(enable = "avx512f")]
pub(super) unsafe fn sweep_quads_16_packed_avx512(out_base: &mut [f32], p: &PackedQuadSweep<'_>) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{_mm512_fmadd_ps, _mm512_loadu_ps, _mm512_set1_ps, _mm512_storeu_ps};
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{_mm512_fmadd_ps, _mm512_loadu_ps, _mm512_set1_ps, _mm512_storeu_ps};

    let p_out_root = out_base.as_mut_ptr();
    let p_x_root = p.x_base.as_ptr();
    let p_w_root = p.w_panel.as_ptr();
    let out_stride = p.out_frame_stride;
    let in_stride = p.in_frame_stride;
    let c_in = p.c_in;

    let mut q = 0usize;
    while q + 2 <= p.q_count {
        let f0 = 4 * q;
        // SAFETY: Caller verified all `4 * q_count` frames and `c_in * 16` weights are in-bounds.
        unsafe {
            let p_o0 = p_out_root.add(f0 * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_o2 = p_o1.add(out_stride);
            let p_o3 = p_o2.add(out_stride);
            let p_o4 = p_o3.add(out_stride);
            let p_o5 = p_o4.add(out_stride);
            let p_o6 = p_o5.add(out_stride);
            let p_o7 = p_o6.add(out_stride);

            let p_x0 = p_x_root.add(f0 * in_stride);
            let p_x1 = p_x0.add(in_stride);
            let p_x2 = p_x1.add(in_stride);
            let p_x3 = p_x2.add(in_stride);
            let p_x4 = p_x3.add(in_stride);
            let p_x5 = p_x4.add(in_stride);
            let p_x6 = p_x5.add(in_stride);
            let p_x7 = p_x6.add(in_stride);

            let mut a0 = _mm512_loadu_ps(p_o0);
            let mut a1 = _mm512_loadu_ps(p_o1);
            let mut a2 = _mm512_loadu_ps(p_o2);
            let mut a3 = _mm512_loadu_ps(p_o3);
            let mut a4 = _mm512_loadu_ps(p_o4);
            let mut a5 = _mm512_loadu_ps(p_o5);
            let mut a6 = _mm512_loadu_ps(p_o6);
            let mut a7 = _mm512_loadu_ps(p_o7);

            let mut w_ptr = p_w_root;
            for ic in 0..c_in {
                let w = _mm512_loadu_ps(w_ptr);
                w_ptr = w_ptr.add(PACKED_OC_TILE);
                a0 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x0.add(ic)), w, a0);
                a1 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x1.add(ic)), w, a1);
                a2 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x2.add(ic)), w, a2);
                a3 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x3.add(ic)), w, a3);
                a4 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x4.add(ic)), w, a4);
                a5 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x5.add(ic)), w, a5);
                a6 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x6.add(ic)), w, a6);
                a7 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x7.add(ic)), w, a7);
            }

            _mm512_storeu_ps(p_o0, a0);
            _mm512_storeu_ps(p_o1, a1);
            _mm512_storeu_ps(p_o2, a2);
            _mm512_storeu_ps(p_o3, a3);
            _mm512_storeu_ps(p_o4, a4);
            _mm512_storeu_ps(p_o5, a5);
            _mm512_storeu_ps(p_o6, a6);
            _mm512_storeu_ps(p_o7, a7);
        }
        q += 2;
    }

    if q < p.q_count {
        let f0 = 4 * q;
        // SAFETY: Trailing odd quad is within `4 * q_count` bounds.
        unsafe {
            let p_o0 = p_out_root.add(f0 * out_stride + p.out_oc_offset);
            let p_o1 = p_o0.add(out_stride);
            let p_o2 = p_o1.add(out_stride);
            let p_o3 = p_o2.add(out_stride);

            let p_x0 = p_x_root.add(f0 * in_stride);
            let p_x1 = p_x0.add(in_stride);
            let p_x2 = p_x1.add(in_stride);
            let p_x3 = p_x2.add(in_stride);

            let mut a0 = _mm512_loadu_ps(p_o0);
            let mut a1 = _mm512_loadu_ps(p_o1);
            let mut a2 = _mm512_loadu_ps(p_o2);
            let mut a3 = _mm512_loadu_ps(p_o3);

            let mut w_ptr = p_w_root;
            for ic in 0..c_in {
                let w = _mm512_loadu_ps(w_ptr);
                w_ptr = w_ptr.add(PACKED_OC_TILE);
                a0 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x0.add(ic)), w, a0);
                a1 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x1.add(ic)), w, a1);
                a2 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x2.add(ic)), w, a2);
                a3 = _mm512_fmadd_ps(_mm512_set1_ps(*p_x3.add(ic)), w, a3);
            }

            _mm512_storeu_ps(p_o0, a0);
            _mm512_storeu_ps(p_o1, a1);
            _mm512_storeu_ps(p_o2, a2);
            _mm512_storeu_ps(p_o3, a3);
        }
    }
}

/// # Safety
/// Caller must ensure `avx512f` is available and `dst16.len() >= 16`, `src.len() >= c_in`,
/// `w_panel.len() >= c_in * 16`.
#[target_feature(enable = "avx512f")]
pub(super) unsafe fn matmul_add_1x16_packed_avx512(
    dst16: &mut [f32],
    src: &[f32],
    w_panel: &[f32],
    c_in: usize,
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{_mm512_fmadd_ps, _mm512_loadu_ps, _mm512_set1_ps, _mm512_storeu_ps};
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{_mm512_fmadd_ps, _mm512_loadu_ps, _mm512_set1_ps, _mm512_storeu_ps};

    let p_d = dst16.as_mut_ptr();
    let p_x = src.as_ptr();
    let mut w_ptr = w_panel.as_ptr();
    // SAFETY: Caller verified `dst16.len() >= 16`, `src.len() >= c_in`, `w_panel.len() >= c_in * 16`.
    unsafe {
        let mut a0 = _mm512_loadu_ps(p_d);
        for ic in 0..c_in {
            let s = _mm512_set1_ps(*p_x.add(ic));
            a0 = _mm512_fmadd_ps(s, _mm512_loadu_ps(w_ptr), a0);
            w_ptr = w_ptr.add(PACKED_OC_TILE);
        }
        _mm512_storeu_ps(p_d, a0);
    }
}

/// # Safety
/// Caller must ensure `avx512f` is available on the current processor.
#[target_feature(enable = "avx512f")]
pub(super) unsafe fn dot_simd_avx512(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm512_add_ps, _mm512_fmadd_ps, _mm512_loadu_ps, _mm512_reduce_add_ps, _mm512_setzero_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm512_add_ps, _mm512_fmadd_ps, _mm512_loadu_ps, _mm512_reduce_add_ps, _mm512_setzero_ps,
    };

    let n = a.len().min(b.len());
    let pa = a.as_ptr();
    let pb = b.as_ptr();
    let mut i = 0usize;
    // SAFETY: Every pointer offset is bounded by `i + 64 <= n` or `i + 16 <= n`.
    let mut sum = unsafe {
        let mut acc0 = _mm512_setzero_ps();
        let mut acc1 = _mm512_setzero_ps();
        let mut acc2 = _mm512_setzero_ps();
        let mut acc3 = _mm512_setzero_ps();
        while i + TILE_OC_64 <= n {
            acc0 = _mm512_fmadd_ps(_mm512_loadu_ps(pa.add(i)), _mm512_loadu_ps(pb.add(i)), acc0);
            acc1 = _mm512_fmadd_ps(
                _mm512_loadu_ps(pa.add(i + PACKED_OC_TILE)),
                _mm512_loadu_ps(pb.add(i + PACKED_OC_TILE)),
                acc1,
            );
            acc2 = _mm512_fmadd_ps(
                _mm512_loadu_ps(pa.add(i + 2 * PACKED_OC_TILE)),
                _mm512_loadu_ps(pb.add(i + 2 * PACKED_OC_TILE)),
                acc2,
            );
            acc3 = _mm512_fmadd_ps(
                _mm512_loadu_ps(pa.add(i + 3 * PACKED_OC_TILE)),
                _mm512_loadu_ps(pb.add(i + 3 * PACKED_OC_TILE)),
                acc3,
            );
            i += TILE_OC_64;
        }
        let mut acc = _mm512_add_ps(_mm512_add_ps(acc0, acc1), _mm512_add_ps(acc2, acc3));
        while i + PACKED_OC_TILE <= n {
            acc = _mm512_fmadd_ps(_mm512_loadu_ps(pa.add(i)), _mm512_loadu_ps(pb.add(i)), acc);
            i += PACKED_OC_TILE;
        }
        _mm512_reduce_add_ps(acc)
    };
    while i < n {
        sum = a[i].mul_add(b[i], sum);
        i += 1;
    }
    sum
}

/// Applies `LeakyReLU(neg_slope)` in-place across `buf` using 16-wide masked `AVX-512F` multiplies.
///
/// # Safety
/// Caller must ensure `avx512f` is available on the current processor.
#[target_feature(enable = "avx512f")]
pub(super) unsafe fn apply_leaky_relu_avx512(buf: &mut [f32], neg_slope: f32) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_LT_OQ, _mm512_cmp_ps_mask, _mm512_loadu_ps, _mm512_mask_mul_ps, _mm512_set1_ps,
        _mm512_setzero_ps, _mm512_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_LT_OQ, _mm512_cmp_ps_mask, _mm512_loadu_ps, _mm512_mask_mul_ps, _mm512_set1_ps,
        _mm512_setzero_ps, _mm512_storeu_ps,
    };

    let zero = _mm512_setzero_ps();
    let slope = _mm512_set1_ps(neg_slope);
    let n = buf.len();
    let ptr = buf.as_mut_ptr();
    let mut i = 0usize;
    // SAFETY: Loop guard verifies `i + 16 <= n` before every unaligned 16-lane load/store.
    unsafe {
        while i + PACKED_OC_TILE <= n {
            let p = ptr.add(i);
            let v = _mm512_loadu_ps(p);
            let mask = _mm512_cmp_ps_mask::<_CMP_LT_OQ>(v, zero);
            _mm512_storeu_ps(p, _mm512_mask_mul_ps(v, mask, v, slope));
            i += PACKED_OC_TILE;
        }
    }
    for v in &mut buf[i..] {
        if *v < 0.0 {
            *v *= neg_slope;
        }
    }
}

/// Evaluates `dst[i] = LeakyReLU(src[i], neg_slope)` using 16-wide masked `AVX-512F` multiplies.
///
/// # Safety
/// Caller must ensure `avx512f` is available on the current processor.
#[target_feature(enable = "avx512f")]
pub(super) unsafe fn copy_leaky_relu_avx512(src: &[f32], dst: &mut [f32], neg_slope: f32) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_LT_OQ, _mm512_cmp_ps_mask, _mm512_loadu_ps, _mm512_mask_mul_ps, _mm512_set1_ps,
        _mm512_setzero_ps, _mm512_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_LT_OQ, _mm512_cmp_ps_mask, _mm512_loadu_ps, _mm512_mask_mul_ps, _mm512_set1_ps,
        _mm512_setzero_ps, _mm512_storeu_ps,
    };

    let zero = _mm512_setzero_ps();
    let slope = _mm512_set1_ps(neg_slope);
    let n = src.len().min(dst.len());
    let ps = src.as_ptr();
    let pd = dst.as_mut_ptr();
    let mut i = 0usize;
    // SAFETY: Loop guard verifies `i + 16 <= n` across both `src` and `dst`.
    unsafe {
        while i + PACKED_OC_TILE <= n {
            let v = _mm512_loadu_ps(ps.add(i));
            let mask = _mm512_cmp_ps_mask::<_CMP_LT_OQ>(v, zero);
            _mm512_storeu_ps(pd.add(i), _mm512_mask_mul_ps(v, mask, v, slope));
            i += PACKED_OC_TILE;
        }
    }
    for (&sv, dv) in src[i..n].iter().zip(&mut dst[i..n]) {
        *dv = if sv < 0.0 { sv * neg_slope } else { sv };
    }
}

/// Applies `LeakyReLU(neg_slope)` in-place across `buf` using 8-wide `AVX2` compare-and-blend.
///
/// # Safety
/// Caller must ensure `avx2` is available on the current processor.
#[target_feature(enable = "avx2")]
pub(super) unsafe fn apply_leaky_relu_avx2(buf: &mut [f32], neg_slope: f32) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_LT_OQ, _mm256_blendv_ps, _mm256_cmp_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_set1_ps, _mm256_setzero_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_LT_OQ, _mm256_blendv_ps, _mm256_cmp_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_set1_ps, _mm256_setzero_ps, _mm256_storeu_ps,
    };

    const AVX2_LANES: usize = 8;
    let zero = _mm256_setzero_ps();
    let slope = _mm256_set1_ps(neg_slope);
    let n = buf.len();
    let ptr = buf.as_mut_ptr();
    let mut i = 0usize;
    // SAFETY: Loop guard verifies `i + 8 <= n` before every unaligned 8-lane load/store.
    unsafe {
        while i + AVX2_LANES <= n {
            let p = ptr.add(i);
            let v = _mm256_loadu_ps(p);
            let mask = _mm256_cmp_ps::<_CMP_LT_OQ>(v, zero);
            _mm256_storeu_ps(p, _mm256_blendv_ps(v, _mm256_mul_ps(v, slope), mask));
            i += AVX2_LANES;
        }
    }
    for v in &mut buf[i..] {
        if *v < 0.0 {
            *v *= neg_slope;
        }
    }
}

/// Evaluates `dst[i] = LeakyReLU(src[i], neg_slope)` using 8-wide `AVX2` compare-and-blend.
///
/// # Safety
/// Caller must ensure `avx2` is available on the current processor.
#[target_feature(enable = "avx2")]
pub(super) unsafe fn copy_leaky_relu_avx2(src: &[f32], dst: &mut [f32], neg_slope: f32) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_LT_OQ, _mm256_blendv_ps, _mm256_cmp_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_set1_ps, _mm256_setzero_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_LT_OQ, _mm256_blendv_ps, _mm256_cmp_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_set1_ps, _mm256_setzero_ps, _mm256_storeu_ps,
    };

    const AVX2_LANES: usize = 8;
    let zero = _mm256_setzero_ps();
    let slope = _mm256_set1_ps(neg_slope);
    let n = src.len().min(dst.len());
    let ps = src.as_ptr();
    let pd = dst.as_mut_ptr();
    let mut i = 0usize;
    // SAFETY: Loop guard verifies `i + 8 <= n` across both `src` and `dst`.
    unsafe {
        while i + AVX2_LANES <= n {
            let v = _mm256_loadu_ps(ps.add(i));
            let mask = _mm256_cmp_ps::<_CMP_LT_OQ>(v, zero);
            _mm256_storeu_ps(
                pd.add(i),
                _mm256_blendv_ps(v, _mm256_mul_ps(v, slope), mask),
            );
            i += AVX2_LANES;
        }
    }
    for (&sv, dv) in src[i..n].iter().zip(&mut dst[i..n]) {
        *dv = if sv < 0.0 { sv * neg_slope } else { sv };
    }
}
