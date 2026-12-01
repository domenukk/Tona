//! Perceptual color math (`sRGB`, linear RGB, `OKLab`, `OKLCH`), alpha compositing,
//! WCAG 2.2 contrast ratios, APCA (`Lc`) lightness contrast, and automatic contrast enforcement.

use serde::{Deserialize, Serialize};

const SRGB_LINEAR_THRESHOLD: f32 = 0.040_45;
const LINEAR_SRGB_THRESHOLD: f32 = 0.003_130_8;
const RAD_TO_DEG: f32 = 180.0 / core::f32::consts::PI;
const DEG_TO_RAD: f32 = core::f32::consts::PI / 180.0;
const LUT_STEPS: usize = 1024;
const LUT_SCALE: f32 = 1024.0;
const LOG2_E: f32 = core::f32::consts::LOG2_E;
const LN_2: f32 = core::f32::consts::LN_2;

const fn const_ln_f64(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut mantissa = x;
    let mut exp = 0_i32;
    loop {
        if mantissa < core::f64::consts::SQRT_2 {
            break;
        }
        mantissa *= 0.5;
        exp += 1;
    }
    loop {
        if mantissa >= core::f64::consts::FRAC_1_SQRT_2 {
            break;
        }
        mantissa *= 2.0;
        exp -= 1;
    }
    let ratio = (mantissa - 1.0) / (mantissa + 1.0);
    let ratio_sq = ratio * ratio;
    let mut term = ratio;
    let mut sum = ratio;
    let mut denom = 3.0;
    let mut step = 0_u8;
    while step < 10 {
        term *= ratio_sq;
        sum += term / denom;
        denom += 2.0;
        step += 1;
    }
    2.0 * sum + (exp as f64) * core::f64::consts::LN_2
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "Compile-time LUT exponent |y / ln 2| < 20 fits cleanly in i32"
)]
const fn const_exp_f64(y: f64) -> f64 {
    let scaled = y / core::f64::consts::LN_2;
    let exp_int = if scaled >= 0.0 {
        (scaled + 0.5) as i32
    } else {
        (scaled - 0.5) as i32
    };
    let rem = y - (exp_int as f64) * core::f64::consts::LN_2;
    let mut term = 1.0;
    let mut sum = 1.0;
    let mut degree = 1_u8;
    while degree <= 18 {
        term *= rem / (degree as f64);
        sum += term;
        degree += 1;
    }
    let mut scale = 1.0;
    if exp_int > 0 {
        let mut step = 0;
        while step < exp_int {
            scale *= 2.0;
            step += 1;
        }
    } else if exp_int < 0 {
        let mut step = 0;
        while step < -exp_int {
            scale *= 0.5;
            step += 1;
        }
    }
    sum * scale
}

const fn const_pow_f64(base: f64, exp: f64) -> f64 {
    if base <= 0.0 {
        0.0
    } else {
        const_exp_f64(exp * const_ln_f64(base))
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    reason = "Compile-time LUT index is bounded by while idx <= LUT_STEPS on [f32; LUT_STEPS + 1]"
)]
const fn build_srgb_to_linear_lut() -> [f32; LUT_STEPS + 1] {
    let mut table = [0.0_f32; LUT_STEPS + 1];
    let mut idx = 0_u16;
    while (idx as usize) <= LUT_STEPS {
        let chan = (idx as f64) / 1024.0;
        let lin = if chan <= 0.040_45 {
            chan / 12.92
        } else {
            const_pow_f64((chan + 0.055) / 1.055, 2.4)
        };
        table[idx as usize] = lin as f32;
        idx += 1;
    }
    table
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    reason = "Compile-time LUT index is bounded by while idx <= LUT_STEPS on [f32; LUT_STEPS + 1]"
)]
const fn build_linear_to_srgb_sqrt_lut() -> [f32; LUT_STEPS + 1] {
    let mut table = [0.0_f32; LUT_STEPS + 1];
    let mut idx = 0_u16;
    while (idx as usize) <= LUT_STEPS {
        let root = (idx as f64) / 1024.0;
        let chan = root * root;
        let srgb = if chan <= 0.003_130_8 {
            chan * 12.92
        } else {
            1.055 * const_pow_f64(chan, 1.0 / 2.4) - 0.055
        };
        table[idx as usize] = srgb as f32;
        idx += 1;
    }
    table
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    reason = "Compile-time LUT index is bounded by while idx <= LUT_STEPS on [f32; LUT_STEPS + 1]"
)]
const fn build_pow24_lut() -> [f32; LUT_STEPS + 1] {
    let mut table = [0.0_f32; LUT_STEPS + 1];
    let mut idx = 0_u16;
    while (idx as usize) <= LUT_STEPS {
        let chan = (idx as f64) / 1024.0;
        table[idx as usize] = const_pow_f64(chan, 2.4) as f32;
        idx += 1;
    }
    table
}

