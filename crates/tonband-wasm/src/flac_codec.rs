//! Pure-Rust FLAC encoder (`try_encode_flac` / `encode_flac`) and WASM linear-memory handle.

use wasm_bindgen::prelude::*;

use crate::{
    TonbandWasmError,
    constants::{MAX_FLAC_SAMPLE_RATE_HZ, MIN_FLAC_SAMPLE_RATE_HZ, VALID_FLAC_BIT_DEPTHS},
};

/// Returns the active WebAssembly linear memory handle, or `undefined` on native targets.
///
/// Enables zero-copy `Float32Array` views over `planar_left_ptr`, `planar_right_ptr`, and
/// `telemetry_f32_ptr` inside an `AudioWorkletProcessor`.
#[must_use]
#[wasm_bindgen]
pub fn wasm_linear_memory() -> JsValue {
    #[cfg(target_arch = "wasm32")]
    {
        wasm_bindgen::memory()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        <JsValue as Default>::default()
    }
}

/// Converts a normalized (`-1.0..=1.0`) float sample to a signed integer of the
/// given bit depth using half-toward-+infinity rounding matching JS `Math.round`.
pub fn to_int(sample: f32, max_val: f64, min_magnitude: f64) -> i32 {
    if !sample.is_finite() {
        return 0;
    }
    let s = f64::from(sample).clamp(-1.0, 1.0);
    let scaled = if s < 0.0 {
        s * min_magnitude
    } else {
        s * max_val
    };
    (scaled + 0.5).floor() as i32
}

/// Fallible pure-Rust FLAC encoder validating `bits_per_sample` (`8 | 16 | 24`) and
/// `sample_rate` (`1..=96000` Hz) without integer shift or `flacenc` verification panics.
///
/// # Errors
///
/// Returns [`TonbandWasmError::InvalidFlacBitDepth`] for unsupported bit depths,
/// [`TonbandWasmError::InvalidSampleRateHz`] for out-of-range sample rates (`0` or `> 96000`), or
/// [`TonbandWasmError::FlacEncoding`] if `flacenc` fails.
pub fn try_encode_flac(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    bits_per_sample: u32,
) -> Result<Vec<u8>, TonbandWasmError> {
    if !VALID_FLAC_BIT_DEPTHS.contains(&bits_per_sample) {
        return Err(TonbandWasmError::InvalidFlacBitDepth(bits_per_sample));
    }
    if !(MIN_FLAC_SAMPLE_RATE_HZ..=MAX_FLAC_SAMPLE_RATE_HZ).contains(&sample_rate) {
        return Err(TonbandWasmError::InvalidSampleRateHz(sample_rate));
    }
    let channels = if right.is_empty() { 1usize } else { 2usize };
    let bps = bits_per_sample as usize;
    let shift = bits_per_sample - 1;
    let min_magnitude = (1_i64 << shift) as f64;
    let max_val = min_magnitude - 1.0;
    let frames = if channels == 2 {
        left.len().max(right.len())
    } else {
        left.len()
    };

    let mut samples = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        let l = left.get(i).copied().unwrap_or(0.0);
        samples.push(to_int(l, max_val, min_magnitude));
        if channels == 2 {
            let r = right.get(i).copied().unwrap_or(0.0);
            samples.push(to_int(r, max_val, min_magnitude));
        }
    }

    audio_engine::io::encode_fixed_flac_bytes(&samples, channels, bps, sample_rate, None)
        .map_err(|err| TonbandWasmError::FlacEncoding(err.to_string()))
}

/// Encodes planar mono or stereo `f32` PCM (`-1.0..=1.0`) to a lossless FLAC byte stream.
///
/// Pass an empty `right` slice for mono encoding (when `right` is non-empty, shorter channels are
/// zero-padded to match the longer channel). Supported `bits_per_sample` values are `8`, `16`,
/// and `24`, and `sample_rate` must be within `1..=96000` Hz. Returns an empty `Uint8Array` and
/// logs a warning if the format parameters are out of range.
#[must_use]
#[wasm_bindgen]
pub fn encode_flac(left: &[f32], right: &[f32], sample_rate: u32, bits_per_sample: u32) -> Vec<u8> {
    match try_encode_flac(left, right, sample_rate, bits_per_sample) {
        Ok(bytes) => bytes,
        Err(err) => {
            audio_engine::logging::warn!("[tonband_wasm] encode_flac rejected input: {err}");
            Vec::new()
        }
    }
}

/// Encodes planar mono or stereo `f32` PCM (`-1.0..=1.0`) to a lossless FLAC byte stream
/// (`fLaC` header), matching the `encode_pcm_to_wav16_wasm` naming convention.
#[must_use]
#[wasm_bindgen]
pub fn encode_pcm_to_flac_wasm(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    bits_per_sample: u32,
) -> Vec<u8> {
    encode_flac(left, right, sample_rate, bits_per_sample)
}
