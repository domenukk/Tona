//! Chord quality lookup, Roman numeral / slash chord resolution, genre progressions, and voice leading.

use alloc::{format, vec::Vec};

use super::{
    constants::{
        ACCIDENTAL_FLAT, ACCIDENTAL_SHARP, CHORD_6, CHORD_6_9, CHORD_7_AUG, CHORD_7_FLAT5,
        CHORD_7_FLAT9, CHORD_7_FLAT9_PAREN, CHORD_7_FLAT13, CHORD_7_FLAT13_PAREN,
        CHORD_7_MINUS5_PAREN, CHORD_7_PLUS5_PAREN, CHORD_7_SHARP_FLAT9_PAREN, CHORD_7_SHARP5,
        CHORD_7_SHARP9, CHORD_7_SHARP9_PAREN, CHORD_7_SHARP11, CHORD_7_SHARP11_PAREN, CHORD_7ALT,
        CHORD_7SUS, CHORD_7SUS4, CHORD_9SUS, CHORD_9SUS4, CHORD_11, CHORD_13, CHORD_13_FLAT9,
        CHORD_69, CHORD_ADD9, CHORD_ADD11, CHORD_ALT, CHORD_AUG, CHORD_DIM, CHORD_DIM_SYM,
        CHORD_DIM7, CHORD_DIM7_SYM, CHORD_DOM7, CHORD_DOM9, CHORD_HALF_DIM, CHORD_HALF_DIM_SYM,
        CHORD_M, CHORD_M_MAJ7_PAREN, CHORD_M6, CHORD_M7, CHORD_M7B5, CHORD_M9, CHORD_M11,
        CHORD_M13, CHORD_MAJ, CHORD_MAJ6, CHORD_MAJ7, CHORD_MAJ7_SHARP11, CHORD_MAJ7_SHARP11_PAREN,
        CHORD_MAJ9, CHORD_MAJ13, CHORD_MIN, CHORD_MIN6, CHORD_MIN7, CHORD_MIN9, CHORD_MIN11,
        CHORD_MIN13, CHORD_MINMAJ7, CHORD_MMAJ7, CHORD_SUS2, CHORD_SUS4, DEFAULT_OCTAVE, GENRE_251,
        GENRE_ANDALUSIAN, GENRE_ANTHEM, GENRE_DARK, GENRE_DEEP_HOUSE, GENRE_EDM, GENRE_EPIC,
        GENRE_EPIC_EDM, GENRE_FLAMENCO, GENRE_FOUR_CHORD, GENRE_HOUSE, GENRE_II_V_I, GENRE_JAZZ,
        GENRE_JAZZ_251, GENRE_LOFI, GENRE_NEO_SOUL, GENRE_POP, GENRE_RNB, GENRE_TECHNO,
        GENRE_TECHNO_DARK, INTERVALS_6_9, INTERVALS_7_FLAT5, INTERVALS_7_FLAT9, INTERVALS_7_FLAT13,
        INTERVALS_7_SHARP5, INTERVALS_7_SHARP9, INTERVALS_7_SHARP11, INTERVALS_7ALT,
        INTERVALS_7SUS4, INTERVALS_9SUS4, INTERVALS_13_FLAT9, INTERVALS_ADD9,
        INTERVALS_AUGMENTED_TRIAD, INTERVALS_DIM7, INTERVALS_DIMINISHED_TRIAD, INTERVALS_DOM7,
        INTERVALS_DOM9, INTERVALS_DOM11, INTERVALS_DOM13, INTERVALS_HALF_DIM7, INTERVALS_MAJ6,
        INTERVALS_MAJ7, INTERVALS_MAJ7_SHARP11, INTERVALS_MAJ9, INTERVALS_MAJ13,
        INTERVALS_MAJOR_TRIAD, INTERVALS_MIN_6_9, INTERVALS_MIN_MAJ7, INTERVALS_MIN6,
        INTERVALS_MIN7, INTERVALS_MIN9, INTERVALS_MIN11, INTERVALS_MIN13, INTERVALS_MINOR_TRIAD,
        INTERVALS_SUS2, INTERVALS_SUS4, NOTE_CHAR_A, NOTE_CHAR_B, NOTE_CHAR_C, NOTE_CHAR_D,
        NOTE_CHAR_E, NOTE_CHAR_F, NOTE_CHAR_G, PITCH_BEND_DOWN, PROGRESSION_DEFAULT,
        PROGRESSION_EPIC_EDM, PROGRESSION_FLAMENCO, PROGRESSION_HOUSE, PROGRESSION_JAZZ_251,
        PROGRESSION_NEO_SOUL, PROGRESSION_POP, PROGRESSION_TECHNO_DARK, ROMAN_I, ROMAN_II,
        ROMAN_III, ROMAN_IV, ROMAN_V, ROMAN_VI, ROMAN_VII, SCALE_INTERVALS_MAJOR, SEMITONE_A,
        SEMITONE_B, SEMITONE_C, SEMITONE_D, SEMITONE_E, SEMITONE_F, SEMITONE_G,
        SEMITONES_PER_OCTAVE, STEP_STR_REST,
    },
    get_scale_intervals, parse_note,
};
use crate::fast_math::ext::MissingFloatExt;