static SRGB_TO_LINEAR_LUT: [f32; LUT_STEPS + 1] = build_srgb_to_linear_lut();
static LINEAR_TO_SRGB_SQRT_LUT: [f32; LUT_STEPS + 1] = build_linear_to_srgb_sqrt_lut();
static POW24_LUT: [f32; LUT_STEPS + 1] = build_pow24_lut();

#[inline]
const fn hex_nibble_char(nibble: usize) -> char {
    match nibble & 0xF {
        0 => '0',
        1 => '1',
        2 => '2',
        3 => '3',
        4 => '4',
        5 => '5',
        6 => '6',
        7 => '7',
        8 => '8',
        9 => '9',
        10 => 'A',
        11 => 'B',
        12 => 'C',
        13 => 'D',
        14 => 'E',
        _ => 'F',
    }
}

/// Sanitized sRGBA color with channels in `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RgbaColor {
    /// Red channel in sRGB `[0.0, 1.0]`.
    pub r: f32,
    /// Green channel in sRGB `[0.0, 1.0]`.
    pub g: f32,
    /// Blue channel in sRGB `[0.0, 1.0]`.
    pub b: f32,
    /// Alpha opacity in `[0.0, 1.0]`.
    pub a: f32,
}

impl Default for RgbaColor {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

impl RgbaColor {
    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    /// Opaque white.
    pub const WHITE: Self = Self::rgb(1.0, 1.0, 1.0);
    /// Opaque black.
    pub const BLACK: Self = Self::rgb(0.0, 0.0, 0.0);

    /// Creates an sRGBA color, clamping non-finite channels safely.
    #[must_use]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            r: clamp01(r),
            g: clamp01(g),
            b: clamp01(b),
            a: clamp01(a),
        }
    }

    /// Creates an opaque sRGB color.
    #[must_use]
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self::new(r, g, b, 1.0)
    }

    /// Creates a color from 8-bit sRGBA components.
    #[must_use]
    pub const fn from_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::new(
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
            a as f32 / 255.0,
        )
    }

    /// Parses `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA` hex strings.
    #[must_use]
    pub fn from_hex(hex: &str) -> Option<Self> {
        let trimmed = hex.strip_prefix('#').unwrap_or(hex);
        let nibble = |byte_val: u8| -> Option<u8> {
            match byte_val {
                b'0'..=b'9' => Some(byte_val - b'0'),
                b'a'..=b'f' => Some(byte_val - b'a' + 10),
                b'A'..=b'F' => Some(byte_val - b'A' + 10),
                _ => None,
            }
        };
        let byte = |hi: u8, lo: u8| -> Option<u8> { Some((nibble(hi)? << 4) | nibble(lo)?) };
        match *trimmed.as_bytes() {
            [rh, gh, bh] => Some(Self::from_u8(
                nibble(rh)? * 17,
                nibble(gh)? * 17,
                nibble(bh)? * 17,
                255,
            )),
            [rh, gh, bh, ah] => Some(Self::from_u8(
                nibble(rh)? * 17,
                nibble(gh)? * 17,
                nibble(bh)? * 17,
                nibble(ah)? * 17,
            )),
            [r0, r1, g0, g1, b0, b1] => Some(Self::from_u8(
                byte(r0, r1)?,
                byte(g0, g1)?,
                byte(b0, b1)?,
                255,
            )),
            [r0, r1, g0, g1, b0, b1, a0, a1] => Some(Self::from_u8(
                byte(r0, r1)?,
                byte(g0, g1)?,
                byte(b0, b1)?,
                byte(a0, a1)?,
            )),
            _ => None,
        }
    }

    /// Formats this color as `#RRGGBB` (when opaque) or `#RRGGBBAA`.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Channels are clamped to [0.0, 1.0], so (c * 255.0 + 0.5) fits in 0..=255"
    )]
    pub fn to_hex_string(self) -> alloc::string::String {
        let red = (clamp01(self.r) * 255.0 + 0.5) as usize;
        let green = (clamp01(self.g) * 255.0 + 0.5) as usize;
        let blue = (clamp01(self.b) * 255.0 + 0.5) as usize;
        let alpha = (clamp01(self.a) * 255.0 + 0.5) as usize;
        let mut out = alloc::string::String::with_capacity(if alpha >= 255 { 7 } else { 9 });
        out.push('#');
        out.push(hex_nibble_char(red >> 4));
        out.push(hex_nibble_char(red));
        out.push(hex_nibble_char(green >> 4));
        out.push(hex_nibble_char(green));
        out.push(hex_nibble_char(blue >> 4));
        out.push(hex_nibble_char(blue));
        if alpha < 255 {
            out.push(hex_nibble_char(alpha >> 4));
            out.push(hex_nibble_char(alpha));
        }
        out
    }

    /// Returns a copy of this color with a new alpha value.
    #[must_use]
    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self::new(self.r, self.g, self.b, alpha)
    }

    /// Scales alpha multiplicatively (used by `SubtreeOpacity`).
    #[must_use]
    pub const fn mul_alpha(self, factor: f32) -> Self {
        Self::new(self.r, self.g, self.b, self.a * clamp01(factor))
    }

    /// Converts sRGBA into linear light RGBA.
    #[must_use]
    pub fn to_linear(self) -> LinearRgbaColor {
        LinearRgbaColor {
            r: srgb_to_linear(self.r),
            g: srgb_to_linear(self.g),
            b: srgb_to_linear(self.b),
            a: clamp01(self.a),
        }
    }

    /// Converts sRGBA into perceptual `OKLab`.
    #[must_use]
    pub fn to_oklab(self) -> OklabColor {
        self.to_linear().to_oklab()
    }

    /// Converts sRGBA into cylindrical `OKLCH`.
    #[must_use]
    pub fn to_oklch(self) -> OklchColor {
        self.to_oklab().to_oklch()
    }

    /// Perceptually smooth `OKLab` interpolation between `self` and `other`.
    #[must_use]
    pub fn lerp_oklab(self, other: Self, t: f32) -> Self {
        let t = clamp01(t);
        if t <= 0.0 || self == other {
            return self;
        }
        if t >= 1.0 {
            return other;
        }
        self.to_oklab().lerp(other.to_oklab(), t).to_rgba()
    }

    /// Porter-Duff source-over compositing (`self` over `backdrop`) in linear light.
    #[must_use]
    pub fn over(self, backdrop: Self) -> Self {
        if self.a >= 1.0 - 1e-6 {
            return self.with_alpha(1.0);
        }
        if self.a <= 1e-6 {
            return backdrop;
        }
        let fg = self.to_linear();
        let bg = backdrop.to_linear();
        let inv_fg_a = 1.0 - fg.a;
        let out_a = fg.a + bg.a * inv_fg_a;
        if out_a <= 1e-6 {
            return Self::TRANSPARENT;
        }
        let inv = 1.0 / out_a;
        LinearRgbaColor {
            r: (fg.r * fg.a + bg.r * bg.a * inv_fg_a) * inv,
            g: (fg.g * fg.a + bg.g * bg.a * inv_fg_a) * inv,
            b: (fg.b * fg.a + bg.b * bg.a * inv_fg_a) * inv,
            a: out_a,
        }
        .to_rgba()
    }

    /// Applies a non-destructive interaction state overlay (`tint` at `alpha`) over `self`.
    #[must_use]
    pub fn with_state_layer(self, tint: Self, layer_alpha: f32) -> Self {
        tint.with_alpha(clamp01(layer_alpha)).over(self)
    }
}

