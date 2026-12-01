//! Reversible Integer Color Transform (`YCoCg-R` + Alpha) for Remote GUI Streaming.
//!
//! Maps RGBA8 pixels into decorrelated Luma (`Y`), Orange Chroma (`Co`), Green Chroma (`Cg`),
//! and Alpha (`A`) using 100% integer lifting operations with zero floating-point rounding.
//! Guarantees bit-exact lossless reconstruction when `quant_shift == 0`, and supports
//! perceptual chroma/luma dead-zone quantization when `quant_shift > 0`.

use serde::{Deserialize, Serialize};

/// Reversible integer `YCoCg-R` + Alpha pixel representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct YCoCgRAlpha {
    /// Luma channel in `[0, 255]`.
    pub y: i16,
    /// Orange chrominance channel in `[-255, 255]`.
    pub co: i16,
    /// Green chrominance channel in `[-255, 255]`.
    pub cg: i16,
    /// Alpha channel in `[0, 255]`.
    pub a: u8,
}

/// Forward reversible lifting transform from `[R, G, B, A]` to `YCoCgRAlpha`.
///
/// When `quant_shift == 0`, this transform is strictly lossless across all $256^3$ RGB triples.
/// When `quant_shift > 0`, chroma (`Co`, `Cg`) is quantized by `quant_shift` bits and luma (`Y`)
/// by `quant_shift / 2` bits.
#[inline]
#[must_use]
pub fn rgba_to_ycocgr(rgba: [u8; 4], quant_shift: u8) -> YCoCgRAlpha {
    let r = i16::from(rgba[0]);
    let g = i16::from(rgba[1]);
    let b = i16::from(rgba[2]);
    let a = rgba[3];

    let co = r - b;
    let t = b + (co >> 1);
    let cg = g - t;
    let y = t + (cg >> 1);

    if quant_shift == 0 {
        YCoCgRAlpha { y, co, cg, a }
    } else {
        let c_shift = quant_shift.min(6);
        let y_shift = (c_shift >> 1).min(4);
        YCoCgRAlpha {
            y: y >> y_shift,
            co: co >> c_shift,
            cg: cg >> c_shift,
            a,
        }
    }
}

/// Inverse reversible lifting transform from `YCoCgRAlpha` back to `[R, G, B, A]`.
#[inline]
#[must_use]
pub fn ycocgr_to_rgba(px: YCoCgRAlpha, quant_shift: u8) -> [u8; 4] {
    let (y, co, cg) = if quant_shift == 0 {
        (px.y, px.co, px.cg)
    } else {
        let c_shift = quant_shift.min(6);
        let y_shift = (c_shift >> 1).min(4);
        (px.y << y_shift, px.co << c_shift, px.cg << c_shift)
    };

    let t = y - (cg >> 1);
    let g = cg + t;
    let b = t - (co >> 1);
    let r = b + co;

    [
        r.clamp(0, 255) as u8,
        g.clamp(0, 255) as u8,
        b.clamp(0, 255) as u8,
        px.a,
    ]
}

/// Quantizes an RGBA8 pixel in `YCoCg-R` space and reconstructs `[R, G, B, A]`.
///
/// Keeps encoder and decoder reference buffers bit-identical under `PerceptualNearLossless`.
#[inline]
#[must_use]
pub fn quantize_rgba_ycocgr(rgba: [u8; 4], quant_shift: u8) -> [u8; 4] {
    if quant_shift == 0 {
        rgba
    } else {
        ycocgr_to_rgba(rgba_to_ycocgr(rgba, quant_shift), quant_shift)
    }
}