const ALLOWED_CHORD_QUALITY_CHARS: &str = "0123456789abdghijlmnostu#+-/()_°øØ";
const MIDDLE_C_MIDI: f64 = 60.0;
const PITCH_CLASSES_PER_OCTAVE: i32 = 12;
const BASS_DUPLICATE_EPSILON: f64 = 0.01;
const MIN_CHORD_OCTAVE: i32 = -1;
const MAX_CHORD_OCTAVE: i32 = 8;
const INVERSION_MARKER: char = '^';
const SLASH_BASS_DELIMITER: char = '/';
const MINUS_SIGN_PREFIX: &str = "-1";
const MINUS_ONE_OCTAVE: i32 = -1;

const CHORD_MAJOR: &str = "major";
const CHORD_MINOR: &str = "minor";
const CHORD_DOM7_WORD: &str = "dom7";
const CHORD_DOM9_WORD: &str = "dom9";
const CHORD_DOM11_WORD: &str = "dom11";
const CHORD_DOM13_WORD: &str = "dom13";
const CHORD_DIM9: &str = "dim9";
const CHORD_DIM9_SYM: &str = "°9";
const CHORD_AUG7: &str = "aug7";
const CHORD_PLUS: &str = "+";
const CHORD_PLUS7: &str = "+7";
const CHORD_HALF_DIM7_SYM: &str = "ø7";
const CHORD_HALF_DIM_UPPER_SYM: &str = "Ø";
const CHORD_HALF_DIM7_UPPER_SYM: &str = "Ø7";
const CHORD_HALF_DIM7_WORD: &str = "half_dim7";
const CHORD_M7_FLAT5_PAREN: &str = "m7(b5)";
const CHORD_M7_MINUS5_PAREN: &str = "m7(-5)";
const CHORD_M6_9: &str = "m6/9";
const CHORD_MIN6_9: &str = "min6/9";
const CHORD_M69: &str = "m69";
const CHORD_MIN69: &str = "min69";
const CHORD_MAJ11: &str = "maj11";
const CHORD_MMAJ9: &str = "mmaj9";
const CHORD_MINMAJ9: &str = "minmaj9";
const CHORD_M_MAJ9_PAREN: &str = "m(maj9)";
const CHORD_MMAJ11: &str = "mmaj11";
const CHORD_MINMAJ11: &str = "minmaj11";
const CHORD_MMAJ13: &str = "mmaj13";
const CHORD_MINMAJ13: &str = "minmaj13";
const CHORD_M_MAJ13_PAREN: &str = "m(maj13)";
const CHORD_MADD9: &str = "madd9";
const CHORD_MINADD9: &str = "minadd9";
const CHORD_SUS: &str = "sus";
const CHORD_7SUS2: &str = "7sus2";
const CHORD_9_SHARP11: &str = "9#11";
const CHORD_MAJ9_SHARP11: &str = "maj9#11";

const INTERVALS_DIM9: &[f64] = &[0.0, 3.0, 6.0, 9.0, 14.0];
const INTERVALS_MAJ11: &[f64] = &[0.0, 4.0, 7.0, 11.0, 14.0, 17.0];
const INTERVALS_MIN_MAJ9: &[f64] = &[0.0, 3.0, 7.0, 11.0, 14.0];
const INTERVALS_MIN_MAJ11: &[f64] = &[0.0, 3.0, 7.0, 11.0, 14.0, 17.0];
const INTERVALS_MIN_MAJ13: &[f64] = &[0.0, 3.0, 7.0, 11.0, 14.0, 21.0];
const INTERVALS_ADD11: &[f64] = &[0.0, 4.0, 7.0, 17.0];
const INTERVALS_MIN_ADD9: &[f64] = &[0.0, 3.0, 7.0, 14.0];
const INTERVALS_7SUS2: &[f64] = &[0.0, 2.0, 7.0, 10.0];
const INTERVALS_9_SHARP11: &[f64] = &[0.0, 4.0, 7.0, 10.0, 14.0, 18.0];
const INTERVALS_MAJ9_SHARP11: &[f64] = &[0.0, 4.0, 7.0, 11.0, 14.0, 18.0];

const VALID_TENSION_TAILS: &[&str] = &[
    "(#11)", "(b13)", "(b9)", "(#9)", "(b5)", "(-5)", "(#5)", "(+5)", "add11", "add9", "sus4",
    "sus2", "#11", "b13", "alt", "b9", "#9", "b5", "#5",
];

/// Mapping entry for matching chord quality suffixes to constant interval slices.
struct ChordQualityMapping {
    patterns: &'static [&'static str],
    intervals: &'static [f64],
}