/// Linear-light RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LinearRgbaColor {
    /// Linear red channel.
    pub r: f32,
    /// Linear green channel.
    pub g: f32,
    /// Linear blue channel.
    pub b: f32,
    /// Alpha channel in `[0.0, 1.0]`.
    pub a: f32,
}

impl LinearRgbaColor {
    /// Converts back into sRGBA with gamut clamping.
    #[must_use]
    pub fn to_rgba(self) -> RgbaColor {
        RgbaColor::new(
            linear_to_srgb(self.r),
            linear_to_srgb(self.g),
            linear_to_srgb(self.b),
            self.a,
        )
    }

    /// Converts linear RGB to Björn Ottosson's `OKLab` space.
    #[must_use]
    pub fn to_oklab(self) -> OklabColor {
        let l_c = 0.412_221_46 * self.r + 0.536_332_55 * self.g + 0.051_445_995 * self.b;
        let m_c = 0.211_903_5 * self.r + 0.680_699_5 * self.g + 0.107_396_96 * self.b;
        let s_c = 0.088_302_46 * self.r + 0.281_718_85 * self.g + 0.629_978_7 * self.b;

        let l_ = fast_cbrtf_nonneg(l_c);
        let m_ = fast_cbrtf_nonneg(m_c);
        let s_ = fast_cbrtf_nonneg(s_c);

        OklabColor {
            l: 0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_,
            a: 1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_,
            b: 0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_,
            alpha: clamp01(self.a),
        }
    }
}

/// Perceptual `OKLab` color with alpha.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OklabColor {
    /// Perceptual lightness in `[0.0, 1.0]`.
    pub l: f32,
    /// Green-red opponent axis.
    pub a: f32,
    /// Blue-yellow opponent axis.
    pub b: f32,
    /// Opacity in `[0.0, 1.0]`.
    pub alpha: f32,
}

