//! Runtime-dispatched native SIMD kernels for embarrassingly parallel buffer operations
//! used on the mix bus.
//!
//! # Layers
//!
//! Every public entry point is a **safe dispatcher** with an identical,
//! architecture-agnostic signature so call sites never need `#[cfg]`. Each
//! dispatcher selects, at runtime / compile time, the fastest available kernel:
//!
//! 1. **Scalar ground truth** (`*_scalar`) — always compiled. Used as the
//!    fallback on targets without a specialised kernel, as the remainder-tail
//!    handler for every vector kernel, and as the reference in tests.
//! 2. **x86 / x86_64 AVX2** (`*_avx2`) — `#[target_feature(enable = "avx2")]`
//!    kernels selected via `std::is_x86_feature_detected!("avx2")` at runtime.
//!    Gated on `feature = "std"` (the detection macro lives in `std`) and on the
//!    x86 architectures. The portable [`wide`] crate only lowers to the SSE2
//!    baseline on a generic x86_64 target, so a runtime-detected AVX2 kernel is
//!    the concrete win this module adds.
//! 3. **`aarch64` NEON** (`*_neon`) — NEON is a mandatory part of the AArch64
//!    ISA, so these are gated purely on `target_arch = "aarch64"` (no runtime
//!    detection, works in `no_std`).
//! 4. **Portable `wide`** (`*_wide`) — the existing `feature = "simd"` path,
//!    used on every other target (notably `wasm32`, which is excluded from the
//!    x86/aarch64 gates and therefore keeps its `simd128`/`wide` behaviour).
//!
//! # Scope
//!
//! Only the *embarrassingly parallel* buffer kernels live here
//! (`dest += src * gain`, `buf *= gain`, `max(|buf|)`). Per-sample IIR
//! recurrences (biquad banks, oscillator state) have a serial data dependency
//! across samples and are **not** vectorised here; doing so correctly requires a
//! different (block-parallel / state-space) formulation and is left as future
//! work.

/// `dest[i] += src[i] * gain` over the overlapping prefix of both slices.
///
/// Lengths may differ; the shorter length is used (extra elements of the longer
/// slice are left untouched).
#[inline]
pub fn mix_accumulate(dest: &mut [f32], src: &[f32], gain: f32) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by the runtime AVX2 detection above.
            unsafe { mix_accumulate_avx2(dest, src, gain) };
        } else {
            mix_accumulate_fallback(dest, src, gain);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of the AArch64 ISA, so
        // the `target_feature` requirement is always satisfied here.
        unsafe { mix_accumulate_neon(dest, src, gain) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        mix_accumulate_fallback(dest, src, gain);
    }
}

/// `buf[i] *= gain` over the whole slice.
#[inline]
pub fn scale(buf: &mut [f32], gain: f32) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by the runtime AVX2 detection above.
            unsafe { scale_avx2(buf, gain) };
        } else {
            scale_fallback(buf, gain);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of the AArch64 ISA.
        unsafe { scale_neon(buf, gain) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        scale_fallback(buf, gain);
    }
}

/// Returns `max(|buf[i]|)`, or `0.0` for an empty slice.
///
/// NaN inputs are ignored (matching the scalar reference: `abs > peak` is false
/// for NaN, so a NaN never becomes the maximum). Infinities are preserved, so a
/// buffer containing `±Inf` reports an infinite peak.
#[inline]
#[must_use]
pub fn peak_abs(buf: &[f32]) -> f32 {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by the runtime AVX2 detection above.
            unsafe { peak_abs_avx2(buf) }
        } else {
            peak_abs_fallback(buf)
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of the AArch64 ISA.
        unsafe { peak_abs_neon(buf) }
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        peak_abs_fallback(buf)
    }
}

/// `dest[i*2] += src[i*2] * gain_l` and `dest[i*2+1] += src[i*2+1] * gain_r` for interleaved stereo.
#[inline]
pub fn mix_accumulate_stereo(dest: &mut [f32], src: &[f32], gain_l: f32, gain_r: f32) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by the runtime AVX2 detection above.
            unsafe { mix_accumulate_stereo_avx2(dest, src, gain_l, gain_r) };
        } else {
            mix_accumulate_stereo_fallback(dest, src, gain_l, gain_r);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of the AArch64 ISA.
        unsafe { mix_accumulate_stereo_neon(dest, src, gain_l, gain_r) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        mix_accumulate_stereo_fallback(dest, src, gain_l, gain_r);
    }
}

