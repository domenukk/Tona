//! Pure, `no_std`, zero-allocation chord theory, continuous note-by-note voicing,
//! bass split, multi-octave harp expansion, and rhythmic comping masks.

use serde::{Deserialize, Serialize};

/// Maximum simultaneous MIDI notes generated per held input root (up to 3 octaves + bass).
pub const MAX_CHORD_NOTES: usize = 16;
/// Maximum base chord pitch classes (triad + up to 2 extensions).
pub const MAX_BASE_CHORD_NOTES: usize = 6;
/// Default continuous voicing rotation span in octaves (`-1.0..=+1.0` sweeps `±3` octaves).
pub const DEFAULT_VOICING_OCTAVE_SPAN: i32 = 3;
/// Lowest MIDI note emitted by the independent bass split engine (`C1 = 24`).
pub const MIN_BASS_SPLIT_MIDI: i32 = 24;
/// Highest MIDI note emitted by the independent bass split engine (`C4 = 60`).
pub const MAX_BASS_SPLIT_MIDI: i32 = 60;
/// Maximum supported multi-octave strum/harp span.
pub const MAX_STRUM_OCTAVES: u8 = 3;

const SEMITONES_PER_OCTAVE: i32 = 12;
const MIN_MIDI_NOTE: i32 = 0;
const MAX_MIDI_NOTE: i32 = 127;

/// Diatonic major scale pitch-class offsets and triad qualities (`I ii iii IV V vi vii°`).
const MAJOR_DIATONIC_DEGREES: [(i32, ChordType); 7] = [
    (0, ChordType::Major),
    (2, ChordType::Minor),
    (4, ChordType::Minor),
    (5, ChordType::Major),
    (7, ChordType::Major),
    (9, ChordType::Minor),
    (11, ChordType::Dim),
];

/// Diatonic natural minor scale pitch-class offsets and triad qualities (`i ii° III iv v VI VII`).
const MINOR_DIATONIC_DEGREES: [(i32, ChordType); 7] = [
    (0, ChordType::Minor),
    (2, ChordType::Dim),
    (3, ChordType::Major),
    (5, ChordType::Minor),
    (7, ChordType::Minor),
    (8, ChordType::Major),
    (10, ChordType::Major),
];

/// Comping step velocity-tier masks (`0`=rest, `1`=soft/broken, `2`=normal, `3`=accent).
const COMP_MASK_QUARTER: [u8; 16] = [3, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0];
const COMP_MASK_OFFBEAT: [u8; 16] = [0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0, 3, 0];
const COMP_MASK_BOSSA: [u8; 16] = [3, 0, 0, 2, 0, 0, 2, 0, 0, 0, 3, 0, 0, 2, 0, 0];
const COMP_MASK_BROKEN: [u8; 16] = [3, 0, 1, 0, 2, 0, 1, 0, 3, 0, 1, 0, 2, 0, 1, 0];
const COMP_MASK_SYNCOPATED: [u8; 16] = [3, 0, 0, 2, 0, 0, 3, 0, 0, 2, 0, 0, 2, 0, 1, 0];
const COMP_MASK_WALTZ: [u8; 12] = [3, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0];

