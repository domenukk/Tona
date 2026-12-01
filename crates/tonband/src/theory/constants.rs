//! Named constants for scales, genres, chord qualities, units, intervals, and step notation.

pub const SCALE_CHROMATIC: &str = "chromatic";
pub const SCALE_MAJOR: &str = "major";
pub const SCALE_IONIAN: &str = "ionian";
pub const SCALE_MINOR: &str = "minor";
pub const SCALE_NATURAL_MINOR: &str = "natural_minor";
pub const SCALE_AEOLIAN: &str = "aeolian";
pub const SCALE_DORIAN: &str = "dorian";
pub const SCALE_PHRYGIAN: &str = "phrygian";
pub const SCALE_LYDIAN: &str = "lydian";
pub const SCALE_MIXOLYDIAN: &str = "mixolydian";
pub const SCALE_LOCRIAN: &str = "locrian";
pub const SCALE_HARMONIC_MINOR: &str = "harmonic_minor";
pub const SCALE_MELODIC_MINOR: &str = "melodic_minor";
pub const SCALE_PENTATONIC_MAJOR: &str = "pentatonic_major";
pub const SCALE_PENTATONIC_MINOR: &str = "pentatonic_minor";
pub const SCALE_BLUES: &str = "blues";
pub const SCALE_PHRYGIAN_DOMINANT: &str = "phrygian_dominant";
pub const SCALE_HUNGARIAN_MINOR: &str = "hungarian_minor";
pub const SCALE_WHOLE_TONE: &str = "whole_tone";
pub const SCALE_ARABIC: &str = "arabic";
pub const SCALE_JAPANESE_INZEN: &str = "japanese_inzen";
pub const SCALE_HIRAJOSHI: &str = "hirajoshi";
pub const SCALE_SLENDRO: &str = "slendro";
pub const SCALE_PELOG: &str = "pelog";

// --- Genre Progression Constants ---
pub const GENRE_NEO_SOUL: &str = "neo_soul";
pub const GENRE_RNB: &str = "rnb";
pub const GENRE_LOFI: &str = "lofi";
pub const GENRE_JAZZ_251: &str = "jazz_251";
pub const GENRE_JAZZ: &str = "jazz";
pub const GENRE_251: &str = "251";
pub const GENRE_II_V_I: &str = "ii_v_i";
pub const GENRE_TECHNO_DARK: &str = "techno_dark";
pub const GENRE_TECHNO: &str = "techno";
pub const GENRE_DARK: &str = "dark";
pub const GENRE_EPIC_EDM: &str = "epic_edm";
pub const GENRE_EPIC: &str = "epic";
pub const GENRE_EDM: &str = "edm";
pub const GENRE_ANTHEM: &str = "anthem";
pub const GENRE_FLAMENCO: &str = "flamenco";
pub const GENRE_ANDALUSIAN: &str = "andalusian";
pub const GENRE_POP: &str = "pop";
pub const GENRE_FOUR_CHORD: &str = "four_chord";
pub const GENRE_HOUSE: &str = "house";
pub const GENRE_DEEP_HOUSE: &str = "deep_house";