const CHORD_QUALITY_TABLE: &[ChordQualityMapping] = &[
    ChordQualityMapping {
        patterns: &[
            CHORD_M7B5,
            CHORD_HALF_DIM,
            CHORD_HALF_DIM7_WORD,
            CHORD_HALF_DIM_SYM,
            CHORD_HALF_DIM7_SYM,
            CHORD_HALF_DIM_UPPER_SYM,
            CHORD_HALF_DIM7_UPPER_SYM,
            CHORD_M7_FLAT5_PAREN,
            CHORD_M7_MINUS5_PAREN,
        ],
        intervals: INTERVALS_HALF_DIM7,
    },
    ChordQualityMapping {
        patterns: &[CHORD_M6_9, CHORD_MIN6_9, CHORD_M69, CHORD_MIN69],
        intervals: INTERVALS_MIN_6_9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_6_9, CHORD_69],
        intervals: INTERVALS_6_9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MAJ9_SHARP11],
        intervals: INTERVALS_MAJ9_SHARP11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MAJ7_SHARP11, CHORD_MAJ7_SHARP11_PAREN],
        intervals: INTERVALS_MAJ7_SHARP11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_9_SHARP11],
        intervals: INTERVALS_9_SHARP11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_7_SHARP11, CHORD_7_SHARP11_PAREN],
        intervals: INTERVALS_7_SHARP11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_7_SHARP9, CHORD_7_SHARP9_PAREN],
        intervals: INTERVALS_7_SHARP9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_13_FLAT9],
        intervals: INTERVALS_13_FLAT9,
    },
    ChordQualityMapping {
        patterns: &[
            CHORD_7_FLAT9,
            CHORD_7_SHARP_FLAT9_PAREN,
            CHORD_7_FLAT9_PAREN,
        ],
        intervals: INTERVALS_7_FLAT9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_7_FLAT13, CHORD_7_FLAT13_PAREN],
        intervals: INTERVALS_7_FLAT13,
    },
    ChordQualityMapping {
        patterns: &[CHORD_7ALT, CHORD_ALT],
        intervals: INTERVALS_7ALT,
    },
    ChordQualityMapping {
        patterns: &[
            CHORD_7_SHARP5,
            CHORD_7_PLUS5_PAREN,
            CHORD_7_AUG,
            CHORD_AUG7,
            CHORD_PLUS7,
        ],
        intervals: INTERVALS_7_SHARP5,
    },
    ChordQualityMapping {
        patterns: &[CHORD_7_FLAT5, CHORD_7_MINUS5_PAREN],
        intervals: INTERVALS_7_FLAT5,
    },
    ChordQualityMapping {
        patterns: &[CHORD_9SUS4, CHORD_9SUS],
        intervals: INTERVALS_9SUS4,
    },
    ChordQualityMapping {
        patterns: &[CHORD_7SUS4, CHORD_7SUS],
        intervals: INTERVALS_7SUS4,
    },
    ChordQualityMapping {
        patterns: &[CHORD_7SUS2],
        intervals: INTERVALS_7SUS2,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MAJ13],
        intervals: INTERVALS_MAJ13,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MIN13, CHORD_M13],
        intervals: INTERVALS_MIN13,
    },
    ChordQualityMapping {
        patterns: &[CHORD_13, CHORD_DOM13_WORD],
        intervals: INTERVALS_DOM13,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MAJ11],
        intervals: INTERVALS_MAJ11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MIN11, CHORD_M11],
        intervals: INTERVALS_MIN11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_11, CHORD_DOM11_WORD],
        intervals: INTERVALS_DOM11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MMAJ13, CHORD_MINMAJ13, CHORD_M_MAJ13_PAREN],
        intervals: INTERVALS_MIN_MAJ13,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MMAJ11, CHORD_MINMAJ11],
        intervals: INTERVALS_MIN_MAJ11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MMAJ9, CHORD_MINMAJ9, CHORD_M_MAJ9_PAREN],
        intervals: INTERVALS_MIN_MAJ9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MMAJ7, CHORD_MINMAJ7, CHORD_M_MAJ7_PAREN],
        intervals: INTERVALS_MIN_MAJ7,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MAJ9],
        intervals: INTERVALS_MAJ9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MIN9, CHORD_M9],
        intervals: INTERVALS_MIN9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MADD9, CHORD_MINADD9],
        intervals: INTERVALS_MIN_ADD9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_ADD9],
        intervals: INTERVALS_ADD9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_ADD11],
        intervals: INTERVALS_ADD11,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MAJ7],
        intervals: INTERVALS_MAJ7,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MIN7, CHORD_M7],
        intervals: INTERVALS_MIN7,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MIN6, CHORD_M6],
        intervals: INTERVALS_MIN6,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MAJ6, CHORD_6],
        intervals: INTERVALS_MAJ6,
    },
    ChordQualityMapping {
        patterns: &[CHORD_DOM9, CHORD_DOM9_WORD],
        intervals: INTERVALS_DOM9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_DOM7, CHORD_DOM7_WORD],
        intervals: INTERVALS_DOM7,
    },
    ChordQualityMapping {
        patterns: &[CHORD_SUS4, CHORD_SUS],
        intervals: INTERVALS_SUS4,
    },
    ChordQualityMapping {
        patterns: &[CHORD_SUS2],
        intervals: INTERVALS_SUS2,
    },
    ChordQualityMapping {
        patterns: &[CHORD_DIM9, CHORD_DIM9_SYM],
        intervals: INTERVALS_DIM9,
    },
    ChordQualityMapping {
        patterns: &[CHORD_DIM7, CHORD_DIM7_SYM],
        intervals: INTERVALS_DIM7,
    },
    ChordQualityMapping {
        patterns: &[CHORD_DIM, CHORD_DIM_SYM],
        intervals: INTERVALS_DIMINISHED_TRIAD,
    },
    ChordQualityMapping {
        patterns: &[CHORD_AUG, CHORD_PLUS],
        intervals: INTERVALS_AUGMENTED_TRIAD,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MIN, CHORD_MINOR, CHORD_M],
        intervals: INTERVALS_MINOR_TRIAD,
    },
    ChordQualityMapping {
        patterns: &[CHORD_MAJ, CHORD_MAJOR],
        intervals: INTERVALS_MAJOR_TRIAD,
    },
];

