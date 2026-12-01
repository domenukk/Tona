//! Pure `#![no_std]` 7-segment VFD / LED digital display bitmasks and style tokens.
//!
//! Bit layout per digit mask (`u8`):
//! - bit 0 (`0x01`): `A` (top horizontal)
//! - bit 1 (`0x02`): `B` (top-right vertical)
//! - bit 2 (`0x04`): `C` (bottom-right vertical)
//! - bit 3 (`0x08`): `D` (bottom horizontal)
//! - bit 4 (`0x10`): `E` (bottom-left vertical)
//! - bit 5 (`0x20`): `F` (top-left vertical)
//! - bit 6 (`0x40`): `G` (middle horizontal)
//! - bit 7 (`0x80`): `DP` (decimal point dot)

use serde::{Deserialize, Serialize};

use crate::color::RgbaColor;

/// Segment bit `A` (top horizontal bar).
pub const SEG_A: u8 = 1 << 0;
/// Segment bit `B` (top-right vertical bar).
pub const SEG_B: u8 = 1 << 1;
/// Segment bit `C` (bottom-right vertical bar).
pub const SEG_C: u8 = 1 << 2;
/// Segment bit `D` (bottom horizontal bar).
pub const SEG_D: u8 = 1 << 3;
/// Segment bit `E` (bottom-left vertical bar).
pub const SEG_E: u8 = 1 << 4;
/// Segment bit `F` (top-left vertical bar).
pub const SEG_F: u8 = 1 << 5;
/// Segment bit `G` (middle horizontal bar).
pub const SEG_G: u8 = 1 << 6;
/// Segment bit `DP` (optional trailing decimal point).
pub const SEG_DP: u8 = 1 << 7;

const DIGIT_MASKS: [u8; 10] = [
    SEG_A | SEG_B | SEG_C | SEG_D | SEG_E | SEG_F,
    SEG_B | SEG_C,
    SEG_A | SEG_B | SEG_G | SEG_E | SEG_D,
    SEG_A | SEG_B | SEG_G | SEG_C | SEG_D,
    SEG_F | SEG_G | SEG_B | SEG_C,
    SEG_A | SEG_F | SEG_G | SEG_C | SEG_D,
    SEG_A | SEG_F | SEG_G | SEG_E | SEG_C | SEG_D,
    SEG_A | SEG_B | SEG_C,
    SEG_A | SEG_B | SEG_C | SEG_D | SEG_E | SEG_F | SEG_G,
    SEG_A | SEG_B | SEG_C | SEG_D | SEG_F | SEG_G,
];

/// Encodes a single decimal digit (`0..=9`) into its 7-segment bitmask (`0` for out-of-range).
#[must_use]
#[inline]
pub const fn encode_seven_segment_digit(digit: u8) -> u8 {
    if digit < 10 {
        DIGIT_MASKS[digit as usize]
    } else {
        0
    }
}

/// Encodes an ASCII character into its 7-segment display bitmask (`0` for space/unknown).
#[must_use]
pub const fn encode_seven_segment_ascii(ch: u8) -> u8 {
    match ch {
        b'0'..=b'9' => encode_seven_segment_digit(ch - b'0'),
        b'-' => SEG_G,
        b'_' => SEG_D,
        b'A' | b'a' => SEG_A | SEG_B | SEG_C | SEG_E | SEG_F | SEG_G,
        b'C' => SEG_A | SEG_D | SEG_E | SEG_F,
        b'c' => SEG_D | SEG_E | SEG_G,
        b'E' | b'e' => SEG_A | SEG_D | SEG_E | SEG_F | SEG_G,
        b'F' | b'f' => SEG_A | SEG_E | SEG_F | SEG_G,
        b'H' => SEG_B | SEG_C | SEG_E | SEG_F | SEG_G,
        b'h' => SEG_C | SEG_E | SEG_F | SEG_G,
        b'L' | b'l' => SEG_D | SEG_E | SEG_F,
        b'o' => SEG_C | SEG_D | SEG_E | SEG_G,
        b'P' | b'p' => SEG_A | SEG_B | SEG_E | SEG_F | SEG_G,
        b'r' => SEG_E | SEG_G,
        b'U' => SEG_B | SEG_C | SEG_D | SEG_E | SEG_F,
        _ => 0,
    }
}

/// Complete visual specification for a 1–4 digit analytical 7-segment VFD / LED readout.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SegmentDisplaySpec {
    /// Per-digit 7-segment bitmasks (`digits[0..digit_count]` displayed left-to-right).
    pub digits: [u8; 4],
    /// Number of active digit slots (`1..=4`).
    pub digit_count: u8,
    /// When `true` and `digit_count == 4`, allocates and renders a centered dual-dot `:` colon slot.
    pub show_colon: bool,
    /// Center dual-dot colon illumination (`0.0` = off, `1.0` = full glow; used when `show_colon`).
    pub colon_alpha: f32,
    /// Lit phosphor / LED segment color.
    pub lit_color: RgbaColor,
    /// Dim unlit glass ghost segment color.
    pub unlit_color: RgbaColor,
    /// Phosphor bloom halo tint around active segments.
    pub glow_color: RgbaColor,
    /// Retro italic shear tangent (`0.0` upright, `0.10` classic 1980s VFD slant).
    pub skew_tan: f32,
    /// Outer phosphor bloom strength (`0.0..=1.0`).
    pub glow_strength: f32,
}