// --- Chord Quality & Extension Constants ---
pub const CHORD_MAJ: &str = "maj";
pub const CHORD_MIN: &str = "min";
pub const CHORD_M: &str = "m";
pub const CHORD_MAJ7: &str = "maj7";
pub const CHORD_MIN7: &str = "min7";
pub const CHORD_M7: &str = "m7";
pub const CHORD_MAJ9: &str = "maj9";
pub const CHORD_MIN9: &str = "min9";
pub const CHORD_M9: &str = "m9";
pub const CHORD_DOM7: &str = "7";
pub const CHORD_DOM9: &str = "9";
pub const CHORD_11: &str = "11";
pub const CHORD_13: &str = "13";
pub const CHORD_7ALT: &str = "7alt";
pub const CHORD_ALT: &str = "alt";
pub const CHORD_SUS4: &str = "sus4";
pub const CHORD_SUS2: &str = "sus2";
pub const CHORD_9SUS4: &str = "9sus4";
pub const CHORD_9SUS: &str = "9sus";
pub const CHORD_7SUS4: &str = "7sus4";
pub const CHORD_7SUS: &str = "7sus";
pub const CHORD_DIM: &str = "dim";
pub const CHORD_DIM7: &str = "dim7";
pub const CHORD_DIM_SYM: &str = "°";
pub const CHORD_DIM7_SYM: &str = "°7";
pub const CHORD_AUG: &str = "aug";
pub const CHORD_M7B5: &str = "m7b5";
pub const CHORD_HALF_DIM: &str = "half_dim";
pub const CHORD_HALF_DIM_SYM: &str = "ø";
pub const CHORD_6_9: &str = "6/9";
pub const CHORD_69: &str = "69";
pub const CHORD_MAJ7_SHARP11: &str = "maj7#11";
pub const CHORD_MAJ7_SHARP11_PAREN: &str = "maj7(#11)";
pub const CHORD_7_SHARP11: &str = "7#11";
pub const CHORD_7_SHARP11_PAREN: &str = "7(#11)";
pub const CHORD_7_SHARP9: &str = "7#9";
pub const CHORD_7_SHARP9_PAREN: &str = "7(#9)";
pub const CHORD_13_FLAT9: &str = "13b9";
pub const CHORD_7_FLAT9: &str = "7b9";
pub const CHORD_7_SHARP_FLAT9_PAREN: &str = "7(#b9)";
pub const CHORD_7_FLAT9_PAREN: &str = "7(b9)";
pub const CHORD_7_FLAT13: &str = "7b13";
pub const CHORD_7_FLAT13_PAREN: &str = "7(b13)";
pub const CHORD_7_SHARP5: &str = "7#5";
pub const CHORD_7_PLUS5_PAREN: &str = "7(+5)";
pub const CHORD_7_AUG: &str = "7aug";
pub const CHORD_7_FLAT5: &str = "7b5";
pub const CHORD_7_MINUS5_PAREN: &str = "7(-5)";
pub const CHORD_MAJ13: &str = "maj13";
pub const CHORD_MIN13: &str = "min13";
pub const CHORD_M13: &str = "m13";
pub const CHORD_MIN11: &str = "min11";
pub const CHORD_M11: &str = "m11";
pub const CHORD_MMAJ7: &str = "mmaj7";
pub const CHORD_MINMAJ7: &str = "minmaj7";
pub const CHORD_M_MAJ7_PAREN: &str = "m(maj7)";
pub const CHORD_ADD9: &str = "add9";
pub const CHORD_ADD11: &str = "add11";
pub const CHORD_M6: &str = "m6";
pub const CHORD_MIN6: &str = "min6";
pub const CHORD_MAJ6: &str = "maj6";
pub const CHORD_6: &str = "6";

// --- Unit & Timing Suffix Constants ---
pub const UNIT_DB: &str = "db";
pub const UNIT_HZ: &str = "hz";
pub const UNIT_KHZ: &str = "khz";
pub const UNIT_MS: &str = "ms";
pub const UNIT_S: &str = "s";
pub const UNIT_SECS: &str = "secs";
pub const UNIT_CENT: &str = "cent";
pub const UNIT_CENTS: &str = "cents";
pub const UNIT_ST: &str = "st";
pub const UNIT_SEMITONE: &str = "semitone";
pub const UNIT_SEMITONES: &str = "semitones";
pub const UNIT_BEAT: &str = "beat";
pub const UNIT_BEATS: &str = "beats";
pub const UNIT_BAR: &str = "bar";
pub const UNIT_BARS: &str = "bars";
pub const UNIT_DOTTED: &str = "dotted";
pub const UNIT_TRIPLET: &str = "triplet";

// --- Roman Numeral Degrees ---
pub const ROMAN_I: &str = "I";
pub const ROMAN_II: &str = "II";
pub const ROMAN_III: &str = "III";
pub const ROMAN_IV: &str = "IV";
pub const ROMAN_V: &str = "V";
pub const ROMAN_VI: &str = "VI";
pub const ROMAN_VII: &str = "VII";

// --- Base Semitone Note Constants ---
pub const SEMITONE_C: i32 = 0;
pub const SEMITONE_D: i32 = 2;
pub const SEMITONE_E: i32 = 4;
pub const SEMITONE_F: i32 = 5;
pub const SEMITONE_G: i32 = 7;
pub const SEMITONE_A: i32 = 9;
pub const SEMITONE_B: i32 = 11;

