//! `no_std`-compatible SIMD PCM format conversions and stereo interleave/deinterleave kernels.
//!
//! All functions accept arbitrary slice lengths (including `0` and non-multiples of SIMD width),
//! operate over the overlapping prefix of their inputs/outputs, and handle `NaN`, `±Inf`, and
//! out-of-range floats deterministically without panics or integer overflow.

/// Scale factor converting signed 8-bit PCM (`i8`) to normalized `f32` (`[-1.0, 127/128]`).
pub const F32_FROM_I8: f32 = 1.0 / 128.0;

/// Scale factor converting normalized `f32` to signed 8-bit PCM (`i8`).
pub const F32_TO_I8: f32 = 127.0;

/// Scale factor converting signed 16-bit PCM (`i16`) to normalized `f32` (`[-1.0, 32767/32768]`).
pub const F32_FROM_I16: f32 = 1.0 / 32_768.0;

/// Scale factor converting normalized `f32` to signed 16-bit PCM (`i16`).
pub const F32_TO_I16: f32 = 32_767.0;

/// Scale factor converting signed 24-bit PCM to normalized `f32` (`[-1.0, 8388607/8388608]`).
pub const F32_FROM_I24: f32 = 1.0 / 8_388_608.0;

/// Scale factor converting normalized `f32` to signed 24-bit PCM.
pub const F32_TO_I24: f32 = 8_388_607.0;

/// Scale factor converting signed 32-bit PCM (`i32`) to normalized `f32` (`[-1.0, 1.0)`).
pub const F32_FROM_I32: f32 = 1.0 / 2_147_483_648.0;

/// Largest exact IEEE-754 `f32` strictly below `2^31` (`2_147_483_520.0_f32`).
///
/// Using `i32::MAX as f32` rounds up to `2^31 = 2_147_483_648.0`, which wraps to `i32::MIN`
/// under non-saturating hardware `cvttps2dq` instructions. Callers doing non-saturating casts
/// must clamp against `F32_TO_I32_SAFE`, while [`convert_f32_to_i32`] uses exact saturating
/// conversion (`2^31` scale + saturating `trunc_int`) so `+1.0_f32` maps cleanly to `i32::MAX`.
pub const F32_TO_I32_SAFE: f32 = 2_147_483_520.0;

/// Exact `2^31` scale paired with saturating float-to-`i32` conversion so `-1.0 -> i32::MIN`,
/// `0.5 -> 2^30`, and `+1.0 -> i32::MAX` without overflow or wrap-around.
const F32_TO_I32_SATURATING: f32 = 2_147_483_648.0;

/// Bit shift used to sign-extend 24-bit signed PCM packed in the low 24 bits of an `i32`.
const I24_SIGN_SHIFT: u32 = 8;

/// Byte width of one packed 24-bit little-endian PCM sample.
const I24_PACKED_BYTES: usize = 3;

/// Number of stereo channels for interleave/deinterleave kernels.
const STEREO_CHANNELS: usize = 2;

/// Number of `f32`/`i32` lanes per `wide` SIMD vector chunk.
#[cfg(feature = "simd")]
const SIMD_LANES: usize = 8;

/// Byte length of `SIMD_LANES` packed 24-bit samples (`8 * 3 = 24`).
#[cfg(feature = "simd")]
const SIMD_I24_PACKED_CHUNK_BYTES: usize = SIMD_LANES * I24_PACKED_BYTES;

/// Replaces `NaN` with `0.0` and clamps finite or infinite values to `[-1.0, 1.0]`.
#[inline]
#[must_use]
const fn sanitize_clamp_unit(sample: f32) -> f32 {
    if sample.is_nan() {
        0.0
    } else {
        sample.clamp(-1.0, 1.0)
    }
}