impl OklabColor {
    /// Linearly interpolates in perceptual `OKLab` space.
    #[must_use]
    pub const fn lerp(self, other: Self, t: f32) -> Self {
        let t = clamp01(t);
        Self {
            l: self.l + (other.l - self.l) * t,
            a: self.a + (other.a - self.a) * t,
            b: self.b + (other.b - self.b) * t,
            alpha: self.alpha + (other.alpha - self.alpha) * t,
        }
    }

    /// Converts to linear RGB.
    #[must_use]
    pub fn to_linear(self) -> LinearRgbaColor {
        let l_ = self.l + 0.396_337_78 * self.a + 0.215_803_76 * self.b;
        let m_ = self.l - 0.105_561_346 * self.a - 0.063_854_17 * self.b;
        let s_ = self.l - 0.089_484_18 * self.a - 1.291_485_5 * self.b;

        let l = l_ * l_ * l_;
        let m = m_ * m_ * m_;
        let s = s_ * s_ * s_;

        LinearRgbaColor {
            r: 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            g: -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            b: -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
            a: clamp01(self.alpha),
        }
    }

    /// Converts to sRGBA with smooth chroma gamut mapping.
    #[must_use]
    pub fn to_rgba(self) -> RgbaColor {
        self.to_linear().to_rgba()
    }

    /// Converts to cylindrical `OKLCH`.
    #[must_use]
    pub fn to_oklch(self) -> OklchColor {
        let c = fast_sqrtf(self.a * self.a + self.b * self.b);
        let mut h = fast_atan2f(self.b, self.a) * RAD_TO_DEG;
        if h < 0.0 {
            h += 360.0;
        }
        OklchColor {
            l: clamp01(self.l),
            c: c.max(0.0),
            h,
            alpha: clamp01(self.alpha),
        }
    }
}

/// Cylindrical perceptual `OKLCH` color (`l` lightness, `c` chroma, `h` hue degrees, `alpha`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OklchColor {
    /// Perceptual lightness in `[0.0, 1.0]`.
    pub l: f32,
    /// Perceptual chroma in `[0.0, ~0.4]`.
    pub c: f32,
    /// Hue angle in degrees `[0.0, 360.0)`.
    pub h: f32,
    /// Opacity in `[0.0, 1.0]`.
    #[serde(default = "default_alpha_one")]
    pub alpha: f32,
}

const fn default_alpha_one() -> f32 {
    1.0
}

impl OklchColor {
    /// Creates an opaque `OKLCH` color.
    #[must_use]
    pub const fn new(l: f32, c: f32, h: f32) -> Self {
        Self::with_alpha(l, c, h, 1.0)
    }

    /// Creates an `OKLCH` color with explicit alpha.
    #[must_use]
    pub const fn with_alpha(l: f32, c: f32, h: f32, alpha: f32) -> Self {
        let safe_c = if c.is_finite() && c > 0.0 { c } else { 0.0 };
        let safe_h = if h.is_finite() { h } else { 0.0 };
        Self {
            l: clamp01(l),
            c: safe_c,
            h: safe_h,
            alpha: clamp01(alpha),
        }
    }

    /// Converts to `OKLab`.
    #[must_use]
    pub fn to_oklab(self) -> OklabColor {
        let (sin_h, cos_h) = fast_sincosf(self.h * DEG_TO_RAD);
        OklabColor {
            l: clamp01(self.l),
            a: self.c * cos_h,
            b: self.c * sin_h,
            alpha: clamp01(self.alpha),
        }
    }

    /// Converts to gamut-mapped sRGBA using binary chroma compression (preserves hue and lightness).
    #[must_use]
    pub fn to_rgba(self) -> RgbaColor {
        let (sin_h, cos_h) = fast_sincosf(self.h * DEG_TO_RAD);
        oklch_sincos_gamut_linear(self.l, self.c, cos_h, sin_h, self.alpha).to_rgba()
    }
}

#[inline]
fn hue_lms_slopes(cos_h: f32, sin_h: f32) -> (f32, f32, f32) {
    (
        0.396_337_78 * cos_h + 0.215_803_76 * sin_h,
        -0.105_561_346 * cos_h - 0.063_854_17 * sin_h,
        -0.089_484_18 * cos_h - 1.291_485_5 * sin_h,
    )
}