// --- Acoustic & Tuning Constants ---
pub const CONCERT_A4_FREQ: f64 = 440.0;
pub const CONCERT_A4_MIDI: f64 = 69.0;
pub const SEMITONES_PER_OCTAVE: f64 = 12.0;
pub const DEFAULT_OCTAVE: i32 = 4;
pub const NOTE_NAMES_SHARP: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

// --- Tracker Step Notation Constants ---
pub const STEP_CHAR_HIT_LOWER: char = 'x';
pub const STEP_CHAR_HIT_UPPER: char = 'X';
pub const STEP_CHAR_GHOST_LOWER: char = 'o';
pub const STEP_CHAR_GHOST_UPPER: char = 'O';
pub const STEP_CHAR_ACCENT: char = '^';
pub const STEP_CHAR_SLIDE: char = '~';
pub const STEP_CHAR_REST_DOT: char = '.';
pub const STEP_CHAR_REST_UNDERSCORE: char = '_';
pub const STEP_CHAR_REST_DASH: char = '-';
pub const STEP_STR_REST: &str = "rest";
pub const DEFAULT_HIT_VELOCITY: f64 = 0.85;
pub const DEFAULT_GHOST_VELOCITY: f64 = DEFAULT_HIT_VELOCITY * 0.35;
pub const DEFAULT_ACCENT_VELOCITY: f64 = 1.0;
pub const DEFAULT_SLIDE_VELOCITY: f64 = 0.8;
pub const DEFAULT_REST_VELOCITY: f64 = 0.0;

// --- Slide, Bend & Accidental Notation ---
pub const SLIDE_ARROW: &str = "->";
pub const SLIDE_TILDE_ARROW: &str = "~>";
pub const SLIDE_TILDE: char = '~';
pub const PITCH_BEND_UP: char = '^';
pub const PITCH_BEND_DOWN: char = 'v';
pub const PITCH_CENTS_PLUS: char = '+';
pub const PITCH_CENTS_MINUS: char = '-';
pub const PITCH_CENTS_SUFFIX: char = 'c';
pub const ACCIDENTAL_SHARP: char = '#';
pub const ACCIDENTAL_SHARP_LETTER: char = 's';
pub const ACCIDENTAL_FLAT: char = 'b';
pub const NOTE_CHAR_C: char = 'C';
pub const NOTE_CHAR_D: char = 'D';
pub const NOTE_CHAR_E: char = 'E';
pub const NOTE_CHAR_F: char = 'F';
pub const NOTE_CHAR_G: char = 'G';
pub const NOTE_CHAR_A: char = 'A';
pub const NOTE_CHAR_B: char = 'B';

