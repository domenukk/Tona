//! Music theory, scale calculations, chord resolution, and voicing algorithms.

mod chords;
mod constants;

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

pub use chords::{
    get_genre_progression, is_chord_symbol, lookup_chord_intervals, resolve_chord_notes,
    voice_lead_chords,
};
pub use constants::*;

const CENTS_PER_SEMITONE: f64 = 100.0;
const MIDDLE_C_MIDI: f64 = 60.0;

/// Returns true if the string slice matches a reserved unit suffix or keyword.
#[inline]
#[must_use]
pub fn is_reserved_unit_suffix(s: &str) -> bool {
    matches!(
        s,
        UNIT_DB
            | UNIT_HZ
            | UNIT_KHZ
            | UNIT_MS
            | UNIT_S
            | UNIT_SECS
            | UNIT_CENT
            | UNIT_CENTS
            | UNIT_ST
            | UNIT_SEMITONE
            | UNIT_SEMITONES
            | UNIT_BEAT
            | UNIT_BEATS
            | UNIT_BAR
            | UNIT_BARS
            | UNIT_DOTTED
            | UNIT_TRIPLET
    )
}

/// Parsed information about a musical pitch.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteInfo {
    pub name: String,
    pub midi: f64,
    pub freq: f64,
    pub bend_semitones: f64,
    pub slide_target: Option<f64>,
}

/// Parsed rhythmic step from string tracker notation.
#[derive(Debug, Clone, PartialEq)]
pub struct StepInfo {
    pub active: bool,
    pub velocity: f64,
    pub slide: bool,
    pub accent: bool,
}

/// Converts standard 12-TET MIDI pitch to frequency in Hz (A4 = 440 Hz).
#[inline]
#[must_use]
pub fn midi_to_freq(midi: f64) -> f64 {
    CONCERT_A4_FREQ * libm::pow(2.0, (midi - CONCERT_A4_MIDI) / SEMITONES_PER_OCTAVE)
}

/// Converts arbitrary EDO (Equal Division of Octave) microtonal MIDI pitch to frequency.
#[inline]
#[must_use]
pub fn midi_to_edo_freq(midi: f64, edo: usize) -> f64 {
    let divisions = if edo == 0 {
        SEMITONES_PER_OCTAVE
    } else {
        edo as f64
    };
    CONCERT_A4_FREQ * libm::pow(2.0, (midi - CONCERT_A4_MIDI) / divisions)
}

