//! Architecture-specific AVX2 and `AArch64` NEON SIMD buffer kernels.

#[cfg(any(
    all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")),
    target_arch = "aarch64"
))]
use super::{
    convert::{deinterleave_stereo_scalar, interleave_stereo_scalar},
    mix_accumulate_envelope_scalar, mix_accumulate_mono_to_stereo_envelope_scalar,
    mix_accumulate_mono_to_stereo_scalar, mix_accumulate_scalar,
    mix_accumulate_stereo_envelope_scalar, mix_accumulate_stereo_scalar, peak_abs_scalar,
    scale_scalar, scale_stereo_scalar,
};

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * Slices `dest` and `src` must be valid for reads/writes of `min(dest.len(), src.len())` floats.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn mix_accumulate_avx2(dest: &mut [f32], src: &[f32], gain: f32) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm256_add_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm256_add_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_storeu_ps,
    };

    let len = dest.len().min(src.len());
    let chunks = len / 8;
    // SAFETY: `c` ranges over `0..chunks`. Each iteration processes 8 floats from `c * 8` to `c * 8 + 7`.
    // Since `chunks = len / 8`, `chunks * 8 <= len`, so `dp.add(i)` and `sp.add(i)` are strictly
    // within the bounds of `dest` and `src`. `_mm256_loadu_ps` and `_mm256_storeu_ps` allow unaligned access.
    // Rust borrow rules guarantee `dest` and `src` do not alias.
    unsafe {
        let gain_vec = _mm256_set1_ps(gain);
        let dp = dest.as_mut_ptr();
        let sp = src.as_ptr();
        for c in 0..chunks {
            let i = c * 8;
            let d = _mm256_loadu_ps(dp.add(i));
            let s = _mm256_loadu_ps(sp.add(i));
            let res = _mm256_add_ps(d, _mm256_mul_ps(s, gain_vec));
            _mm256_storeu_ps(dp.add(i), res);
        }
    }
    let done = chunks * 8;
    mix_accumulate_scalar(&mut dest[done..len], &src[done..len], gain);
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * `buf` must be valid for reading and writing `buf.len()` floats.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn scale_avx2(buf: &mut [f32], gain: f32) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{_mm256_loadu_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_storeu_ps};
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{_mm256_loadu_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_storeu_ps};

    let len = buf.len();
    let chunks = len / 8;
    // SAFETY: `c` ranges over `0..chunks` with step size 8. `chunks * 8 <= len`, ensuring every
    // unaligned load/store via `_mm256_loadu_ps` / `_mm256_storeu_ps` is strictly within `buf` bounds.
    unsafe {
        let gain_vec = _mm256_set1_ps(gain);
        let p = buf.as_mut_ptr();
        for c in 0..chunks {
            let i = c * 8;
            let res = _mm256_mul_ps(_mm256_loadu_ps(p.add(i)), gain_vec);
            _mm256_storeu_ps(p.add(i), res);
        }
    }
    let done = chunks * 8;
    scale_scalar(&mut buf[done..], gain);
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * `buf` must be valid for reading `buf.len()` floats.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn peak_abs_avx2(buf: &[f32]) -> f32 {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_UNORD_Q, _mm256_andnot_ps, _mm256_cmp_ps, _mm256_loadu_ps, _mm256_max_ps,
        _mm256_set1_ps, _mm256_setzero_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_UNORD_Q, _mm256_andnot_ps, _mm256_cmp_ps, _mm256_loadu_ps, _mm256_max_ps,
        _mm256_set1_ps, _mm256_setzero_ps, _mm256_storeu_ps,
    };

    let len = buf.len();
    let chunks = len / 8;
    let mut lanes = [0.0f32; 8];
    // SAFETY: `c` ranges over `0..chunks`. `p.add(c * 8)` is strictly within `buf` for 8 elements.
    // The final `_mm256_storeu_ps` writes exactly 8 floats into `lanes.as_mut_ptr()` which has capacity 8.
    unsafe {
        let sign_mask = _mm256_set1_ps(-0.0f32);
        let mut acc = _mm256_setzero_ps();
        let p = buf.as_ptr();
        for c in 0..chunks {
            let v = _mm256_loadu_ps(p.add(c * 8));
            let abs = _mm256_andnot_ps(sign_mask, v);
            let nan_mask = _mm256_cmp_ps::<_CMP_UNORD_Q>(abs, abs);
            let abs = _mm256_andnot_ps(nan_mask, abs);
            acc = _mm256_max_ps(acc, abs);
        }
        _mm256_storeu_ps(lanes.as_mut_ptr(), acc);
    }
    let done = chunks * 8;
    let peak = peak_abs_scalar(&lanes);
    let rem = peak_abs_scalar(&buf[done..]);
    if rem > peak { rem } else { peak }
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * Slices `dest` and `src` must be valid for reads/writes of `min(dest.len(), src.len())` floats.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn mix_accumulate_stereo_avx2(dest: &mut [f32], src: &[f32], gain_l: f32, gain_r: f32) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm256_add_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_setr_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm256_add_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_setr_ps, _mm256_storeu_ps,
    };

    let len = (dest.len() / 2).min(src.len() / 2) * 2;
    let chunks = len / 8;
    // SAFETY: `c` ranges over `0..chunks`. `chunks * 8 <= len`, guaranteeing `dp.add(i)` and `sp.add(i)`
    // are within bounds of both stereo buffers. `gain_vec` has 8 interleaved L/R gain coefficients.
    unsafe {
        let gain_vec = _mm256_setr_ps(
            gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
        );
        let dp = dest.as_mut_ptr();
        let sp = src.as_ptr();
        for c in 0..chunks {
            let i = c * 8;
            let d = _mm256_loadu_ps(dp.add(i));
            let s = _mm256_loadu_ps(sp.add(i));
            let res = _mm256_add_ps(d, _mm256_mul_ps(s, gain_vec));
            _mm256_storeu_ps(dp.add(i), res);
        }
    }
    let done = chunks * 8;
    mix_accumulate_stereo_scalar(&mut dest[done..len], &src[done..len], gain_l, gain_r);
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * `buf` must be valid for reading and writing `buf.len()` floats.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn scale_stereo_avx2(buf: &mut [f32], gain_l: f32, gain_r: f32) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{_mm256_loadu_ps, _mm256_mul_ps, _mm256_setr_ps, _mm256_storeu_ps};
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{_mm256_loadu_ps, _mm256_mul_ps, _mm256_setr_ps, _mm256_storeu_ps};

    let len = (buf.len() / 2) * 2;
    let chunks = len / 8;
    // SAFETY: `c` ranges over `0..chunks`. `chunks * 8 <= len`, ensuring unaligned access to `p.add(i)`
    // remains strictly within `buf`. Interleaved L/R gains match stereo float pair layout.
    unsafe {
        let gain_vec = _mm256_setr_ps(
            gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
        );
        let p = buf.as_mut_ptr();
        for c in 0..chunks {
            let i = c * 8;
            let res = _mm256_mul_ps(_mm256_loadu_ps(p.add(i)), gain_vec);
            _mm256_storeu_ps(p.add(i), res);
        }
    }
    let done = chunks * 8;
    scale_stereo_scalar(&mut buf[done..len], gain_l, gain_r);
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * `dest` must have at least `frames * 2` elements; `src_mono` must have at least `frames` elements.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn mix_accumulate_mono_to_stereo_avx2(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm_loadu_ps, _mm_unpackhi_ps, _mm_unpacklo_ps, _mm256_add_ps, _mm256_castps128_ps256,
        _mm256_insertf128_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_setr_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm_loadu_ps, _mm_unpackhi_ps, _mm_unpacklo_ps, _mm256_add_ps, _mm256_castps128_ps256,
        _mm256_insertf128_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_setr_ps, _mm256_storeu_ps,
    };

    let frames = (dest.len() / 2).min(src_mono.len());
    let chunks = frames / 4;
    // SAFETY: `c` ranges over `0..chunks`. In each chunk, 4 mono floats are loaded from `sp.add(c * 4)`
    // (`c * 4 + 3 < frames <= src_mono.len()`) and duplicated to 8 stereo floats written to `dp.add(c * 8)`
    // (`c * 8 + 7 < frames * 2 <= dest.len()`), preserving strict in-bounds memory safety.
    unsafe {
        let gain_vec = _mm256_setr_ps(
            gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
        );
        let dp = dest.as_mut_ptr();
        let sp = src_mono.as_ptr();
        for c in 0..chunks {
            let src_quad = _mm_loadu_ps(sp.add(c * 4));
            let lo = _mm_unpacklo_ps(src_quad, src_quad);
            let hi = _mm_unpackhi_ps(src_quad, src_quad);
            let duplicated = _mm256_insertf128_ps(_mm256_castps128_ps256(lo), hi, 1);
            let d_idx = c * 8;
            let d = _mm256_loadu_ps(dp.add(d_idx));
            let res = _mm256_add_ps(d, _mm256_mul_ps(duplicated, gain_vec));
            _mm256_storeu_ps(dp.add(d_idx), res);
        }
    }
    let done_frames = chunks * 4;
    mix_accumulate_mono_to_stereo_scalar(
        &mut dest[done_frames * 2..frames * 2],
        &src_mono[done_frames..frames],
        gain_l,
        gain_r,
    );
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * Slices `dest`, `src`, and `env` must be valid for reads/writes of `min(dest.len(), min(src.len(), env.len()))` floats.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn mix_accumulate_envelope_avx2(dest: &mut [f32], src: &[f32], gain: f32, env: &[f32]) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm256_add_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm256_add_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_set1_ps, _mm256_storeu_ps,
    };

    let len = dest.len().min(src.len()).min(env.len());
    let chunks = len / 8;
    // SAFETY: `c` ranges over `0..chunks`. `chunks * 8 <= len`, ensuring `dp.add(i)`, `sp.add(i)`,
    // and `ep.add(i)` are strictly within bounds of `dest`, `src`, and `env`.
    unsafe {
        let gain_vec = _mm256_set1_ps(gain);
        let dp = dest.as_mut_ptr();
        let sp = src.as_ptr();
        let ep = env.as_ptr();
        for c in 0..chunks {
            let i = c * 8;
            let d = _mm256_loadu_ps(dp.add(i));
            let s = _mm256_loadu_ps(sp.add(i));
            let e = _mm256_loadu_ps(ep.add(i));
            let effective_gain = _mm256_mul_ps(e, gain_vec);
            let res = _mm256_add_ps(d, _mm256_mul_ps(s, effective_gain));
            _mm256_storeu_ps(dp.add(i), res);
        }
    }
    let done = chunks * 8;
    mix_accumulate_envelope_scalar(&mut dest[done..len], &src[done..len], gain, &env[done..len]);
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * `dest` and `src` must have at least `frames * 2` elements; `env` must have at least `frames` elements.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn mix_accumulate_stereo_envelope_avx2(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm_loadu_ps, _mm_unpackhi_ps, _mm_unpacklo_ps, _mm256_add_ps, _mm256_castps128_ps256,
        _mm256_insertf128_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_setr_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm_loadu_ps, _mm_unpackhi_ps, _mm_unpacklo_ps, _mm256_add_ps, _mm256_castps128_ps256,
        _mm256_insertf128_ps, _mm256_loadu_ps, _mm256_mul_ps, _mm256_setr_ps, _mm256_storeu_ps,
    };

    let frames = (dest.len() / 2).min(src.len() / 2).min(env.len());
    let chunks = frames / 4;
    // SAFETY: `c` ranges over `0..chunks`. `c * 4 + 3 < frames <= env.len()` and
    // `c * 8 + 7 < frames * 2 <= min(dest.len(), src.len())`, preserving memory bounds.
    unsafe {
        let gain_vec = _mm256_setr_ps(
            gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
        );
        let dp = dest.as_mut_ptr();
        let sp = src.as_ptr();
        let ep = env.as_ptr();
        for c in 0..chunks {
            let env_quad = _mm_loadu_ps(ep.add(c * 4));
            let lo = _mm_unpacklo_ps(env_quad, env_quad);
            let hi = _mm_unpackhi_ps(env_quad, env_quad);
            let env_dup = _mm256_insertf128_ps(_mm256_castps128_ps256(lo), hi, 1);
            let effective_gain = _mm256_mul_ps(env_dup, gain_vec);

            let d_idx = c * 8;
            let d = _mm256_loadu_ps(dp.add(d_idx));
            let s = _mm256_loadu_ps(sp.add(d_idx));
            let res = _mm256_add_ps(d, _mm256_mul_ps(s, effective_gain));
            _mm256_storeu_ps(dp.add(d_idx), res);
        }
    }
    let done_frames = chunks * 4;
    mix_accumulate_stereo_envelope_scalar(
        &mut dest[done_frames * 2..frames * 2],
        &src[done_frames * 2..frames * 2],
        gain_l,
        gain_r,
        &env[done_frames..frames],
    );
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * `dest` must have at least `frames * 2` elements; `src_mono` and `env` must have at least `frames` elements.
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn mix_accumulate_mono_to_stereo_envelope_avx2(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm_loadu_ps, _mm_mul_ps, _mm_unpackhi_ps, _mm_unpacklo_ps, _mm256_add_ps,
        _mm256_castps128_ps256, _mm256_insertf128_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_setr_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm_loadu_ps, _mm_mul_ps, _mm_unpackhi_ps, _mm_unpacklo_ps, _mm256_add_ps,
        _mm256_castps128_ps256, _mm256_insertf128_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_setr_ps, _mm256_storeu_ps,
    };

    let frames = (dest.len() / 2).min(src_mono.len()).min(env.len());
    let chunks = frames / 4;
    // SAFETY: `c` ranges over `0..chunks`. In each chunk, 4 mono floats from `src_mono` and `env`
    // are loaded and duplicated to 8 stereo floats written to `dest`, with strictly checked bounds.
    unsafe {
        let gain_vec = _mm256_setr_ps(
            gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
        );
        let dp = dest.as_mut_ptr();
        let sp = src_mono.as_ptr();
        let ep = env.as_ptr();
        for c in 0..chunks {
            let src_quad = _mm_loadu_ps(sp.add(c * 4));
            let env_quad = _mm_loadu_ps(ep.add(c * 4));
            let scaled_quad = _mm_mul_ps(src_quad, env_quad);
            let lo = _mm_unpacklo_ps(scaled_quad, scaled_quad);
            let hi = _mm_unpackhi_ps(scaled_quad, scaled_quad);
            let duplicated = _mm256_insertf128_ps(_mm256_castps128_ps256(lo), hi, 1);
            let d_idx = c * 8;
            let d = _mm256_loadu_ps(dp.add(d_idx));
            let res = _mm256_add_ps(d, _mm256_mul_ps(duplicated, gain_vec));
            _mm256_storeu_ps(dp.add(d_idx), res);
        }
    }
    let done_frames = chunks * 4;
    mix_accumulate_mono_to_stereo_envelope_scalar(
        &mut dest[done_frames * 2..frames * 2],
        &src_mono[done_frames..frames],
        gain_l,
        gain_r,
        &env[done_frames..frames],
    );
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * `left`, `right`, and `out` must be valid slices (`frames = min(left.len(), right.len(), out.len() / 2)`).
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn interleave_stereo_avx2(left: &[f32], right: &[f32], out: &mut [f32]) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm256_loadu_ps, _mm256_permute2f128_ps, _mm256_storeu_ps, _mm256_unpackhi_ps,
        _mm256_unpacklo_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm256_loadu_ps, _mm256_permute2f128_ps, _mm256_storeu_ps, _mm256_unpackhi_ps,
        _mm256_unpacklo_ps,
    };

    const PERM_LO_LANES: i32 = 0x20;
    const PERM_HI_LANES: i32 = 0x31;

    let frames = left.len().min(right.len()).min(out.len() / 2);
    let chunks = frames / 8;
    // SAFETY: `c` ranges over `0..chunks`, so `c * 8 + 7 < frames <= min(left.len(), right.len())`
    // and `c * 16 + 15 < frames * 2 <= out.len()`. All unaligned loads/stores stay strictly in bounds
    // and Rust borrow rules guarantee `out` does not alias `left` or `right`.
    unsafe {
        let lp = left.as_ptr();
        let rp = right.as_ptr();
        let op = out.as_mut_ptr();
        for c in 0..chunks {
            let lv = _mm256_loadu_ps(lp.add(c * 8));
            let rv = _mm256_loadu_ps(rp.add(c * 8));
            let lo = _mm256_unpacklo_ps(lv, rv);
            let hi = _mm256_unpackhi_ps(lv, rv);
            let out_lo = _mm256_permute2f128_ps::<PERM_LO_LANES>(lo, hi);
            let out_hi = _mm256_permute2f128_ps::<PERM_HI_LANES>(lo, hi);
            _mm256_storeu_ps(op.add(c * 16), out_lo);
            _mm256_storeu_ps(op.add(c * 16 + 8), out_hi);
        }
    }
    let done = chunks * 8;
    interleave_stereo_scalar(
        &left[done..frames],
        &right[done..frames],
        &mut out[done * 2..frames * 2],
    );
}