/// Scalar ground truth for stereo planar-to-interleaved conversion.
#[inline]
pub(crate) fn interleave_stereo_scalar(left: &[f32], right: &[f32], out: &mut [f32]) {
    let frames = left.len().min(right.len()).min(out.len() / STEREO_CHANNELS);
    let left = &left[..frames];
    let right = &right[..frames];
    let out = &mut out[..frames * STEREO_CHANNELS];

    let (l_chunks, l_rem) = left.as_chunks::<4>();
    let (r_chunks, r_rem) = right.as_chunks::<4>();
    let (o_chunks, o_rem) = out.as_chunks_mut::<8>();
    for ((l, r), o) in l_chunks
        .iter()
        .zip(r_chunks.iter())
        .zip(o_chunks.iter_mut())
    {
        o[0] = l[0];
        o[1] = r[0];
        o[2] = l[1];
        o[3] = r[1];
        o[4] = l[2];
        o[5] = r[2];
        o[6] = l[3];
        o[7] = r[3];
    }
    for ((&l, &r), pair) in l_rem
        .iter()
        .zip(r_rem.iter())
        .zip(o_rem.as_chunks_mut::<STEREO_CHANNELS>().0.iter_mut())
    {
        pair[0] = l;
        pair[1] = r;
    }
}

/// Scalar ground truth for stereo interleaved-to-planar conversion.
#[inline]
pub(crate) fn deinterleave_stereo_scalar(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
    let frames = (interleaved.len() / STEREO_CHANNELS)
        .min(left.len())
        .min(right.len());
    let interleaved = &interleaved[..frames * STEREO_CHANNELS];
    let left = &mut left[..frames];
    let right = &mut right[..frames];

    let (s_chunks, s_rem) = interleaved.as_chunks::<8>();
    let (l_chunks, l_rem) = left.as_chunks_mut::<4>();
    let (r_chunks, r_rem) = right.as_chunks_mut::<4>();
    for (s, (l, r)) in s_chunks
        .iter()
        .zip(l_chunks.iter_mut().zip(r_chunks.iter_mut()))
    {
        l[0] = s[0];
        r[0] = s[1];
        l[1] = s[2];
        r[1] = s[3];
        l[2] = s[4];
        r[2] = s[5];
        l[3] = s[6];
        r[3] = s[7];
    }
    for (pair, (l, r)) in s_rem
        .as_chunks::<STEREO_CHANNELS>()
        .0
        .iter()
        .zip(l_rem.iter_mut().zip(r_rem.iter_mut()))
    {
        *l = pair[0];
        *r = pair[1];
    }
}

/// Interleaves planar stereo channels `left` and `right` into `out` (`[L0, R0, L1, R1, ...]`).
///
/// Processes `min(left.len(), right.len(), out.len() / 2)` frames.
#[inline]
pub fn interleave_stereo(left: &[f32], right: &[f32], out: &mut [f32]) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by runtime AVX2 detection above.
            unsafe { super::arch::interleave_stereo_avx2(left, right, out) };
        } else {
            interleave_stereo_scalar(left, right, out);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of the AArch64 ISA.
        unsafe { super::arch::interleave_stereo_neon(left, right, out) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        interleave_stereo_scalar(left, right, out);
    }
}

/// Deinterleaves stereo `interleaved` (`[L0, R0, L1, R1, ...]`) into planar `left` and `right`.
///
/// Processes `min(interleaved.len() / 2, left.len(), right.len())` frames.
#[inline]
pub fn deinterleave_stereo(interleaved: &[f32], left: &mut [f32], right: &mut [f32]) {
    #[cfg(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86")))]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by runtime AVX2 detection above.
            unsafe { super::arch::deinterleave_stereo_avx2(interleaved, left, right) };
        } else {
            deinterleave_stereo_scalar(interleaved, left, right);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is a mandatory baseline feature of the AArch64 ISA.
        unsafe { super::arch::deinterleave_stereo_neon(interleaved, left, right) };
    }
    #[cfg(all(
        not(all(feature = "std", any(target_arch = "x86_64", target_arch = "x86"))),
        not(target_arch = "aarch64")
    ))]
    {
        deinterleave_stereo_scalar(interleaved, left, right);
    }
}

/// Converts signed 16-bit PCM (`i16`) samples into normalized `f32` using [`F32_FROM_I16`].
///
/// `i16::MIN` maps cleanly to `-1.0_f32` and `0` maps to `0.0_f32`.
#[inline]
pub fn convert_i16_to_f32(src: &[i16], dst: &mut [f32]) {
    let n = src.len().min(dst.len());
    let src = &src[..n];
    let dst = &mut dst[..n];

    #[cfg(feature = "simd")]
    {
        use wide::{f32x8, i16x8, i32x8};
        let scale = f32x8::splat(F32_FROM_I16);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_LANES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
        for (s_chunk, d_chunk) in s_chunks.iter().zip(d_chunks.iter_mut()) {
            let widened = i32x8::from_i16x8(i16x8::from_array(*s_chunk));
            *d_chunk = (widened.round_float() * scale).to_array();
        }
        for (&s, d) in s_rem.iter().zip(d_rem.iter_mut()) {
            *d = f32::from(s) * F32_FROM_I16;
        }
    }

    #[cfg(not(feature = "simd"))]
    {
        for (&s, d) in src.iter().zip(dst.iter_mut()) {
            *d = f32::from(s) * F32_FROM_I16;
        }
    }
}

