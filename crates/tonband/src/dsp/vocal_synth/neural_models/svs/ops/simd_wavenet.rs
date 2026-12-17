//! Hardware-vectorized branchless `WaveNet` gated activation (`sigmoid(g) * tanh(f)`) across
//! `AVX-512F` (16-wide), `AVX2+FMA` (8-wide), `AArch64 NEON` (4-wide), and portable `wide::f32x8`.
//!
//! Uses Cody-Waite range reduction with a degree-6 Horner `expf` polynomial (`< 1e-7` error),
//! explicit `NaN -> 0.0` scrubbing, and branchless linear blending for `|filt| < 1e-3`.

#[cfg(target_arch = "x86")]
use core::arch::x86::{__m256, __m512};
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::{__m256, __m512};

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
const AVX512_LANES: usize = 16;
const SIMD_LANES: usize = 8;
#[cfg(target_arch = "aarch64")]
const NEON_LANES: usize = 4;

const EXP_CLAMP_LIMIT: f32 = 80.0;
const EXP_LOG2_E: f32 = core::f32::consts::LOG2_E;
/// IEEE-754 integer rounding constant `1.5 * 2^23` (`0x4b40_0000`).
const EXP_ROUND_MAGIC: f32 = 12_582_912.0;
const EXP_LN2_HI: f32 = 0.693_145_75;
const EXP_LN2_LO: f32 = 1.428_606_8e-6;
const EXP_C2: f32 = 0.5;
const EXP_C3: f32 = 1.0 / 6.0;
const EXP_C4: f32 = 1.0 / 24.0;
const EXP_C5: f32 = 1.0 / 120.0;
const EXP_C6: f32 = 1.0 / 720.0;
const TANH_LINEAR_THRESHOLD: f32 = 1.0e-3;
const TANH_EXP_SCALE: f32 = -2.0;

/// Raw bits of `EXP_ROUND_MAGIC` minus the IEEE-754 `f32` exponent bias (`0x4b40_0000 - 127`),
/// converting `biased` directly into the biased exponent `(n + 127)` in a single integer subtract.
const EXP_MAGIC_MINUS_BIAS_U32: u32 = 0x4b3f_ff81;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
const EXP_MAGIC_MINUS_BIAS_I32: i32 = 0x4b3f_ff81;
const IEEE754_F32_MANTISSA_BITS_U32: u32 = 23;
#[cfg(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64"))]
const IEEE754_F32_MANTISSA_BITS_I32: i32 = 23;
const F32_ABS_MASK_U32: u32 = 0x7fff_ffff;
const F32_SIGN_MASK_U32: u32 = 0x8000_0000;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
const F32_ABS_MASK_I32: i32 = 0x7fff_ffff;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
const F32_SIGN_MASK_I32: i32 = i32::MIN;

/// Evaluates `act[t, c] = sigmoid(dil_out[t, c] + c_proj[t, c]) * tanh(dil_out[t, h + c] + c_proj[t, h + c])`
/// across `[t_len, hidden_dim]` using hardware-vectorized branchless Cody-Waite `expf`.
#[inline]
pub fn wavenet_gated_act_tc(
    dil_out: &[f32],
    c_proj: &[f32],
    act: &mut [f32],
    t_len: usize,
    hidden_dim: usize,
) {
    let Some(total_act) = t_len.checked_mul(hidden_dim) else {
        return;
    };
    let Some(total_pair) = total_act.checked_mul(2) else {
        return;
    };
    if hidden_dim == 0
        || dil_out.len() < total_pair
        || c_proj.len() < total_pair
        || act.len() < total_act
    {
        return;
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx512f") {
        // SAFETY: Runtime feature detection verified `avx512f`, and slice bounds were verified above.
        unsafe {
            wavenet_gated_act_tc_avx512(dil_out, c_proj, act, t_len, hidden_dim);
        }
        return;
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
        // SAFETY: Runtime feature detection verified `avx2` + `fma`, and slice bounds were verified.
        unsafe {
            wavenet_gated_act_tc_avx2(dil_out, c_proj, act, t_len, hidden_dim);
        }
        return;
    }

    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: Runtime feature detection verified `neon`, and slice bounds were verified above.
        unsafe {
            wavenet_gated_act_tc_neon(dil_out, c_proj, act, t_len, hidden_dim);
        }
        return;
    }

    wavenet_gated_act_tc_wide(dil_out, c_proj, act, t_len, hidden_dim);
}

