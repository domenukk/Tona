//! Roman-numeral chord parsing, extended quality resolution, inversions (`^N`), and slash bass
//! for the single-dialect `harmony [...]` timeline (`SPEC.md` §7).

use alloc::{string::ToString, vec, vec::Vec};

use crate::{
    evaluator::Evaluator,
    theory::{get_scale_intervals, parse_note},
};

const PITCH_CLASSES_PER_OCTAVE: i32 = 12;
const OCTAVE_SEMITONES_U8: u8 = 12;
const DEFAULT_TONIC_MIDI: f64 = 60.0;
const BASE_CHORD_OCTAVE_MIDI: u8 = 60;
const SLASH_BASS_BASE_MIDI: u8 = 48;

impl Evaluator {
    pub(super) fn try_resolve_roman_numeral(
        clean: &str,
        root_note: &str,
        scale_name: &str,
    ) -> Option<(u8, Vec<u8>)> {
        let (accidental, roman_core, raw_tail) = split_roman_prefix(clean)?;
        let (tail_no_inv, inversion_count) = split_roman_inversion(raw_tail);
        let (qual_raw, slash_bass_str) = match tail_no_inv.split_once('/') {
            Some((before, bass)) if !bass.is_empty() => (before, Some(bass.trim())),
            _ => (tail_no_inv, None),
        };
        let suffix_lower = qual_raw.to_ascii_lowercase();
        if !Self::is_valid_roman_quality_suffix(qual_raw, &suffix_lower) {
            return None;
        }
        let (degree, major_semitones): (usize, i32) = match roman_core.to_ascii_uppercase().as_str()
        {
            "I" => (0, 0),
            "II" => (1, 2),
            "III" => (2, 4),
            "IV" => (3, 5),
            "V" => (4, 7),
            "VI" => (5, 9),
            "VII" => (6, 11),
            _ => return None,
        };
        let is_minor = roman_core.starts_with(|c: char| c.is_ascii_lowercase())
            || (suffix_lower.starts_with('m') && !suffix_lower.starts_with("maj"));
        let tonic_pc = (parse_note(root_note)
            .map_or(DEFAULT_TONIC_MIDI, |n| n.midi)
            .round() as i32)
            .rem_euclid(PITCH_CLASSES_PER_OCTAVE);
        let degree_offset = if accidental != 0 {
            major_semitones + accidental
        } else {
            let sc = get_scale_intervals(scale_name);
            sc[degree % sc.len()]
        };
        let root_midi = BASE_CHORD_OCTAVE_MIDI
            + (tonic_pc + degree_offset).rem_euclid(PITCH_CLASSES_PER_OCTAVE) as u8;
        let mut chord_notes = build_roman_chord_tones(root_midi, is_minor, qual_raw, &suffix_lower);
        apply_roman_inversion(&mut chord_notes, inversion_count);
        if let Some(bass_tok) = slash_bass_str
            && let Some(bass_pc) = Self::parse_slash_bass_pc(bass_tok)
        {
            prepend_slash_bass(&mut chord_notes, bass_pc);
        }
        Some((root_midi, chord_notes))
    }

    #[must_use]
    fn is_valid_roman_quality_suffix(raw: &str, lower: &str) -> bool {
        if raw.is_empty() {
            return true;
        }
        matches!(
            lower,
            "m" | "min"
                | "maj"
                | "6"
                | "m6"
                | "6/9"
                | "7"
                | "m7"
                | "min7"
                | "maj7"
                | "mmaj7"
                | "9"
                | "m9"
                | "min9"
                | "maj9"
                | "add9"
                | "madd9"
                | "7b9"
                | "7#9"
                | "11"
                | "m11"
                | "min11"
                | "maj11"
                | "7#11"
                | "9#11"
                | "13"
                | "m13"
                | "min13"
                | "maj13"
                | "7b13"
                | "sus"
                | "sus2"
                | "sus4"
                | "7sus"
                | "7sus2"
                | "7sus4"
                | "9sus4"
                | "dim"
                | "dim7"
                | "m7b5"
                | "7b5"
                | "7#5"
                | "aug"
                | "aug7"
                | "+"
                | "+7"
        ) || matches!(raw, "°" | "°7" | "ø" | "ø7" | "Ø" | "Ø7")
    }

    #[must_use]
    fn parse_slash_bass_pc(token: &str) -> Option<u8> {
        let with_oct = if token.bytes().any(|b| b.is_ascii_digit()) {
            token.to_string()
        } else {
            alloc::format!("{token}3")
        };
        parse_note(&with_oct)
            .map(|n| (n.midi.round() as i32).rem_euclid(PITCH_CLASSES_PER_OCTAVE) as u8)
    }
}

fn split_roman_prefix(clean: &str) -> Option<(i32, &str, &str)> {
    let bytes = clean.as_bytes();
    let mut idx = 0;
    let mut accidental: i32 = 0;
    while idx < bytes.len() {
        match bytes[idx] as char {
            'b' if bytes
                .get(idx + 1)
                .is_some_and(|&next| matches!(next as char, 'I' | 'i' | 'V' | 'v')) =>
            {
                accidental -= 1;
                idx += 1;
            }
            '#' => {
                accidental += 1;
                idx += 1;
            }
            _ => break,
        }
    }
    let start_roman = idx;
    while idx < bytes.len() && matches!(bytes[idx] as char, 'I' | 'i' | 'V' | 'v') {
        idx += 1;
    }
    if idx == start_roman {
        return None;
    }
    Some((accidental, &clean[start_roman..idx], clean[idx..].trim()))
}