/// Converts normalized `f32` samples into clamped signed 16-bit PCM (`i16`) using [`F32_TO_I16`].
///
/// `NaN` maps to `0`, values `<= -1.0` clamp to `-32_767`, and values `>= 1.0` clamp to `32_767`.
#[inline]
pub fn convert_f32_to_i16(src: &[f32], dst: &mut [i16]) {
    let n = src.len().min(dst.len());
    let src = &src[..n];
    let dst = &mut dst[..n];

    #[cfg(feature = "simd")]
    {
        use wide::{f32x8, i16x8};
        let zero = f32x8::ZERO;
        let neg_one = f32x8::splat(-1.0);
        let pos_one = f32x8::splat(1.0);
        let scale = f32x8::splat(F32_TO_I16);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_LANES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
        for (s_chunk, d_chunk) in s_chunks.iter().zip(d_chunks.iter_mut()) {
            let v = f32x8::from_array(*s_chunk);
            let clean = v.simd_eq(v).select(v, zero).max(neg_one).min(pos_one);
            let ints = (clean * scale).trunc_int();
            *d_chunk = i16x8::from_i32x8_saturate(ints).to_array();
        }
        for (&s, d) in s_rem.iter().zip(d_rem.iter_mut()) {
            *d = (sanitize_clamp_unit(s) * F32_TO_I16) as i16;
        }
    }

    #[cfg(not(feature = "simd"))]
    {
        for (&s, d) in src.iter().zip(dst.iter_mut()) {
            *d = (sanitize_clamp_unit(s) * F32_TO_I16) as i16;
        }
    }
}

/// Unpacks one little-endian 24-bit signed PCM sample into a sign-extended `i32`.
#[inline]
#[must_use]
const fn unpack_i24_le(bytes: [u8; I24_PACKED_BYTES]) -> i32 {
    i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> I24_SIGN_SHIFT
}

/// Converts packed 24-bit little-endian signed PCM bytes (`3` bytes/sample) to normalized `f32`
/// using [`F32_FROM_I24`].
///
/// Processes `min(src.len() / 3, dst.len())` samples. `-8_388_608` maps cleanly to `-1.0_f32`.
#[inline]
pub fn convert_i24_packed_to_f32(src: &[u8], dst: &mut [f32]) {
    let n = (src.len() / I24_PACKED_BYTES).min(dst.len());
    let src = &src[..n * I24_PACKED_BYTES];
    let dst = &mut dst[..n];

    #[cfg(feature = "simd")]
    {
        use wide::{f32x8, i32x8};
        let scale = f32x8::splat(F32_FROM_I24);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_I24_PACKED_CHUNK_BYTES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
        for (s_chunk, d_chunk) in s_chunks.iter().zip(d_chunks.iter_mut()) {
            let unpacked = [
                unpack_i24_le([s_chunk[0], s_chunk[1], s_chunk[2]]),
                unpack_i24_le([s_chunk[3], s_chunk[4], s_chunk[5]]),
                unpack_i24_le([s_chunk[6], s_chunk[7], s_chunk[8]]),
                unpack_i24_le([s_chunk[9], s_chunk[10], s_chunk[11]]),
                unpack_i24_le([s_chunk[12], s_chunk[13], s_chunk[14]]),
                unpack_i24_le([s_chunk[15], s_chunk[16], s_chunk[17]]),
                unpack_i24_le([s_chunk[18], s_chunk[19], s_chunk[20]]),
                unpack_i24_le([s_chunk[21], s_chunk[22], s_chunk[23]]),
            ];
            *d_chunk = (i32x8::from_array(unpacked).round_float() * scale).to_array();
        }
        for (triple, d) in s_rem
            .as_chunks::<I24_PACKED_BYTES>()
            .0
            .iter()
            .zip(d_rem.iter_mut())
        {
            *d = (unpack_i24_le(*triple) as f32) * F32_FROM_I24;
        }
    }

    #[cfg(not(feature = "simd"))]
    {
        for (triple, d) in src
            .as_chunks::<I24_PACKED_BYTES>()
            .0
            .iter()
            .zip(dst.iter_mut())
        {
            *d = (unpack_i24_le(*triple) as f32) * F32_FROM_I24;
        }
    }
}