const INTERVAL_SECOND: f64 = 2.0;
const INTERVAL_MINOR_THIRD: f64 = 3.0;
const INTERVAL_MAJOR_THIRD: f64 = 4.0;
const INTERVAL_FOURTH: f64 = 5.0;
const INTERVAL_FLAT_FIFTH: f64 = 6.0;
const INTERVAL_PERFECT_FIFTH: f64 = 7.0;
const INTERVAL_SHARP_FIFTH: f64 = 8.0;
const INTERVAL_FLAT_NINTH: f64 = 13.0;
const INTERVAL_NINTH: f64 = 14.0;
const INTERVAL_SHARP_NINTH: f64 = 15.0;
const INTERVAL_ELEVENTH: f64 = 17.0;
const INTERVAL_SHARP_ELEVENTH: f64 = 18.0;
const INTERVAL_FLAT_THIRTEENTH: f64 = 20.0;
const INTERVAL_THIRTEENTH: f64 = 21.0;

#[must_use]
fn normalize_chord_quality_case(trimmed: &str) -> alloc::string::String {
    if let Some(rest) = trimmed.strip_prefix("mM")
        && (rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit()))
    {
        return format!("{CHORD_M}{CHORD_MAJ}{}", rest.to_ascii_lowercase());
    }
    if let Some(rest) = trimmed.strip_prefix('M')
        && (rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit()))
    {
        return format!("{CHORD_MAJ}{}", rest.to_ascii_lowercase());
    }
    trimmed.to_ascii_lowercase()
}

fn push_unique_interval(intervals: &mut Vec<f64>, semitone: f64) {
    if !intervals
        .iter()
        .any(|&existing| (existing - semitone).abs() < BASS_DUPLICATE_EPSILON)
    {
        intervals.push(semitone);
    }
}

fn replace_or_push_interval(intervals: &mut Vec<f64>, target: f64, replacement: f64) {
    intervals.retain(|&existing| (existing - target).abs() >= BASS_DUPLICATE_EPSILON);
    push_unique_interval(intervals, replacement);
}

fn apply_chord_tension_tail(intervals: &mut Vec<f64>, tail: &str) {
    match tail {
        "b9" | "(b9)" => replace_or_push_interval(intervals, INTERVAL_NINTH, INTERVAL_FLAT_NINTH),
        "#9" | "(#9)" => replace_or_push_interval(intervals, INTERVAL_NINTH, INTERVAL_SHARP_NINTH),
        "#11" | "(#11)" => {
            replace_or_push_interval(intervals, INTERVAL_ELEVENTH, INTERVAL_SHARP_ELEVENTH);
        }
        "b13" | "(b13)" => {
            replace_or_push_interval(intervals, INTERVAL_THIRTEENTH, INTERVAL_FLAT_THIRTEENTH);
        }
        "b5" | "(b5)" | "(-5)" => {
            replace_or_push_interval(intervals, INTERVAL_PERFECT_FIFTH, INTERVAL_FLAT_FIFTH);
        }
        "#5" | "(#5)" | "(+5)" => {
            replace_or_push_interval(intervals, INTERVAL_PERFECT_FIFTH, INTERVAL_SHARP_FIFTH);
        }
        "add9" => push_unique_interval(intervals, INTERVAL_NINTH),
        "add11" => push_unique_interval(intervals, INTERVAL_ELEVENTH),
        "sus4" => {
            intervals.retain(|&x| {
                (x - INTERVAL_MINOR_THIRD).abs() >= BASS_DUPLICATE_EPSILON
                    && (x - INTERVAL_MAJOR_THIRD).abs() >= BASS_DUPLICATE_EPSILON
            });
            push_unique_interval(intervals, INTERVAL_FOURTH);
        }
        "sus2" => {
            intervals.retain(|&x| {
                (x - INTERVAL_MINOR_THIRD).abs() >= BASS_DUPLICATE_EPSILON
                    && (x - INTERVAL_MAJOR_THIRD).abs() >= BASS_DUPLICATE_EPSILON
            });
            push_unique_interval(intervals, INTERVAL_SECOND);
        }
        "alt" => {
            replace_or_push_interval(intervals, INTERVAL_PERFECT_FIFTH, INTERVAL_FLAT_FIFTH);
            push_unique_interval(intervals, INTERVAL_SHARP_FIFTH);
            push_unique_interval(intervals, INTERVAL_FLAT_NINTH);
            push_unique_interval(intervals, INTERVAL_SHARP_NINTH);
        }
        _ => {}
    }
}

#[must_use]
fn exact_quality_intervals(trimmed: &str, normalized: &str) -> Option<&'static [f64]> {
    for entry in CHORD_QUALITY_TABLE {
        for &pattern in entry.patterns {
            if normalized == pattern || trimmed == pattern {
                return Some(entry.intervals);
            }
        }
    }
    None
}