/// Parses a note string (e.g. "C4", "F#3", "D4^2", "D4~G4", "D4+50c") into [`NoteInfo`].
#[must_use]
pub fn parse_note(note_str: &str) -> Option<NoteInfo> {
    let trimmed = note_str.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.contains(SLIDE_ARROW)
        || trimmed.contains(SLIDE_TILDE_ARROW)
        || trimmed.contains(SLIDE_TILDE)
    {
        let (from_str, to_str) = if let Some(pair) = trimmed.split_once(SLIDE_ARROW) {
            pair
        } else if let Some(pair) = trimmed.split_once(SLIDE_TILDE_ARROW) {
            pair
        } else {
            trimmed.split_once(SLIDE_TILDE)?
        };
        let mut from_note = parse_note(from_str)?;
        let to_note = parse_note(to_str)?;
        from_note.slide_target = Some(to_note.midi);
        from_note.name = trimmed.to_string();
        return Some(from_note);
    }

    let lower = trimmed.to_ascii_lowercase();
    if is_reserved_unit_suffix(lower.as_str()) {
        return None;
    }

    let mut bend_semitones = 0.0;
    let mut base_note_str = trimmed;

    if let Some(hat_idx) = trimmed.find(PITCH_BEND_UP) {
        let bend_part = &trimmed[hat_idx + 1..];
        match bend_part.parse::<f64>() {
            Ok(b) => {
                base_note_str = &trimmed[..hat_idx];
                bend_semitones = b;
            }
            Err(parse_err) => {
                crate::logging::debug!(
                    "Invalid upward pitch bend suffix in '{trimmed}': {parse_err}"
                );
                return None;
            }
        }
    } else if let Some(v_idx) = trimmed.find(PITCH_BEND_DOWN) {
        let bend_part = &trimmed[v_idx + 1..];
        match bend_part.parse::<f64>() {
            Ok(b) => {
                base_note_str = &trimmed[..v_idx];
                bend_semitones = -b;
            }
            Err(parse_err) => {
                crate::logging::debug!(
                    "Invalid downward pitch bend suffix in '{trimmed}': {parse_err}"
                );
                return None;
            }
        }
    } else if trimmed.ends_with(PITCH_CENTS_SUFFIX)
        && (trimmed.contains(PITCH_CENTS_PLUS) || trimmed.contains(PITCH_CENTS_MINUS))
        && let Some(plus_idx) = trimmed
            .rfind(PITCH_CENTS_PLUS)
            .or_else(|| trimmed.rfind(PITCH_CENTS_MINUS))
    {
        let cents_str = &trimmed[plus_idx..trimmed.len() - 1];
        match cents_str.parse::<f64>() {
            Ok(cents) => {
                base_note_str = &trimmed[..plus_idx];
                bend_semitones = cents / CENTS_PER_SEMITONE;
            }
            Err(parse_err) => {
                crate::logging::debug!("Invalid cents suffix in '{trimmed}': {parse_err}");
                return None;
            }
        }
    }

    let mut chars = base_note_str.chars();
    let letter = chars.next()?.to_ascii_uppercase();

    let base_semitone = match letter {
        NOTE_CHAR_C => SEMITONE_C,
        NOTE_CHAR_D => SEMITONE_D,
        NOTE_CHAR_E => SEMITONE_E,
        NOTE_CHAR_F => SEMITONE_F,
        NOTE_CHAR_G => SEMITONE_G,
        NOTE_CHAR_A => SEMITONE_A,
        NOTE_CHAR_B => SEMITONE_B,
        _ => return None,
    };

    let mut accidental = 0;
    let mut rest = chars.as_str();

    while !rest.is_empty() {
        if rest.starts_with(ACCIDENTAL_SHARP)
            || (rest.starts_with(ACCIDENTAL_SHARP_LETTER)
                && rest[1..].starts_with(|c: char| c.is_ascii_digit() || c == PITCH_CENTS_MINUS))
        {
            accidental += 1;
            rest = &rest[1..];
        } else if rest.starts_with(ACCIDENTAL_FLAT) {
            accidental -= 1;
            rest = &rest[1..];
        } else {
            break;
        }
    }

    let octave: i32 = if rest.is_empty() {
        DEFAULT_OCTAVE
    } else {
        match rest.parse::<i32>() {
            Ok(oct) => oct,
            Err(parse_err) => {
                crate::logging::debug!("Invalid note octave '{rest}' in '{trimmed}': {parse_err}");
                return None;
            }
        }
    };

    let midi = ((octave + 1) * 12 + base_semitone + accidental) as f64;
    let freq = midi_to_freq(midi + bend_semitones);

    Some(NoteInfo {
        name: trimmed.to_string(),
        midi: midi + bend_semitones,
        freq,
        bend_semitones,
        slide_target: None,
    })
}

/// Converts a MIDI pitch value back into a human-readable note name (e.g. 60.0 -> "C4").
#[must_use]
pub fn midi_to_note_name(midi: f64) -> String {
    let round_midi = libm::round(midi) as i32;
    let octave = (round_midi / 12) - 1;
    let note_idx = ((round_midi % 12) + 12) % 12;
    format!("{}{}", NOTE_NAMES_SHARP[note_idx as usize], octave)
}

