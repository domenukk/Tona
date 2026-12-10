//! Exact NAM activation and gating/blending functions (`no_std + alloc` + `wide::f32x8`).

use alloc::{format, vec, vec::Vec};

use libm::{expf, fabsf, tanhf};
use wide::f32x8;

use super::{
    layers::{PlanarSlice, PlanarSliceMut},
    schema::{
        ActivationConfigJson, DEFAULT_HARDTANH_MAX_VAL, DEFAULT_HARDTANH_MIN_VAL,
        DEFAULT_LEAKY_SLOPE, NamError,
    },
};

const FAST_TANH_C0: f32 = 2.455_507_5;
const FAST_TANH_C1: f32 = 0.893_229_84;
const FAST_TANH_C2: f32 = 0.821_226_66;
const FAST_TANH_D0: f32 = 2.445_066_5;
const FAST_TANH_D1: f32 = 0.814_642_7;
const HARDSWISH_OFFSET: f32 = 3.0;
const HARDSWISH_MAX: f32 = 6.0;
const HARDSWISH_INV_SIX: f32 = 1.0 / 6.0;
const SIMD_LANES: usize = 8;

/// Rational `fast_tanh` matching `NeuralAmpModelerCore/NAM/activations.h:91-98`.
#[inline]
#[must_use]
pub fn nam_fast_tanh(x: f32) -> f32 {
    let ax = fabsf(x);
    let x2 = x * x;
    let num = x * (FAST_TANH_C0 + FAST_TANH_C0 * ax + (FAST_TANH_C1 + FAST_TANH_C2 * ax) * x2);
    let den = FAST_TANH_D0 + (FAST_TANH_D0 + x2) * fabsf(x + FAST_TANH_D1 * x * ax);
    num / den
}

/// Rational `fast_sigmoid` matching `NeuralAmpModelerCore/NAM/activations.h:100-103`.
#[inline]
#[must_use]
pub fn nam_fast_sigmoid(x: f32) -> f32 {
    f32::midpoint(nam_fast_tanh(x * 0.5), 1.0)
}

/// Exact logistic sigmoid `1 / (1 + exp(-x))`.
#[inline]
#[must_use]
pub fn exact_sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + expf(-x))
}

/// Supported per-layer gating modes in `WaveNet`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatingMode {
    /// Standard single-branch activation (`out = primary(z)`).
    None,
    /// Multiplicative gating (`out = primary(z_top) * secondary(z_bot)`).
    Gated,
    /// Convex residual blending (`alpha = secondary(z_bot); out = alpha * primary(z_top) + (1 - alpha) * z_top`).
    Blended,
}