/// `buf[i*2] *= gain_l` and `buf[i*2+1] *= gain_r` for interleaved stereo.
#[inline]
pub fn scale_stereo(buf: &mut [f32], gain_l: f32, gain_r: f32) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by the runtime AVX2 detection above.
            unsafe { scale_stereo_avx2(buf, gain_l, gain_r) };
        } else {
            scale_stereo_fallback(buf, gain_l, gain_r);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of the AArch64 ISA.
        unsafe { scale_stereo_neon(buf, gain_l, gain_r) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        scale_stereo_fallback(buf, gain_l, gain_r);
    }
}

/// Accumulates a mono source into an interleaved stereo destination:
/// `dest[i*2] += src_mono[i] * gain_l`, `dest[i*2+1] += src_mono[i] * gain_r`.
#[inline]
pub fn mix_accumulate_mono_to_stereo(dest: &mut [f32], src_mono: &[f32], gain_l: f32, gain_r: f32) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by the runtime AVX2 detection above.
            unsafe { mix_accumulate_mono_to_stereo_avx2(dest, src_mono, gain_l, gain_r) };
        } else {
            mix_accumulate_mono_to_stereo_fallback(dest, src_mono, gain_l, gain_r);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of the AArch64 ISA.
        unsafe { mix_accumulate_mono_to_stereo_neon(dest, src_mono, gain_l, gain_r) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        mix_accumulate_mono_to_stereo_fallback(dest, src_mono, gain_l, gain_r);
    }
}

/// `dest[i] += src[i] * (gain * env[i])` over the overlapping prefix of all three slices.
#[inline]
pub fn mix_accumulate_envelope(dest: &mut [f32], src: &[f32], gain: f32, env: &[f32]) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by runtime AVX2 detection.
            unsafe { mix_accumulate_envelope_avx2(dest, src, gain, env) };
        } else {
            mix_accumulate_envelope_fallback(dest, src, gain, env);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of AArch64.
        unsafe { mix_accumulate_envelope_neon(dest, src, gain, env) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        mix_accumulate_envelope_fallback(dest, src, gain, env);
    }
}

/// `dest[i*2] += src[i*2] * (gain_l * env[i])` and `dest[i*2+1] += src[i*2+1] * (gain_r * env[i])` for interleaved stereo.
#[inline]
pub fn mix_accumulate_stereo_envelope(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by runtime AVX2 detection.
            unsafe { mix_accumulate_stereo_envelope_avx2(dest, src, gain_l, gain_r, env) };
        } else {
            mix_accumulate_stereo_envelope_fallback(dest, src, gain_l, gain_r, env);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of AArch64.
        unsafe { mix_accumulate_stereo_envelope_neon(dest, src, gain_l, gain_r, env) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        mix_accumulate_stereo_envelope_fallback(dest, src, gain_l, gain_r, env);
    }
}

/// Accumulates a mono source into an interleaved stereo destination scaled by per-frame envelope:
/// `dest[i*2] += src_mono[i] * (gain_l * env[i])`, `dest[i*2+1] += src_mono[i] * (gain_r * env[i])`.
#[inline]
pub fn mix_accumulate_mono_to_stereo_envelope(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by runtime AVX2 detection.
            unsafe {
                mix_accumulate_mono_to_stereo_envelope_avx2(dest, src_mono, gain_l, gain_r, env);
            };
        } else {
            mix_accumulate_mono_to_stereo_envelope_fallback(dest, src_mono, gain_l, gain_r, env);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of AArch64.
        unsafe { mix_accumulate_mono_to_stereo_envelope_neon(dest, src_mono, gain_l, gain_r, env) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        mix_accumulate_mono_to_stereo_envelope_fallback(dest, src_mono, gain_l, gain_r, env);
    }
}

// ---------------------------------------------------------------------------
// Layer 1: scalar ground truth (always compiled).
// ---------------------------------------------------------------------------