#[inline]
fn oklch_slopes_gamut_linear<const STEPS: usize>(
    safe_l: f32,
    safe_c: f32,
    slopes: (f32, f32, f32),
    safe_a: f32,
) -> LinearRgbaColor {
    let (k_l, k_m, k_s) = slopes;
    let eval_c = |ch: f32| -> LinearRgbaColor {
        let l_ = safe_l + ch * k_l;
        let m_ = safe_l + ch * k_m;
        let s_ = safe_l + ch * k_s;
        let lc = l_ * l_ * l_;
        let mc = m_ * m_ * m_;
        let sc = s_ * s_ * s_;
        LinearRgbaColor {
            r: 4.076_741_7 * lc - 3.307_711_6 * mc + 0.230_969_94 * sc,
            g: -1.268_438 * lc + 2.609_757_4 * mc - 0.341_319_38 * sc,
            b: -0.004_196_086_3 * lc - 0.703_418_6 * mc + 1.707_614_7 * sc,
            a: safe_a,
        }
    };

    let lin = eval_c(safe_c);
    if in_srgb_gamut(lin) {
        return lin;
    }
    let mut lo = 0.0_f32;
    let mut hi = safe_c;
    for _ in 0..STEPS {
        let mid = f32::midpoint(lo, hi);
        if in_srgb_gamut(eval_c(mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    eval_c(lo)
}

#[inline]
fn oklch_sincos_gamut_linear(
    l: f32,
    c: f32,
    cos_h: f32,
    sin_h: f32,
    alpha: f32,
) -> LinearRgbaColor {
    let safe_l = clamp01(l);
    let safe_c = if c.is_finite() && c > 0.0 { c } else { 0.0 };
    let safe_a = clamp01(alpha);
    oklch_slopes_gamut_linear::<10>(safe_l, safe_c, hue_lms_slopes(cos_h, sin_h), safe_a)
}

#[inline]
fn linear_luminance(lin: LinearRgbaColor) -> f32 {
    0.2126 * lin.r + 0.7152 * lin.g + 0.0722 * lin.b
}

#[inline]
fn contrast_from_luminance(l1: f32, l2: f32) -> f32 {
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Computes WCAG 2.2 relative luminance `Y` in `[0.0, 1.0]`.
#[must_use]
pub fn relative_luminance(color: RgbaColor) -> f32 {
    linear_luminance(color.to_linear())
}

#[inline]
pub(crate) fn wcag_ratio_against_linear_bg(
    fg: RgbaColor,
    bg_lin: LinearRgbaColor,
    bg_lum: f32,
) -> f32 {
    let l1 = if fg.a >= 1.0 - 1e-6 {
        linear_luminance(fg.to_linear())
    } else {
        let fg_a = clamp01(fg.a);
        let fg_lin = fg.to_linear();
        let inv_a = 1.0 - fg_a;
        linear_luminance(
            LinearRgbaColor {
                r: clamp01(fg_lin.r * fg_a + bg_lin.r * inv_a),
                g: clamp01(fg_lin.g * fg_a + bg_lin.g * inv_a),
                b: clamp01(fg_lin.b * fg_a + bg_lin.b * inv_a),
                a: 1.0,
            }
            .to_rgba()
            .to_linear(),
        )
    };
    contrast_from_luminance(l1, bg_lum)
}

/// Computes WCAG 2.2 contrast ratio in `[1.0, 21.0]` between `fg` (composited over `bg`) and `bg`.
#[must_use]
pub fn wcag_contrast_ratio(fg: RgbaColor, bg: RgbaColor) -> f32 {
    let bg_lin = bg.with_alpha(1.0).to_linear();
    let bg_lum = linear_luminance(bg_lin);
    wcag_ratio_against_linear_bg(fg, bg_lin, bg_lum)
}

/// Computes perceptual APCA `Lc` lightness contrast (signed `[-108, +106]`; magnitude `>= 60` for body text).
#[must_use]
pub fn apca_contrast_lc(fg: RgbaColor, bg: RgbaColor) -> f32 {
    let bg_opaque = bg.with_alpha(1.0);
    let fg_eff = if fg.a >= 1.0 - 1e-6 {
        fg.with_alpha(1.0)
    } else {
        fg.over(bg_opaque)
    };
    let y_txt = apca_soft_clamp(apca_y(fg_eff));
    let y_bg = apca_soft_clamp(apca_y(bg_opaque));
    if (y_bg - y_txt).abs() < 0.0005 {
        return 0.0;
    }
    if y_bg > y_txt {
        let sapc = (fast_powf_pos(y_bg, 0.56) - fast_powf_pos(y_txt, 0.57)) * 1.14;
        if sapc < 0.1 {
            0.0
        } else {
            (sapc - 0.027) * 100.0
        }
    } else {
        let sapc = (fast_powf_pos(y_bg, 0.65) - fast_powf_pos(y_txt, 0.62)) * 1.14;
        if sapc > -0.1 {
            0.0
        } else {
            (sapc + 0.027) * 100.0
        }
    }
}

/// Adjusts `fg`'s perceptual `OKLCH` lightness (keeping hue intact) until it reaches at least
/// `min_wcag_ratio` against `bg`, falling back to white/black only if the hue cannot reach it.
#[must_use]
pub fn ensure_min_contrast_oklch(fg: RgbaColor, bg: RgbaColor, min_wcag_ratio: f32) -> RgbaColor {
    let bg_lin = bg.with_alpha(1.0).to_linear();
    let bg_lum = linear_luminance(bg_lin);
    ensure_min_contrast_oklch_with_bg(fg, bg_lin, bg_lum, min_wcag_ratio)
}

#[inline]
pub(crate) fn linear_luminance_pub(lin: LinearRgbaColor) -> f32 {
    linear_luminance(lin)
}

#[inline]
fn fallback_high_contrast(bg_lum: f32, fg_a: f32) -> RgbaColor {
    if contrast_from_luminance(1.0, bg_lum) >= contrast_from_luminance(0.0, bg_lum) {
        RgbaColor::WHITE.with_alpha(fg_a)
    } else {
        RgbaColor::BLACK.with_alpha(fg_a)
    }
}

pub(crate) fn ensure_min_contrast_oklch_with_bg(
    fg: RgbaColor,
    bg_lin: LinearRgbaColor,
    bg_lum: f32,
    min_wcag_ratio: f32,
) -> RgbaColor {
    let target = if min_wcag_ratio.is_finite() {
        min_wcag_ratio.clamp(1.0, 21.0)
    } else {
        4.5
    };
    let fg_a = clamp01(fg.a);
    let inv_fg_a = 1.0 - fg_a;
    let is_opaque = fg_a >= 1.0 - 1e-6;

    let ratio_for_lin = |lin: LinearRgbaColor| -> f32 {
        let (r, g, b) = (clamp01(lin.r), clamp01(lin.g), clamp01(lin.b));
        let lum = if is_opaque {
            0.2126 * r + 0.7152 * g + 0.0722 * b
        } else {
            0.2126 * (r * fg_a + bg_lin.r * inv_fg_a)
                + 0.7152 * (g * fg_a + bg_lin.g * inv_fg_a)
                + 0.0722 * (b * fg_a + bg_lin.b * inv_fg_a)
        };
        contrast_from_luminance(lum, bg_lum)
    };

    let fg_lin = fg.to_linear();
    if ratio_for_lin(fg_lin) >= target
        && (is_opaque || wcag_ratio_against_linear_bg(fg, bg_lin, bg_lum) >= target)
    {
        return fg;
    }

    let go_lighter = bg_lum < 0.18;
    let endpoint_lum = if is_opaque {
        if go_lighter { 1.0 } else { 0.0 }
    } else if go_lighter {
        fg_a + bg_lum * inv_fg_a
    } else {
        bg_lum * inv_fg_a
    };
    if contrast_from_luminance(endpoint_lum, bg_lum) < target {
        return fallback_high_contrast(bg_lum, fg_a);
    }

    let lch = fg_lin.to_oklab().to_oklch();
    let safe_c = if lch.c.is_finite() && lch.c > 0.0 {
        lch.c
    } else {
        0.0
    };
    let (sin_h, cos_h) = if safe_c > 0.0 {
        fast_sincosf(lch.h * DEG_TO_RAD)
    } else {
        (0.0, 1.0)
    };
    let slopes = hue_lms_slopes(cos_h, sin_h);
    let (mut lo, mut hi) = if go_lighter {
        (lch.l, 1.0)
    } else {
        (0.0, lch.l)
    };
    let mut best_lin: Option<LinearRgbaColor> = None;

    for _ in 0..14 {
        let mid = f32::midpoint(lo, hi);
        let cand_lin = oklch_slopes_gamut_linear::<10>(mid, safe_c, slopes, fg_a);
        if ratio_for_lin(cand_lin) >= target {
            best_lin = Some(cand_lin);
            if go_lighter {
                hi = mid;
            } else {
                lo = mid;
            }
        } else if go_lighter {
            lo = mid;
        } else {
            hi = mid;
        }
    }

    let best = best_lin.map_or_else(
        || {
            if go_lighter {
                RgbaColor::WHITE.with_alpha(fg_a)
            } else {
                RgbaColor::BLACK.with_alpha(fg_a)
            }
        },
        LinearRgbaColor::to_rgba,
    );
    if wcag_ratio_against_linear_bg(best, bg_lin, bg_lum) >= target {
        return best;
    }
    let nudge_l = if go_lighter {
        (hi + 0.002).min(1.0)
    } else {
        (lo - 0.002).max(0.0)
    };
    let nudged = oklch_slopes_gamut_linear::<10>(nudge_l, safe_c, slopes, fg_a).to_rgba();
    if wcag_ratio_against_linear_bg(nudged, bg_lin, bg_lum) >= target {
        nudged
    } else {
        fallback_high_contrast(bg_lum, fg_a)
    }
}

#[inline]
const fn in_srgb_gamut(lin: LinearRgbaColor) -> bool {
    lin.r >= -1e-4
        && lin.r <= 1.0001
        && lin.g >= -1e-4
        && lin.g <= 1.0001
        && lin.b >= -1e-4
        && lin.b <= 1.0001
}

#[inline]
const fn clamp01(v: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else if v >= 1.0 {
        1.0
    } else {
        v
    }
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "LUT input x is clamped to [0.0, 1.0], so idx is strictly in 0..1024"
)]
fn lut_lerp_1024(table: &[f32; LUT_STEPS + 1], x: f32) -> f32 {
    let scaled = x * LUT_SCALE;
    let idx = (scaled as usize).min(LUT_STEPS - 1);
    let frac = scaled - (idx as f32);
    if let Some(&[a, b, ..]) = table.get(idx..) {
        a + (b - a) * frac
    } else {
        0.0
    }
}

#[inline]
fn fast_sqrtf(x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        x.sqrt()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::sqrtf(x)
    }
}

#[inline]
fn fast_cbrtf_nonneg(x: f32) -> f32 {
    if !x.is_finite() || x <= 1.0e-38 {
        return 0.0;
    }
    if x > 1.0e30 {
        return libm::cbrtf(x);
    }
    // Exact magic multiply for `u32 / 3` avoiding integer division.
    let third_bits = ((u64::from(x.to_bits()) * 0xAAAA_AAAB_u64) >> 33) as u32;
    let mut est = f32::from_bits(0x2a51_067f_u32.wrapping_add(third_bits));
    let est_cubed = est * est * est;
    est *= (est_cubed + 2.0 * x) / (2.0 * est_cubed + x);
    (1.0 / 3.0) * (2.0 * est + x / (est * est))
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "Quadrant index for |rad| <= 1e5 fits cleanly in i32 and f32"
)]
fn fast_sincosf(rad: f32) -> (f32, f32) {
    const PI_OVER_2_HI: f32 = core::f32::consts::FRAC_PI_2;
    const PI_OVER_2_LO: f32 = (core::f64::consts::FRAC_PI_2 - (PI_OVER_2_HI as f64)) as f32;
    if !rad.is_finite() {
        return (0.0, 1.0);
    }
    if rad.abs() > 1.0e5 {
        return (libm::sinf(rad), libm::cosf(rad));
    }
    let quadrant_f = rad * core::f32::consts::FRAC_2_PI;
    let quadrant = (if quadrant_f >= 0.0 {
        quadrant_f + 0.5
    } else {
        quadrant_f - 0.5
    }) as i32;
    let quad_f32 = quadrant as f32;
    let rem = (rad - quad_f32 * PI_OVER_2_HI) - quad_f32 * PI_OVER_2_LO;
    let rem_sq = rem * rem;
    let sin_val = rem
        * (1.0 + rem_sq * (-1.666_666_7e-1 + rem_sq * (8.333_332e-3 + rem_sq * (-1.984_09e-4))));
    let cos_val = 1.0
        + rem_sq
            * (-0.5
                + rem_sq * (4.166_664_6e-2 + rem_sq * (-1.388_731_6e-3 + rem_sq * 2.443_315_7e-5)));
    match quadrant & 3 {
        0 => (sin_val, cos_val),
        1 => (cos_val, -sin_val),
        2 => (-sin_val, -cos_val),
        _ => (-cos_val, sin_val),
    }
}

#[inline]
fn fast_atan2f(y: f32, x: f32) -> f32 {
    const TAN_PI_12: f32 = 0.267_949_2;
    const SQRT_3: f32 = 1.732_050_8;
    const FRAC_PI_6: f32 = core::f32::consts::FRAC_PI_6;
    if !y.is_finite() || !x.is_finite() || (x == 0.0 && y == 0.0) {
        return 0.0;
    }
    let abs_x = x.abs();
    let abs_y = y.abs();
    let (minor, major, swapped) = if abs_y > abs_x {
        (abs_x, abs_y, true)
    } else {
        (abs_y, abs_x, false)
    };
    let ratio = minor / major;
    // Range reduction: if ratio > tan(pi/12) = 2 - sqrt(3), shift by pi/6 so |reduced| <= 0.26795.
    let (reduced, base) = if ratio > TAN_PI_12 {
        ((ratio * SQRT_3 - 1.0) / (ratio + SQRT_3), FRAC_PI_6)
    } else {
        (ratio, 0.0)
    };
    let red_sq = reduced * reduced;
    let mut ang = base
        + reduced * (1.0 - red_sq * ((1.0 / 3.0) - red_sq * ((1.0 / 5.0) - red_sq * (1.0 / 7.0))));
    if swapped {
        ang = core::f32::consts::FRAC_PI_2 - ang;
    }
    if x < 0.0 {
        ang = core::f32::consts::PI - ang;
    }
    if y < 0.0 { -ang } else { ang }
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "IEEE-754 exponent extraction and [-126, 127] power range are exact in i32 and f32"
)]
fn fast_powf_pos(base: f32, power: f32) -> f32 {
    if !base.is_finite() || !power.is_finite() || base <= 0.0 {
        return 0.0;
    }
    let (val, exp_bias) = if base.to_bits() < 0x0080_0000 {
        (base * 8_388_608.0, -23_i32)
    } else {
        (base, 0_i32)
    };
    let bits = val.to_bits();
    let mut exp = (bits >> 23).cast_signed() - 127 + exp_bias;
    let mut mant_bits = (bits & 0x007f_ffff) | 0x3f80_0000;
    if mant_bits >= 0x3fb5_04f3 {
        mant_bits -= 0x0080_0000;
        exp += 1;
    }
    let mantissa = f32::from_bits(mant_bits);
    let ratio = (mantissa - 1.0) / (mantissa + 1.0);
    let ratio_sq = ratio * ratio;
    let log2_m = ratio
        * ((2.0 * LOG2_E)
            + ratio_sq
                * (((2.0 / 3.0) * LOG2_E)
                    + ratio_sq * (((2.0 / 5.0) * LOG2_E) + ratio_sq * ((2.0 / 7.0) * LOG2_E))));
    let scaled = power * ((exp as f32) + log2_m);
    if scaled <= -126.0 {
        return 0.0;
    }
    if scaled >= 127.0 {
        return f32::INFINITY;
    }
    let exp_int = (if scaled >= 0.0 {
        scaled + 0.5
    } else {
        scaled - 0.5
    }) as i32;
    let rem = (scaled - (exp_int as f32)) * LN_2;
    let poly = 1.0
        + rem
            * (1.0
                + rem
                    * (0.5
                        + rem
                            * ((1.0 / 6.0)
                                + rem
                                    * ((1.0 / 24.0)
                                        + rem * ((1.0 / 120.0) + rem * (1.0 / 720.0))))));
    poly * f32::from_bits((exp_int + 127).cast_unsigned() << 23)
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    let c = clamp01(c);
    if c <= SRGB_LINEAR_THRESHOLD {
        c * (1.0 / 12.92)
    } else {
        lut_lerp_1024(&SRGB_TO_LINEAR_LUT, c)
    }
}