/// Maps a scale name or alias (`"major"`, `"#dorian"`, `"pent_minor"`, `"hirajoshi"`, ...) to its
/// canonical index (`0..=20`) in [`constants::ALL_SCALE_INTERVALS_U8`].
#[must_use]
pub fn parse_scale_index(scale_name: &str) -> Option<u8> {
    let clean = scale_name
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':')
        .trim_matches('"')
        .trim_matches('\'')
        .to_ascii_lowercase();
    match clean.as_str() {
        SCALE_CHROMATIC | "chrom" | "12tet" | "all" => Some(0),
        SCALE_MAJOR | SCALE_IONIAN | "maj" => Some(1),
        SCALE_MINOR | SCALE_NATURAL_MINOR | SCALE_AEOLIAN | "min" => Some(2),
        SCALE_DORIAN => Some(3),
        SCALE_PHRYGIAN => Some(4),
        SCALE_LYDIAN => Some(5),
        SCALE_MIXOLYDIAN | "mixo" => Some(6),
        SCALE_LOCRIAN => Some(7),
        SCALE_HARMONIC_MINOR | "harmonic" => Some(8),
        SCALE_MELODIC_MINOR | "melodic" => Some(9),
        SCALE_PENTATONIC_MAJOR | "pent_major" | "major_pentatonic" | "pentatonic" => Some(10),
        SCALE_PENTATONIC_MINOR | "pent_minor" | "minor_pentatonic" => Some(11),
        SCALE_BLUES => Some(12),
        SCALE_PHRYGIAN_DOMINANT => Some(13),
        SCALE_HUNGARIAN_MINOR => Some(14),
        SCALE_WHOLE_TONE => Some(15),
        SCALE_ARABIC => Some(16),
        SCALE_JAPANESE_INZEN | "inzen" => Some(17),
        SCALE_HIRAJOSHI => Some(18),
        SCALE_SLENDRO => Some(19),
        SCALE_PELOG => Some(20),
        _ => None,
    }
}

/// Returns the semitone offsets for a given scale mode.
#[must_use]
pub fn get_scale_intervals(scale_name: &str) -> &'static [i32] {
    const ALL_I32: [&[i32]; 21] = [
        SCALE_INTERVALS_CHROMATIC,
        SCALE_INTERVALS_MAJOR,
        SCALE_INTERVALS_MINOR,
        SCALE_INTERVALS_DORIAN,
        SCALE_INTERVALS_PHRYGIAN,
        SCALE_INTERVALS_LYDIAN,
        SCALE_INTERVALS_MIXOLYDIAN,
        SCALE_INTERVALS_LOCRIAN,
        SCALE_INTERVALS_HARMONIC_MINOR,
        SCALE_INTERVALS_MELODIC_MINOR,
        SCALE_INTERVALS_PENTATONIC_MAJOR,
        SCALE_INTERVALS_PENTATONIC_MINOR,
        SCALE_INTERVALS_BLUES,
        SCALE_INTERVALS_PHRYGIAN_DOMINANT,
        SCALE_INTERVALS_HUNGARIAN_MINOR,
        SCALE_INTERVALS_WHOLE_TONE,
        SCALE_INTERVALS_ARABIC,
        SCALE_INTERVALS_JAPANESE_INZEN,
        SCALE_INTERVALS_HIRAJOSHI,
        SCALE_INTERVALS_SLENDRO,
        SCALE_INTERVALS_PELOG,
    ];
    parse_scale_index(scale_name).map_or(SCALE_INTERVALS_MAJOR, |idx| ALL_I32[idx as usize])
}

/// Generates a sequence of scale note MIDI pitches starting from a root note and octave.
#[must_use]
pub fn get_scale_notes(root_note: &str, scale_name: &str, octave: i32, count: usize) -> Vec<f64> {
    let root_midi = parse_note(root_note).map_or(MIDDLE_C_MIDI, |n| n.midi);
    let base_root = (root_midi % SEMITONES_PER_OCTAVE) + ((octave + 1) * 12) as f64;
    let intervals = get_scale_intervals(scale_name);

    let mut notes = Vec::with_capacity(count);
    for i in 0..count {
        let oct_offset = (i / intervals.len()) as f64 * SEMITONES_PER_OCTAVE;
        let scale_step = intervals[i % intervals.len()] as f64;
        notes.push(base_root + oct_offset + scale_step);
    }
    notes
}

/// Generates an Euclidean rhythm binary pattern using Bjorklund's algorithm.
#[must_use]
pub fn generate_euclidean_rhythm(hits: usize, steps: usize) -> Vec<bool> {
    if steps == 0 {
        return Vec::new();
    }
    if hits >= steps {
        return vec![true; steps];
    }
    if hits == 0 {
        return vec![false; steps];
    }

    let mut pattern = vec![false; steps];
    for (i, item) in pattern.iter_mut().enumerate().take(steps) {
        if (i * hits) % steps < hits {
            *item = true;
        }
    }
    pattern
}