impl GatingMode {
    /// Parses a JSON `"gating_mode"` string (`"none" | "gated" | "blended"`).
    ///
    /// # Errors
    ///
    /// Returns [`NamError::InvalidConfig`] when `raw` is not a recognized gating mode.
    pub fn parse(raw: &str) -> Result<Self, NamError> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "none" | "" => Ok(Self::None),
            "gated" => Ok(Self::Gated),
            "blended" => Ok(Self::Blended),
            _ => Err(NamError::InvalidConfig(format!(
                "unsupported WaveNet gating_mode '{raw}'"
            ))),
        }
    }

    /// Returns `true` when the layer pre-activation has `2 * bottleneck` channels.
    #[inline]
    #[must_use]
    pub const fn uses_double_channels(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Compiled activation function supporting planar channel-major slices.
#[derive(Debug, Clone, PartialEq)]
pub enum NamActivation {
    /// Pass-through identity.
    Identity,
    /// Hyperbolic tangent (`tanhf`).
    Tanh,
    /// Rational Padé-like `fast_tanh`.
    Fasttanh,
    /// Clamped identity `[-1, 1]`.
    Hardtanh,
    /// Rectified linear unit `max(0, x)`.
    Relu,
    /// Leaky `ReLU` with uniform negative slope.
    LeakyRelu { negative_slope: f32 },
    /// Parametric `ReLU` with per-channel negative slopes (or scalar broadcast).
    Prelu { slopes: Vec<f32> },
    /// Logistic sigmoid.
    Sigmoid,
    /// Swish / `SiLU` `x * sigmoid(x)`.
    Silu,
    /// `Hardswish` `x * clamp(x + 3, 0, 6) / 6`.
    Hardswish,
    /// Piecewise-linear leaky hardtanh.
    LeakyHardtanh {
        min_val: f32,
        max_val: f32,
        min_slope: f32,
        max_slope: f32,
    },
    /// `Softsign` `x / (1 + |x|)`.
    Softsign,
}

impl NamActivation {
    /// Compiles a JSON activation descriptor into [`NamActivation`].
    ///
    /// # Errors
    ///
    /// Returns [`NamError::InvalidConfig`] when the activation type is unsupported,
    /// parameters are non-finite, `PReLU` slopes have invalid length, or `min_val > max_val`.
    pub fn from_json(
        cfg: &ActivationConfigJson,
        expected_channels: usize,
    ) -> Result<Self, NamError> {
        match cfg {
            ActivationConfigJson::Name(name) => Self::from_name_only(name),
            ActivationConfigJson::Object(obj) => {
                let key = obj.kind.trim();
                match key {
                    "Tanh" => Ok(Self::Tanh),
                    "Fasttanh" => Ok(Self::Fasttanh),
                    "Hardtanh" => Ok(Self::Hardtanh),
                    "ReLU" => Ok(Self::Relu),
                    "LeakyReLU" => {
                        let slope = obj.negative_slope.unwrap_or(DEFAULT_LEAKY_SLOPE);
                        validate_finite(slope, "LeakyReLU.negative_slope")?;
                        Ok(Self::LeakyRelu {
                            negative_slope: slope,
                        })
                    }
                    "PReLU" => {
                        let slopes = if let Some(list) = &obj.negative_slopes {
                            if list.is_empty() {
                                return Err(NamError::InvalidConfig(alloc::string::String::from(
                                    "PReLU.negative_slopes must be non-empty",
                                )));
                            }
                            for &s in list {
                                validate_finite(s, "PReLU.negative_slopes")?;
                            }
                            if list.len() != 1
                                && expected_channels > 0
                                && list.len() != expected_channels
                            {
                                return Err(NamError::InvalidConfig(format!(
                                    "PReLU.negative_slopes length {} != channels {expected_channels}",
                                    list.len()
                                )));
                            }
                            list.clone()
                        } else {
                            let s = obj.negative_slope.unwrap_or(DEFAULT_LEAKY_SLOPE);
                            validate_finite(s, "PReLU.negative_slope")?;
                            vec![s]
                        };
                        Ok(Self::Prelu { slopes })
                    }
                    "Sigmoid" => Ok(Self::Sigmoid),
                    "SiLU" | "Swish" => Ok(Self::Silu),
                    "Hardswish" => Ok(Self::Hardswish),
                    "LeakyHardtanh" | "LeakyHardTanh" => {
                        let min_val = obj.min_val.unwrap_or(DEFAULT_HARDTANH_MIN_VAL);
                        let max_val = obj.max_val.unwrap_or(DEFAULT_HARDTANH_MAX_VAL);
                        let min_slope = obj.min_slope.unwrap_or(DEFAULT_LEAKY_SLOPE);
                        let max_slope = obj.max_slope.unwrap_or(DEFAULT_LEAKY_SLOPE);
                        validate_finite(min_val, "LeakyHardtanh.min_val")?;
                        validate_finite(max_val, "LeakyHardtanh.max_val")?;
                        validate_finite(min_slope, "LeakyHardtanh.min_slope")?;
                        validate_finite(max_slope, "LeakyHardtanh.max_slope")?;
                        if min_val > max_val {
                            return Err(NamError::InvalidConfig(format!(
                                "LeakyHardtanh min_val ({min_val}) > max_val ({max_val})"
                            )));
                        }
                        Ok(Self::LeakyHardtanh {
                            min_val,
                            max_val,
                            min_slope,
                            max_slope,
                        })
                    }
                    "Softsign" => Ok(Self::Softsign),
                    other => Err(NamError::InvalidConfig(format!(
                        "unsupported NAM activation type '{other}'"
                    ))),
                }
            }
        }
    }

    fn from_name_only(name: &str) -> Result<Self, NamError> {
        match name.trim() {
            "Tanh" => Ok(Self::Tanh),
            "Fasttanh" => Ok(Self::Fasttanh),
            "Hardtanh" => Ok(Self::Hardtanh),
            "ReLU" => Ok(Self::Relu),
            "LeakyReLU" => Ok(Self::LeakyRelu {
                negative_slope: DEFAULT_LEAKY_SLOPE,
            }),
            "PReLU" => Ok(Self::Prelu {
                slopes: vec![DEFAULT_LEAKY_SLOPE],
            }),
            "Sigmoid" => Ok(Self::Sigmoid),
            "SiLU" | "Swish" => Ok(Self::Silu),
            "Hardswish" => Ok(Self::Hardswish),
            "LeakyHardtanh" | "LeakyHardTanh" => Ok(Self::LeakyHardtanh {
                min_val: DEFAULT_HARDTANH_MIN_VAL,
                max_val: DEFAULT_HARDTANH_MAX_VAL,
                min_slope: DEFAULT_LEAKY_SLOPE,
                max_slope: DEFAULT_LEAKY_SLOPE,
            }),
            "Softsign" => Ok(Self::Softsign),
            other => Err(NamError::InvalidConfig(format!(
                "unsupported NAM activation '{other}'"
            ))),
        }
    }

    /// Slices per-channel `PReLU` parameters when slimming a `WaveNet` to `slim_channels`.
    #[must_use]
    pub fn slice_channels(&self, slim_channels: usize) -> Self {
        match self {
            Self::Prelu { slopes } if slopes.len() > 1 => Self::Prelu {
                slopes: slopes[..slim_channels.min(slopes.len())].to_vec(),
            },
            other => other.clone(),
        }
    }

    /// Evaluates one scalar sample at channel index `ch`.
    #[inline]
    #[must_use]
    pub fn eval_scalar(&self, ch: usize, x: f32) -> f32 {
        match self {
            Self::Identity => x,
            Self::Tanh => tanhf(x),
            Self::Fasttanh => nam_fast_tanh(x),
            Self::Hardtanh => x.clamp(DEFAULT_HARDTANH_MIN_VAL, DEFAULT_HARDTANH_MAX_VAL),
            Self::Relu => {
                if x > 0.0 {
                    x
                } else {
                    0.0
                }
            }
            Self::LeakyRelu { negative_slope } => {
                if x > 0.0 {
                    x
                } else {
                    *negative_slope * x
                }
            }
            Self::Prelu { slopes } => {
                let slope = if slopes.len() == 1 {
                    slopes[0]
                } else {
                    slopes[ch % slopes.len()]
                };
                if x > 0.0 { x } else { slope * x }
            }
            Self::Sigmoid => exact_sigmoid(x),
            Self::Silu => x * exact_sigmoid(x),
            Self::Hardswish => {
                x * (x + HARDSWISH_OFFSET).clamp(0.0, HARDSWISH_MAX) * HARDSWISH_INV_SIX
            }
            Self::LeakyHardtanh {
                min_val,
                max_val,
                min_slope,
                max_slope,
            } => {
                if x < *min_val {
                    (x - *min_val) * *min_slope + *min_val
                } else if x > *max_val {
                    (x - *max_val) * *max_slope + *max_val
                } else {
                    x
                }
            }
            Self::Softsign => x / (1.0 + fabsf(x)),
        }
    }

    /// Applies this activation in place over one channel plane `row[..frames]`.
    pub fn apply_plane_in_place(&self, ch: usize, row: &mut [f32]) {
        match self {
            Self::Identity => {}
            Self::Relu => apply_relu_simd(row),
            Self::LeakyRelu { negative_slope } => apply_leaky_relu_simd(row, *negative_slope),
            Self::Prelu { slopes } => {
                let slope = if slopes.len() == 1 {
                    slopes[0]
                } else {
                    slopes[ch % slopes.len()]
                };
                apply_leaky_relu_simd(row, slope);
            }
            Self::Hardtanh => apply_hardtanh_simd(row),
            Self::Hardswish => apply_hardswish_simd(row),
            Self::Softsign => apply_softsign_simd(row),
            Self::Tanh => {
                for v in row {
                    *v = tanhf(*v);
                }
            }
            Self::Fasttanh => {
                for v in row {
                    *v = nam_fast_tanh(*v);
                }
            }
            Self::Sigmoid => {
                for v in row {
                    *v = exact_sigmoid(*v);
                }
            }
            Self::Silu => {
                for v in row {
                    *v = *v * exact_sigmoid(*v);
                }
            }
            Self::LeakyHardtanh {
                min_val,
                max_val,
                min_slope,
                max_slope,
            } => {
                for v in row {
                    let x = *v;
                    *v = if x < *min_val {
                        (x - *min_val) * *min_slope + *min_val
                    } else if x > *max_val {
                        (x - *max_val) * *max_slope + *max_val
                    } else {
                        x
                    };
                }
            }
        }
    }
}

/// Applies SIMD `LeakyReLU(slope)` in place on a contiguous float plane.
#[inline]
pub fn apply_leaky_relu_simd(row: &mut [f32], slope: f32) {
    let zero = f32x8::ZERO;
    let slope_v = f32x8::splat(slope);
    let (chunks, rem) = row.as_chunks_mut::<SIMD_LANES>();
    for chunk in chunks {
        let x = f32x8::from(*chunk);
        let y = x.simd_gt(zero).select(x, x * slope_v);
        *chunk = y.to_array();
    }
    for v in rem {
        if *v <= 0.0 {
            *v *= slope;
        }
    }
}

#[inline]
fn apply_relu_simd(row: &mut [f32]) {
    let zero = f32x8::ZERO;
    let (chunks, rem) = row.as_chunks_mut::<SIMD_LANES>();
    for chunk in chunks {
        let x = f32x8::from(*chunk);
        let y = x.simd_gt(zero).select(x, zero);
        *chunk = y.to_array();
    }
    for v in rem {
        if *v <= 0.0 {
            *v = 0.0;
        }
    }
}

#[inline]
fn apply_hardtanh_simd(row: &mut [f32]) {
    let lo = f32x8::splat(DEFAULT_HARDTANH_MIN_VAL);
    let hi = f32x8::splat(DEFAULT_HARDTANH_MAX_VAL);
    let (chunks, rem) = row.as_chunks_mut::<SIMD_LANES>();
    for chunk in chunks {
        let x = f32x8::from(*chunk);
        let clamped_lo = x.simd_lt(lo).select(lo, x);
        let y = clamped_lo.simd_gt(hi).select(hi, clamped_lo);
        *chunk = y.to_array();
    }
    for v in rem {
        *v = v.clamp(DEFAULT_HARDTANH_MIN_VAL, DEFAULT_HARDTANH_MAX_VAL);
    }
}

#[inline]
fn apply_hardswish_simd(row: &mut [f32]) {
    let zero = f32x8::ZERO;
    let offset = f32x8::splat(HARDSWISH_OFFSET);
    let six = f32x8::splat(HARDSWISH_MAX);
    let inv_six = f32x8::splat(HARDSWISH_INV_SIX);
    let (chunks, rem) = row.as_chunks_mut::<SIMD_LANES>();
    for chunk in chunks {
        let x = f32x8::from(*chunk);
        let shifted = x + offset;
        let lo = shifted.simd_lt(zero).select(zero, shifted);
        let hi = lo.simd_gt(six).select(six, lo);
        let y = x * hi * inv_six;
        *chunk = y.to_array();
    }
    for v in rem {
        let x = *v;
        *v = x * (x + HARDSWISH_OFFSET).clamp(0.0, HARDSWISH_MAX) * HARDSWISH_INV_SIX;
    }
}

#[inline]
fn apply_softsign_simd(row: &mut [f32]) {
    let one = f32x8::ONE;
    let (chunks, rem) = row.as_chunks_mut::<SIMD_LANES>();
    for chunk in chunks {
        let x = f32x8::from(*chunk);
        let y = x / (one + x.abs());
        *chunk = y.to_array();
    }
    for v in rem {
        *v = *v / (1.0 + fabsf(*v));
    }
}

/// Primary/secondary activation pairing for one `WaveNet` layer.
#[derive(Debug, Clone, Copy)]
pub struct LayerActivationSpec<'a> {
    /// Gating mode (`none`, `gated`, or `blended`).
    pub mode: GatingMode,
    /// Primary branch activation.
    pub primary: &'a NamActivation,
    /// Secondary branch activation (used for `gated` and `blended` modes).
    pub secondary: &'a NamActivation,
}