fn split_roman_inversion(raw_tail: &str) -> (&str, usize) {
    match raw_tail.rsplit_once('^') {
        Some((before, inv_str))
            if !inv_str.is_empty() && inv_str.bytes().all(|b| b.is_ascii_digit()) =>
        {
            match inv_str.parse::<usize>() {
                Ok(inv) => (before, inv),
                Err(err) => {
                    tracing::debug!(
                        inversion = %inv_str,
                        error = %err,
                        "Roman numeral inversion overflowed usize"
                    );
                    (raw_tail, 0)
                }
            }
        }
        _ => (raw_tail, 0),
    }
}

fn build_roman_chord_tones(
    root_midi: u8,
    is_minor: bool,
    qual_raw: &str,
    suffix_lower: &str,
) -> Vec<u8> {
    let is_half_dim =
        qual_raw.contains('ø') || qual_raw.contains('Ø') || suffix_lower.contains("m7b5");
    let is_dim7 = suffix_lower.contains("dim7") || qual_raw.contains("°7");
    let is_dim = is_half_dim || is_dim7 || qual_raw.contains('°') || suffix_lower.contains("dim");
    let is_aug = qual_raw.contains('+') || suffix_lower.contains("aug");
    let is_sus2 = suffix_lower.contains("sus2");
    let is_sus4 = suffix_lower.contains("sus4") || (suffix_lower.contains("sus") && !is_sus2);
    let third: u8 = if is_sus2 {
        2
    } else if is_sus4 {
        5
    } else if is_dim || is_minor {
        3
    } else {
        4
    };
    let fifth: u8 = if is_dim || suffix_lower.contains("b5") {
        6
    } else if is_aug || suffix_lower.contains("#5") {
        8
    } else {
        7
    };
    let mut chord_notes = vec![root_midi, root_midi + third, root_midi + fifth];
    let is_add9 = suffix_lower.contains("add9");
    let has_13 = suffix_lower.contains("13");
    let has_11 = suffix_lower.contains("11");
    let has_9 = !is_add9 && suffix_lower.contains('9');
    let has_maj7 = suffix_lower.contains("maj7")
        || suffix_lower.contains("maj9")
        || suffix_lower.contains("maj11")
        || suffix_lower.contains("maj13");
    let has_7 = is_half_dim || is_dim7 || has_maj7 || suffix_lower.contains('7');
    let has_6 = suffix_lower.contains('6') && !has_13;

    let push_unique = |notes: &mut Vec<u8>, interval: u8| {
        let candidate = root_midi.saturating_add(interval);
        if !notes.contains(&candidate) {
            notes.push(candidate);
        }
    };

    if has_6 && !has_7 {
        push_unique(&mut chord_notes, 9);
    }
    if has_maj7 {
        push_unique(&mut chord_notes, 11);
    } else if is_dim7 {
        push_unique(&mut chord_notes, 9);
    } else if has_7 || has_9 || has_11 || has_13 {
        push_unique(&mut chord_notes, 10);
    }
    if is_add9 || has_9 || has_11 || has_13 {
        let ninth = if suffix_lower.contains("b9") {
            13
        } else if suffix_lower.contains("#9") {
            15
        } else {
            14
        };
        push_unique(&mut chord_notes, ninth);
    }
    if has_11 || has_13 {
        let eleventh = if suffix_lower.contains("#11") { 18 } else { 17 };
        push_unique(&mut chord_notes, eleventh);
    }
    if has_13 {
        let thirteenth = if suffix_lower.contains("b13") { 20 } else { 21 };
        push_unique(&mut chord_notes, thirteenth);
    }
    chord_notes
}

fn apply_roman_inversion(chord_notes: &mut [u8], inversion_count: usize) {
    if inversion_count > 0 && !chord_notes.is_empty() {
        let n = chord_notes.len();
        for step in 0..inversion_count {
            let idx_to_raise = step % n;
            chord_notes[idx_to_raise] =
                chord_notes[idx_to_raise].saturating_add(OCTAVE_SEMITONES_U8);
        }
        chord_notes.sort_unstable();
    }
}

fn prepend_slash_bass(chord_notes: &mut Vec<u8>, bass_pc: u8) {
    let mut bass_midi = SLASH_BASS_BASE_MIDI + bass_pc;
    if let Some(&lowest) = chord_notes.first() {
        while bass_midi + OCTAVE_SEMITONES_U8 < lowest {
            bass_midi += OCTAVE_SEMITONES_U8;
        }
        while bass_midi >= lowest && bass_midi >= OCTAVE_SEMITONES_U8 {
            bass_midi -= OCTAVE_SEMITONES_U8;
        }
    }
    chord_notes.insert(0, bass_midi);
}