/// # Safety
///
/// * Target feature `"avx2"` must be enabled on the host CPU.
/// * `interleaved`, `left`, and `right` must be valid slices (`frames = min(interleaved.len() / 2, left.len(), right.len())`).
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
#[target_feature(enable = "avx2")]
pub unsafe fn deinterleave_stereo_avx2(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _mm256_loadu_ps, _mm256_permute2f128_ps, _mm256_shuffle_ps, _mm256_storeu_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _mm256_loadu_ps, _mm256_permute2f128_ps, _mm256_shuffle_ps, _mm256_storeu_ps,
    };

    const PERM_LO_LANES: i32 = 0x20;
    const PERM_HI_LANES: i32 = 0x31;
    const SHUFFLE_EVEN_LANES: i32 = 0x88;
    const SHUFFLE_ODD_LANES: i32 = 0xDD;

    let frames = (interleaved.len() / 2).min(left.len()).min(right.len());
    let chunks = frames / 8;
    // SAFETY: `c` ranges over `0..chunks`, so `c * 16 + 15 < frames * 2 <= interleaved.len()` and
    // `c * 8 + 7 < frames <= min(left.len(), right.len())`. All unaligned loads/stores stay in bounds
    // and Rust borrow rules guarantee `left` and `right` are disjoint from each other and `interleaved`.
    unsafe {
        let sp = interleaved.as_ptr();
        let lp = left.as_mut_ptr();
        let rp = right.as_mut_ptr();
        for c in 0..chunks {
            let v0 = _mm256_loadu_ps(sp.add(c * 16));
            let v1 = _mm256_loadu_ps(sp.add(c * 16 + 8));
            let p0 = _mm256_permute2f128_ps::<PERM_LO_LANES>(v0, v1);
            let p1 = _mm256_permute2f128_ps::<PERM_HI_LANES>(v0, v1);
            let lv = _mm256_shuffle_ps::<SHUFFLE_EVEN_LANES>(p0, p1);
            let rv = _mm256_shuffle_ps::<SHUFFLE_ODD_LANES>(p0, p1);
            _mm256_storeu_ps(lp.add(c * 8), lv);
            _mm256_storeu_ps(rp.add(c * 8), rv);
        }
    }
    let done = chunks * 8;
    deinterleave_stereo_scalar(
        &interleaved[done * 2..frames * 2],
        &mut left[done..frames],
        &mut right[done..frames],
    );
}