#[inline(always)]
fn fast_exp_f32x8(x: wide::f32x8) -> wide::f32x8 {
    use wide::{f32x8, u32x8};

    let clean = x.simd_eq(x) & x;
    let xc = clean
        .max(f32x8::splat(-EXP_CLAMP_LIMIT))
        .min(f32x8::splat(EXP_CLAMP_LIMIT));
    let magic = f32x8::splat(EXP_ROUND_MAGIC);
    let biased = xc.mul_add(f32x8::splat(EXP_LOG2_E), magic);
    let n = biased - magic;
    let r = (-n).mul_add(
        f32x8::splat(EXP_LN2_LO),
        (-n).mul_add(f32x8::splat(EXP_LN2_HI), xc),
    );
    let one = f32x8::ONE;
    let mut p = r.mul_add(f32x8::splat(EXP_C6), f32x8::splat(EXP_C5));
    p = r.mul_add(p, f32x8::splat(EXP_C4));
    p = r.mul_add(p, f32x8::splat(EXP_C3));
    p = r.mul_add(p, f32x8::splat(EXP_C2));
    p = r.mul_add(p, one);
    p = r.mul_add(p, one);
    let exp_bits = (bytemuck::cast::<f32x8, u32x8>(biased)
        - u32x8::splat(EXP_MAGIC_MINUS_BIAS_U32))
        << IEEE754_F32_MANTISSA_BITS_U32;
    p * bytemuck::cast::<u32x8, f32x8>(exp_bits)
}

#[inline(always)]
fn eval_wavenet_gate_f32x8(gate: wide::f32x8, filt: wide::f32x8) -> wide::f32x8 {
    use wide::{f32x8, u32x8};

    let one = f32x8::ONE;
    let sig = one / (one + fast_exp_f32x8(-gate));
    let f_clean = filt.simd_eq(filt) & filt;
    let f_bits: u32x8 = bytemuck::cast(f_clean);
    let abs_f: f32x8 = bytemuck::cast(f_bits & u32x8::splat(F32_ABS_MASK_U32));
    let sign_bit = f_bits & u32x8::splat(F32_SIGN_MASK_U32);
    let em2 = fast_exp_f32x8(abs_f * f32x8::splat(TANH_EXP_SCALE));
    let th_mag = (one - em2) / (one + em2);
    let th_signed: f32x8 = bytemuck::cast(bytemuck::cast::<f32x8, u32x8>(th_mag) | sign_bit);
    let th = abs_f
        .simd_lt(f32x8::splat(TANH_LINEAR_THRESHOLD))
        .select(f_clean, th_signed);
    sig * th
}

#[inline(always)]
fn fast_exp_scalar<const USE_FMA: bool>(x: f32) -> f32 {
    let xc = if x.is_nan() {
        0.0
    } else {
        x.clamp(-EXP_CLAMP_LIMIT, EXP_CLAMP_LIMIT)
    };
    let biased = if USE_FMA {
        xc.mul_add(EXP_LOG2_E, EXP_ROUND_MAGIC)
    } else {
        xc * EXP_LOG2_E + EXP_ROUND_MAGIC
    };
    let n = biased - EXP_ROUND_MAGIC;
    let r = if USE_FMA {
        (-n).mul_add(EXP_LN2_LO, (-n).mul_add(EXP_LN2_HI, xc))
    } else {
        (xc - n * EXP_LN2_HI) - n * EXP_LN2_LO
    };
    let p = if USE_FMA {
        let p = r.mul_add(EXP_C6, EXP_C5);
        let p = r.mul_add(p, EXP_C4);
        let p = r.mul_add(p, EXP_C3);
        let p = r.mul_add(p, EXP_C2);
        let p = r.mul_add(p, 1.0);
        r.mul_add(p, 1.0)
    } else {
        let p = r * EXP_C6 + EXP_C5;
        let p = r * p + EXP_C4;
        let p = r * p + EXP_C3;
        let p = r * p + EXP_C2;
        let p = r * p + 1.0;
        r * p + 1.0
    };
    let pow2n = f32::from_bits(
        biased.to_bits().wrapping_sub(EXP_MAGIC_MINUS_BIAS_U32) << IEEE754_F32_MANTISSA_BITS_U32,
    );
    p * pow2n
}

