//! Strongly-typed `SafeTensors` archive loader, pre-transposed SIMD 1D convolutions, and
//! deterministic math primitives for pure-Rust `TechSinger` + `HifiGAN_NSF` inference.

mod conv_kernels;
#[cfg(not(target_arch = "wasm32"))]
mod conv_pool;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod simd_avx512;
mod simd_kernels;
mod simd_wavenet;

use alloc::{string::String, vec, vec::Vec};
use std::path::Path;

use fast_rands::{Rand, StdRand};
use hashbrown::HashMap;
use serde::Deserialize;

#[cfg(not(target_arch = "wasm32"))]
pub(super) use self::conv_pool::SubphraseWorkerLease;
pub(super) use self::simd_kernels::{apply_leaky_relu_slice, copy_leaky_relu_slice};
pub use self::{
    conv_kernels::{Conv1dLayer, ConvTranspose1dLayer, svs_worker_spawn_count},
    simd_kernels::dot_simd,
    simd_wavenet::wavenet_gated_act_tc,
};

const SAFETENSORS_HEADER_LEN_BYTES: usize = 8;
const MAX_SAFETENSORS_HEADER_BYTES: usize = 32 * 1024 * 1024;
const F32_BYTE_LEN: usize = core::mem::size_of::<f32>();
const GELU_SQRT_2_OVER_PI: f32 = 0.797_884_6;
const GELU_CUBIC_COEFF: f32 = 0.044_715;
const MISH_LINEAR_CUTOFF: f32 = 20.0;
const SINUSOIDAL_BASE: f32 = 10_000.0;

#[derive(Debug, Deserialize)]
struct RawSafetensorMeta {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum SafetensorHeaderEntry {
    Tensor(RawSafetensorMeta),
    Metadata(HashMap<String, String>),
}

/// Zero-copy borrowed `F32` tensor slice directly referencing a loaded `.safetensors` buffer.
#[derive(Debug, Clone)]
pub struct SvsTensorView<'a> {
    /// Dimension extents.
    pub shape: Vec<usize>,
    /// Validated little-endian `f32` byte payload (`len == shape.product() * 4`).
    raw_le: &'a [u8],
}

impl<'a> SvsTensorView<'a> {
    /// Builds a validated [`SvsTensorView`] over a little-endian `f32` byte slice.
    #[must_use]
    pub fn from_le_bytes(shape: Vec<usize>, raw_le: &'a [u8]) -> Option<Self> {
        let elem_count = shape.iter().copied().try_fold(1usize, usize::checked_mul)?;
        if elem_count.checked_mul(F32_BYTE_LEN)? != raw_le.len() {
            return None;
        }
        Some(Self { shape, raw_le })
    }

    /// Number of `f32` elements in this tensor.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.raw_le.len() / F32_BYTE_LEN
    }

    /// Returns `true` when this tensor holds zero elements.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.raw_le.is_empty()
    }

    /// Reads the little-endian `f32` element at linear index `idx` without intermediate allocation.
    #[inline]
    #[must_use]
    pub const fn read_f32(&self, idx: usize) -> f32 {
        let base = idx * F32_BYTE_LEN;
        f32::from_le_bytes([
            self.raw_le[base],
            self.raw_le[base + 1],
            self.raw_le[base + 2],
            self.raw_le[base + 3],
        ])
    }

    /// Decodes element sub-range `start..end` into a contiguous `Vec<f32>`.
    #[must_use]
    pub fn slice_to_vec(&self, start: usize, end: usize) -> Option<Vec<f32>> {
        if start > end || end > self.len() {
            return None;
        }
        let raw = &self.raw_le[start * F32_BYTE_LEN..end * F32_BYTE_LEN];
        let mut out = Vec::with_capacity(end - start);
        for chunk in raw.as_chunks::<F32_BYTE_LEN>().0 {
            out.push(f32::from_le_bytes(*chunk));
        }
        Some(out)
    }

    /// Decodes the entire tensor payload into a contiguous `Vec<f32>`.
    #[must_use]
    pub fn to_vec(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.len());
        for chunk in self.raw_le.as_chunks::<F32_BYTE_LEN>().0 {
            out.push(f32::from_le_bytes(*chunk));
        }
        out
    }
}

/// Dense linear layer `[out_dim, in_dim]`.
#[derive(Debug, Clone)]
pub struct LinearLayer {
    /// Output dimension.
    pub out_dim: usize,
    /// Input dimension.
    pub in_dim: usize,
    /// Row-major weights `[out_dim, in_dim]`.
    pub weight: Vec<f32>,
    /// Bias `[out_dim]`.
    pub bias: Vec<f32>,
}