#[must_use]
fn is_recognized_chord_quality(quality: &str) -> bool {
    let trimmed = quality.trim();
    if trimmed.is_empty() {
        return false;
    }
    if !trimmed.chars().all(|c| {
        ALLOWED_CHORD_QUALITY_CHARS.contains(c)
            || ALLOWED_CHORD_QUALITY_CHARS.contains(c.to_ascii_lowercase())
    }) {
        return false;
    }
    let normalized = normalize_chord_quality_case(trimmed);
    if exact_quality_intervals(trimmed, &normalized).is_some() {
        return true;
    }
    let mut rem = normalized.as_str();
    let mut stripped_any = false;
    loop {
        let mut matched_tail = false;
        for &tail in VALID_TENSION_TAILS {
            if let Some(prefix) = rem.strip_suffix(tail)
                && !prefix.is_empty()
            {
                rem = prefix;
                stripped_any = true;
                matched_tail = true;
                break;
            }
        }
        if !matched_tail {
            break;
        }
    }
    stripped_any && exact_quality_intervals(rem, rem).is_some()
}

/// Looks up the constant semitone interval slice for a given chord quality string.
#[must_use]
pub fn lookup_chord_intervals(quality: &str) -> &'static [f64] {
    let trimmed = quality.trim();
    if trimmed.is_empty() {
        return INTERVALS_MAJOR_TRIAD;
    }
    let normalized = normalize_chord_quality_case(trimmed);
    if let Some(exact) = exact_quality_intervals(trimmed, &normalized) {
        return exact;
    }
    let mut best: Option<(usize, &'static [f64])> = None;
    for entry in CHORD_QUALITY_TABLE {
        for &pattern in entry.patterns {
            let matches_prefix = if pattern == CHORD_M {
                normalized.starts_with(CHORD_M) && !normalized.starts_with(CHORD_MAJ)
            } else {
                normalized.starts_with(pattern) || trimmed.starts_with(pattern)
            };
            if matches_prefix && best.is_none_or(|(best_len, _)| pattern.len() > best_len) {
                best = Some((pattern.len(), entry.intervals));
            }
        }
    }
    best.map_or(INTERVALS_MAJOR_TRIAD, |(_, intervals)| intervals)
}

#[must_use]
fn resolve_chord_intervals(quality: &str) -> Vec<f64> {
    let trimmed = quality.trim();
    if trimmed.is_empty() {
        return INTERVALS_MAJOR_TRIAD.to_vec();
    }
    let normalized = normalize_chord_quality_case(trimmed);
    if let Some(exact) = exact_quality_intervals(trimmed, &normalized) {
        return exact.to_vec();
    }
    let mut rem = normalized.as_str();
    let mut peeled_tails: Vec<&str> = Vec::new();
    while exact_quality_intervals(rem, rem).is_none() {
        let mut matched_tail = false;
        for &tail in VALID_TENSION_TAILS {
            if let Some(prefix) = rem.strip_suffix(tail)
                && !prefix.is_empty()
            {
                peeled_tails.push(tail);
                rem = prefix;
                matched_tail = true;
                break;
            }
        }
        if !matched_tail {
            break;
        }
    }
    if !peeled_tails.is_empty()
        && let Some(base_intervals) = exact_quality_intervals(rem, rem)
    {
        let mut intervals = base_intervals.to_vec();
        for tail in peeled_tails.into_iter().rev() {
            apply_chord_tension_tail(&mut intervals, tail);
        }
        intervals.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
        return intervals;
    }
    lookup_chord_intervals(trimmed).to_vec()
}

#[must_use]
fn split_inversion_suffix(clean: &str) -> (&str, usize) {
    let Some((base, inv_str)) = clean.rsplit_once(INVERSION_MARKER) else {
        return (clean, 0);
    };
    if base.is_empty() || inv_str.is_empty() || !inv_str.chars().all(|c| c.is_ascii_digit()) {
        return (clean, 0);
    }
    match inv_str.parse::<usize>() {
        Ok(inv) => (base, inv),
        Err(err) => {
            crate::logging::debug!("Chord inversion '{inv_str}' in '{clean}' overflowed: {err}");
            (clean, 0)
        }
    }
}

const MAX_INVERSION_OCTAVE_SHIFTS: usize = 11;
const MAX_MIDI_NOTE_F64: f64 = 127.0;

fn apply_chord_inversion_f64(notes: &mut [f64], inv_count: usize) {
    if inv_count == 0 || notes.is_empty() {
        return;
    }
    notes.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    let len = notes.len();
    let oct_shifts = (inv_count / len).min(MAX_INVERSION_OCTAVE_SHIFTS);
    let rem = inv_count % len;
    let base_shift = (oct_shifts as f64) * SEMITONES_PER_OCTAVE;
    for (idx, note) in notes.iter_mut().enumerate() {
        let extra = if idx < rem { SEMITONES_PER_OCTAVE } else { 0.0 };
        *note = (*note + base_shift + extra).min(MAX_MIDI_NOTE_F64);
    }
    notes.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
}