// --- Scale Interval Constants (Zero-allocation static slices) ---
pub const SCALE_INTERVALS_CHROMATIC: &[i32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
pub const SCALE_INTERVALS_MAJOR: &[i32] = &[0, 2, 4, 5, 7, 9, 11];
pub const SCALE_INTERVALS_MINOR: &[i32] = &[0, 2, 3, 5, 7, 8, 10];
pub const SCALE_INTERVALS_DORIAN: &[i32] = &[0, 2, 3, 5, 7, 9, 10];
pub const SCALE_INTERVALS_PHRYGIAN: &[i32] = &[0, 1, 3, 5, 7, 8, 10];
pub const SCALE_INTERVALS_LYDIAN: &[i32] = &[0, 2, 4, 6, 7, 9, 11];
pub const SCALE_INTERVALS_MIXOLYDIAN: &[i32] = &[0, 2, 4, 5, 7, 9, 10];
pub const SCALE_INTERVALS_LOCRIAN: &[i32] = &[0, 1, 3, 5, 6, 8, 10];
pub const SCALE_INTERVALS_HARMONIC_MINOR: &[i32] = &[0, 2, 3, 5, 7, 8, 11];
pub const SCALE_INTERVALS_MELODIC_MINOR: &[i32] = &[0, 2, 3, 5, 7, 9, 11];
pub const SCALE_INTERVALS_PENTATONIC_MAJOR: &[i32] = &[0, 2, 4, 7, 9];
pub const SCALE_INTERVALS_PENTATONIC_MINOR: &[i32] = &[0, 3, 5, 7, 10];
pub const SCALE_INTERVALS_BLUES: &[i32] = &[0, 3, 5, 6, 7, 10];
pub const SCALE_INTERVALS_PHRYGIAN_DOMINANT: &[i32] = &[0, 1, 4, 5, 7, 8, 10];
pub const SCALE_INTERVALS_HUNGARIAN_MINOR: &[i32] = &[0, 2, 3, 6, 7, 8, 11];
pub const SCALE_INTERVALS_WHOLE_TONE: &[i32] = &[0, 2, 4, 6, 8, 10];
pub const SCALE_INTERVALS_ARABIC: &[i32] = &[0, 1, 4, 5, 7, 8, 11];
pub const SCALE_INTERVALS_JAPANESE_INZEN: &[i32] = &[0, 1, 5, 7, 10];
pub const SCALE_INTERVALS_HIRAJOSHI: &[i32] = &[0, 2, 3, 7, 8];
pub const SCALE_INTERVALS_SLENDRO: &[i32] = &[0, 2, 5, 7, 9];
pub const SCALE_INTERVALS_PELOG: &[i32] = &[0, 1, 3, 7, 8];

/// Canonical 21-scale semitone interval table (`u8` offsets in `[0, 11]`, indices `0..=20`)
/// shared as the Single Source of Truth across `theory`, `PitchLockNode`, and `Tona`.
pub const ALL_SCALE_INTERVALS_U8: [&[u8]; 21] = [
    &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], // 0: Chromatic
    &[0, 2, 4, 5, 7, 9, 11],                 // 1: Major (Ionian)
    &[0, 2, 3, 5, 7, 8, 10],                 // 2: Minor (Aeolian)
    &[0, 2, 3, 5, 7, 9, 10],                 // 3: Dorian
    &[0, 1, 3, 5, 7, 8, 10],                 // 4: Phrygian
    &[0, 2, 4, 6, 7, 9, 11],                 // 5: Lydian
    &[0, 2, 4, 5, 7, 9, 10],                 // 6: Mixolydian
    &[0, 1, 3, 5, 6, 8, 10],                 // 7: Locrian
    &[0, 2, 3, 5, 7, 8, 11],                 // 8: Harmonic Minor
    &[0, 2, 3, 5, 7, 9, 11],                 // 9: Melodic Minor
    &[0, 2, 4, 7, 9],                        // 10: Major Pentatonic
    &[0, 3, 5, 7, 10],                       // 11: Minor Pentatonic
    &[0, 3, 5, 6, 7, 10],                    // 12: Blues
    &[0, 1, 4, 5, 7, 8, 10],                 // 13: Phrygian Dominant
    &[0, 2, 3, 6, 7, 8, 11],                 // 14: Hungarian Minor
    &[0, 2, 4, 6, 8, 10],                    // 15: Whole Tone
    &[0, 1, 4, 5, 7, 8, 11],                 // 16: Arabic (Double Harmonic Major)
    &[0, 1, 5, 7, 10],                       // 17: Japanese In Sen
    &[0, 2, 3, 7, 8],                        // 18: Hirajoshi
    &[0, 2, 5, 7, 9],                        // 19: Slendro
    &[0, 1, 3, 7, 8],                        // 20: Pelog
];