#[inline]
pub(crate) fn mix_accumulate_scalar(dest: &mut [f32], src: &[f32], gain: f32) {
    let len = dest.len().min(src.len());
    let (d_chunks, d_rem) = dest[..len].as_chunks_mut::<4>();
    let (s_chunks, s_rem) = src[..len].as_chunks::<4>();
    for (d, s) in d_chunks.iter_mut().zip(s_chunks.iter()) {
        d[0] += s[0] * gain;
        d[1] += s[1] * gain;
        d[2] += s[2] * gain;
        d[3] += s[3] * gain;
    }
    for (d, s) in d_rem.iter_mut().zip(s_rem.iter()) {
        *d += *s * gain;
    }
}

#[inline]
pub(crate) fn scale_scalar(buf: &mut [f32], gain: f32) {
    let (chunks, rem) = buf.as_chunks_mut::<4>();
    for c in chunks.iter_mut() {
        c[0] *= gain;
        c[1] *= gain;
        c[2] *= gain;
        c[3] *= gain;
    }
    for x in rem.iter_mut() {
        *x *= gain;
    }
}

#[inline]
pub(crate) fn peak_abs_scalar(buf: &[f32]) -> f32 {
    let mut peak = 0.0f32;
    let (chunks, rem) = buf.as_chunks::<4>();
    for c in chunks {
        let a0 = if c[0] < 0.0 { -c[0] } else { c[0] };
        let a1 = if c[1] < 0.0 { -c[1] } else { c[1] };
        let a2 = if c[2] < 0.0 { -c[2] } else { c[2] };
        let a3 = if c[3] < 0.0 { -c[3] } else { c[3] };
        if a0 > peak {
            peak = a0;
        }
        if a1 > peak {
            peak = a1;
        }
        if a2 > peak {
            peak = a2;
        }
        if a3 > peak {
            peak = a3;
        }
    }
    for &s in rem {
        let abs_s = if s < 0.0 { -s } else { s };
        if abs_s > peak {
            peak = abs_s;
        }
    }
    peak
}

#[inline]
pub(crate) fn mix_accumulate_stereo_scalar(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
) {
    let frames = (dest.len() / 2).min(src.len() / 2);
    for f in 0..frames {
        dest[f * 2] += src[f * 2] * gain_l;
        dest[f * 2 + 1] += src[f * 2 + 1] * gain_r;
    }
}

#[inline]
pub(crate) fn scale_stereo_scalar(buf: &mut [f32], gain_l: f32, gain_r: f32) {
    let frames = buf.len() / 2;
    for f in 0..frames {
        buf[f * 2] *= gain_l;
        buf[f * 2 + 1] *= gain_r;
    }
}

#[inline]
pub(crate) fn mix_accumulate_mono_to_stereo_scalar(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
) {
    let frames = (dest.len() / 2).min(src_mono.len());
    for (i, &sample) in src_mono[..frames].iter().enumerate() {
        dest[i * 2] += sample * gain_l;
        dest[i * 2 + 1] += sample * gain_r;
    }
}

#[inline]
pub(crate) fn mix_accumulate_envelope_scalar(
    dest: &mut [f32],
    src: &[f32],
    gain: f32,
    env: &[f32],
) {
    let len = dest.len().min(src.len()).min(env.len());
    for i in 0..len {
        dest[i] += src[i] * (gain * env[i]);
    }
}

#[inline]
pub(crate) fn mix_accumulate_stereo_envelope_scalar(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    let frames = (dest.len() / 2).min(src.len() / 2).min(env.len());
    for f in 0..frames {
        let vol = env[f];
        dest[f * 2] += src[f * 2] * (gain_l * vol);
        dest[f * 2 + 1] += src[f * 2 + 1] * (gain_r * vol);
    }
}

#[inline]
pub(crate) fn mix_accumulate_mono_to_stereo_envelope_scalar(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    let frames = (dest.len() / 2).min(src_mono.len()).min(env.len());
    for (i, (&sample, &vol)) in src_mono[..frames].iter().zip(&env[..frames]).enumerate() {
        let s = sample * vol;
        dest[i * 2] += s * gain_l;
        dest[i * 2 + 1] += s * gain_r;
    }
}