/// Converts normalized `f32` samples into packed 24-bit little-endian signed PCM bytes
/// (`3` bytes/sample) using [`F32_TO_I24`].
///
/// Processes `min(src.len(), dst.len() / 3)` samples. `NaN` maps to `0`.
#[inline]
pub fn convert_f32_to_i24_packed(src: &[f32], dst: &mut [u8]) {
    let n = src.len().min(dst.len() / I24_PACKED_BYTES);
    let src = &src[..n];
    let dst = &mut dst[..n * I24_PACKED_BYTES];

    #[cfg(feature = "simd")]
    {
        use wide::f32x8;
        let zero = f32x8::ZERO;
        let neg_one = f32x8::splat(-1.0);
        let pos_one = f32x8::splat(1.0);
        let scale = f32x8::splat(F32_TO_I24);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_LANES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_I24_PACKED_CHUNK_BYTES>();
        for (s_chunk, d_chunk) in s_chunks.iter().zip(d_chunks.iter_mut()) {
            let v = f32x8::from_array(*s_chunk);
            let clean = v.simd_eq(v).select(v, zero).max(neg_one).min(pos_one);
            let ints = (clean * scale).trunc_int().to_array();
            for (i, &val) in ints.iter().enumerate() {
                let le = val.to_le_bytes();
                let base = i * I24_PACKED_BYTES;
                d_chunk[base] = le[0];
                d_chunk[base + 1] = le[1];
                d_chunk[base + 2] = le[2];
            }
        }
        for (&s, triple) in s_rem
            .iter()
            .zip(d_rem.as_chunks_mut::<I24_PACKED_BYTES>().0.iter_mut())
        {
            let val = (sanitize_clamp_unit(s) * F32_TO_I24) as i32;
            let le = val.to_le_bytes();
            triple[0] = le[0];
            triple[1] = le[1];
            triple[2] = le[2];
        }
    }

    #[cfg(not(feature = "simd"))]
    {
        for (&s, triple) in src
            .iter()
            .zip(dst.as_chunks_mut::<I24_PACKED_BYTES>().0.iter_mut())
        {
            let val = (sanitize_clamp_unit(s) * F32_TO_I24) as i32;
            let le = val.to_le_bytes();
            triple[0] = le[0];
            triple[1] = le[1];
            triple[2] = le[2];
        }
    }
}

/// Converts 24-bit signed PCM stored in the low 24 bits of each `i32` into normalized `f32`
/// using [`F32_FROM_I24`].
///
/// Sign-extends the low 24 bits `(v << 8) >> 8`, handling both sign-extended `i32` values and
/// 24-bit masked hardware buffers (`0x00FF_FFFF`) identically.
#[inline]
pub fn convert_i24_in_i32_to_f32(src: &[i32], dst: &mut [f32]) {
    let n = src.len().min(dst.len());
    let src = &src[..n];
    let dst = &mut dst[..n];

    #[cfg(feature = "simd")]
    {
        use wide::{f32x8, i32x8};
        let scale = f32x8::splat(F32_FROM_I24);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_LANES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
        for (s_chunk, d_chunk) in s_chunks.iter().zip(d_chunks.iter_mut()) {
            let v = i32x8::from_array(*s_chunk);
            let ext = (v << I24_SIGN_SHIFT) >> I24_SIGN_SHIFT;
            *d_chunk = (ext.round_float() * scale).to_array();
        }
        for (&s, d) in s_rem.iter().zip(d_rem.iter_mut()) {
            let ext = (s << I24_SIGN_SHIFT) >> I24_SIGN_SHIFT;
            *d = (ext as f32) * F32_FROM_I24;
        }
    }

    #[cfg(not(feature = "simd"))]
    {
        for (&s, d) in src.iter().zip(dst.iter_mut()) {
            let ext = (s << I24_SIGN_SHIFT) >> I24_SIGN_SHIFT;
            *d = (ext as f32) * F32_FROM_I24;
        }
    }
}