impl LinearLayer {
    /// Builds a [`LinearLayer`] from `[out_dim, in_dim]` weight and `[out_dim]` bias tensor views.
    #[must_use]
    pub fn from_tensors(weight: &SvsTensorView<'_>, bias: &SvsTensorView<'_>) -> Option<Self> {
        if weight.shape.len() != 2 {
            return None;
        }
        let out_dim = weight.shape[0];
        let in_dim = weight.shape[1];
        let expected_len = out_dim.checked_mul(in_dim)?;
        if out_dim == 0 || in_dim == 0 || weight.len() != expected_len || bias.len() != out_dim {
            return None;
        }
        Some(Self {
            out_dim,
            in_dim,
            weight: weight.to_vec(),
            bias: bias.to_vec(),
        })
    }

    /// Evaluates `y = W x + b` into a caller-provided slice `dst`.
    pub fn forward_into(&self, x: &[f32], dst: &mut [f32]) {
        if dst.len() < self.out_dim || x.len() < self.in_dim {
            return;
        }
        dst[..self.out_dim].copy_from_slice(&self.bias);
        let x_in = &x[..self.in_dim];
        for (o, slot) in dst.iter_mut().enumerate().take(self.out_dim) {
            let row = &self.weight[o * self.in_dim..(o + 1) * self.in_dim];
            *slot += dot_simd(x_in, row);
        }
    }
}

/// Reads a `.safetensors` archive file into a single contiguous byte buffer.
#[must_use]
pub fn read_safetensors_bytes(path: &Path) -> Option<Vec<u8>> {
    match std::fs::read(path) {
        Ok(b) => Some(b),
        Err(err) => {
            crate::logging::debug!("Failed reading SVS safetensors {}: {err}", path.display());
            None
        }
    }
}

/// Parses a complete `F32` `.safetensors` byte buffer into zero-copy borrowed [`SvsTensorView`]s
/// plus a 64-bit `SplitMix64`/FNV-1a content fingerprint over the entire raw archive payload.
#[must_use]
pub fn parse_safetensors_views(bytes: &[u8]) -> Option<(HashMap<String, SvsTensorView<'_>>, u64)> {
    const FNV64_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV64_PRIME: u64 = 0x0100_0000_01b3;
    if bytes.len() < SAFETENSORS_HEADER_LEN_BYTES {
        return None;
    }
    let mut byte_fp = FNV64_OFFSET ^ (bytes.len() as u64);
    byte_fp = byte_fp.wrapping_mul(FNV64_PRIME);
    let (u64_chunks, rem_bytes) = bytes.as_chunks::<8>();
    for chunk in u64_chunks {
        byte_fp ^= u64::from_le_bytes(*chunk);
        byte_fp ^= byte_fp >> 30;
        byte_fp = byte_fp.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        byte_fp ^= byte_fp >> 27;
        byte_fp = byte_fp.wrapping_mul(0x94d0_49bb_1331_11eb);
        byte_fp ^= byte_fp >> 31;
    }
    for &b in rem_bytes {
        byte_fp ^= u64::from(b);
        byte_fp = byte_fp.wrapping_mul(FNV64_PRIME);
    }

    let mut len_arr = [0u8; SAFETENSORS_HEADER_LEN_BYTES];
    len_arr.copy_from_slice(&bytes[..SAFETENSORS_HEADER_LEN_BYTES]);
    let hdr_len = match usize::try_from(u64::from_le_bytes(len_arr)) {
        Ok(n) => n,
        Err(err) => {
            crate::logging::debug!("Safetensors header length overflow: {err}");
            return None;
        }
    };
    let data_base = SAFETENSORS_HEADER_LEN_BYTES.checked_add(hdr_len)?;
    if hdr_len == 0 || hdr_len > MAX_SAFETENSORS_HEADER_BYTES || data_base > bytes.len() {
        return None;
    }
    let hdr_slice = &bytes[SAFETENSORS_HEADER_LEN_BYTES..data_base];
    let parsed: HashMap<String, SafetensorHeaderEntry> = match serde_json::from_slice(hdr_slice) {
        Ok(m) => m,
        Err(err) => {
            crate::logging::debug!("Invalid SVS safetensors JSON header: {err}");
            return None;
        }
    };
    let mut map = HashMap::with_capacity(parsed.len());
    for (name, entry) in parsed {
        let meta = match entry {
            SafetensorHeaderEntry::Tensor(m) => m,
            SafetensorHeaderEntry::Metadata(kv) => {
                if name != "__metadata__" {
                    crate::logging::debug!(
                        "Rejecting unexpected non-tensor safetensors header map {name} ({} keys)",
                        kv.len()
                    );
                    return None;
                }
                continue;
            }
        };
        if meta.dtype != "F32" {
            crate::logging::debug!("Unsupported SVS tensor dtype {} on {name}", meta.dtype);
            return None;
        }
        let start = data_base.checked_add(meta.data_offsets[0])?;
        let end = data_base.checked_add(meta.data_offsets[1])?;
        if start > end || end > bytes.len() || !(end - start).is_multiple_of(F32_BYTE_LEN) {
            return None;
        }
        let view = SvsTensorView::from_le_bytes(meta.shape, &bytes[start..end])?;
        map.insert(name, view);
    }
    Some((map, byte_fp))
}