#[inline(always)]
fn eval_wavenet_gate_scalar<const USE_FMA: bool>(gate: f32, filt: f32) -> f32 {
    let sig = 1.0 / (1.0 + fast_exp_scalar::<USE_FMA>(-gate));
    let f_clean = if filt.is_nan() { 0.0 } else { filt };
    let f_bits = f_clean.to_bits();
    let abs_f = f32::from_bits(f_bits & F32_ABS_MASK_U32);
    if abs_f < TANH_LINEAR_THRESHOLD {
        return sig * f_clean;
    }
    let em2 = fast_exp_scalar::<USE_FMA>(TANH_EXP_SCALE * abs_f);
    let th_mag = (1.0 - em2) / (1.0 + em2);
    let th_signed = f32::from_bits(th_mag.to_bits() | (f_bits & F32_SIGN_MASK_U32));
    sig * th_signed
}

#[inline(always)]
fn load_f32x8(slice: &[f32], offset: usize) -> wide::f32x8 {
    let mut arr = [0.0_f32; SIMD_LANES];
    arr.copy_from_slice(&slice[offset..offset + SIMD_LANES]);
    wide::f32x8::from_array(arr)
}

fn wavenet_gated_act_tc_wide(
    dil_out: &[f32],
    c_proj: &[f32],
    act: &mut [f32],
    t_len: usize,
    hidden_dim: usize,
) {
    let two_h = 2 * hidden_dim;
    for t in 0..t_len {
        let dr = &dil_out[t * two_h..(t + 1) * two_h];
        let cr = &c_proj[t * two_h..(t + 1) * two_h];
        let ar = &mut act[t * hidden_dim..(t + 1) * hidden_dim];
        let mut c = 0usize;
        while c + SIMD_LANES <= hidden_dim {
            let g = load_f32x8(dr, c) + load_f32x8(cr, c);
            let f = load_f32x8(dr, hidden_dim + c) + load_f32x8(cr, hidden_dim + c);
            ar[c..c + SIMD_LANES].copy_from_slice(&eval_wavenet_gate_f32x8(g, f).to_array());
            c += SIMD_LANES;
        }
        while c < hidden_dim {
            ar[c] = eval_wavenet_gate_scalar::<false>(
                dr[c] + cr[c],
                dr[hidden_dim + c] + cr[hidden_dim + c],
            );
            c += 1;
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
#[inline]
fn fast_exp_avx2(x: __m256) -> __m256 {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_ORD_Q, _mm256_and_ps, _mm256_castps_si256, _mm256_castsi256_ps, _mm256_cmp_ps,
        _mm256_fmadd_ps, _mm256_fnmadd_ps, _mm256_max_ps, _mm256_min_ps, _mm256_mul_ps,
        _mm256_set1_epi32, _mm256_set1_ps, _mm256_slli_epi32, _mm256_sub_epi32, _mm256_sub_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_ORD_Q, _mm256_and_ps, _mm256_castps_si256, _mm256_castsi256_ps, _mm256_cmp_ps,
        _mm256_fmadd_ps, _mm256_fnmadd_ps, _mm256_max_ps, _mm256_min_ps, _mm256_mul_ps,
        _mm256_set1_epi32, _mm256_set1_ps, _mm256_slli_epi32, _mm256_sub_epi32, _mm256_sub_ps,
    };

    let clean = _mm256_and_ps(x, _mm256_cmp_ps::<_CMP_ORD_Q>(x, x));
    let xc = _mm256_min_ps(
        _mm256_max_ps(clean, _mm256_set1_ps(-EXP_CLAMP_LIMIT)),
        _mm256_set1_ps(EXP_CLAMP_LIMIT),
    );
    let magic = _mm256_set1_ps(EXP_ROUND_MAGIC);
    let biased = _mm256_fmadd_ps(xc, _mm256_set1_ps(EXP_LOG2_E), magic);
    let n = _mm256_sub_ps(biased, magic);
    let r = _mm256_fnmadd_ps(
        n,
        _mm256_set1_ps(EXP_LN2_LO),
        _mm256_fnmadd_ps(n, _mm256_set1_ps(EXP_LN2_HI), xc),
    );
    let one = _mm256_set1_ps(1.0);
    let mut p = _mm256_fmadd_ps(r, _mm256_set1_ps(EXP_C6), _mm256_set1_ps(EXP_C5));
    p = _mm256_fmadd_ps(r, p, _mm256_set1_ps(EXP_C4));
    p = _mm256_fmadd_ps(r, p, _mm256_set1_ps(EXP_C3));
    p = _mm256_fmadd_ps(r, p, _mm256_set1_ps(EXP_C2));
    p = _mm256_fmadd_ps(r, p, one);
    p = _mm256_fmadd_ps(r, p, one);
    let exp_i = _mm256_sub_epi32(
        _mm256_castps_si256(biased),
        _mm256_set1_epi32(EXP_MAGIC_MINUS_BIAS_I32),
    );
    let pow2n = _mm256_castsi256_ps(_mm256_slli_epi32::<IEEE754_F32_MANTISSA_BITS_I32>(exp_i));
    _mm256_mul_ps(p, pow2n)
}

/// # Safety
/// Caller must verify `avx2` + `fma` support and slice lengths `>= t_len * 2 * hidden_dim` / `t_len * hidden_dim`.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
unsafe fn wavenet_gated_act_tc_avx2(
    dil_out: &[f32],
    c_proj: &[f32],
    act: &mut [f32],
    t_len: usize,
    hidden_dim: usize,
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_LT_OQ, _CMP_ORD_Q, _mm256_add_ps, _mm256_and_ps, _mm256_blendv_ps,
        _mm256_castsi256_ps, _mm256_cmp_ps, _mm256_div_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_or_ps, _mm256_set1_epi32, _mm256_set1_ps, _mm256_setzero_ps, _mm256_storeu_ps,
        _mm256_sub_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_LT_OQ, _CMP_ORD_Q, _mm256_add_ps, _mm256_and_ps, _mm256_blendv_ps,
        _mm256_castsi256_ps, _mm256_cmp_ps, _mm256_div_ps, _mm256_loadu_ps, _mm256_mul_ps,
        _mm256_or_ps, _mm256_set1_epi32, _mm256_set1_ps, _mm256_setzero_ps, _mm256_storeu_ps,
        _mm256_sub_ps,
    };

    let zero = _mm256_setzero_ps();
    let one = _mm256_set1_ps(1.0);
    let neg_two = _mm256_set1_ps(TANH_EXP_SCALE);
    let small_thresh = _mm256_set1_ps(TANH_LINEAR_THRESHOLD);
    let abs_mask = _mm256_castsi256_ps(_mm256_set1_epi32(F32_ABS_MASK_I32));
    let sign_mask = _mm256_castsi256_ps(_mm256_set1_epi32(F32_SIGN_MASK_I32));
    let two_h = 2 * hidden_dim;

    for t in 0..t_len {
        let dr = &dil_out[t * two_h..(t + 1) * two_h];
        let cr = &c_proj[t * two_h..(t + 1) * two_h];
        let ar = &mut act[t * hidden_dim..(t + 1) * hidden_dim];
        let p_d = dr.as_ptr();
        let p_c = cr.as_ptr();
        let p_a = ar.as_mut_ptr();
        let mut c = 0usize;
        while c + SIMD_LANES <= hidden_dim {
            // SAFETY: `c + 8 <= hidden_dim` and `hidden_dim + c + 8 <= 2 * hidden_dim`.
            let (gate, filt) = unsafe {
                let g = _mm256_add_ps(_mm256_loadu_ps(p_d.add(c)), _mm256_loadu_ps(p_c.add(c)));
                let f = _mm256_add_ps(
                    _mm256_loadu_ps(p_d.add(hidden_dim + c)),
                    _mm256_loadu_ps(p_c.add(hidden_dim + c)),
                );
                (g, f)
            };
            let sig = _mm256_div_ps(
                one,
                _mm256_add_ps(one, fast_exp_avx2(_mm256_sub_ps(zero, gate))),
            );
            let f_clean = _mm256_and_ps(filt, _mm256_cmp_ps::<_CMP_ORD_Q>(filt, filt));
            let abs_f = _mm256_and_ps(f_clean, abs_mask);
            let sign_bit = _mm256_and_ps(f_clean, sign_mask);
            let em2 = fast_exp_avx2(_mm256_mul_ps(abs_f, neg_two));
            let th_mag = _mm256_div_ps(_mm256_sub_ps(one, em2), _mm256_add_ps(one, em2));
            let th_signed = _mm256_or_ps(th_mag, sign_bit);
            let th = _mm256_blendv_ps(
                th_signed,
                f_clean,
                _mm256_cmp_ps::<_CMP_LT_OQ>(abs_f, small_thresh),
            );
            let out = _mm256_mul_ps(sig, th);
            // SAFETY: `c + 8 <= hidden_dim == ar.len()`.
            unsafe {
                _mm256_storeu_ps(p_a.add(c), out);
            }
            c += SIMD_LANES;
        }
        while c < hidden_dim {
            ar[c] = eval_wavenet_gate_scalar::<true>(
                dr[c] + cr[c],
                dr[hidden_dim + c] + cr[hidden_dim + c],
            );
            c += 1;
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx512f")]
#[inline]
fn fast_exp_avx512(x: __m512) -> __m512 {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_ORD_Q, _mm512_castps_si512, _mm512_castsi512_ps, _mm512_cmp_ps_mask, _mm512_fmadd_ps,
        _mm512_fnmadd_ps, _mm512_mask_blend_ps, _mm512_max_ps, _mm512_min_ps, _mm512_mul_ps,
        _mm512_set1_epi32, _mm512_set1_ps, _mm512_setzero_ps, _mm512_slli_epi32, _mm512_sub_epi32,
        _mm512_sub_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_ORD_Q, _mm512_castps_si512, _mm512_castsi512_ps, _mm512_cmp_ps_mask, _mm512_fmadd_ps,
        _mm512_fnmadd_ps, _mm512_mask_blend_ps, _mm512_max_ps, _mm512_min_ps, _mm512_mul_ps,
        _mm512_set1_epi32, _mm512_set1_ps, _mm512_setzero_ps, _mm512_slli_epi32, _mm512_sub_epi32,
        _mm512_sub_ps,
    };

    let ord = _mm512_cmp_ps_mask::<_CMP_ORD_Q>(x, x);
    let clean = _mm512_mask_blend_ps(ord, _mm512_setzero_ps(), x);
    let xc = _mm512_min_ps(
        _mm512_max_ps(clean, _mm512_set1_ps(-EXP_CLAMP_LIMIT)),
        _mm512_set1_ps(EXP_CLAMP_LIMIT),
    );
    let magic = _mm512_set1_ps(EXP_ROUND_MAGIC);
    let biased = _mm512_fmadd_ps(xc, _mm512_set1_ps(EXP_LOG2_E), magic);
    let n = _mm512_sub_ps(biased, magic);
    let r = _mm512_fnmadd_ps(
        n,
        _mm512_set1_ps(EXP_LN2_LO),
        _mm512_fnmadd_ps(n, _mm512_set1_ps(EXP_LN2_HI), xc),
    );
    let one = _mm512_set1_ps(1.0);
    let mut p = _mm512_fmadd_ps(r, _mm512_set1_ps(EXP_C6), _mm512_set1_ps(EXP_C5));
    p = _mm512_fmadd_ps(r, p, _mm512_set1_ps(EXP_C4));
    p = _mm512_fmadd_ps(r, p, _mm512_set1_ps(EXP_C3));
    p = _mm512_fmadd_ps(r, p, _mm512_set1_ps(EXP_C2));
    p = _mm512_fmadd_ps(r, p, one);
    p = _mm512_fmadd_ps(r, p, one);
    let exp_i = _mm512_sub_epi32(
        _mm512_castps_si512(biased),
        _mm512_set1_epi32(EXP_MAGIC_MINUS_BIAS_I32),
    );
    let pow2n = _mm512_castsi512_ps(_mm512_slli_epi32::<IEEE754_F32_MANTISSA_BITS_U32>(exp_i));
    _mm512_mul_ps(p, pow2n)
}

/// # Safety
/// Caller must verify `avx512f` support and slice lengths `>= t_len * 2 * hidden_dim` / `t_len * hidden_dim`.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx512f")]
unsafe fn wavenet_gated_act_tc_avx512(
    dil_out: &[f32],
    c_proj: &[f32],
    act: &mut [f32],
    t_len: usize,
    hidden_dim: usize,
) {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{
        _CMP_LT_OQ, _CMP_ORD_Q, _mm512_add_ps, _mm512_and_si512, _mm512_castps_si512,
        _mm512_castsi512_ps, _mm512_cmp_ps_mask, _mm512_div_ps, _mm512_loadu_ps,
        _mm512_mask_blend_ps, _mm512_mul_ps, _mm512_or_si512, _mm512_set1_epi32, _mm512_set1_ps,
        _mm512_setzero_ps, _mm512_storeu_ps, _mm512_sub_ps,
    };
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{
        _CMP_LT_OQ, _CMP_ORD_Q, _mm512_add_ps, _mm512_and_si512, _mm512_castps_si512,
        _mm512_castsi512_ps, _mm512_cmp_ps_mask, _mm512_div_ps, _mm512_loadu_ps,
        _mm512_mask_blend_ps, _mm512_mul_ps, _mm512_or_si512, _mm512_set1_epi32, _mm512_set1_ps,
        _mm512_setzero_ps, _mm512_storeu_ps, _mm512_sub_ps,
    };

    let zero = _mm512_setzero_ps();
    let one = _mm512_set1_ps(1.0);
    let neg_two = _mm512_set1_ps(TANH_EXP_SCALE);
    let small_thresh = _mm512_set1_ps(TANH_LINEAR_THRESHOLD);
    let abs_mask = _mm512_set1_epi32(F32_ABS_MASK_I32);
    let sign_mask = _mm512_set1_epi32(F32_SIGN_MASK_I32);
    let two_h = 2 * hidden_dim;

    for t in 0..t_len {
        let dr = &dil_out[t * two_h..(t + 1) * two_h];
        let cr = &c_proj[t * two_h..(t + 1) * two_h];
        let ar = &mut act[t * hidden_dim..(t + 1) * hidden_dim];
        let p_d = dr.as_ptr();
        let p_c = cr.as_ptr();
        let p_a = ar.as_mut_ptr();
        let mut c = 0usize;
        while c + AVX512_LANES <= hidden_dim {
            // SAFETY: `c + 16 <= hidden_dim` and `hidden_dim + c + 16 <= 2 * hidden_dim`.
            let (gate, filt) = unsafe {
                let g = _mm512_add_ps(_mm512_loadu_ps(p_d.add(c)), _mm512_loadu_ps(p_c.add(c)));
                let f = _mm512_add_ps(
                    _mm512_loadu_ps(p_d.add(hidden_dim + c)),
                    _mm512_loadu_ps(p_c.add(hidden_dim + c)),
                );
                (g, f)
            };
            let sig = _mm512_div_ps(
                one,
                _mm512_add_ps(one, fast_exp_avx512(_mm512_sub_ps(zero, gate))),
            );
            let f_ord = _mm512_cmp_ps_mask::<_CMP_ORD_Q>(filt, filt);
            let f_clean = _mm512_mask_blend_ps(f_ord, zero, filt);
            let f_bits = _mm512_castps_si512(f_clean);
            let abs_f = _mm512_castsi512_ps(_mm512_and_si512(f_bits, abs_mask));
            let sign_bit = _mm512_and_si512(f_bits, sign_mask);
            let em2 = fast_exp_avx512(_mm512_mul_ps(abs_f, neg_two));
            let th_mag = _mm512_div_ps(_mm512_sub_ps(one, em2), _mm512_add_ps(one, em2));
            let th_signed =
                _mm512_castsi512_ps(_mm512_or_si512(_mm512_castps_si512(th_mag), sign_bit));
            let is_small = _mm512_cmp_ps_mask::<_CMP_LT_OQ>(abs_f, small_thresh);
            let th = _mm512_mask_blend_ps(is_small, th_signed, f_clean);
            let out = _mm512_mul_ps(sig, th);
            // SAFETY: `c + 16 <= hidden_dim == ar.len()`.
            unsafe {
                _mm512_storeu_ps(p_a.add(c), out);
            }
            c += AVX512_LANES;
        }
        while c < hidden_dim {
            ar[c] = eval_wavenet_gate_scalar::<true>(
                dr[c] + cr[c],
                dr[hidden_dim + c] + cr[hidden_dim + c],
            );
            c += 1;
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
fn fast_exp_neon(x: core::arch::aarch64::float32x4_t) -> core::arch::aarch64::float32x4_t {
    use core::arch::aarch64::{
        vbslq_f32, vceqq_f32, vdupq_n_f32, vdupq_n_u32, vfmaq_f32, vfmsq_f32, vmaxq_f32, vminq_f32,
        vmulq_f32, vreinterpretq_f32_u32, vreinterpretq_u32_f32, vshlq_n_u32, vsubq_f32, vsubq_u32,
    };

    let clean = vbslq_f32(vceqq_f32(x, x), x, vdupq_n_f32(0.0));
    let xc = vminq_f32(
        vmaxq_f32(clean, vdupq_n_f32(-EXP_CLAMP_LIMIT)),
        vdupq_n_f32(EXP_CLAMP_LIMIT),
    );
    let magic = vdupq_n_f32(EXP_ROUND_MAGIC);
    let biased = vfmaq_f32(magic, xc, vdupq_n_f32(EXP_LOG2_E));
    let n = vsubq_f32(biased, magic);
    let r = vfmsq_f32(
        vfmsq_f32(xc, n, vdupq_n_f32(EXP_LN2_HI)),
        n,
        vdupq_n_f32(EXP_LN2_LO),
    );
    let one = vdupq_n_f32(1.0);
    let mut p = vfmaq_f32(vdupq_n_f32(EXP_C5), r, vdupq_n_f32(EXP_C6));
    p = vfmaq_f32(vdupq_n_f32(EXP_C4), r, p);
    p = vfmaq_f32(vdupq_n_f32(EXP_C3), r, p);
    p = vfmaq_f32(vdupq_n_f32(EXP_C2), r, p);
    p = vfmaq_f32(one, r, p);
    p = vfmaq_f32(one, r, p);
    let exp_u = vsubq_u32(
        vreinterpretq_u32_f32(biased),
        vdupq_n_u32(EXP_MAGIC_MINUS_BIAS_U32),
    );
    let pow2n = vreinterpretq_f32_u32(vshlq_n_u32::<IEEE754_F32_MANTISSA_BITS_I32>(exp_u));
    vmulq_f32(p, pow2n)
}

/// # Safety
/// Caller must verify `neon` support and slice lengths `>= t_len * 2 * hidden_dim` / `t_len * hidden_dim`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn wavenet_gated_act_tc_neon(
    dil_out: &[f32],
    c_proj: &[f32],
    act: &mut [f32],
    t_len: usize,
    hidden_dim: usize,
) {
    use core::arch::aarch64::{
        vabsq_f32, vaddq_f32, vbslq_f32, vceqq_f32, vcltq_f32, vdivq_f32, vdupq_n_f32, vdupq_n_u32,
        vld1q_f32, vmulq_f32, vnegq_f32, vst1q_f32, vsubq_f32,
    };

    let zero = vdupq_n_f32(0.0);
    let one = vdupq_n_f32(1.0);
    let neg_two = vdupq_n_f32(TANH_EXP_SCALE);
    let small_thresh = vdupq_n_f32(TANH_LINEAR_THRESHOLD);
    let sign_mask = vdupq_n_u32(F32_SIGN_MASK_U32);
    let two_h = 2 * hidden_dim;

    for t in 0..t_len {
        let dr = &dil_out[t * two_h..(t + 1) * two_h];
        let cr = &c_proj[t * two_h..(t + 1) * two_h];
        let ar = &mut act[t * hidden_dim..(t + 1) * hidden_dim];
        let p_d = dr.as_ptr();
        let p_c = cr.as_ptr();
        let p_a = ar.as_mut_ptr();
        let mut c = 0usize;
        while c + NEON_LANES <= hidden_dim {
            // SAFETY: `c + 4 <= hidden_dim` and `hidden_dim + c + 4 <= 2 * hidden_dim`.
            let (gate, filt) = unsafe {
                let g = vaddq_f32(vld1q_f32(p_d.add(c)), vld1q_f32(p_c.add(c)));
                let f = vaddq_f32(
                    vld1q_f32(p_d.add(hidden_dim + c)),
                    vld1q_f32(p_c.add(hidden_dim + c)),
                );
                (g, f)
            };
            let sig = vdivq_f32(one, vaddq_f32(one, fast_exp_neon(vnegq_f32(gate))));
            let f_clean = vbslq_f32(vceqq_f32(filt, filt), filt, zero);
            let abs_f = vabsq_f32(f_clean);
            let em2 = fast_exp_neon(vmulq_f32(abs_f, neg_two));
            let th_mag = vdivq_f32(vsubq_f32(one, em2), vaddq_f32(one, em2));
            let th_signed = vbslq_f32(sign_mask, f_clean, th_mag);
            let th = vbslq_f32(vcltq_f32(abs_f, small_thresh), f_clean, th_signed);
            let out = vmulq_f32(sig, th);
            // SAFETY: `c + 4 <= hidden_dim == ar.len()`.
            unsafe {
                vst1q_f32(p_a.add(c), out);
            }
            c += NEON_LANES;
        }
        while c < hidden_dim {
            ar[c] = eval_wavenet_gate_scalar::<true>(
                dr[c] + cr[c],
                dr[hidden_dim + c] + cr[hidden_dim + c],
            );
            c += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::{wavenet_gated_act_tc, wavenet_gated_act_tc_wide};

    #[test]
    fn wavenet_gated_act_matches_libm_within_micro_ulp_and_guards_nan() {
        for h_dim in [19usize, 192, 256] {
            let t_len = 7usize;
            let total2 = t_len * 2 * h_dim;
            let mut dil = vec![0.0_f32; total2];
            let mut cond = vec![0.0_f32; total2];
            for i in 0..total2 {
                dil[i] = ((i as f32) * 0.137 - 90.0).sin() * 14.0;
                cond[i] = ((i as f32) * 0.071 + 3.0).cos() * 12.0;
            }
            // Explicitly probe tiny `|filt| < 1e-3` lanes alongside normal/saturated lanes.
            for (k, &tiny) in [0.0_f32, -0.0, 1.0e-7, -4.5e-4, 9.99e-4, -1.0e-3, 1.001e-3]
                .iter()
                .enumerate()
            {
                dil[h_dim + k] = tiny;
                cond[h_dim + k] = 0.0;
            }
            let mut act_hw = vec![0.0_f32; t_len * h_dim];
            let mut act_wide = vec![0.0_f32; t_len * h_dim];
            wavenet_gated_act_tc(&dil, &cond, &mut act_hw, t_len, h_dim);
            wavenet_gated_act_tc_wide(&dil, &cond, &mut act_wide, t_len, h_dim);
            for t in 0..t_len {
                for c in 0..h_dim {
                    let g = dil[t * 2 * h_dim + c] + cond[t * 2 * h_dim + c];
                    let f = dil[t * 2 * h_dim + h_dim + c] + cond[t * 2 * h_dim + h_dim + c];
                    let ref_val =
                        (1.0 / (1.0 + libm::expf(-g.clamp(-40.0, 40.0)))) * libm::tanhf(f);
                    let err_hw = (act_hw[t * h_dim + c] - ref_val).abs();
                    let err_wide = (act_wide[t * h_dim + c] - ref_val).abs();
                    assert!(
                        err_hw < 1.0e-6 && err_wide < 1.0e-6,
                        "wavenet_gated_act mismatch at h={h_dim} ({t},{c}): hw={} wide={} ref={ref_val}",
                        act_hw[t * h_dim + c],
                        act_wide[t * h_dim + c],
                    );
                }
            }
        }

        // Verify NaN and +/-Inf inputs across full 16-lane AVX-512, 8-lane AVX2/wide, and scalar tail.
        let mut bad = [0.0_f32; 38];
        for (i, slot) in bad.iter_mut().enumerate() {
            *slot = match i % 5 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => f32::NEG_INFINITY,
                3 => 200.0,
                _ => -200.0,
            };
        }
        let mut bad_hw = [0.0_f32; 19];
        let mut bad_wide = [0.0_f32; 19];
        wavenet_gated_act_tc(&bad, &[0.0; 38], &mut bad_hw, 1, 19);
        wavenet_gated_act_tc_wide(&bad, &[0.0; 38], &mut bad_wide, 1, 19);
        assert!(bad_hw.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        assert!(bad_wide.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
    }
}