#[must_use]
fn parse_roman_numeral_parts(clean: &str) -> Option<(i32, usize, bool, &str)> {
    let bytes = clean.as_bytes();
    let mut idx = 0;
    let mut accidental = 0_i32;
    while idx < bytes.len() {
        match bytes[idx] as char {
            ACCIDENTAL_FLAT => {
                let next_ch = clean[idx + 1..].chars().next()?;
                if !matches!(next_ch, 'I' | 'V' | 'i' | 'v' | ACCIDENTAL_FLAT) {
                    return None;
                }
                accidental -= 1;
                idx += 1;
            }
            ACCIDENTAL_SHARP => {
                accidental += 1;
                idx += 1;
            }
            _ => break,
        }
    }
    let rest = &clean[idx..];
    let first = rest.chars().next()?;
    if !matches!(first, 'I' | 'V' | 'i' | 'v') {
        return None;
    }
    let is_minor = first.is_ascii_lowercase();
    let mut roman_end = 0;
    for ch in rest.chars() {
        if matches!(ch, 'I' | 'V' | 'i' | 'v') && ch.is_ascii_lowercase() == is_minor {
            roman_end += ch.len_utf8();
        } else {
            break;
        }
    }
    let roman_core = rest[..roman_end].to_ascii_uppercase();
    let degree = match roman_core.as_str() {
        ROMAN_I => 0,
        ROMAN_II => 1,
        ROMAN_III => 2,
        ROMAN_IV => 3,
        ROMAN_V => 4,
        ROMAN_VI => 5,
        ROMAN_VII => 6,
        _ => return None,
    };
    let suffix = &rest[roman_end..];
    if !suffix.is_empty() && !is_recognized_chord_quality(suffix) {
        return None;
    }
    Some((accidental, degree, is_minor, suffix))
}

#[must_use]
fn resolve_roman_quality_intervals(is_minor: bool, suffix: &str) -> Vec<f64> {
    let trimmed = suffix.trim();
    if trimmed.is_empty() {
        return if is_minor {
            INTERVALS_MINOR_TRIAD.to_vec()
        } else {
            INTERVALS_MAJOR_TRIAD.to_vec()
        };
    }
    let norm = normalize_chord_quality_case(trimmed);
    match norm.as_str() {
        CHORD_DOM7 | CHORD_DOM7_WORD => {
            if is_minor {
                INTERVALS_MIN7.to_vec()
            } else {
                INTERVALS_DOM7.to_vec()
            }
        }
        CHORD_DOM9 | CHORD_DOM9_WORD => {
            if is_minor {
                INTERVALS_MIN9.to_vec()
            } else {
                INTERVALS_DOM9.to_vec()
            }
        }
        CHORD_11 | CHORD_DOM11_WORD => {
            if is_minor {
                INTERVALS_MIN11.to_vec()
            } else {
                INTERVALS_DOM11.to_vec()
            }
        }
        CHORD_13 | CHORD_DOM13_WORD => {
            if is_minor {
                INTERVALS_MIN13.to_vec()
            } else {
                INTERVALS_DOM13.to_vec()
            }
        }
        CHORD_6 => {
            if is_minor {
                INTERVALS_MIN6.to_vec()
            } else {
                INTERVALS_MAJ6.to_vec()
            }
        }
        CHORD_6_9 | CHORD_69 => {
            if is_minor {
                INTERVALS_MIN_6_9.to_vec()
            } else {
                INTERVALS_6_9.to_vec()
            }
        }
        _ => {
            let is_major_seventh_ext =
                norm.starts_with(CHORD_MAJ) && norm != CHORD_MAJ && norm != CHORD_MAJOR;
            let has_explicit_quality_prefix = (norm.starts_with(CHORD_M) && !is_major_seventh_ext)
                || norm.starts_with(CHORD_DIM)
                || trimmed.starts_with(CHORD_DIM_SYM)
                || trimmed.starts_with(CHORD_HALF_DIM_SYM)
                || trimmed.starts_with(CHORD_HALF_DIM_UPPER_SYM)
                || norm.starts_with(CHORD_AUG)
                || norm.starts_with(CHORD_PLUS)
                || norm.starts_with(CHORD_SUS);
            if is_minor && !has_explicit_quality_prefix {
                let prefixed = format!("{CHORD_M}{norm}");
                resolve_chord_intervals(&prefixed)
            } else {
                resolve_chord_intervals(trimmed)
            }
        }
    }
}

#[must_use]
fn split_letter_chord_parts(clean: &str) -> Option<(i32, i32, i32, &str)> {
    let first_char = clean.chars().next()?;
    let base_semitone = match first_char {
        NOTE_CHAR_C => SEMITONE_C,
        NOTE_CHAR_D => SEMITONE_D,
        NOTE_CHAR_E => SEMITONE_E,
        NOTE_CHAR_F => SEMITONE_F,
        NOTE_CHAR_G => SEMITONE_G,
        NOTE_CHAR_A => SEMITONE_A,
        NOTE_CHAR_B => SEMITONE_B,
        _ => return None,
    };
    let mut idx = 1;
    let bytes = clean.as_bytes();
    let mut accidental = 0_i32;
    while idx < bytes.len() {
        match bytes[idx] as char {
            ACCIDENTAL_SHARP => accidental += 1,
            ACCIDENTAL_FLAT => accidental -= 1,
            _ => break,
        }
        idx += 1;
    }
    let raw_tail = &clean[idx..];
    if raw_tail.is_empty() || is_recognized_chord_quality(raw_tail) {
        return Some((base_semitone, accidental, DEFAULT_OCTAVE, raw_tail));
    }
    if let Some(after_neg) = raw_tail.strip_prefix(MINUS_SIGN_PREFIX)
        && !after_neg.is_empty()
        && !after_neg.starts_with(|c: char| c.is_ascii_digit())
        && is_recognized_chord_quality(after_neg)
    {
        return Some((base_semitone, accidental, MINUS_ONE_OCTAVE, after_neg));
    }
    let mut tail_chars = raw_tail.chars();
    if let Some(oct_ch) = tail_chars.next()
        && let Some(oct_digit) = oct_ch.to_digit(10)
    {
        let octave = oct_digit as i32;
        let rest = tail_chars.as_str();
        if (MIN_CHORD_OCTAVE..=MAX_CHORD_OCTAVE).contains(&octave)
            && !rest.is_empty()
            && !rest.starts_with(|c: char| c.is_ascii_digit())
            && is_recognized_chord_quality(rest)
        {
            return Some((base_semitone, accidental, octave, rest));
        }
    }
    None
}