/// Parses string tracker step patterns (e.g. `"x...x...x...x..."`, `"^.~."`) into [`StepInfo`].
#[must_use]
pub fn parse_step_pattern(pattern_str: &str) -> Vec<StepInfo> {
    let mut steps = Vec::new();
    let trimmed = pattern_str.trim().trim_matches(|c| c == '"' || c == '\'');

    for ch in trimmed.chars() {
        match ch {
            STEP_CHAR_HIT_LOWER | STEP_CHAR_HIT_UPPER => steps.push(StepInfo {
                active: true,
                velocity: DEFAULT_HIT_VELOCITY,
                slide: false,
                accent: false,
            }),
            STEP_CHAR_GHOST_LOWER | STEP_CHAR_GHOST_UPPER => steps.push(StepInfo {
                active: true,
                velocity: DEFAULT_GHOST_VELOCITY,
                slide: false,
                accent: false,
            }),
            STEP_CHAR_ACCENT => steps.push(StepInfo {
                active: true,
                velocity: DEFAULT_ACCENT_VELOCITY,
                slide: false,
                accent: true,
            }),
            STEP_CHAR_SLIDE => steps.push(StepInfo {
                active: true,
                velocity: DEFAULT_SLIDE_VELOCITY,
                slide: true,
                accent: false,
            }),
            STEP_CHAR_REST_DOT | STEP_CHAR_REST_UNDERSCORE | STEP_CHAR_REST_DASH => {
                steps.push(StepInfo {
                    active: false,
                    velocity: DEFAULT_REST_VELOCITY,
                    slide: false,
                    accent: false,
                });
            }
            _ => {}
        }
    }

    if steps.is_empty() {
        steps.push(StepInfo {
            active: true,
            velocity: DEFAULT_SLIDE_VELOCITY,
            slide: false,
            accent: false,
        });
    }

    steps
}

/// Parsed rhythmic and pitch step info.
#[derive(Debug, Clone, PartialEq)]
pub struct StepPitchInfo {
    pub active: bool,
    pub midi: f64,
    pub velocity: f64,
    pub slide: bool,
    pub accent: bool,
}

fn push_char_steps(base_tok: &str, default_root_midi: f64, steps: &mut Vec<StepPitchInfo>) {
    for ch in base_tok.chars() {
        match ch {
            STEP_CHAR_HIT_LOWER | STEP_CHAR_HIT_UPPER => steps.push(StepPitchInfo {
                active: true,
                midi: default_root_midi,
                velocity: DEFAULT_HIT_VELOCITY,
                slide: false,
                accent: false,
            }),
            STEP_CHAR_GHOST_LOWER | STEP_CHAR_GHOST_UPPER => steps.push(StepPitchInfo {
                active: true,
                midi: default_root_midi,
                velocity: DEFAULT_GHOST_VELOCITY,
                slide: false,
                accent: false,
            }),
            STEP_CHAR_ACCENT => steps.push(StepPitchInfo {
                active: true,
                midi: default_root_midi + SEMITONES_PER_OCTAVE,
                velocity: DEFAULT_ACCENT_VELOCITY,
                slide: false,
                accent: true,
            }),
            STEP_CHAR_SLIDE => steps.push(StepPitchInfo {
                active: true,
                midi: default_root_midi,
                velocity: DEFAULT_SLIDE_VELOCITY,
                slide: true,
                accent: false,
            }),
            STEP_CHAR_REST_DOT | STEP_CHAR_REST_UNDERSCORE | STEP_CHAR_REST_DASH => {
                steps.push(StepPitchInfo {
                    active: false,
                    midi: default_root_midi,
                    velocity: DEFAULT_REST_VELOCITY,
                    slide: false,
                    accent: false,
                });
            }
            _ => {}
        }
    }
}