/// Available base chord qualities for [`super::ChordifierNode`].
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    audio_engine_macros::ParamEnum,
)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum ChordType {
    /// Major triad (`0, 4, 7` semitones).
    #[default]
    #[param_enum(tag = "major", aliases = ["maj", "ionian"])]
    Major = 0,
    /// Minor triad (`0, 3, 7` semitones).
    #[param_enum(tag = "minor", aliases = ["min", "m", "aeolian"])]
    Minor = 1,
    /// Major 7th (`0, 4, 7, 11` semitones).
    #[param_enum(tag = "maj7", aliases = ["major7", "major_7"])]
    Maj7 = 2,
    /// Minor 7th (`0, 3, 7, 10` semitones).
    #[param_enum(tag = "min7", aliases = ["minor7", "minor_7", "m7"])]
    Min7 = 3,
    /// Suspended 4th (`0, 5, 7` semitones).
    #[param_enum(tag = "sus4", aliases = ["sus", "suspended"])]
    Sus4 = 4,
    /// Power chord (`0, 7, 12` semitones).
    #[param_enum(tag = "power", aliases = ["fifth", "5", "power_chord"])]
    Power = 5,
    /// Octave duplicate (`0, 12` semitones).
    #[param_enum(tag = "octave", aliases = ["oct"])]
    Octave = 6,
    /// Diminished triad (`0, 3, 6` semitones).
    #[param_enum(tag = "dim", aliases = ["diminished"])]
    Dim = 7,
    /// Augmented triad (`0, 4, 8` semitones).
    #[param_enum(tag = "aug", aliases = ["augmented"])]
    Aug = 8,
}

/// Backwards-compatible alias for [`ChordType`].
pub type ChordScheme = ChordType;

impl ChordType {
    #[must_use]
    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Minor,
            2 => Self::Maj7,
            3 => Self::Min7,
            4 => Self::Sus4,
            5 => Self::Power,
            6 => Self::Octave,
            7 => Self::Dim,
            8 => Self::Aug,
            _ => Self::Major,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> f32 {
        self as u8 as f32
    }

    #[must_use]
    pub const fn get_intervals(self) -> &'static [i32] {
        match self {
            Self::Major => &[0, 4, 7],
            Self::Minor => &[0, 3, 7],
            Self::Maj7 => &[0, 4, 7, 11],
            Self::Min7 => &[0, 3, 7, 10],
            Self::Sus4 => &[0, 5, 7],
            Self::Power => &[0, 7, 12],
            Self::Octave => &[0, 12],
            Self::Dim => &[0, 3, 6],
            Self::Aug => &[0, 4, 8],
        }
    }
}

/// Stackable harmonic extension modifier layered over a [`ChordType`].
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    audio_engine_macros::ParamEnum,
)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum ChordExtension {
    /// No extra harmonic extension beyond [`ChordType`].
    #[default]
    #[param_enum(tag = "none", aliases = ["off"])]
    None = 0,
    /// Major 6th (`+9` semitones).
    #[param_enum(tag = "sixth", aliases = ["6", "add6"])]
    Sixth = 1,
    /// Minor 7th (`+10` semitones).
    #[param_enum(tag = "m7", aliases = ["min7", "dom7", "b7"])]
    Minor7 = 2,
    /// Major 7th (`+11` semitones).
    #[param_enum(tag = "maj7", aliases = ["M7"])]
    Major7 = 3,
    /// Ninth (`+10` + `+14` semitones when no 7th is present, else `+14`).
    #[param_enum(tag = "ninth", aliases = ["9"])]
    Ninth = 4,
    /// Added 9th without 7th (`+14` semitones).
    #[param_enum(tag = "add9")]
    Add9 = 5,
}

impl ChordExtension {
    #[must_use]
    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Sixth,
            2 => Self::Minor7,
            3 => Self::Major7,
            4 => Self::Ninth,
            5 => Self::Add9,
            _ => Self::None,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> f32 {
        self as u8 as f32
    }
}

/// Key-lock scale mode for automatic diatonic root snapping and triad quality selection.
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    audio_engine_macros::ParamEnum,
)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum ChordKeyScale {
    /// Natural major (`I ii iii IV V vi vii°`).
    #[default]
    #[param_enum(tag = "major", aliases = ["maj"])]
    Major = 0,
    /// Natural minor (`i ii° III iv v VI VII`).
    #[param_enum(tag = "minor", aliases = ["min"])]
    Minor = 1,
}

impl ChordKeyScale {
    #[must_use]
    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Minor,
            _ => Self::Major,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> f32 {
        self as u8 as f32
    }
}