/// Resolves a chord string (e.g. "Dm9", "Bbmaj7", "C2m7", "i", "bVI", "ii°", "V7alt") into MIDI pitches.
#[must_use]
pub fn resolve_chord_notes(chord_str: &str, root_note: &str, scale_name: &str) -> Vec<f64> {
    let clean = chord_str.trim().trim_matches(|c| c == '"' || c == '\'');
    if clean.is_empty() {
        return INTERVALS_MAJOR_TRIAD
            .iter()
            .map(|&offset| MIDDLE_C_MIDI + offset)
            .collect();
    }
    if matches!(clean, "_" | "." | "-" | "~") || clean.eq_ignore_ascii_case(STEP_STR_REST) {
        return Vec::new();
    }

    let (base_clean, inv_count) = split_inversion_suffix(clean);

    if let Some((base_part, bass_part)) = base_clean.rsplit_once(SLASH_BASS_DELIMITER)
        && bass_part
            .chars()
            .next()
            .is_some_and(|c| ('A'..='G').contains(&c))
        && let Some(bass_info) = parse_note(bass_part)
    {
        let mut chord_notes = if is_chord_symbol(base_part) {
            resolve_chord_notes(base_part, root_note, scale_name)
        } else if let Some(root_info) = parse_note(base_part) {
            INTERVALS_MAJOR_TRIAD
                .iter()
                .map(|&off| root_info.midi + off)
                .collect()
        } else {
            resolve_chord_notes(base_part, root_note, scale_name)
        };
        let lowest = chord_notes.first().copied().unwrap_or(MIDDLE_C_MIDI);
        let bass_pc =
            (MissingFloatExt::round(bass_info.midi) as i32).rem_euclid(PITCH_CLASSES_PER_OCTAVE);
        let has_explicit_octave = bass_part.chars().any(|c| c.is_ascii_digit());
        let bass_midi = if has_explicit_octave {
            bass_info.midi
        } else {
            let mut candidate = ((libm::floor(lowest) as i32 / PITCH_CLASSES_PER_OCTAVE)
                * PITCH_CLASSES_PER_OCTAVE
                + bass_pc) as f64;
            if candidate > lowest {
                candidate -= SEMITONES_PER_OCTAVE;
            }
            candidate
        };
        for n in &mut chord_notes {
            if *n < bass_midi {
                let octaves = libm::ceil((bass_midi - *n) / SEMITONES_PER_OCTAVE);
                *n += octaves * SEMITONES_PER_OCTAVE;
            }
        }
        if !chord_notes
            .iter()
            .any(|&n| (n - bass_midi).abs() < BASS_DUPLICATE_EPSILON)
        {
            chord_notes.insert(0, bass_midi);
        }
        chord_notes.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
        apply_chord_inversion_f64(&mut chord_notes, inv_count);
        return chord_notes;
    }

    // Check Roman numerals BEFORE letter roots so flat numerals (`bII`, `bIII`, `bVI`, `bVII`)
    // never collide with note letter `B`.
    if let Some((accidental, degree, is_minor, suffix)) = parse_roman_numeral_parts(base_clean) {
        let root_midi = parse_note(root_note).map_or(MIDDLE_C_MIDI, |n| n.midi);
        let scale_intervals = get_scale_intervals(scale_name);
        let degree_offset = if accidental != 0 {
            SCALE_INTERVALS_MAJOR[degree % SCALE_INTERVALS_MAJOR.len()] + accidental
        } else {
            scale_intervals[degree % scale_intervals.len()]
        };
        let base_chord_root = root_midi + f64::from(degree_offset);
        let intervals = resolve_roman_quality_intervals(is_minor, suffix);
        let mut notes: Vec<f64> = intervals
            .iter()
            .map(|&offset| base_chord_root + offset)
            .collect();
        apply_chord_inversion_f64(&mut notes, inv_count);
        return notes;
    }

    if let Some((base_semitone, accidental, octave, quality)) = split_letter_chord_parts(base_clean)
    {
        let chord_root_midi = ((octave + 1) as f64 * SEMITONES_PER_OCTAVE)
            + f64::from(base_semitone)
            + f64::from(accidental);
        let intervals = resolve_chord_intervals(quality);
        let mut notes: Vec<f64> = intervals
            .iter()
            .map(|&offset| chord_root_midi + offset)
            .collect();
        apply_chord_inversion_f64(&mut notes, inv_count);
        return notes;
    }

    let first_char = base_clean.chars().next().unwrap_or(NOTE_CHAR_C);
    if ('A'..='G').contains(&first_char) {
        let mut idx = 1;
        let bytes = base_clean.as_bytes();
        let mut accidental = 0_i32;
        while idx < bytes.len() {
            match bytes[idx] as char {
                ACCIDENTAL_SHARP => accidental += 1,
                ACCIDENTAL_FLAT => accidental -= 1,
                _ => break,
            }
            idx += 1;
        }
        let base_semitone = match first_char {
            NOTE_CHAR_D => SEMITONE_D,
            NOTE_CHAR_E => SEMITONE_E,
            NOTE_CHAR_F => SEMITONE_F,
            NOTE_CHAR_G => SEMITONE_G,
            NOTE_CHAR_A => SEMITONE_A,
            NOTE_CHAR_B => SEMITONE_B,
            _ => SEMITONE_C,
        };
        let chord_root_midi = ((DEFAULT_OCTAVE + 1) as f64 * SEMITONES_PER_OCTAVE)
            + f64::from(base_semitone)
            + f64::from(accidental);
        let intervals = resolve_chord_intervals(&base_clean[idx..]);
        let mut notes: Vec<f64> = intervals
            .iter()
            .map(|&offset| chord_root_midi + offset)
            .collect();
        apply_chord_inversion_f64(&mut notes, inv_count);
        return notes;
    }

    let root_midi = parse_note(root_note).map_or(MIDDLE_C_MIDI, |n| n.midi);
    let mut notes: Vec<f64> = INTERVALS_MAJOR_TRIAD
        .iter()
        .map(|&offset| root_midi + offset)
        .collect();
    apply_chord_inversion_f64(&mut notes, inv_count);
    notes
}