// --- Chord Semitone Interval Constants (Zero-allocation static slices) ---
pub const INTERVALS_MAJOR_TRIAD: &[f64] = &[0.0, 4.0, 7.0];
pub const INTERVALS_MINOR_TRIAD: &[f64] = &[0.0, 3.0, 7.0];
pub const INTERVALS_DIMINISHED_TRIAD: &[f64] = &[0.0, 3.0, 6.0];
pub const INTERVALS_AUGMENTED_TRIAD: &[f64] = &[0.0, 4.0, 8.0];
pub const INTERVALS_SUS2: &[f64] = &[0.0, 2.0, 7.0];
pub const INTERVALS_SUS4: &[f64] = &[0.0, 5.0, 7.0];
pub const INTERVALS_DOM7: &[f64] = &[0.0, 4.0, 7.0, 10.0];
pub const INTERVALS_MAJ7: &[f64] = &[0.0, 4.0, 7.0, 11.0];
pub const INTERVALS_MIN7: &[f64] = &[0.0, 3.0, 7.0, 10.0];
pub const INTERVALS_MIN_MAJ7: &[f64] = &[0.0, 3.0, 7.0, 11.0];
pub const INTERVALS_DIM7: &[f64] = &[0.0, 3.0, 6.0, 9.0];
pub const INTERVALS_HALF_DIM7: &[f64] = &[0.0, 3.0, 6.0, 10.0];
pub const INTERVALS_MAJ9: &[f64] = &[0.0, 4.0, 7.0, 11.0, 14.0];
pub const INTERVALS_MIN9: &[f64] = &[0.0, 3.0, 7.0, 10.0, 14.0];
pub const INTERVALS_DOM9: &[f64] = &[0.0, 4.0, 7.0, 10.0, 14.0];
pub const INTERVALS_ADD9: &[f64] = &[0.0, 4.0, 7.0, 14.0];
pub const INTERVALS_MAJ6: &[f64] = &[0.0, 4.0, 7.0, 9.0];
pub const INTERVALS_MIN6: &[f64] = &[0.0, 3.0, 7.0, 9.0];
pub const INTERVALS_6_9: &[f64] = &[0.0, 4.0, 7.0, 9.0, 14.0];
pub const INTERVALS_MIN_6_9: &[f64] = &[0.0, 3.0, 7.0, 9.0, 14.0];
pub const INTERVALS_DOM11: &[f64] = &[0.0, 4.0, 7.0, 10.0, 14.0, 17.0];
pub const INTERVALS_MIN11: &[f64] = &[0.0, 3.0, 7.0, 10.0, 14.0, 17.0];
pub const INTERVALS_DOM13: &[f64] = &[0.0, 4.0, 7.0, 10.0, 14.0, 21.0];
pub const INTERVALS_MAJ13: &[f64] = &[0.0, 4.0, 7.0, 11.0, 14.0, 21.0];
pub const INTERVALS_MIN13: &[f64] = &[0.0, 3.0, 7.0, 10.0, 14.0, 21.0];
pub const INTERVALS_7ALT: &[f64] = &[0.0, 4.0, 8.0, 10.0, 13.0];
pub const INTERVALS_7_SHARP11: &[f64] = &[0.0, 4.0, 7.0, 10.0, 18.0];
pub const INTERVALS_MAJ7_SHARP11: &[f64] = &[0.0, 4.0, 7.0, 11.0, 18.0];
pub const INTERVALS_7_SHARP9: &[f64] = &[0.0, 4.0, 7.0, 10.0, 15.0];
pub const INTERVALS_7_FLAT9: &[f64] = &[0.0, 4.0, 7.0, 10.0, 13.0];
pub const INTERVALS_13_FLAT9: &[f64] = &[0.0, 4.0, 7.0, 10.0, 13.0, 21.0];
pub const INTERVALS_7_FLAT13: &[f64] = &[0.0, 4.0, 7.0, 10.0, 20.0];
pub const INTERVALS_7_SHARP5: &[f64] = &[0.0, 4.0, 8.0, 10.0];
pub const INTERVALS_7_FLAT5: &[f64] = &[0.0, 4.0, 6.0, 10.0];
pub const INTERVALS_7SUS4: &[f64] = &[0.0, 5.0, 7.0, 10.0];
pub const INTERVALS_9SUS4: &[f64] = &[0.0, 5.0, 7.0, 10.0, 14.0];

// --- Genre Progression Constants ---
pub const PROGRESSION_NEO_SOUL: &[&str] = &["i9", "iv9", "bVII9", "V7alt"];
pub const PROGRESSION_JAZZ_251: &[&str] = &["ii7", "V7", "Imaj7", "VI7"];
pub const PROGRESSION_TECHNO_DARK: &[&str] = &["i", "bVI", "iv", "v7"];
pub const PROGRESSION_EPIC_EDM: &[&str] = &["i", "VI", "III", "VII"];
pub const PROGRESSION_FLAMENCO: &[&str] = &["i", "bVII", "bVI", "V"];
pub const PROGRESSION_POP: &[&str] = &["I", "V", "vi", "IV"];
pub const PROGRESSION_HOUSE: &[&str] = &["i7", "iv7", "bVII7", "bVImaj7"];
pub const PROGRESSION_DEFAULT: &[&str] = &["i", "iv", "v", "i"];
