use alloc::{boxed::Box, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::fast_math::FastMathExt;

const CENTS_PER_OCTAVE: f32 = 1200.0;
const INV_CENTS_PER_OCTAVE: f32 = 1.0 / CENTS_PER_OCTAVE;
const DEFAULT_SCALE_SIZE: u32 = 12;
const DEFAULT_FIRST_MIDI_NOTE: u8 = 0;
const DEFAULT_LAST_MIDI_NOTE: u8 = 127;
const DEFAULT_MIDDLE_MIDI_NOTE: u8 = 60;
const DEFAULT_REF_MIDI_NOTE: u8 = 69;
const DEFAULT_REF_FREQ_HZ: f32 = 440.0;
const MAX_EXP2_ARG: f32 = 127.0;
const MIN_EXP2_ARG: f32 = -126.0;
const IEEE754_EXP_BIAS: i32 = 127;
const IEEE754_EXP_SHIFT: u32 = 23;
const INV_FACT_3: f32 = 1.0 / 6.0;
const INV_FACT_4: f32 = 1.0 / 24.0;
const INV_FACT_5: f32 = 1.0 / 120.0;
const INV_FACT_6: f32 = 1.0 / 720.0;

/// Pure-`f32` `2^t` accurate to `< 2e-7` relative error (`< 0.0003` cents) with zero `f64`
/// soft-float operations on Cortex-M33.
#[inline]
#[must_use]
pub(crate) fn exp2_exact_f32(t: f32) -> f32 {
    if !t.is_finite() {
        return if t.is_nan() {
            1.0
        } else if t.is_sign_negative() {
            0.0
        } else {
            f32::MAX
        };
    }
    let clamped = t.clamp(MIN_EXP2_ARG, MAX_EXP2_ARG);
    let i_flt = clamped.fast_round().clamp(MIN_EXP2_ARG, MAX_EXP2_ARG);
    let i_int = i_flt as i32;
    let x = (clamped - i_flt) * core::f32::consts::LN_2;
    let p = 1.0
        + x * (1.0
            + x * (0.5 + x * (INV_FACT_3 + x * (INV_FACT_4 + x * (INV_FACT_5 + x * INV_FACT_6)))));
    let scale = f32::from_bits(((IEEE754_EXP_BIAS + i_int) as u32) << IEEE754_EXP_SHIFT);
    scale * p
}

/// Exact 12-TET equal-temperament frequency (Hz, `A4 = 440 Hz`) for MIDI `note` (`0..=127`).
#[inline]
#[must_use]
pub(crate) fn standard_12tet_freq(note: u8) -> f32 {
    crate::fast_math::midi_note_to_freq(note)
}

/// Represents a single line in a Scala (.scl) file.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ScalaLine {
    /// Cents value (e.g., 1200.0)
    Cents(f32),
    /// Ratio (e.g., 2/1)
    Ratio(u32, u32),
}

impl ScalaLine {
    #[must_use]
    pub fn to_cents(&self) -> f32 {
        match self {
            Self::Cents(c) => *c,
            Self::Ratio(n, d) => {
                if *d == 0 || *n == 0 {
                    0.0
                } else {
                    CENTS_PER_OCTAVE * (*n as f32 / *d as f32).fast_log2()
                }
            }
        }
    }

    #[inline]
    #[must_use]
    fn cents_exact(&self) -> f32 {
        match self {
            Self::Cents(c) => *c,
            Self::Ratio(n, d) => {
                if *d == 0 || *n == 0 {
                    0.0
                } else {
                    CENTS_PER_OCTAVE * libm::log2f(*n as f32 / *d as f32)
                }
            }
        }
    }
}

fn default_freq_map() -> Box<[f32; 128]> {
    Box::new([0.0; 128])
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tuning {
    pub description: alloc::string::String,
    pub notes: Vec<ScalaLine>,
    pub keyboard_mapping: Option<KeyboardMapping>,
    #[serde(skip, default = "default_freq_map")]
    freq_map: Box<[f32; 128]>,
}

fn parse_next_token<'a, T: core::str::FromStr>(
    lines: &mut impl Iterator<Item = &'a str>,
    err_msg: &'static str,
) -> Result<T, &'static str> {
    let token = lines
        .next()
        .and_then(|s| s.split_whitespace().next())
        .ok_or(err_msg)?;
    match token.parse::<T>() {
        Ok(val) => Ok(val),
        Err(_parse_err) => Err(err_msg),
    }
}