/// Returns standard progression chord symbols for common musical genres.
#[must_use]
pub fn get_genre_progression(style: &str) -> &'static [&'static str] {
    let clean = style.trim().trim_start_matches('#').to_ascii_lowercase();
    match clean.as_str() {
        GENRE_NEO_SOUL | GENRE_RNB | GENRE_LOFI => PROGRESSION_NEO_SOUL,
        GENRE_JAZZ_251 | GENRE_JAZZ | GENRE_251 | GENRE_II_V_I => PROGRESSION_JAZZ_251,
        GENRE_TECHNO_DARK | GENRE_TECHNO | GENRE_DARK => PROGRESSION_TECHNO_DARK,
        GENRE_EPIC_EDM | GENRE_EPIC | GENRE_EDM | GENRE_ANTHEM => PROGRESSION_EPIC_EDM,
        GENRE_FLAMENCO | GENRE_ANDALUSIAN => PROGRESSION_FLAMENCO,
        GENRE_POP | GENRE_FOUR_CHORD => PROGRESSION_POP,
        GENRE_HOUSE | GENRE_DEEP_HOUSE => PROGRESSION_HOUSE,
        _ => PROGRESSION_DEFAULT,
    }
}

/// Applies voice leading to smooth pitch transitions between successive chords.
#[must_use]
pub fn voice_lead_chords(chords: &[Vec<f64>]) -> Vec<Vec<f64>> {
    if chords.len() <= 1 {
        return chords.to_vec();
    }
    let mut result = Vec::with_capacity(chords.len());
    result.push(chords[0].clone());

    for i in 1..chords.len() {
        let prev = &result[i - 1];
        let curr = &chords[i];
        let mut voiced = Vec::with_capacity(curr.len());

        for (idx, &note) in curr.iter().enumerate() {
            let target = prev
                .get(idx)
                .copied()
                .unwrap_or_else(|| prev.last().copied().unwrap_or(note));
            let mut best_note = note;
            let mut best_diff = (note - target).abs();

            for oct_shift in [-24.0, -12.0, 12.0, 24.0] {
                let shifted = note + oct_shift;
                let diff = (shifted - target).abs();
                if diff < best_diff {
                    best_diff = diff;
                    best_note = shifted;
                }
            }
            voiced.push(best_note);
        }
        result.push(voiced);
    }
    result
}

/// Checks whether an unquoted identifier name represents a valid chord symbol.
#[must_use]
pub fn is_chord_symbol(name: &str) -> bool {
    let clean = name.trim();
    if clean.is_empty() {
        return false;
    }
    let (base_clean, _) = split_inversion_suffix(clean);
    if let Some((base_part, bass_part)) = base_clean.rsplit_once(SLASH_BASS_DELIMITER)
        && bass_part
            .chars()
            .next()
            .is_some_and(|c| ('A'..='G').contains(&c))
        && !bass_part.contains(PITCH_BEND_DOWN)
        && parse_note(bass_part).is_some()
        && (is_chord_symbol(base_part)
            || (base_part
                .chars()
                .next()
                .is_some_and(|c| ('A'..='G').contains(&c))
                && !base_part.contains(PITCH_BEND_DOWN)
                && parse_note(base_part).is_some()))
    {
        return true;
    }
    if parse_roman_numeral_parts(base_clean).is_some() {
        return true;
    }
    matches!(
        split_letter_chord_parts(base_clean),
        Some((_, _, _, quality)) if !quality.is_empty()
    )
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::resolve_chord_notes;

    #[test]
    fn bounded_chord_inversion_handles_huge_exponents_in_constant_time() {
        assert_eq!(
            resolve_chord_notes("C^1", "C4", "major"),
            vec![64.0, 67.0, 72.0]
        );
        assert_eq!(
            resolve_chord_notes("C^2", "C4", "major"),
            vec![67.0, 72.0, 76.0]
        );
        assert_eq!(
            resolve_chord_notes("C^3", "C4", "major"),
            vec![72.0, 76.0, 79.0]
        );
        let huge = resolve_chord_notes("C^9999999999", "C4", "major");
        assert_eq!(huge.len(), 3);
        assert!(huge.iter().all(|&n| n.is_finite() && n <= 127.0));
    }
}