pub fn layer_norm_tc(x: &mut [f32], channels: usize, gamma: &[f32], beta: &[f32], eps: f32) {
    if channels == 0 || gamma.len() < channels || beta.len() < channels {
        return;
    }
    let inv_c = 1.0 / (channels as f32);
    for row in x.chunks_exact_mut(channels) {
        let mean = row.iter().sum::<f32>() * inv_c;
        let var = row
            .iter()
            .map(|&v| {
                let d = v - mean;
                d * d
            })
            .sum::<f32>()
            * inv_c;
        let inv_std = 1.0 / libm::sqrtf(var + eps);
        for ((slot, &g), &b) in row.iter_mut().zip(gamma).zip(beta) {
            *slot = ((*slot - mean) * inv_std).mul_add(g, b);
        }
    }
}

#[inline]
#[must_use]
pub fn gelu_approx(x: f32) -> f32 {
    0.5 * x * (1.0 + libm::tanhf(GELU_SQRT_2_OVER_PI * (x + GELU_CUBIC_COEFF * x * x * x)))
}

#[inline]
#[must_use]
pub fn mish_exact(x: f32) -> f32 {
    let sp = if x > MISH_LINEAR_CUTOFF {
        x
    } else {
        libm::logf(1.0 + libm::expf(x))
    };
    x * libm::tanhf(sp)
}

#[must_use]
pub fn sinusoidal_step_embedding(step_val: f32, dim: usize) -> Vec<f32> {
    let half = dim / 2;
    let scale = libm::logf(SINUSOIDAL_BASE) / ((half.saturating_sub(1).max(1)) as f32);
    let mut out = vec![0.0_f32; dim];
    for i in 0..half {
        let arg = step_val * libm::expf(-(i as f32) * scale);
        let (s, c) = libm::sincosf(arg);
        out[i] = s;
        out[half + i] = c;
    }
    out
}

/// Samples a standard normal `N(0, 1)` variate via Box-Muller on `fast_rands::StdRand`.
#[inline]
pub fn sample_standard_normal(rng: &mut StdRand) -> f32 {
    let u1 = (rng.next_float() as f32).clamp(1.0e-7, 1.0);
    let u2 = rng.next_float() as f32;
    libm::sqrtf(-2.0 * libm::logf(u1)) * libm::cosf(core::f32::consts::TAU * u2)
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::{parse_safetensors_views, read_safetensors_bytes};

    fn build_minimal_safetensors(header_json: &str, floats: &[f32]) -> Vec<u8> {
        let hb = header_json.as_bytes();
        let mut out = Vec::with_capacity(8 + hb.len() + floats.len() * 4);
        out.extend_from_slice(&(hb.len() as u64).to_le_bytes());
        out.extend_from_slice(hb);
        for &f in floats {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out
    }

    #[test]
    fn zero_copy_safetensors_view_preserves_fingerprint_values_and_rejects_bad_headers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p1 = dir.path().join("a.safetensors");
        let p2 = dir.path().join("b.safetensors");
        let hdr = r#"{"__metadata__":{"fmt":"pt"},"w":{"dtype":"F32","shape":[2,2],"data_offsets":[0,16]}}"#;
        std::fs::write(&p1, build_minimal_safetensors(hdr, &[1.0, 1.0, 2.0, -3.5])).expect("w1");
        std::fs::write(&p2, build_minimal_safetensors(hdr, &[1.0, -1.0, 2.0, 3.5])).expect("w2");
        let b1 = read_safetensors_bytes(&p1).expect("read p1");
        let b2 = read_safetensors_bytes(&p2).expect("read p2");
        let (m1, fp1) = parse_safetensors_views(&b1).expect("parse p1");
        let (_, fp2) = parse_safetensors_views(&b2).expect("parse p2");
        assert_ne!(
            fp1, fp2,
            "Odd-indexed f32 sign-bit pair flip must not collide in 64-bit archive fingerprint"
        );
        let w = m1.get("w").expect("tensor w");
        assert_eq!(w.shape, [2, 2]);
        assert_eq!(w.len(), 4);
        assert_eq!(w.read_f32(3), -3.5);
        assert_eq!(w.slice_to_vec(1, 4).as_deref(), Some(&[1.0, 2.0, -3.5][..]));
        assert_eq!(w.to_vec(), [1.0, 1.0, 2.0, -3.5]);

        for bad_hdr in [
            r#"{"not_metadata":{"a":"b"},"w":{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}"#,
            r#"{"w":{"dtype":"F16","shape":[2],"data_offsets":[0,4]}}"#,
            r#"{"w":{"dtype":"F32","shape":[2],"data_offsets":[0,4]}}"#,
            r#"{"w":{"dtype":"F32","shape":[1],"data_offsets":[0,8]}}"#,
        ] {
            let bytes = build_minimal_safetensors(bad_hdr, &[1.0]);
            assert!(
                parse_safetensors_views(&bytes).is_none(),
                "Malformed safetensors header must be rejected: {bad_hdr}"
            );
        }
    }
}