impl Tuning {
    /// Parses a Scala (.scl) tuning definition, optionally with a keyboard mapping.
    ///
    /// # Errors
    ///
    /// Returns an error string if the SCL or KBM data is malformed.
    pub fn from_scl<'a>(scl_data: &'a str, kbm_data: Option<&'a str>) -> Result<Self, &'a str> {
        let mut lines = scl_data
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('!'));
        let description = alloc::string::String::from(lines.next().unwrap_or(""));
        let num_notes: usize = parse_next_token(&mut lines, "Invalid number of notes")?;

        let mut notes = Vec::with_capacity(num_notes);
        for line in lines {
            let Some(pitch_token) = line.split_whitespace().next() else {
                continue;
            };
            if pitch_token.contains('.') {
                let cents = pitch_token
                    .parse::<f32>()
                    .map_err(|_parse_err| "Invalid cents format")?;
                notes.push(ScalaLine::Cents(cents));
            } else if let Some((n_str, d_str)) = pitch_token.split_once('/') {
                let n = n_str.parse().map_err(|e| {
                    crate::logging::error!("Failed to parse ratio numerator: {e:?}");
                    "Invalid ratio numerator"
                })?;
                let d = d_str.parse().map_err(|e| {
                    crate::logging::error!("Failed to parse ratio denominator: {e:?}");
                    "Invalid ratio denominator"
                })?;
                if d == 0 {
                    return Err("Ratio denominator cannot be zero");
                }
                notes.push(ScalaLine::Ratio(n, d));
            } else {
                let n = pitch_token
                    .parse::<u32>()
                    .map_err(|_parse_err| "Invalid line format")?;
                notes.push(ScalaLine::Ratio(n, 1));
            }
        }

        let keyboard_mapping = if let Some(kbm_data) = kbm_data {
            Some(KeyboardMapping::from_kbm(kbm_data)?)
        } else {
            None
        };

        let mut tuning = Self {
            description,
            notes,
            keyboard_mapping,
            freq_map: default_freq_map(),
        };
        tuning.build_freq_map();
        Ok(tuning)
    }

    pub fn set_keyboard_mapping(&mut self, kbm: KeyboardMapping) {
        self.keyboard_mapping = Some(kbm);
        self.build_freq_map();
    }

    /// Removes any attached custom keyboard mapping and rebuilds the frequency
    /// table using a linear mapping sized to `self.notes.len()`.
    pub fn clear_keyboard_mapping(&mut self) {
        self.keyboard_mapping = None;
        self.build_freq_map();
    }

    /// Returns `true` when an explicit `.kbm` keyboard mapping is attached to this tuning.
    #[inline]
    #[must_use]
    pub const fn has_custom_kbm(&self) -> bool {
        self.keyboard_mapping.is_some()
    }

    #[inline]
    #[must_use]
    pub fn note_to_freq(&self, note: u8) -> f32 {
        self.freq_map[note as usize]
    }

    /// Computes the tuned sample playback ratio for `midi_note` against a zone recorded at `root_note`.
    ///
    /// Scale intervals always follow `self.note_to_freq(midi_note) / self.note_to_freq(root_note)`
    /// so non-12-TET `.scl` scales play strictly in tune (`ratio == 1.0`) at `midi_note == root_note`.
    /// When an explicit `.kbm` mapping overrides concert reference pitch (`ref_freq` on `ref_note`,
    /// e.g. `A4 = 432 Hz` vs `440 Hz`), applies `kbm.ref_freq / standard_12tet_freq(kbm.ref_note)`
    /// so samples recorded at `440 Hz` concert pitch track global concert retuning accurately.
    #[inline]
    #[must_use]
    pub fn sample_playback_ratio(&self, midi_note: u8, root_note: u8) -> Option<f32> {
        let freq_note = self.note_to_freq(midi_note);
        let freq_root = self.note_to_freq(root_note);
        if !(freq_note > 0.0 && freq_root > 0.0) {
            return None;
        }
        let concert_shift = if let Some(kbm) = &self.keyboard_mapping {
            let std_ref = standard_12tet_freq(kbm.ref_note);
            if kbm.ref_freq.is_finite() && kbm.ref_freq > 0.0 && std_ref > 0.0 {
                kbm.ref_freq / std_ref
            } else {
                1.0
            }
        } else {
            1.0
        };
        Some((freq_note / freq_root) * concert_shift)
    }

    #[must_use]
    pub fn note_to_freq_f32(&self, note: f32) -> f32 {
        let note = note.clamp(0.0, 127.0);
        let idx = note.fast_floor() as usize;
        let frac = note - idx as f32;
        if idx >= 127 {
            return self.freq_map[127];
        }
        let f0 = self.freq_map[idx];
        let f1 = self.freq_map[idx + 1];
        f0 + (f1 - f0) * frac
    }

    fn build_freq_map(&mut self) {
        let auto_kbm = if self.keyboard_mapping.is_none() {
            Some(KeyboardMapping::linear_for_scale(self.notes.len()))
        } else {
            None
        };
        let Some(kbm) = self.keyboard_mapping.as_ref().or(auto_kbm.as_ref()) else {
            return;
        };

        let formal_octave_cents = if kbm.formal_octave == 0 {
            CENTS_PER_OCTAVE
        } else {
            self.notes
                .get(kbm.formal_octave as usize - 1)
                .map_or(CENTS_PER_OCTAVE, ScalaLine::cents_exact)
        };

        let (ref_degree, ref_octave) = kbm.map_note(kbm.ref_note);
        let ref_cents = if ref_degree <= 0 {
            0.0
        } else {
            self.notes
                .get(ref_degree as usize - 1)
                .map_or(formal_octave_cents, ScalaLine::cents_exact)
        };

        let total_ref_cents = ref_cents + ref_octave as f32 * formal_octave_cents;

        for i in 0..128_u8 {
            let (degree, octave) = kbm.map_note(i);
            if degree < 0 {
                self.freq_map[i as usize] = 0.0;
                continue;
            }
            let cents = if degree == 0 {
                0.0
            } else {
                self.notes
                    .get(degree as usize - 1)
                    .map_or(formal_octave_cents, ScalaLine::cents_exact)
            };
            let total_cents = cents + octave as f32 * formal_octave_cents;
            self.freq_map[i as usize] = kbm.ref_freq
                * exp2_exact_f32((total_cents - total_ref_cents) * INV_CENTS_PER_OCTAVE);
        }
    }
}