/// Converts normalized `f32` samples into sign-extended 24-bit PCM stored in `i32`
/// (`[-8_388_607, 8_388_607]`) using [`F32_TO_I24`].
///
/// `NaN` maps to `0`, and out-of-range values saturate to `±8_388_607`.
#[inline]
pub fn convert_f32_to_i24_in_i32(src: &[f32], dst: &mut [i32]) {
    let n = src.len().min(dst.len());
    let src = &src[..n];
    let dst = &mut dst[..n];

    #[cfg(feature = "simd")]
    {
        use wide::f32x8;
        let zero = f32x8::ZERO;
        let neg_one = f32x8::splat(-1.0);
        let pos_one = f32x8::splat(1.0);
        let scale = f32x8::splat(F32_TO_I24);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_LANES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
        for (s_chunk, d_chunk) in s_chunks.iter().zip(d_chunks.iter_mut()) {
            let v = f32x8::from_array(*s_chunk);
            let clean = v.simd_eq(v).select(v, zero).max(neg_one).min(pos_one);
            *d_chunk = (clean * scale).trunc_int().to_array();
        }
        for (&s, d) in s_rem.iter().zip(d_rem.iter_mut()) {
            *d = (sanitize_clamp_unit(s) * F32_TO_I24) as i32;
        }
    }

    #[cfg(not(feature = "simd"))]
    {
        for (&s, d) in src.iter().zip(dst.iter_mut()) {
            *d = (sanitize_clamp_unit(s) * F32_TO_I24) as i32;
        }
    }
}

/// Converts signed 32-bit PCM (`i32`) samples into normalized `f32` using [`F32_FROM_I32`].
///
/// `i32::MIN` maps cleanly to `-1.0_f32` and `0` maps to `0.0_f32`.
#[inline]
pub fn convert_i32_to_f32(src: &[i32], dst: &mut [f32]) {
    let n = src.len().min(dst.len());
    let src = &src[..n];
    let dst = &mut dst[..n];

    #[cfg(feature = "simd")]
    {
        use wide::{f32x8, i32x8};
        let scale = f32x8::splat(F32_FROM_I32);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_LANES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
        for (s_chunk, d_chunk) in s_chunks.iter().zip(d_chunks.iter_mut()) {
            *d_chunk = (i32x8::from_array(*s_chunk).round_float() * scale).to_array();
        }
        for (&s, d) in s_rem.iter().zip(d_rem.iter_mut()) {
            *d = (s as f32) * F32_FROM_I32;
        }
    }

    #[cfg(not(feature = "simd"))]
    {
        for (&s, d) in src.iter().zip(dst.iter_mut()) {
            *d = (s as f32) * F32_FROM_I32;
        }
    }
}

/// Converts normalized `f32` samples into signed 32-bit PCM (`i32`) with exact saturation.
///
/// `NaN` maps to `0`, `<= -1.0` maps to `i32::MIN` (`-2_147_483_648`), and `>= 1.0` maps
/// cleanly to `i32::MAX` (`2_147_483_647`) without signed-integer overflow.
#[inline]
pub fn convert_f32_to_i32(src: &[f32], dst: &mut [i32]) {
    let n = src.len().min(dst.len());
    let src = &src[..n];
    let dst = &mut dst[..n];

    #[cfg(feature = "simd")]
    {
        use wide::f32x8;
        let zero = f32x8::ZERO;
        let neg_one = f32x8::splat(-1.0);
        let pos_one = f32x8::splat(1.0);
        let scale = f32x8::splat(F32_TO_I32_SATURATING);
        let (s_chunks, s_rem) = src.as_chunks::<SIMD_LANES>();
        let (d_chunks, d_rem) = dst.as_chunks_mut::<SIMD_LANES>();
        for (s_chunk, d_chunk) in s_chunks.iter().zip(d_chunks.iter_mut()) {
            let v = f32x8::from_array(*s_chunk);
            let clean = v.simd_eq(v).select(v, zero).max(neg_one).min(pos_one);
            *d_chunk = (clean * scale).trunc_int().to_array();
        }
        for (&s, d) in s_rem.iter().zip(d_rem.iter_mut()) {
            *d = (sanitize_clamp_unit(s) * F32_TO_I32_SATURATING) as i32;
        }
    }

    #[cfg(not(feature = "simd"))]
    {
        for (&s, d) in src.iter().zip(dst.iter_mut()) {
            *d = (sanitize_clamp_unit(s) * F32_TO_I32_SATURATING) as i32;
        }
    }
}