/// Note ordering for multi-octave strum and harp sweeps.
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    audio_engine_macros::ParamEnum,
)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum StrumDirection {
    /// Ascending from lowest to highest voice.
    #[default]
    #[param_enum(tag = "up")]
    Up = 0,
    /// Descending from highest to lowest voice.
    #[param_enum(tag = "down")]
    Down = 1,
    /// Ascending then descending back without repeating apex/nadir notes.
    #[param_enum(tag = "updown", aliases = ["up_down", "harp"])]
    UpDown = 2,
}

impl StrumDirection {
    #[must_use]
    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Down,
            2 => Self::UpDown,
            _ => Self::Up,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> f32 {
        self as u8 as f32
    }
}

/// Built-in rhythmic chord comping pattern applied while keys are held.
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    audio_engine_macros::ParamEnum,
)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum CompPattern {
    /// Disabled: sustain held chord directly.
    #[default]
    #[param_enum(tag = "off", aliases = ["pad", "sustained"])]
    Off = 0,
    /// Quarter-note pulse (`1, 2, 3, 4`).
    #[param_enum(tag = "quarter", aliases = ["pulse"])]
    QuarterPulse = 1,
    /// Offbeat 8th-note stabs (`1&, 2&, 3&, 4&`).
    #[param_enum(tag = "offbeat", aliases = ["stab", "dub"])]
    OffbeatStab = 2,
    /// Classic syncopated bossa/latin comping figure.
    #[param_enum(tag = "bossa")]
    Bossa = 3,
    /// Broken-chord alternating root/upper voices.
    #[param_enum(tag = "broken", aliases = ["harp"])]
    BrokenHarp = 4,
    /// Pop/house syncopated 16th-grid chord figure.
    #[param_enum(tag = "syncopated", aliases = ["pop"])]
    SyncopatedPop = 5,
    /// 3/4 waltz pulse (`1-2-3` across 12 sixteenth steps).
    #[param_enum(tag = "waltz")]
    Waltz = 6,
}

impl CompPattern {
    #[must_use]
    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => Self::QuarterPulse,
            2 => Self::OffbeatStab,
            3 => Self::Bossa,
            4 => Self::BrokenHarp,
            5 => Self::SyncopatedPop,
            6 => Self::Waltz,
            _ => Self::Off,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> f32 {
        self as u8 as f32
    }

    /// Returns the rhythmic velocity-tier slice (`0`=rest, `1`=soft, `2`=normal, `3`=accent).
    #[must_use]
    pub const fn step_mask(self) -> &'static [u8] {
        match self {
            Self::Off => &[],
            Self::QuarterPulse => &COMP_MASK_QUARTER,
            Self::OffbeatStab => &COMP_MASK_OFFBEAT,
            Self::Bossa => &COMP_MASK_BOSSA,
            Self::BrokenHarp => &COMP_MASK_BROKEN,
            Self::SyncopatedPop => &COMP_MASK_SYNCOPATED,
            Self::Waltz => &COMP_MASK_WALTZ,
        }
    }
}

/// Snaps an input MIDI root note to the nearest diatonic degree in `(key_root_pc, scale)`
/// and returns `(snapped_midi, diatonic_triad_quality)`.
#[must_use]
pub fn snap_root_and_quality_to_key(
    root_midi: u8,
    key_root_pc: u8,
    scale: ChordKeyScale,
) -> (u8, ChordType) {
    let table = match scale {
        ChordKeyScale::Major => &MAJOR_DIATONIC_DEGREES,
        ChordKeyScale::Minor => &MINOR_DIATONIC_DEGREES,
    };
    let key_pc = i32::from(key_root_pc % 12);
    let midi = i32::from(root_midi);
    let rel_pc = (midi - key_pc).rem_euclid(SEMITONES_PER_OCTAVE);
    let mut best_delta = SEMITONES_PER_OCTAVE;
    let mut best_quality = table[0].1;
    for &(deg_pc, quality) in table {
        let mut delta = deg_pc - rel_pc;
        if delta > 6 {
            delta -= SEMITONES_PER_OCTAVE;
        } else if delta < -6 {
            delta += SEMITONES_PER_OCTAVE;
        }
        if delta.abs() < best_delta.abs() {
            best_delta = delta;
            best_quality = quality;
        }
    }
    let snapped = (midi + best_delta).clamp(MIN_MIDI_NOTE, MAX_MIDI_NOTE) as u8;
    (snapped, best_quality)
}