impl AsRef<[f32]> for Tuning {
    fn as_ref(&self) -> &[f32] {
        self.freq_map.as_slice()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeyboardMapping {
    pub size: u32,
    pub first_midi_note: u8,
    pub last_midi_note: u8,
    pub middle_note: u8,
    pub ref_note: u8,
    pub ref_freq: f32,
    pub formal_octave: u32,
    pub mapping: Vec<i32>,
}

impl Default for KeyboardMapping {
    fn default() -> Self {
        Self {
            size: DEFAULT_SCALE_SIZE,
            first_midi_note: DEFAULT_FIRST_MIDI_NOTE,
            last_midi_note: DEFAULT_LAST_MIDI_NOTE,
            middle_note: DEFAULT_MIDDLE_MIDI_NOTE,
            ref_note: DEFAULT_REF_MIDI_NOTE,
            ref_freq: DEFAULT_REF_FREQ_HZ,
            formal_octave: DEFAULT_SCALE_SIZE,
            mapping: (0..DEFAULT_SCALE_SIZE as i32).collect(),
        }
    }
}

impl KeyboardMapping {
    /// Builds a linear, unmapped-free `KeyboardMapping` matching an arbitrary `.scl` degree count.
    ///
    /// Leaving `mapping` empty triggers linear pass-through (`degree = key_in_octave`) in
    /// [`Self::map_note`] without allocating a heap vector, avoiding stuck unisons on scales where
    /// `scale_len != 12` (e.g. 7-tone JI, 13-tone Bohlen-Pierce, 19-EDO).
    #[must_use]
    pub fn linear_for_scale(scale_len: usize) -> Self {
        let clamped_len = scale_len.max(1);
        let size = clamped_len.min(u32::MAX as usize) as u32;
        Self {
            size,
            first_midi_note: DEFAULT_FIRST_MIDI_NOTE,
            last_midi_note: DEFAULT_LAST_MIDI_NOTE,
            middle_note: DEFAULT_MIDDLE_MIDI_NOTE,
            ref_note: DEFAULT_REF_MIDI_NOTE,
            ref_freq: DEFAULT_REF_FREQ_HZ,
            formal_octave: size,
            mapping: Vec::new(),
        }
    }
    /// Parses a Scala keyboard mapping (.kbm) definition.
    ///
    /// # Errors
    ///
    /// Returns an error string if any required field is missing or cannot be parsed.
    pub fn from_kbm(kbm_data: &str) -> Result<Self, &'static str> {
        let mut lines = kbm_data
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('!'));
        let size = parse_next_token(&mut lines, "Invalid size")?;
        let first_midi_note = parse_next_token(&mut lines, "Invalid first midi note")?;
        let last_midi_note = parse_next_token(&mut lines, "Invalid last midi note")?;
        let middle_note = parse_next_token(&mut lines, "Invalid middle note")?;
        let ref_note = parse_next_token(&mut lines, "Invalid ref note")?;
        let ref_freq = parse_next_token(&mut lines, "Invalid ref frequency")?;
        let formal_octave = parse_next_token(&mut lines, "Invalid formal octave")?;
        let mapping = lines
            .filter_map(|s| {
                let token = s.split_whitespace().next()?;
                if token.eq_ignore_ascii_case("x") {
                    Some(-1)
                } else {
                    match token.parse() {
                        Ok(deg) => Some(deg),
                        Err(parse_err) => {
                            crate::logging::debug!(
                                "Ignoring malformed KBM mapping degree '{token}': {parse_err}"
                            );
                            None
                        }
                    }
                }
            })
            .collect();

        Ok(Self {
            size,
            first_midi_note,
            last_midi_note,
            middle_note,
            ref_note,
            ref_freq,
            formal_octave,
            mapping,
        })
    }