// ---------------------------------------------------------------------------
// Layer 4: portable `wide` fallback + non-aarch64 fallback selector.
// ---------------------------------------------------------------------------

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn mix_accumulate_wide(dest: &mut [f32], src: &[f32], gain: f32) {
    use wide::f32x8;
    let len = dest.len().min(src.len());
    let dest = &mut dest[..len];
    let src = &src[..len];
    let gain_vec = f32x8::splat(gain);
    let chunks_iter = dest
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<8>().0);
    let remainder_start = chunks_iter.len() * 8;
    for (d_chunk, s_chunk) in chunks_iter {
        let d_vec = f32x8::from(d_chunk.as_slice());
        let s_vec = f32x8::from(s_chunk.as_slice());
        let res: [f32; 8] = (d_vec + s_vec * gain_vec).into();
        d_chunk.copy_from_slice(&res);
    }
    mix_accumulate_scalar(&mut dest[remainder_start..], &src[remainder_start..], gain);
}

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn scale_wide(buf: &mut [f32], gain: f32) {
    use wide::f32x8;
    let gain_vec = f32x8::splat(gain);
    let chunks_iter = buf.as_chunks_mut::<8>().0.iter_mut();
    let remainder_start = chunks_iter.len() * 8;
    for chunk in chunks_iter {
        let res: [f32; 8] = (f32x8::from(chunk.as_slice()) * gain_vec).into();
        chunk.copy_from_slice(&res);
    }
    scale_scalar(&mut buf[remainder_start..], gain);
}

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn peak_abs_wide(buf: &[f32]) -> f32 {
    use wide::f32x8;
    let (chunks, remainder) = buf.as_chunks::<8>();
    let zero = f32x8::splat(0.0);
    let mut acc = zero;
    for chunk in chunks {
        let abs = f32x8::from(chunk.as_slice()).abs();
        let cleaned = abs.simd_eq(abs).select(abs, zero);
        acc = acc.max(cleaned);
    }
    let lanes: [f32; 8] = acc.into();
    let peak = peak_abs_scalar(&lanes);
    let rem = peak_abs_scalar(remainder);
    if rem > peak { rem } else { peak }
}

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn mix_accumulate_stereo_wide(dest: &mut [f32], src: &[f32], gain_l: f32, gain_r: f32) {
    use wide::f32x8;
    let len = (dest.len() / 2).min(src.len() / 2) * 2;
    let dest = &mut dest[..len];
    let src = &src[..len];
    let gain_vec = f32x8::from([
        gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
    ]);
    let chunks_iter = dest
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<8>().0);
    let remainder_start = chunks_iter.len() * 8;
    for (d_chunk, s_chunk) in chunks_iter {
        let d_vec = f32x8::from(d_chunk.as_slice());
        let s_vec = f32x8::from(s_chunk.as_slice());
        let res: [f32; 8] = (d_vec + s_vec * gain_vec).into();
        d_chunk.copy_from_slice(&res);
    }
    mix_accumulate_stereo_scalar(
        &mut dest[remainder_start..],
        &src[remainder_start..],
        gain_l,
        gain_r,
    );
}

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn scale_stereo_wide(buf: &mut [f32], gain_l: f32, gain_r: f32) {
    use wide::f32x8;
    let len = (buf.len() / 2) * 2;
    let buf = &mut buf[..len];
    let gain_vec = f32x8::from([
        gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
    ]);
    let chunks_iter = buf.as_chunks_mut::<8>().0.iter_mut();
    let remainder_start = chunks_iter.len() * 8;
    for chunk in chunks_iter {
        let res: [f32; 8] = (f32x8::from(chunk.as_slice()) * gain_vec).into();
        chunk.copy_from_slice(&res);
    }
    scale_stereo_scalar(&mut buf[remainder_start..], gain_l, gain_r);
}

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn mix_accumulate_mono_to_stereo_wide(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
) {
    use wide::f32x8;
    let frames = (dest.len() / 2).min(src_mono.len());
    let gain_vec = f32x8::from([
        gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
    ]);
    let chunks = frames / 4;
    for c in 0..chunks {
        let s0 = src_mono[c * 4];
        let s1 = src_mono[c * 4 + 1];
        let s2 = src_mono[c * 4 + 2];
        let s3 = src_mono[c * 4 + 3];
        let s_vec = f32x8::from([s0, s0, s1, s1, s2, s2, s3, s3]);
        let d_idx = c * 8;
        let d_vec = f32x8::from(&dest[d_idx..d_idx + 8]);
        let res: [f32; 8] = (d_vec + s_vec * gain_vec).into();
        dest[d_idx..d_idx + 8].copy_from_slice(&res);
    }
    let done_frames = chunks * 4;
    mix_accumulate_mono_to_stereo_scalar(
        &mut dest[done_frames * 2..frames * 2],
        &src_mono[done_frames..frames],
        gain_l,
        gain_r,
    );
}

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn mix_accumulate_envelope_wide(dest: &mut [f32], src: &[f32], gain: f32, env: &[f32]) {
    use wide::f32x8;
    let len = dest.len().min(src.len()).min(env.len());
    let dest = &mut dest[..len];
    let src = &src[..len];
    let env = &env[..len];
    let gain_vec = f32x8::splat(gain);
    let chunks = len / 8;
    for c in 0..chunks {
        let i = c * 8;
        let d_vec = f32x8::from(&dest[i..i + 8]);
        let s_vec = f32x8::from(&src[i..i + 8]);
        let e_vec = f32x8::from(&env[i..i + 8]);
        let res: [f32; 8] = (d_vec + s_vec * (e_vec * gain_vec)).into();
        dest[i..i + 8].copy_from_slice(&res);
    }
    let remainder_start = chunks * 8;
    mix_accumulate_envelope_scalar(
        &mut dest[remainder_start..],
        &src[remainder_start..],
        gain,
        &env[remainder_start..],
    );
}

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn mix_accumulate_stereo_envelope_wide(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    use wide::f32x8;
    let frames = (dest.len() / 2).min(src.len() / 2).min(env.len());
    let gain_vec = f32x8::from([
        gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
    ]);
    let chunks = frames / 4;
    for c in 0..chunks {
        let e0 = env[c * 4];
        let e1 = env[c * 4 + 1];
        let e2 = env[c * 4 + 2];
        let e3 = env[c * 4 + 3];
        let env_vec = f32x8::from([e0, e0, e1, e1, e2, e2, e3, e3]);
        let effective_gain = env_vec * gain_vec;

        let d_idx = c * 8;
        let d_vec = f32x8::from(&dest[d_idx..d_idx + 8]);
        let s_vec = f32x8::from(&src[d_idx..d_idx + 8]);
        let res: [f32; 8] = (d_vec + s_vec * effective_gain).into();
        dest[d_idx..d_idx + 8].copy_from_slice(&res);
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

#[cfg(all(feature = "simd", not(target_arch = "aarch64")))]
pub(crate) fn mix_accumulate_mono_to_stereo_envelope_wide(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    use wide::f32x8;
    let frames = (dest.len() / 2).min(src_mono.len()).min(env.len());
    let gain_vec = f32x8::from([
        gain_l, gain_r, gain_l, gain_r, gain_l, gain_r, gain_l, gain_r,
    ]);
    let chunks = frames / 4;
    for c in 0..chunks {
        let s0 = src_mono[c * 4] * env[c * 4];
        let s1 = src_mono[c * 4 + 1] * env[c * 4 + 1];
        let s2 = src_mono[c * 4 + 2] * env[c * 4 + 2];
        let s3 = src_mono[c * 4 + 3] * env[c * 4 + 3];
        let s_vec = f32x8::from([s0, s0, s1, s1, s2, s2, s3, s3]);
        let d_idx = c * 8;
        let d_vec = f32x8::from(&dest[d_idx..d_idx + 8]);
        let res: [f32; 8] = (d_vec + s_vec * gain_vec).into();
        dest[d_idx..d_idx + 8].copy_from_slice(&res);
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

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn mix_accumulate_fallback(dest: &mut [f32], src: &[f32], gain: f32) {
    #[cfg(feature = "simd")]
    {
        mix_accumulate_wide(dest, src, gain);
    }
    #[cfg(not(feature = "simd"))]
    {
        mix_accumulate_scalar(dest, src, gain);
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn scale_fallback(buf: &mut [f32], gain: f32) {
    #[cfg(feature = "simd")]
    {
        scale_wide(buf, gain);
    }
    #[cfg(not(feature = "simd"))]
    {
        scale_scalar(buf, gain);
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn peak_abs_fallback(buf: &[f32]) -> f32 {
    #[cfg(feature = "simd")]
    {
        peak_abs_wide(buf)
    }
    #[cfg(not(feature = "simd"))]
    {
        peak_abs_scalar(buf)
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn mix_accumulate_stereo_fallback(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
) {
    #[cfg(feature = "simd")]
    {
        mix_accumulate_stereo_wide(dest, src, gain_l, gain_r);
    }
    #[cfg(not(feature = "simd"))]
    {
        mix_accumulate_stereo_scalar(dest, src, gain_l, gain_r);
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn scale_stereo_fallback(buf: &mut [f32], gain_l: f32, gain_r: f32) {
    #[cfg(feature = "simd")]
    {
        scale_stereo_wide(buf, gain_l, gain_r);
    }
    #[cfg(not(feature = "simd"))]
    {
        scale_stereo_scalar(buf, gain_l, gain_r);
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn mix_accumulate_mono_to_stereo_fallback(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
) {
    #[cfg(feature = "simd")]
    {
        mix_accumulate_mono_to_stereo_wide(dest, src_mono, gain_l, gain_r);
    }
    #[cfg(not(feature = "simd"))]
    {
        mix_accumulate_mono_to_stereo_scalar(dest, src_mono, gain_l, gain_r);
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn mix_accumulate_envelope_fallback(
    dest: &mut [f32],
    src: &[f32],
    gain: f32,
    env: &[f32],
) {
    #[cfg(feature = "simd")]
    {
        mix_accumulate_envelope_wide(dest, src, gain, env);
    }
    #[cfg(not(feature = "simd"))]
    {
        mix_accumulate_envelope_scalar(dest, src, gain, env);
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn mix_accumulate_stereo_envelope_fallback(
    dest: &mut [f32],
    src: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    #[cfg(feature = "simd")]
    {
        mix_accumulate_stereo_envelope_wide(dest, src, gain_l, gain_r, env);
    }
    #[cfg(not(feature = "simd"))]
    {
        mix_accumulate_stereo_envelope_scalar(dest, src, gain_l, gain_r, env);
    }
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
pub(crate) fn mix_accumulate_mono_to_stereo_envelope_fallback(
    dest: &mut [f32],
    src_mono: &[f32],
    gain_l: f32,
    gain_r: f32,
    env: &[f32],
) {
    #[cfg(feature = "simd")]
    {
        mix_accumulate_mono_to_stereo_envelope_wide(dest, src_mono, gain_l, gain_r, env);
    }
    #[cfg(not(feature = "simd"))]
    {
        mix_accumulate_mono_to_stereo_envelope_scalar(dest, src_mono, gain_l, gain_r, env);
    }
}

// ---------------------------------------------------------------------------
// Layer 2: x86 / x86_64 AVX2 kernels (runtime-detected, std-only).
// ---------------------------------------------------------------------------

pub(crate) mod arch;
pub mod convert;
#[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
use self::arch::{
    mix_accumulate_avx2, mix_accumulate_envelope_avx2, mix_accumulate_mono_to_stereo_avx2,
    mix_accumulate_mono_to_stereo_envelope_avx2, mix_accumulate_stereo_avx2,
    mix_accumulate_stereo_envelope_avx2, peak_abs_avx2, scale_avx2, scale_stereo_avx2,
};
#[cfg(target_arch = "aarch64")]
use self::arch::{
    mix_accumulate_envelope_neon, mix_accumulate_mono_to_stereo_envelope_neon,
    mix_accumulate_mono_to_stereo_neon, mix_accumulate_neon, mix_accumulate_stereo_envelope_neon,
    mix_accumulate_stereo_neon, peak_abs_neon, scale_neon, scale_stereo_neon,
};
pub use self::convert::{
    F32_FROM_I8, F32_FROM_I16, F32_FROM_I24, F32_FROM_I32, F32_TO_I8, F32_TO_I16, F32_TO_I24,
    F32_TO_I32_SAFE, convert_f32_to_i16, convert_f32_to_i24_in_i32, convert_f32_to_i24_packed,
    convert_f32_to_i32, convert_i16_to_f32, convert_i24_in_i32_to_f32, convert_i24_packed_to_f32,
    convert_i32_to_f32, deinterleave_stereo, interleave_stereo,
};

#[cfg(test)]
mod tests;