// ---------------------------------------------------------------------------
// Layer 3: aarch64 NEON kernels (mandatory ISA, no runtime detection).
// ---------------------------------------------------------------------------

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * Slices `dest` and `src` must be valid for reads/writes of `min(dest.len(), src.len())` floats.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn mix_accumulate_neon(dest: &mut [f32], src: &[f32], gain: f32) {
    use core::arch::aarch64::{vaddq_f32, vdupq_n_f32, vld1q_f32, vmulq_f32, vst1q_f32};

    let len = dest.len().min(src.len());
    let chunks = len / 4;
    // SAFETY: `c` ranges over `0..chunks`. `chunks * 4 <= len`, so `dp.add(i)` and `sp.add(i)`
    // are strictly within bounds of `dest` and `src`.
    unsafe {
        let gain_vec = vdupq_n_f32(gain);
        let dp = dest.as_mut_ptr();
        let sp = src.as_ptr();
        for c in 0..chunks {
            let i = c * 4;
            let d = vld1q_f32(dp.add(i));
            let s = vld1q_f32(sp.add(i));
            let res = vaddq_f32(d, vmulq_f32(s, gain_vec));
            vst1q_f32(dp.add(i), res);
        }
    }
    let done = chunks * 4;
    mix_accumulate_scalar(&mut dest[done..len], &src[done..len], gain);
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * `buf` must be valid for reading and writing `buf.len()` floats.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn scale_neon(buf: &mut [f32], gain: f32) {
    use core::arch::aarch64::{vdupq_n_f32, vld1q_f32, vmulq_f32, vst1q_f32};

    let len = buf.len();
    let chunks = len / 4;
    // SAFETY: `c` ranges over `0..chunks`. `chunks * 4 <= len`, so `p.add(i)` stays strictly in bounds.
    unsafe {
        let gain_vec = vdupq_n_f32(gain);
        let p = buf.as_mut_ptr();
        for c in 0..chunks {
            let i = c * 4;
            let res = vmulq_f32(vld1q_f32(p.add(i)), gain_vec);
            vst1q_f32(p.add(i), res);
        }
    }
    let done = chunks * 4;
    scale_scalar(&mut buf[done..], gain);
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * `buf` must be valid for reading `buf.len()` floats.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn peak_abs_neon(buf: &[f32]) -> f32 {
    use core::arch::aarch64::{
        vabsq_f32, vbslq_f32, vceqq_f32, vdupq_n_f32, vld1q_f32, vmaxq_f32, vmaxvq_f32,
    };

    let len = buf.len();
    let chunks = len / 4;
    // SAFETY: `c` ranges over `0..chunks`. `p.add(c * 4)` stays within `buf` bounds `0..len`.
    let simd_peak = unsafe {
        let zero = vdupq_n_f32(0.0);
        let mut acc = zero;
        let p = buf.as_ptr();
        for c in 0..chunks {
            let v = vld1q_f32(p.add(c * 4));
            let abs = vabsq_f32(v);
            let finite = vceqq_f32(v, v);
            let cleaned = vbslq_f32(finite, abs, zero);
            acc = vmaxq_f32(acc, cleaned);
        }
        vmaxvq_f32(acc)
    };
    let done = chunks * 4;
    let rem = peak_abs_scalar(&buf[done..]);
    if rem > simd_peak { rem } else { simd_peak }
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * Slices `dest` and `src` must be valid for reads/writes of `min(dest.len(), src.len())` floats.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn mix_accumulate_stereo_neon(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
) {
    use core::arch::aarch64::{vaddq_f32, vld1q_f32, vmulq_f32, vst1q_f32};

    let len = (dest.len() / 2).min(src.len() / 2) * 2;
    let chunks = len / 4;
    let gains = [gain_l, gain_r, gain_l, gain_r];
    // SAFETY: `c` ranges over `0..chunks`. `chunks * 4 <= len`, so `dp.add(i)` and `sp.add(i)` are in bounds.
    unsafe {
        let gain_vec = vld1q_f32(gains.as_ptr());
        let dp = dest.as_mut_ptr();
        let sp = src.as_ptr();
        for c in 0..chunks {
            let i = c * 4;
            let d = vld1q_f32(dp.add(i));
            let s = vld1q_f32(sp.add(i));
            let res = vaddq_f32(d, vmulq_f32(s, gain_vec));
            vst1q_f32(dp.add(i), res);
        }
    }
    let done = chunks * 4;
    mix_accumulate_stereo_scalar(&mut dest[done..len], &src[done..len], gain_l, gain_r);
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * `buf` must be valid for reading and writing `buf.len()` floats.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn scale_stereo_neon(buf: &mut [f32], gain_l: f32, gain_r: f32) {
    use core::arch::aarch64::{vld1q_f32, vmulq_f32, vst1q_f32};

    let len = (buf.len() / 2) * 2;
    let chunks = len / 4;
    let gains = [gain_l, gain_r, gain_l, gain_r];
    // SAFETY: `c` ranges over `0..chunks`. `chunks * 4 <= len`, so `p.add(i)` stays within `buf` bounds.
    unsafe {
        let gain_vec = vld1q_f32(gains.as_ptr());
        let p = buf.as_mut_ptr();
        for c in 0..chunks {
            let i = c * 4;
            let res = vmulq_f32(vld1q_f32(p.add(i)), gain_vec);
            vst1q_f32(p.add(i), res);
        }
    }
    let done = chunks * 4;
    scale_stereo_scalar(&mut buf[done..len], gain_l, gain_r);
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * `dest` must have at least `frames * 2` elements; `src_mono` must have at least `frames` elements.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn mix_accumulate_mono_to_stereo_neon(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
) {
    use core::arch::aarch64::{vaddq_f32, vld1q_f32, vmulq_f32, vst1q_f32};

    let frames = (dest.len() / 2).min(src_mono.len());
    let chunks = frames / 2;
    let gains = [gain_l, gain_r, gain_l, gain_r];
    // SAFETY: `c` ranges over `0..chunks`, accessing 2 elements of `src_mono` and 4 elements of `dest`, strictly bounded by `frames`.
    unsafe {
        let gain_vec = vld1q_f32(gains.as_ptr());
        let dp = dest.as_mut_ptr();
        let sp = src_mono.as_ptr();
        for c in 0..chunks {
            let s0 = *sp.add(c * 2);
            let s1 = *sp.add(c * 2 + 1);
            let s_arr = [s0, s0, s1, s1];
            let s_vec = vld1q_f32(s_arr.as_ptr());
            let d_idx = c * 4;
            let d = vld1q_f32(dp.add(d_idx));
            let res = vaddq_f32(d, vmulq_f32(s_vec, gain_vec));
            vst1q_f32(dp.add(d_idx), res);
        }
    }
    let done_frames = chunks * 2;
    mix_accumulate_mono_to_stereo_scalar(
        &mut dest[done_frames * 2..frames * 2],
        &src_mono[done_frames..frames],
        gain_l,
        gain_r,
    );
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * Slices `dest`, `src`, and `env` must be valid for reads/writes of `min(dest.len(), min(src.len(), env.len()))` floats.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn mix_accumulate_envelope_neon(
    dest: &mut [f32],
    src: &[f32],
    gain: f32,
    env: &[f32],
) {
    use core::arch::aarch64::{vaddq_f32, vdupq_n_f32, vld1q_f32, vmulq_f32, vst1q_f32};

    let len = dest.len().min(src.len()).min(env.len());
    let chunks = len / 4;
    // SAFETY: `c` ranges over `0..chunks`. `chunks * 4 <= len`, so pointers stay in bounds.
    unsafe {
        let gain_vec = vdupq_n_f32(gain);
        let dp = dest.as_mut_ptr();
        let sp = src.as_ptr();
        let ep = env.as_ptr();
        for c in 0..chunks {
            let i = c * 4;
            let d = vld1q_f32(dp.add(i));
            let s = vld1q_f32(sp.add(i));
            let e = vld1q_f32(ep.add(i));
            let effective_gain = vmulq_f32(e, gain_vec);
            let res = vaddq_f32(d, vmulq_f32(s, effective_gain));
            vst1q_f32(dp.add(i), res);
        }
    }
    let done = chunks * 4;
    mix_accumulate_envelope_scalar(&mut dest[done..len], &src[done..len], gain, &env[done..len]);
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * `dest` and `src` must have at least `frames * 2` elements; `env` must have at least `frames` elements.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn mix_accumulate_stereo_envelope_neon(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    use core::arch::aarch64::{vaddq_f32, vld1q_f32, vmulq_f32, vst1q_f32};

    let frames = (dest.len() / 2).min(src.len() / 2).min(env.len());
    let chunks = frames / 2;
    let gains = [gain_l, gain_r, gain_l, gain_r];
    // SAFETY: `c` ranges over `0..chunks`. Each chunk accesses 2 env elements and 4 stereo elements.
    unsafe {
        let gain_vec = vld1q_f32(gains.as_ptr());
        let dp = dest.as_mut_ptr();
        let sp = src.as_ptr();
        let ep = env.as_ptr();
        for c in 0..chunks {
            let e0 = *ep.add(c * 2);
            let e1 = *ep.add(c * 2 + 1);
            let e_arr = [e0, e0, e1, e1];
            let e_vec = vld1q_f32(e_arr.as_ptr());
            let effective_gain = vmulq_f32(e_vec, gain_vec);

            let d_idx = c * 4;
            let d = vld1q_f32(dp.add(d_idx));
            let s = vld1q_f32(sp.add(d_idx));
            let res = vaddq_f32(d, vmulq_f32(s, effective_gain));
            vst1q_f32(dp.add(d_idx), res);
        }
    }
    let done_frames = chunks * 2;
    mix_accumulate_stereo_envelope_scalar(
        &mut dest[done_frames * 2..frames * 2],
        &src[done_frames * 2..frames * 2],
        gain_l,
        gain_r,
        &env[done_frames..frames],
    );
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * `dest` must have at least `frames * 2` elements; `src_mono` and `env` must have at least `frames` elements.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn mix_accumulate_mono_to_stereo_envelope_neon(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    use core::arch::aarch64::{vaddq_f32, vld1q_f32, vmulq_f32, vst1q_f32};

    let frames = (dest.len() / 2).min(src_mono.len()).min(env.len());
    let chunks = frames / 2;
    let gains = [gain_l, gain_r, gain_l, gain_r];
    // SAFETY: `c` ranges over `0..chunks`. In-bounds access for 2 src/env floats and 4 dest floats.
    unsafe {
        let gain_vec = vld1q_f32(gains.as_ptr());
        let dp = dest.as_mut_ptr();
        let sp = src_mono.as_ptr();
        let ep = env.as_ptr();
        for c in 0..chunks {
            let s0 = *sp.add(c * 2) * *ep.add(c * 2);
            let s1 = *sp.add(c * 2 + 1) * *ep.add(c * 2 + 1);
            let s_arr = [s0, s0, s1, s1];
            let s_vec = vld1q_f32(s_arr.as_ptr());
            let d_idx = c * 4;
            let d = vld1q_f32(dp.add(d_idx));
            let res = vaddq_f32(d, vmulq_f32(s_vec, gain_vec));
            vst1q_f32(dp.add(d_idx), res);
        }
    }
    let done_frames = chunks * 2;
    mix_accumulate_mono_to_stereo_envelope_scalar(
        &mut dest[done_frames * 2..frames * 2],
        &src_mono[done_frames..frames],
        gain_l,
        gain_r,
        &env[done_frames..frames],
    );
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * `left`, `right`, and `out` must be valid slices (`frames = min(left.len(), right.len(), out.len() / 2)`).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn interleave_stereo_neon(left: &[f32], right: &[f32], out: &mut [f32]) {
    use core::arch::aarch64::{float32x4x2_t, vld1q_f32, vst2q_f32};

    let frames = left.len().min(right.len()).min(out.len() / 2);
    let chunks = frames / 4;
    // SAFETY: `c` ranges over `0..chunks`, so `c * 4 + 3 < frames` and `c * 8 + 7 < frames * 2 <= out.len()`.
    unsafe {
        let lp = left.as_ptr();
        let rp = right.as_ptr();
        let op = out.as_mut_ptr();
        for c in 0..chunks {
            let pair = float32x4x2_t(vld1q_f32(lp.add(c * 4)), vld1q_f32(rp.add(c * 4)));
            vst2q_f32(op.add(c * 8), pair);
        }
    }
    let done = chunks * 4;
    interleave_stereo_scalar(
        &left[done..frames],
        &right[done..frames],
        &mut out[done * 2..frames * 2],
    );
}

/// # Safety
///
/// * Target architecture must be `aarch64` with NEON support.
/// * `interleaved`, `left`, and `right` must be valid slices (`frames = min(interleaved.len() / 2, left.len(), right.len())`).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(crate) unsafe fn deinterleave_stereo_neon(
    interleaved: &[f32],
    left: &mut [f32],
    right: &mut [f32],
) {
    use core::arch::aarch64::{vld2q_f32, vst1q_f32};

    let frames = (interleaved.len() / 2).min(left.len()).min(right.len());
    let chunks = frames / 4;
    // SAFETY: `c` ranges over `0..chunks`, so `c * 8 + 7 < frames * 2 <= interleaved.len()` and `c * 4 + 3 < frames`.
    unsafe {
        let sp = interleaved.as_ptr();
        let lp = left.as_mut_ptr();
        let rp = right.as_mut_ptr();
        for c in 0..chunks {
            let pair = vld2q_f32(sp.add(c * 8));
            vst1q_f32(lp.add(c * 4), pair.0);
            vst1q_f32(rp.add(c * 4), pair.1);
        }
    }
    let done = chunks * 4;
    deinterleave_stereo_scalar(
        &interleaved[done * 2..frames * 2],
        &mut left[done..frames],
        &mut right[done..frames],
    );
}