impl Default for SegmentDisplaySpec {
    fn default() -> Self {
        Self::clock_hhmm(12, 0, true)
    }
}

impl SegmentDisplaySpec {
    /// Builds a 4-digit `HH:MM` VFD digital clock specification (`hours` wrapped mod 24, `minutes` mod 60).
    #[must_use]
    pub const fn clock_hhmm(hours: u8, minutes: u8, colon_on: bool) -> Self {
        let h = hours % 24;
        let m = minutes % 60;
        Self {
            digits: [
                encode_seven_segment_digit(h / 10),
                encode_seven_segment_digit(h % 10),
                encode_seven_segment_digit(m / 10),
                encode_seven_segment_digit(m % 10),
            ],
            digit_count: 4,
            show_colon: true,
            colon_alpha: if colon_on { 1.0 } else { 0.08 },
            lit_color: RgbaColor::new(0.24, 0.96, 0.88, 1.0),
            unlit_color: RgbaColor::new(0.24, 0.96, 0.88, 0.10),
            glow_color: RgbaColor::new(0.18, 0.90, 0.84, 0.72),
            skew_tan: 0.11,
            glow_strength: 0.58,
        }
    }

    /// Builds a 1–4 digit unsigned integer readout (e.g., speedometer, tachometer, timer, score).
    #[must_use]
    pub const fn integer(value: u32, digit_count: u8, zero_pad: bool) -> Self {
        let count = if digit_count < 1 {
            1
        } else if digit_count > 4 {
            4
        } else {
            digit_count
        };
        let mut digits = [0_u8; 4];
        let mut rem = value;
        let mut idx = count;
        while idx > 0 {
            idx -= 1;
            let d = (rem % 10) as u8;
            let show = zero_pad || rem > 0 || idx == count - 1;
            digits[idx as usize] = if show {
                encode_seven_segment_digit(d)
            } else {
                0
            };
            rem /= 10;
        }
        Self {
            digits,
            digit_count: count,
            show_colon: false,
            colon_alpha: 0.0,
            lit_color: RgbaColor::new(0.24, 0.96, 0.88, 1.0),
            unlit_color: RgbaColor::new(0.24, 0.96, 0.88, 0.10),
            glow_color: RgbaColor::new(0.18, 0.90, 0.84, 0.72),
            skew_tan: 0.11,
            glow_strength: 0.52,
        }
    }

    /// Enables or disables the centered dual-dot colon separator on 4-digit displays.
    #[must_use]
    pub const fn with_colon(mut self, show_colon: bool) -> Self {
        self.show_colon = show_colon;
        self
    }

    /// Updates the four `HH:MM` clock digits in place.
    #[inline]
    pub const fn set_clock_hhmm(&mut self, hours: u8, minutes: u8) {
        let h = hours % 24;
        let m = minutes % 60;
        self.digit_count = 4;
        self.show_colon = true;
        self.digits = [
            encode_seven_segment_digit(h / 10),
            encode_seven_segment_digit(h % 10),
            encode_seven_segment_digit(m / 10),
            encode_seven_segment_digit(m % 10),
        ];
    }

    /// Sets the lit, unlit ghost, and phosphor glow colors.
    #[must_use]
    pub const fn with_colors(
        mut self,
        lit_color: RgbaColor,
        unlit_color: RgbaColor,
        glow_color: RgbaColor,
    ) -> Self {
        self.lit_color = lit_color;
        self.unlit_color = unlit_color;
        self.glow_color = glow_color;
        self
    }

    /// Sets the italic slant tangent (clamped to `[-0.35, 0.35]`) and bloom glow strength (`0.0..=1.0`).
    #[must_use]
    pub const fn with_style(mut self, skew_tan: f32, glow_strength: f32) -> Self {
        self.skew_tan = if skew_tan.is_finite() {
            skew_tan.clamp(-0.35, 0.35)
        } else {
            0.0
        };
        self.glow_strength = if glow_strength.is_finite() {
            glow_strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_all_digits_clock_and_integers() {
        assert_eq!(encode_seven_segment_digit(8), 0x7F);
        assert_eq!(encode_seven_segment_digit(1), SEG_B | SEG_C);
        assert_eq!(encode_seven_segment_ascii(b'-'), SEG_G);
        assert_eq!(encode_seven_segment_ascii(b' '), 0);

        let clock = SegmentDisplaySpec::clock_hhmm(17, 39, true);
        assert_eq!(clock.digit_count, 4);
        assert_eq!(clock.digits[0], encode_seven_segment_digit(1));
        assert_eq!(clock.digits[1], encode_seven_segment_digit(7));
        assert_eq!(clock.digits[2], encode_seven_segment_digit(3));
        assert_eq!(clock.digits[3], encode_seven_segment_digit(9));
        assert!((clock.colon_alpha - 1.0).abs() < 1e-4);

        let spd = SegmentDisplaySpec::integer(25, 3, false);
        assert_eq!(spd.digit_count, 3);
        assert_eq!(spd.digits[0], 0);
        assert_eq!(spd.digits[1], encode_seven_segment_digit(2));
        assert_eq!(spd.digits[2], encode_seven_segment_digit(5));

        let zero = SegmentDisplaySpec::integer(0, 3, false);
        assert_eq!(zero.digits[0], 0);
        assert_eq!(zero.digits[1], 0);
        assert_eq!(zero.digits[2], encode_seven_segment_digit(0));
    }
}