    /// Maps a MIDI note to its octave and key index.
    #[must_use]
    pub fn map_note(&self, note: u8) -> (i32, i32) {
        if note < self.first_midi_note || note > self.last_midi_note {
            return (-1, 0);
        }
        let relative_note = i32::from(note) - i32::from(self.middle_note);
        let size_i32 = i32::try_from(self.size).unwrap_or(12);
        if size_i32 <= 0 {
            return (-1, 0);
        }
        let octave = relative_note.div_euclid(size_i32);
        let key_in_octave = relative_note.rem_euclid(size_i32);
        let key_idx = key_in_octave.unsigned_abs() as usize;
        let degree = if self.mapping.is_empty() {
            key_idx as i32
        } else {
            self.mapping.get(key_idx).copied().unwrap_or(-1)
        };
        (degree, octave)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scl_parsing() {
        let scl = "! 19-TET\n!\n19-TET Test\n19\n!\n63.1578947\n126.315789\n189.473684\n252.631578\n315.789473\n378.947368\n442.105263\n505.263157\n568.421052\n631.578947\n694.736842\n757.894736\n821.052631\n884.210526\n947.368421\n1010.526315\n1073.68421\n1136.84210\n2/1\n";

        let tuning = Tuning::from_scl(scl, None).unwrap();

        assert_eq!(tuning.notes.len(), 19);

        // With the default KBM, A4 (MIDI 69) is always tuned to exactly 440.0Hz
        let a4_freq = tuning.note_to_freq_f32(69.0);
        assert!((a4_freq - 440.0).abs() < 0.1);

        // Check that a note above A4 is higher in frequency
        let a4_sharp = tuning.note_to_freq_f32(70.0);
        assert!(a4_sharp > a4_freq);
    }

    #[test]
    fn test_scl_whole_numbers_are_ratios() {
        let scl = "! Pure ratios\nRatio Scale\n2\n!\n3/2\n2\n";
        let tuning = Tuning::from_scl(scl, None).unwrap();
        assert_eq!(tuning.notes.len(), 2);
        assert_eq!(tuning.notes[0], ScalaLine::Ratio(3, 2));
        assert_eq!(tuning.notes[1], ScalaLine::Ratio(2, 1));
        assert!((tuning.notes[1].to_cents() - 1200.0).abs() < 1e-4);
    }

    #[test]
    fn test_scl_inline_annotations_and_leading_whitespace() {
        let scl = "  ! leading whitespace comment\n  Pythagorean Scale\n  3\n  ! comment\n  9/8 major second\n  81/64 pythagorean major third\n  2 octave\n";
        let tuning = Tuning::from_scl(scl, None).unwrap();
        assert_eq!(tuning.notes.len(), 3);
        assert_eq!(tuning.notes[0], ScalaLine::Ratio(9, 8));
        assert_eq!(tuning.notes[1], ScalaLine::Ratio(81, 64));
        assert_eq!(tuning.notes[2], ScalaLine::Ratio(2, 1));
    }

    #[test]
    fn test_kbm_inline_comments_and_safe_indexing() {
        let kbm = "! KBM with inline comments\n12 ! size\n0 ! first midi note\n127 ! last midi note\n60 ! middle note\n60 ! ref note\n261.625565 ! ref freq\n12 ! formal octave\n0\n1\nx ! unmapped\n3\n";
        let mapping = KeyboardMapping::from_kbm(kbm).unwrap();
        assert_eq!(mapping.size, 12);
        assert_eq!(mapping.middle_note, 60);

        // Note 60 -> relative 0 -> mapping[0] = 0
        assert_eq!(mapping.map_note(60), (0, 0));
        // Note 62 -> relative 2 -> mapping[2] = -1 (x)
        assert_eq!(mapping.map_note(62), (-1, 0));
        // Note 65 -> relative 5 -> mapping is shorter than size (len 4), returns -1 safely without panic
        assert_eq!(mapping.map_note(65), (-1, 0));
    }

    #[test]
    fn test_kbm_empty_mapping_default_linear() {
        let kbm = "12\n0\n127\n60\n60\n261.625565\n12\n";
        let mapping = KeyboardMapping::from_kbm(kbm).unwrap();
        assert_eq!(mapping.mapping.len(), 0);
        // Empty mapping should map key_in_octave linearly: note 60 -> (0, 0), note 61 -> (1, 0), note 72 -> (0, 1)
        assert_eq!(mapping.map_note(60), (0, 0));
        assert_eq!(mapping.map_note(61), (1, 0));
        assert_eq!(mapping.map_note(72), (0, 1));
    }

    #[test]
    fn test_non_12_scl_auto_linear_mapping_no_stuck_unisons() {
        use core::fmt::Write as _;

        // 7-note Just Intonation major scale (7 degrees per octave).
        let ji7 = "! 7-JI\n7-note Just Intonation\n7\n9/8\n5/4\n4/3\n3/2\n5/3\n15/8\n2/1\n";
        let tuning = Tuning::from_scl(ji7, None).expect("valid 7-JI scl");
        for note in 48u8..84u8 {
            let f0 = tuning.note_to_freq(note);
            let f1 = tuning.note_to_freq(note + 1);
            assert!(
                f1 > f0 * 1.01,
                "7-JI keys {note} ({f0} Hz) and {} ({f1} Hz) must strictly ascend (no stuck unisons)",
                note + 1
            );
        }
        let ratio_oct = tuning.note_to_freq(67) / tuning.note_to_freq(60);
        assert!(
            (ratio_oct - 2.0).abs() < 0.01,
            "7-JI octave interval (60 -> 67) must equal 2.0, got {ratio_oct}"
        );

        // 13-note Bohlen-Pierce scale (tritave 3/1 period).
        let mut bp = alloc::string::String::from("BP-13\n13\n");
        for step in 1..=13 {
            if step == 13 {
                bp.push_str("3/1\n");
            } else {
                let cents = 1200.0 * libm::log2f(3.0) * (step as f32 / 13.0);
                writeln!(bp, "{cents:.4}").expect("write to String is infallible");
            }
        }
        let bp_tuning = Tuning::from_scl(&bp, None).expect("valid BP-13 scl");
        let tritave = bp_tuning.note_to_freq(73) / bp_tuning.note_to_freq(60);
        assert!(
            (tritave - 3.0).abs() < 0.02,
            "13-note Bohlen-Pierce period (60 -> 73) must equal 3.0, got {tritave}"
        );

        // 19-EDO octave at note 60 -> 79 must equal 2.0.
        let mut edo19 = alloc::string::String::from("19-EDO\n19\n");
        for step in 1..=19 {
            if step == 19 {
                edo19.push_str("2/1\n");
            } else {
                let cents = 1200.0 * (step as f32 / 19.0);
                writeln!(edo19, "{cents:.4}").expect("write to String is infallible");
            }
        }
        let t19 = Tuning::from_scl(&edo19, None).expect("valid 19-EDO scl");
        let oct19 = t19.note_to_freq(79) / t19.note_to_freq(60);
        assert!(
            (oct19 - 2.0).abs() < 0.01,
            "19-EDO octave interval (60 -> 79) must equal 2.0, got {oct19}"
        );
    }
}