/// Appends unique base chord pitches for `(root_midi, scheme, extension)` into `out`
/// and returns the resulting voice count (`<= MAX_BASE_CHORD_NOTES`).
#[must_use]
pub fn build_base_chord_notes(
    root_midi: u8,
    scheme: ChordType,
    extension: ChordExtension,
    out: &mut [i32; MAX_BASE_CHORD_NOTES],
) -> usize {
    fn push_unique(buf: &mut [i32; MAX_BASE_CHORD_NOTES], cur_len: &mut usize, pitch: i32) {
        if *cur_len < MAX_BASE_CHORD_NOTES && !buf[..*cur_len].contains(&pitch) {
            buf[*cur_len] = pitch;
            *cur_len += 1;
        }
    }
    let root = i32::from(root_midi);
    let mut len = 0_usize;
    for &interval in scheme.get_intervals() {
        push_unique(out, &mut len, root + interval);
    }
    let has_seventh = out[..len].iter().any(|&n| matches!(n - root, 10 | 11));
    match extension {
        ChordExtension::None => {}
        ChordExtension::Sixth => push_unique(out, &mut len, root + 9),
        ChordExtension::Minor7 => push_unique(out, &mut len, root + 10),
        ChordExtension::Major7 => push_unique(out, &mut len, root + 11),
        ChordExtension::Ninth => {
            if !has_seventh {
                push_unique(out, &mut len, root + 10);
            }
            push_unique(out, &mut len, root + 14);
        }
        ChordExtension::Add9 => push_unique(out, &mut len, root + 14),
    }
    out[..len].sort_unstable();
    len
}

/// Applies integer note-by-note inversion rotation (`step > 0` lifts the lowest note `+12 st`
/// one note at a time; `step < 0` drops the highest note `-12 st` one note at a time).
pub fn rotate_chord_inversion_steps(notes: &mut [i32], steps: i32) {
    let len = notes.len() as i32;
    if len == 0 || steps == 0 {
        return;
    }
    notes.sort_unstable();
    if steps > 0 {
        let shifts = (steps % len) as usize;
        let octaves = steps / len;
        for note in notes.iter_mut() {
            *note += octaves * SEMITONES_PER_OCTAVE;
        }
        for note in notes.iter_mut().take(shifts) {
            *note += SEMITONES_PER_OCTAVE;
        }
    } else {
        let inv_abs = steps.saturating_abs();
        let shifts = (inv_abs % len) as usize;
        let octaves = inv_abs / len;
        for note in notes.iter_mut() {
            *note -= octaves * SEMITONES_PER_OCTAVE;
        }
        let n_len = notes.len();
        for k in 0..shifts {
            notes[n_len - 1 - k] -= SEMITONES_PER_OCTAVE;
        }
    }
    notes.sort_unstable();
}

/// Continuously rotates chord tones **one note at a time** across `±max_octave_span` octaves
/// for `voicing ∈ [-1.0, +1.0]` (`0.0` leaves `notes` in root position).
pub fn apply_continuous_chord_voicing(notes: &mut [i32], voicing: f32, max_octave_span: i32) {
    if notes.is_empty() || !voicing.is_finite() || max_octave_span <= 0 {
        return;
    }
    let clamped = voicing.clamp(-1.0, 1.0);
    let max_steps = (notes.len() as i32) * max_octave_span;
    let raw_steps = clamped * (max_steps as f32);
    let rounded = if raw_steps >= 0.0 {
        (raw_steps + 0.5) as i32
    } else {
        (raw_steps - 0.5) as i32
    };
    rotate_chord_inversion_steps(notes, rounded);
}