/// Applies primary/secondary activation pairing from planar `(B_g × stride)` into `(B × stride)`.
pub fn apply_layer_activation(
    spec: LayerActivationSpec<'_>,
    z_in: PlanarSlice<'_>,
    z_out: PlanarSliceMut<'_>,
    bottleneck: usize,
    frames: usize,
) {
    match spec.mode {
        GatingMode::None => {
            for ch in 0..bottleneck {
                let dst = &mut z_out.data[ch * z_out.stride..ch * z_out.stride + frames];
                dst.copy_from_slice(&z_in.data[ch * z_in.stride..ch * z_in.stride + frames]);
                spec.primary.apply_plane_in_place(ch, dst);
            }
        }
        GatingMode::Gated => {
            for ch in 0..bottleneck {
                let top = &z_in.data[ch * z_in.stride..ch * z_in.stride + frames];
                let bot = &z_in.data
                    [(ch + bottleneck) * z_in.stride..(ch + bottleneck) * z_in.stride + frames];
                let dst = &mut z_out.data[ch * z_out.stride..ch * z_out.stride + frames];
                for t in 0..frames {
                    dst[t] = spec.primary.eval_scalar(ch, top[t])
                        * spec.secondary.eval_scalar(ch, bot[t]);
                }
            }
        }
        GatingMode::Blended => {
            for ch in 0..bottleneck {
                let top = &z_in.data[ch * z_in.stride..ch * z_in.stride + frames];
                let bot = &z_in.data
                    [(ch + bottleneck) * z_in.stride..(ch + bottleneck) * z_in.stride + frames];
                let dst = &mut z_out.data[ch * z_out.stride..ch * z_out.stride + frames];
                for t in 0..frames {
                    let x = top[t];
                    let alpha = spec.secondary.eval_scalar(ch, bot[t]);
                    dst[t] = alpha * spec.primary.eval_scalar(ch, x) + (1.0 - alpha) * x;
                }
            }
        }
    }
}

fn validate_finite(value: f32, field_name: &str) -> Result<(), NamError> {
    if !value.is_finite() {
        return Err(NamError::InvalidConfig(format!(
            "{field_name} must be finite, got {value}"
        )));
    }
    Ok(())
}