/// Parses string tracker step patterns with pitch info into [`StepPitchInfo`].
#[must_use]
pub fn parse_pitch_step_pattern(pattern_str: &str, default_root_midi: f64) -> Vec<StepPitchInfo> {
    let mut steps = Vec::new();
    let trimmed = pattern_str.trim().trim_matches(|c| c == '"' || c == '\'');

    for tok in trimmed
        .split(|c: char| c.is_whitespace() || c == '[' || c == ']')
        .filter(|s| !s.is_empty())
    {
        let (base_tok, multiplier) = if let Some(idx) = tok.find('*') {
            let base = &tok[..idx];
            let suffix = &tok[idx + 1..];
            let count: usize = if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
                match suffix.parse::<usize>() {
                    Ok(parsed) => parsed.max(1),
                    Err(overflow_err) => {
                        crate::logging::debug!(
                            "Step multiplier '{suffix}' overflowed ({overflow_err}); clamping to 64"
                        );
                        64
                    }
                }
            } else {
                1
            };
            (base, count)
        } else {
            (tok, 1)
        };

        let step = if let Some(note) = parse_note(base_tok) {
            StepPitchInfo {
                active: true,
                midi: note.midi,
                velocity: DEFAULT_HIT_VELOCITY,
                slide: false,
                accent: false,
            }
        } else {
            match base_tok {
                "x" | "X" => StepPitchInfo {
                    active: true,
                    midi: default_root_midi,
                    velocity: DEFAULT_HIT_VELOCITY,
                    slide: false,
                    accent: false,
                },
                "o" | "O" => StepPitchInfo {
                    active: true,
                    midi: default_root_midi,
                    velocity: DEFAULT_GHOST_VELOCITY,
                    slide: false,
                    accent: false,
                },
                "^" => StepPitchInfo {
                    active: true,
                    midi: default_root_midi + SEMITONES_PER_OCTAVE,
                    velocity: DEFAULT_ACCENT_VELOCITY,
                    slide: false,
                    accent: true,
                },
                "~" => StepPitchInfo {
                    active: true,
                    midi: default_root_midi,
                    velocity: DEFAULT_SLIDE_VELOCITY,
                    slide: true,
                    accent: false,
                },
                "." | "_" | "-" | STEP_STR_REST => StepPitchInfo {
                    active: false,
                    midi: default_root_midi,
                    velocity: DEFAULT_REST_VELOCITY,
                    slide: false,
                    accent: false,
                },
                _ => {
                    push_char_steps(base_tok, default_root_midi, &mut steps);
                    continue;
                }
            }
        };

        for _ in 0..multiplier {
            steps.push(step.clone());
        }
    }

    if steps.is_empty() {
        steps.push(StepPitchInfo {
            active: true,
            midi: default_root_midi,
            velocity: DEFAULT_SLIDE_VELOCITY,
            slide: false,
            accent: false,
        });
    }

    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_NOTE_F_SHARP_HASH_4: &str = "F#4";
    const TEST_NOTE_F_SHARP_S_4: &str = "Fs4";
    const TEST_NOTE_C_SHARP_S_2: &str = "Cs2";
    const EXPECTED_MIDI_F_SHARP_4: f64 = 66.0;
    const EXPECTED_MIDI_C_SHARP_2: f64 = 37.0;
    const MIDI_EPSILON: f64 = 1e-6;

    #[test]
    fn test_parse_note_supports_hash_flat_and_s_sharp_notation() {
        let f_sharp_hash = parse_note(TEST_NOTE_F_SHARP_HASH_4);
        let f_sharp_s = parse_note(TEST_NOTE_F_SHARP_S_4);
        assert!(f_sharp_hash.is_some());
        assert!(f_sharp_s.is_some());
        if let (Some(h), Some(s)) = (f_sharp_hash, f_sharp_s) {
            assert!((h.midi - EXPECTED_MIDI_F_SHARP_4).abs() < MIDI_EPSILON);
            assert!((s.midi - EXPECTED_MIDI_F_SHARP_4).abs() < MIDI_EPSILON);
            assert!((h.freq - s.freq).abs() < MIDI_EPSILON);
        }

        let c_sharp_s = parse_note(TEST_NOTE_C_SHARP_S_2);
        assert!(c_sharp_s.is_some());
        if let Some(cs) = c_sharp_s {
            assert!((cs.midi - EXPECTED_MIDI_C_SHARP_2).abs() < MIDI_EPSILON);
        }
    }

    #[test]
    fn test_parse_note_rejects_malformed_bend_cents_and_octave_suffixes() {
        assert_eq!(parse_note("D4^not_a_number"), None);
        assert_eq!(parse_note("D4vnot_a_number"), None);
        assert_eq!(parse_note("D4+badc"), None);
        assert_eq!(parse_note("D999999999999999999"), None);
    }
}