/// Computes an independent root-following (or chord-tone rotated) bass MIDI note
/// from `bass_voicing ∈ [-2.0, +2.0]`.
///
/// Integer octaves shift down (`-1.0` = one octave below root, `-2.0` = two octaves below);
/// positive `bass_voicing` steps through chord tones (`0..chord_notes.len()`) in the bass
/// register clamped to `[MIN_BASS_SPLIT_MIDI, MAX_BASS_SPLIT_MIDI]`.
#[must_use]
pub fn compute_bass_split_note(
    root_midi: u8,
    chord_notes: &[i32],
    bass_voicing: f32,
) -> Option<u8> {
    if !bass_voicing.is_finite() {
        return None;
    }
    let bv = bass_voicing.clamp(-2.0, 2.0);
    let base_root = i32::from(root_midi);
    let raw_pitch = if bv <= 0.0 || chord_notes.is_empty() {
        let oct_shift = if bv < -1.25 {
            -2
        } else if bv < -0.25 {
            -1
        } else {
            0
        };
        base_root + oct_shift * SEMITONES_PER_OCTAVE
    } else {
        let max_idx = (chord_notes.len() - 1) as f32;
        let idx = ((bv * 0.5) * max_idx + 0.5) as usize;
        let chosen_pc =
            chord_notes[idx.min(chord_notes.len() - 1)].rem_euclid(SEMITONES_PER_OCTAVE);
        let target_oct = (base_root - SEMITONES_PER_OCTAVE).div_euclid(SEMITONES_PER_OCTAVE);
        target_oct * SEMITONES_PER_OCTAVE + chosen_pc
    };
    let mut folded = raw_pitch;
    while folded > MAX_BASS_SPLIT_MIDI {
        folded -= SEMITONES_PER_OCTAVE;
    }
    while folded < MIN_BASS_SPLIT_MIDI {
        folded += SEMITONES_PER_OCTAVE;
    }
    Some(folded.clamp(MIN_MIDI_NOTE, MAX_MIDI_NOTE) as u8)
}

/// Expands `base_notes` across `1..=MAX_STRUM_OCTAVES` octaves in [`StrumDirection`] order,
/// returning the written element count (`<= MAX_CHORD_NOTES`).
#[must_use]
pub fn expand_multi_octave_notes(
    base_notes: &[i32],
    octaves: u8,
    direction: StrumDirection,
    out: &mut [i32; MAX_CHORD_NOTES],
) -> usize {
    let clamped_oct = octaves.clamp(1, MAX_STRUM_OCTAVES);
    let mut asc = [0_i32; MAX_CHORD_NOTES];
    let mut asc_len = 0_usize;
    for oct in 0..clamped_oct {
        let shift = i32::from(oct) * SEMITONES_PER_OCTAVE;
        for &n in base_notes {
            let p = n + shift;
            if (MIN_MIDI_NOTE..=MAX_MIDI_NOTE).contains(&p)
                && asc_len < MAX_CHORD_NOTES
                && !asc[..asc_len].contains(&p)
            {
                asc[asc_len] = p;
                asc_len += 1;
            }
        }
    }
    asc[..asc_len].sort_unstable();
    match direction {
        StrumDirection::Up => {
            out[..asc_len].copy_from_slice(&asc[..asc_len]);
            asc_len
        }
        StrumDirection::Down => {
            for (dst_i, src_i) in (0..asc_len).rev().enumerate() {
                out[dst_i] = asc[src_i];
            }
            asc_len
        }
        StrumDirection::UpDown => {
            out[..asc_len].copy_from_slice(&asc[..asc_len]);
            let mut written = asc_len;
            if asc_len > 2 {
                for src_i in (1..(asc_len - 1)).rev() {
                    if written >= MAX_CHORD_NOTES {
                        break;
                    }
                    out[written] = asc[src_i];
                    written += 1;
                }
            }
            written
        }
    }
}