#[inline]
fn linear_to_srgb(c: f32) -> f32 {
    let c = clamp01(c);
    if c <= LINEAR_SRGB_THRESHOLD {
        c * 12.92
    } else {
        lut_lerp_1024(&LINEAR_TO_SRGB_SQRT_LUT, fast_sqrtf(c))
    }
}

#[inline]
fn apca_y(c: RgbaColor) -> f32 {
    0.212_672_9 * lut_lerp_1024(&POW24_LUT, clamp01(c.r))
        + 0.715_152_2 * lut_lerp_1024(&POW24_LUT, clamp01(c.g))
        + 0.072_175_0 * lut_lerp_1024(&POW24_LUT, clamp01(c.b))
}

#[inline]
fn apca_soft_clamp(y: f32) -> f32 {
    if y > 0.022 {
        y
    } else {
        y + fast_powf_pos(0.022 - y, 1.414)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_oklch_roundtrip_and_contrast_enforcement() {
        let coral = RgbaColor::from_hex("#FF6B4A").expect("valid hex");
        let lch = coral.to_oklch();
        let back = lch.to_rgba();
        assert!((coral.r - back.r).abs() < 0.01);
        assert!((coral.g - back.g).abs() < 0.01);
        assert!((coral.b - back.b).abs() < 0.01);
        assert_eq!(
            RgbaColor::from_hex("#0F8")
                .expect("short hex")
                .to_hex_string(),
            "#00FF88"
        );

        let dark_bg = RgbaColor::rgb(0.08, 0.09, 0.12);
        let dim_fg = RgbaColor::rgb(0.24, 0.28, 0.35);
        assert!(wcag_contrast_ratio(dim_fg, dark_bg) < 4.5);
        let fixed = ensure_min_contrast_oklch(dim_fg, dark_bg, 4.5);
        assert!(wcag_contrast_ratio(fixed, dark_bg) >= 4.5);
        assert!(apca_contrast_lc(fixed, dark_bg).abs() >= 30.0);
        assert!(apca_contrast_lc(RgbaColor::WHITE, dark_bg) <= -100.0);
    }
}
