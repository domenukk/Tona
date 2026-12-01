//! Music theory, microtonality, chord systems, and Euclidean rhythms.
//! Re-exports the single source of truth from `audio_engine::theory`.

pub use audio_engine::theory::*;

use crate::types::constants::{
    SAMPLE_ANALOG_KICK_909, SAMPLE_CLAP_ANALOG, SAMPLE_CRISP_SNARE_808, SAMPLE_HAT_CLOSED,
    SAMPLE_OPEN_HAT_909, SAMPLE_PERC, SAMPLE_TOM,
};

/// General MIDI "Hi Wood Block" note, used for rimshot / side-stick / woodblock voices.
pub const GM_HI_WOOD_BLOCK_NOTE: u8 = 76;

/// Resolves a drum voice name/keyword to its canonical General MIDI note number.
///
/// Returns `None` if the name is not a recognized drum voice, and never emits diagnostics. Callers
/// that want a warning on an unknown voice should use [`parse_drum_or_fallback`]; callers probing
/// whether a name is a valid voice (e.g. `let d = Drum()` default resolution) should use this.
#[inline]
#[must_use]
pub fn drum_voice_note(name: &str) -> Option<u8> {
    let t = name.trim().trim_start_matches('#');
    let lower = t.to_ascii_lowercase();
    let note = if lower == "kick"
        || lower.starts_with("kick_")
        || t.eq_ignore_ascii_case(SAMPLE_ANALOG_KICK_909)
        || lower == "bd"
        || lower == "bass_drum"
        || lower == "sub_kick"
        || lower == "808"
        || lower == "bombo"
    {
        36
    } else if lower == "snare"
        || lower.starts_with("snare_")
        || t.eq_ignore_ascii_case(SAMPLE_CRISP_SNARE_808)
        || lower == "sd"
        || lower == "snare_drum"
    {
        38
    } else if lower == "clap"
        || lower.starts_with("clap_")
        || t.eq_ignore_ascii_case(SAMPLE_CLAP_ANALOG)
        || lower == "cp"
        || lower == "handclap"
    {
        39
    } else if lower == "tambourine"
        || lower == "tamb"
        || lower == "pandereta"
        || lower.starts_with("tambourine_")
        || lower.starts_with("tamb_")
    {
        54
    } else if lower == "tom_1"
        || lower == "tom1"
        || lower == "tom_hi"
        || lower == "high_tom"
        || t.eq_ignore_ascii_case(SAMPLE_PERC)
        || lower.starts_with("perc_")
        || lower == "bongo"
        || lower == "bongo_hi"
        || lower == "hi_bongo"
        || lower == "bongo_high"
        || lower == "high_bongo"
        || lower == "timbale"
        || lower == "timbale_hi"
        || lower == "hi_timbale"
        || lower == "llamador"
        || lower == "tambores"
        || lower == "tambor"
    {
        41
    } else if lower == "hat_open"
        || lower == "open_hat"
        || lower.starts_with("hat_open_")
        || lower.starts_with("open_hat_")
        || t.eq_ignore_ascii_case(SAMPLE_OPEN_HAT_909)
        || lower == "oh"
        || lower == "hihat_open"
        || lower == "hat_o"
        || lower == "hats_o"
        || lower == "shaker_open"
        || lower == "open_shaker"
        || lower.starts_with("shaker_open_")
        || lower.starts_with("open_shaker_")
        || lower == "guiro_long"
    {
        46
    } else if t.eq_ignore_ascii_case(SAMPLE_HAT_CLOSED)
        || lower == "closed_hat"
        || lower.starts_with("hat_closed_")
        || lower.starts_with("closed_hat_")
        || lower == "ch"
        || lower == "hat"
        || lower == "hats"
        || lower == "hihat_closed"
        || lower == "hat_c"
        || lower == "hats_c"
        || lower == "shaker"
        || lower == "shaker_closed"
        || lower == "closed_shaker"
        || lower.starts_with("shaker_")
        || lower == "maracas"
        || lower.starts_with("maracas_")
        || lower == "guiro"
        || lower == "guiro_short"
        || lower == "guacharaca"
        || lower == "maracon"
        || lower == "cabasa"
        || lower.starts_with("cabasa_")
    {
        42
    } else if lower == "tom_2"
        || lower == "tom2"
        || lower == "tom_mid"
        || lower == "mid_tom"
        || lower == "conga"
        || lower == "conga_hi"
        || lower == "hi_conga"
        || lower == "conga_high"
        || lower == "high_conga"
        || lower == "bongo_lo"
        || lower == "lo_bongo"
        || lower == "low_bongo"
        || lower == "timbale_lo"
        || lower == "lo_timbale"
        || lower == "low_timbale"
    {
        43
    } else if lower == "hat_pedal" || lower == "pedal_hat" {
        44
    } else if lower == "tom_3"
        || lower == "tom3"
        || lower == "tom_lo"
        || lower == "low_tom"
        || t.eq_ignore_ascii_case(SAMPLE_TOM)
        || lower == "conga_lo"
        || lower == "lo_conga"
        || lower == "low_conga"
        || lower == "alegre"
    {
        45
    } else if lower == "crash"
        || lower == "cymbal"
        || lower.starts_with("crash_")
        || lower.starts_with("cymbal_")
    {
        49
    } else if lower == "ride" || lower == "ride_cymbal" || lower.starts_with("ride_") {
        51
    } else if lower == "rim"
        || lower == "rimshot"
        || lower.starts_with("rim_")
        || lower.starts_with("rimshot_")
        || lower == "woodblock"
    {
        // GM Hi Wood Block: the `DrumMachine` routes it to the clave/cowbell pad, which the
        // bridge configures as a bright wooden click (not the low tom pad the high-tom note hits).
        GM_HI_WOOD_BLOCK_NOTE
    } else if lower == "cowbell"
        || lower == "cb"
        || lower.starts_with("cowbell_")
        || lower == "clave"
        || lower == "claves"
        || lower.starts_with("clave_")
        || lower == "agogo"
        || lower.starts_with("agogo_")
    {
        56
    } else {
        return None;
    };
    Some(note)
}

#[inline]
fn fallback_drum_note(name: &str) -> u8 {
    let other = name.trim().trim_start_matches('#').to_ascii_lowercase();
    #[cfg(feature = "std")]
    std::eprintln!(
        "[parse_drum_or_fallback] Unknown drum voice '{other}', defaulting to kick (36)"
    );
    #[cfg(not(feature = "std"))]
    tracing::warn!(
        voice = %other,
        "Unknown drum voice; defaulting to kick (36)"
    );
    36
}

/// Helper function to parse drum voice names/keywords into canonical General MIDI note numbers.
/// Unknown voices fall back to the kick (36) and emit a diagnostic on the error channel.
#[inline]
#[must_use]
pub fn parse_drum_or_fallback(name: &str) -> u8 {
    if let Some(note) = drum_voice_note(name) {
        note
    } else {
        fallback_drum_note(name)
    }
}

/// A single resolved chord span on a [`HarmonyTimeline`] (`SPEC.md` §7).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HarmonyChordSpan {
    pub start_beat: f64,
    pub end_beat: f64,
    pub root_pc: u8,
    pub midi_notes: alloc::vec::Vec<u8>,
    pub symbol: alloc::string::String,
}

/// Non-sounding single source of truth chord timeline (`SPEC.md` §7).
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct HarmonyTimeline {
    pub spans: alloc::vec::Vec<HarmonyChordSpan>,
    pub length_beats: f64,
    pub explicit_repeat: Option<usize>,
}

impl HarmonyTimeline {
    /// Returns the active [`HarmonyChordSpan`] at `beat` (wrapping modulo `length_beats` when positive).
    #[must_use]
    pub fn chord_at_beat(&self, beat: f64) -> Option<&HarmonyChordSpan> {
        if self.spans.is_empty() {
            return None;
        }
        let rel = if self.length_beats > 0.0 {
            beat.rem_euclid(self.length_beats)
        } else {
            beat.max(0.0)
        };
        self.spans
            .iter()
            .find(|span| rel >= span.start_beat - 1e-6 && rel < span.end_beat - 1e-6)
            .or_else(|| {
                self.spans
                    .iter()
                    .find(|span| rel >= span.start_beat - 1e-4 && rel <= span.end_beat + 1e-4)
            })
            .or_else(|| self.spans.last())
    }

    /// Tiles this timeline's spans across `target_beats`.
    #[must_use]
    pub fn tiled_to_beats(&self, target_beats: f64) -> Self {
        if self.spans.is_empty() || self.length_beats <= 1e-6 || target_beats <= 1e-6 {
            return self.clone();
        }
        if (self.length_beats - target_beats).abs() <= 1e-4 {
            return self.clone();
        }
        let reps = ((target_beats / self.length_beats) - 1e-6).ceil().max(1.0) as usize;
        let mut tiled_spans = alloc::vec::Vec::with_capacity(self.spans.len() * reps);
        for rep in 0..reps {
            let offset = (rep as f64) * self.length_beats;
            for span in &self.spans {
                let start_beat = offset + span.start_beat;
                if start_beat >= target_beats - 1e-6 {
                    break;
                }
                let end_beat = (offset + span.end_beat).min(target_beats);
                tiled_spans.push(HarmonyChordSpan {
                    start_beat,
                    end_beat,
                    root_pc: span.root_pc,
                    midi_notes: span.midi_notes.clone(),
                    symbol: span.symbol.clone(),
                });
            }
        }
        Self {
            spans: tiled_spans,
            length_beats: target_beats,
            explicit_repeat: self.explicit_repeat,
        }
    }
}

/// Returns `true` if `name` is an octave-less uppercase note letter (`C`, `Db`, `Ab`, `Eb`, `F#`, etc.)
/// representing a major triad chord symbol when used in a chord or `harmony` pattern.
#[must_use]
pub fn is_bare_major_triad_symbol(name: &str) -> bool {
    let clean = name.trim();
    let mut chars = clean.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !('A'..='G').contains(&first) {
        return false;
    }
    let rest = chars.as_str();
    !rest.is_empty() && rest.chars().all(|c| c == '#' || c == 'b') || rest.is_empty()
}

/// Splits an optional `^n` inversion suffix from a chord symbol (e.g. `"Cm9^1"` -> `("Cm9", 1)`).
#[must_use]
pub fn split_chord_inversion(symbol: &str) -> Option<(&str, usize)> {
    let clean = symbol.trim();
    let (base, inv_str) = clean.rsplit_once('^')?;
    if base.is_empty() || inv_str.is_empty() || !inv_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match inv_str.parse::<usize>() {
        Ok(inv) => Some((base, inv)),
        Err(err) => {
            tracing::debug!(symbol = clean, inv_str, error = %err, "Chord inversion suffix overflowed");
            None
        }
    }
}

/// Returns `true` if `token` is a chord symbol, roman numeral, slash chord, inverted chord (`Cm9^1`),
/// or bare major triad (`Db`, `Ab`, `Eb`).
#[must_use]
pub fn is_harmony_chord_token(token: &str) -> bool {
    let clean = token.trim();
    if clean.is_empty() || matches!(clean, "_" | "." | "~" | "-" | "rest") {
        return false;
    }
    let base = split_chord_inversion(clean).map_or(clean, |(b, _)| b);
    is_chord_symbol(base)
        || is_bare_major_triad_symbol(base)
        || parse_roman_numeral_spec(base).is_some()
}

/// Infers the harmonic root pitch class (`0..=11`) of a chord cluster `<C3 Eb3 G3>`.
#[must_use]
pub fn infer_cluster_root_pc(midi_notes: &[u8]) -> u8 {
    let Some(&lowest) = midi_notes.first() else {
        return 0;
    };
    let lowest_pc = lowest % 12;
    let mut pcs = [false; 12];
    for &m in midi_notes {
        pcs[usize::from(m % 12)] = true;
    }
    let has_triad = |r: u8| -> bool {
        let has_fifth = pcs[usize::from((r + 7) % 12)] || pcs[usize::from((r + 6) % 12)];
        let has_third = pcs[usize::from((r + 3) % 12)]
            || pcs[usize::from((r + 4) % 12)]
            || pcs[usize::from((r + 5) % 12)]
            || pcs[usize::from((r + 2) % 12)];
        has_fifth && has_third
    };
    if has_triad(lowest_pc) {
        return lowest_pc;
    }
    for &m in midi_notes {
        let candidate = m % 12;
        if has_triad(candidate) {
            return candidate;
        }
    }
    lowest_pc
}

const HIGH_EXT_CHORD_SUFFIXES: &[&str] = &[CHORD_DOM9, CHORD_11, CHORD_13];
const SLASH_CHORD_DELIMITER: char = '/';
const CHORD_DEGREE_ZERO: i32 = 0;
const CHORD_DEGREE_FLAT2: i32 = 1;
const CHORD_DEGREE_SECOND: i32 = 2;
const CHORD_DEGREE_MINOR_THIRD: i32 = 3;
const CHORD_DEGREE_MAJOR_THIRD: i32 = 4;
const CHORD_DEGREE_FOURTH: i32 = 5;
const CHORD_DEGREE_TRITONE: i32 = 6;
const CHORD_DEGREE_FIFTH: i32 = 7;
const CHORD_DEGREE_AUG_FIFTH: i32 = 8;
const CHORD_DEGREE_SIXTH: i32 = 9;
const CHORD_DEGREE_MINOR_SEVENTH: i32 = 10;
const CHORD_DEGREE_MAJOR_SEVENTH: i32 = 11;
const CHORD_DEGREE_FLAT_NINTH: i32 = 13;
const CHORD_DEGREE_NINTH: i32 = 14;
const CHORD_DEGREE_SHARP_NINTH: i32 = 15;
const CHORD_DEGREE_SHARP_TENTH: i32 = 16;
const CHORD_DEGREE_ELEVENTH: i32 = 17;
const CHORD_DEGREE_SHARP_ELEVENTH: i32 = 18;
const CHORD_DEGREE_FLAT_THIRTEENTH: i32 = 20;
const CHORD_DEGREE_THIRTEENTH: i32 = 21;
const CHORD_DEGREE_FLAT_FOURTEENTH: i32 = 22;
const CHORD_DEGREE_MAJOR_FOURTEENTH: i32 = 23;
const HALF_DIM_UPPER_SYM: char = 'Ø';
const CHORD_PLUS_PREFIX: char = '+';
const CHORD_SUS_PREFIX: &str = "sus";
const CHORD_DOM7_WORD: &str = "dom7";
const CHORD_DOM9_WORD: &str = "dom9";
const CHORD_DOM11_WORD: &str = "dom11";
const CHORD_DOM13_WORD: &str = "dom13";
const CHORD_MAJOR_WORD: &str = "major";
const CHORD_MIN_PREFIX: &str = "min";
const CHORD_DOM_PREFIX: &str = "dom";
const MIDDLE_C_SEMITONE: f64 = 60.0;

/// Returns `true` if `token` is a letter-root high-extension chord (`9`, `11`, `13`, e.g.
/// `Db9`, `C11`, `F#11`, `C13`, `G13`) that is never a playable melodic MIDI note.
#[must_use]
pub fn is_high_extension_chord_symbol(token: &str) -> bool {
    let clean = token.trim();
    let base = split_chord_inversion(clean).map_or(clean, |(b, _)| b);
    let mut chars = base.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !('A'..='G').contains(&first) {
        return false;
    }
    let mut rest = chars.as_str();
    while let Some(stripped) = rest
        .strip_prefix(ACCIDENTAL_SHARP)
        .or_else(|| rest.strip_prefix(ACCIDENTAL_FLAT))
    {
        rest = stripped;
    }
    HIGH_EXT_CHORD_SUFFIXES.contains(&rest)
}

/// Returns `true` if `token` is a valid Roman numeral chord symbol (including accidentals like
/// `bII`, `bIII`, `bVI`, `bVII`, `#IV`, `#iv°`, and diminished/half-diminished forms `ii°`, `iiø7`, `vii°7`).
#[must_use]
pub fn is_roman_numeral_symbol(token: &str) -> bool {
    let clean = token.trim();
    if clean.is_empty() || clean.contains('_') {
        return false;
    }
    let base = split_chord_inversion(clean).map_or(clean, |(b, _)| b);
    parse_roman_numeral_spec(base).is_some()
}

/// Returns `true` if `token` is a valid unquoted musical note identifier (rejecting string-only
/// downward `v` bend syntax such as `D4v2`).
#[must_use]
pub fn is_valid_unquoted_note_ident(token: &str) -> bool {
    let clean = token.trim();
    clean
        .chars()
        .next()
        .is_some_and(|c| ('A'..='G').contains(&c))
        && !clean.contains(PITCH_BEND_DOWN)
        && parse_note(clean).is_some()
}

/// Returns `true` if `token` is a lowercase octave-qualified note identifier inside a melodic
/// pattern (e.g. `c3`, `g3`, `eb3`, `d3`, `a3`, `f#4`).
///
/// Excludes bare lowercase letters without an octave digit, string-only downward `v` bends
/// (`d4v2`), and flat scale degrees (`b3`, `b7`).
#[must_use]
pub fn is_valid_lowercase_octave_note_ident(token: &str) -> bool {
    let clean = token.trim();
    let Some(first) = clean.chars().next() else {
        return false;
    };
    if !('a'..='g').contains(&first)
        || !clean.bytes().any(|b| b.is_ascii_digit())
        || clean.contains(PITCH_BEND_DOWN)
    {
        return false;
    }
    if first == ACCIDENTAL_FLAT && clean[1..].bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    parse_note(clean).is_some()
}

fn parse_roman_numeral_spec(clean: &str) -> Option<(i32, usize, bool, &str)> {
    let bytes = clean.as_bytes();
    let mut idx = 0;
    let mut accidental = 0i32;
    while idx < bytes.len() {
        match bytes[idx] as char {
            ACCIDENTAL_FLAT => {
                // Only treat leading 'b' as flat accidental if followed by Roman numeral I/V/i/v or another b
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
    let is_lower = first.is_ascii_lowercase();
    let mut roman_end = 0;
    for ch in rest.chars() {
        if matches!(ch, 'I' | 'V' | 'i' | 'v') && ch.is_ascii_lowercase() == is_lower {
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
    if !suffix.is_empty() {
        // Roman numerals encode major/minor triad quality by case (`I` vs `i`); a bare `m`/`M`
        // suffix is non-standard and would collide with common identifiers such as `im` or `vm`.
        if suffix.eq_ignore_ascii_case(CHORD_M) {
            return None;
        }
        let starts_octave_prefix = suffix.starts_with(['0', '2', '3', '4', '5', '8'])
            || suffix.starts_with("-1")
            || (suffix.starts_with('1') && !suffix.starts_with("11") && !suffix.starts_with("13"));
        if starts_octave_prefix || !is_chord_symbol(&alloc::format!("{NOTE_CHAR_C}{suffix}")) {
            return None;
        }
    }
    Some((accidental, degree, is_lower, suffix))
}

/// Resolves a chord symbol (`Fm`, `Dbmaj7`, `Cm9^1`, `Abmaj7/C`) or Roman numeral (`i`, `bVI`,
/// `bIII`, `bVII`, `iv`, `V7`) against `root` and `scale` into `(root_pc, midi_notes)`.
#[must_use]
pub fn resolve_harmony_symbol(
    symbol: &str,
    root: &str,
    scale: &str,
) -> Option<(u8, alloc::vec::Vec<u8>)> {
    let clean = symbol.trim().trim_matches(|c| c == '"' || c == '\'');
    if clean.is_empty() || matches!(clean, "_" | "." | "~" | "-" | "rest") {
        return None;
    }
    let (base_sym, inv_count) = split_chord_inversion(clean).unwrap_or((clean, 0));

    // 1. Slash chord `Base/Bass` (e.g. `Abmaj7/C`, `C4/E`, `C6/9/G`, excluding `C6/9`)
    if let Some((chord_part, bass_part)) = base_sym.rsplit_once(SLASH_CHORD_DELIMITER)
        && bass_part
            .chars()
            .next()
            .is_some_and(|c| ('A'..='G').contains(&c))
        && !bass_part.contains(PITCH_BEND_DOWN)
        && let Some(bass_info) = parse_note(bass_part)
    {
        const MAJOR_TRIAD_SEMITONES: [f64; 3] = [0.0, 4.0, 7.0];
        let (base_root_pc, base_notes) =
            if let Some(resolved) = resolve_harmony_symbol(chord_part, root, scale) {
                resolved
            } else if chord_part
                .chars()
                .next()
                .is_some_and(|c| ('A'..='G').contains(&c))
                && !chord_part.contains(PITCH_BEND_DOWN)
                && let Some(root_info) = parse_note(chord_part)
            {
                let root_pc = (root_info.midi.round() as i32).rem_euclid(OCTAVE_SEMITONES) as u8;
                let triad: alloc::vec::Vec<u8> = MAJOR_TRIAD_SEMITONES
                    .iter()
                    .map(|&off| (root_info.midi + off).round().clamp(0.0, 127.0) as u8)
                    .collect();
                (root_pc, triad)
            } else {
                return None;
            };
        let mut floats: alloc::vec::Vec<f64> = base_notes.into_iter().map(f64::from).collect();
        let lowest = floats.first().copied().unwrap_or(60.0);
        let bass_pc = (bass_info.midi.round() as i32).rem_euclid(OCTAVE_SEMITONES);
        let has_explicit_octave = bass_part.chars().any(|c| c.is_ascii_digit());
        let bass_midi = if has_explicit_octave {
            bass_info.midi
        } else {
            let mut candidate = ((libm::floor(lowest) as i32 / OCTAVE_SEMITONES) * OCTAVE_SEMITONES
                + bass_pc) as f64;
            if candidate > lowest {
                candidate -= SEMITONES_PER_OCTAVE;
            }
            candidate
        };
        for n in &mut floats {
            if *n < bass_midi {
                let octs = libm::ceil((bass_midi - *n) / SEMITONES_PER_OCTAVE);
                *n += octs * SEMITONES_PER_OCTAVE;
            }
        }
        if !floats.iter().any(|&n| (n - bass_midi).abs() < 0.01) {
            floats.insert(0, bass_midi);
        }
        floats.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
        let mut out: alloc::vec::Vec<u8> = floats
            .into_iter()
            .map(|n| n.round().clamp(0.0, 127.0) as u8)
            .collect();
        apply_inversion_in_place(&mut out, inv_count);
        return Some((base_root_pc, out));
    }

    // 2. Roman numeral (`i`, `bVI`, `bIII`, `bVII`, `iv`, `V7`, `ii°`, `iiø7`, `vii°7`, etc.)
    if let Some((accidental, degree, is_lower, suffix)) = parse_roman_numeral_spec(base_sym) {
        let root_midi = parse_note(root).map_or(60.0, |n| n.midi);
        let root_pc_tonic = (root_midi.round() as i32).rem_euclid(OCTAVE_SEMITONES);
        let scale_intervals = get_scale_intervals(scale);
        let semitone_offset = if accidental != 0 {
            (SCALE_INTERVALS_MAJOR[degree % SCALE_INTERVALS_MAJOR.len()] + accidental)
                .rem_euclid(OCTAVE_SEMITONES)
        } else {
            scale_intervals[degree % scale_intervals.len()].rem_euclid(OCTAVE_SEMITONES)
        };
        let chord_root_pc = ((root_pc_tonic + semitone_offset).rem_euclid(OCTAVE_SEMITONES)) as u8;
        let chord_root_midi = 60 + i32::from(chord_root_pc);
        let s_low = suffix.to_ascii_lowercase();
        let intervals: alloc::vec::Vec<f64> = match s_low.as_str() {
            "" => {
                if is_lower {
                    INTERVALS_MINOR_TRIAD.to_vec()
                } else {
                    INTERVALS_MAJOR_TRIAD.to_vec()
                }
            }
            CHORD_DOM7 | CHORD_DOM7_WORD => {
                if is_lower {
                    INTERVALS_MIN7.to_vec()
                } else {
                    INTERVALS_DOM7.to_vec()
                }
            }
            CHORD_DOM9 | CHORD_DOM9_WORD => {
                if is_lower {
                    INTERVALS_MIN9.to_vec()
                } else {
                    INTERVALS_DOM9.to_vec()
                }
            }
            CHORD_11 | CHORD_DOM11_WORD => {
                if is_lower {
                    INTERVALS_MIN11.to_vec()
                } else {
                    INTERVALS_DOM11.to_vec()
                }
            }
            CHORD_13 | CHORD_DOM13_WORD => {
                if is_lower {
                    INTERVALS_MIN13.to_vec()
                } else {
                    INTERVALS_DOM13.to_vec()
                }
            }
            CHORD_6 => {
                if is_lower {
                    INTERVALS_MIN6.to_vec()
                } else {
                    INTERVALS_MAJ6.to_vec()
                }
            }
            CHORD_6_9 | CHORD_69 => {
                if is_lower {
                    INTERVALS_MIN_6_9.to_vec()
                } else {
                    INTERVALS_6_9.to_vec()
                }
            }
            _ => {
                let is_upper_m_ext = suffix.starts_with('M')
                    && suffix[1..].starts_with(|c: char| c.is_ascii_digit());
                let is_major_seventh_ext = is_upper_m_ext
                    || (s_low.starts_with(CHORD_MAJ)
                        && s_low != CHORD_MAJ
                        && s_low != CHORD_MAJOR_WORD);
                let has_explicit_prefix = (s_low.starts_with(CHORD_M) && !is_major_seventh_ext)
                    || s_low.starts_with(CHORD_DIM)
                    || suffix.starts_with(CHORD_DIM_SYM)
                    || suffix.starts_with(CHORD_HALF_DIM_SYM)
                    || suffix.starts_with(HALF_DIM_UPPER_SYM)
                    || s_low.starts_with(CHORD_AUG)
                    || s_low.starts_with(CHORD_PLUS_PREFIX)
                    || s_low.starts_with(CHORD_SUS_PREFIX);
                let effective_sym = if is_lower && !has_explicit_prefix {
                    if is_upper_m_ext {
                        alloc::format!("{NOTE_CHAR_C}{CHORD_M}{CHORD_MAJ}{}", &s_low[1..])
                    } else {
                        alloc::format!("{NOTE_CHAR_C}{CHORD_M}{s_low}")
                    }
                } else {
                    alloc::format!("{NOTE_CHAR_C}{suffix}")
                };
                resolve_chord_notes(&effective_sym, "C4", "major")
                    .into_iter()
                    .map(|midi| midi - MIDDLE_C_SEMITONE)
                    .collect()
            }
        };
        let mut out: alloc::vec::Vec<u8> = intervals
            .iter()
            .map(|&off| (f64::from(chord_root_midi) + off).round().clamp(0.0, 127.0) as u8)
            .collect();
        apply_inversion_in_place(&mut out, inv_count);
        return Some((chord_root_pc, out));
    }

    // 3. Standard chord symbol (`Fm`, `Dbmaj7`, `Cm9`, `C2m7`, `C3maj7`, `C6/9`, `Cmaj`, `Db`, `Ab`, `Eb`)
    let first_char = base_sym.chars().next()?;
    if ('A'..='G').contains(&first_char)
        && (is_chord_symbol(base_sym) || is_bare_major_triad_symbol(base_sym))
    {
        let mut idx = 1;
        let bytes = base_sym.as_bytes();
        let mut accidental = 0i32;
        while idx < bytes.len() {
            match bytes[idx] as char {
                ACCIDENTAL_SHARP => accidental += 1,
                ACCIDENTAL_FLAT => accidental -= 1,
                _ => break,
            }
            idx += 1;
        }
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
        let chord_root_pc = (base_semitone + accidental).rem_euclid(OCTAVE_SEMITONES) as u8;
        let notes = resolve_chord_notes(base_sym, root, scale);
        if notes.is_empty() {
            return None;
        }
        let mut out: alloc::vec::Vec<u8> = notes
            .into_iter()
            .map(|n| n.round().clamp(0.0, 127.0) as u8)
            .collect();
        apply_inversion_in_place(&mut out, inv_count);
        return Some((chord_root_pc, out));
    }

    None
}

const MAX_INVERSION_OCTAVE_SHIFTS: usize = 11;
const MAX_MIDI_NOTE_U8: u8 = 127;
const SEMITONES_PER_OCTAVE_U8: u8 = 12;

fn apply_inversion_in_place(notes: &mut [u8], inv_count: usize) {
    if inv_count == 0 || notes.is_empty() {
        return;
    }
    notes.sort_unstable();
    let len = notes.len();
    let oct_shifts = (inv_count / len).min(MAX_INVERSION_OCTAVE_SHIFTS);
    let rem = inv_count % len;
    let base_shift = (oct_shifts as u8).saturating_mul(SEMITONES_PER_OCTAVE_U8);
    for (idx, note) in notes.iter_mut().enumerate() {
        let extra = if idx < rem {
            SEMITONES_PER_OCTAVE_U8
        } else {
            0
        };
        *note = note
            .saturating_add(base_shift)
            .saturating_add(extra)
            .min(MAX_MIDI_NOTE_U8);
    }
    if len > 1 {
        notes.sort_unstable();
    }
}

/// Resolves a chord-relative degree token (`1`, `3`, `5`, `7`, `b7`, `9`, `11`, `13`, `b3`, `#4`,
/// `b6`, or signed chord-tone walk `+1`, `-1`, `+2`, `-2`) against `chord` in `target_octave_midi`.
#[must_use]
pub fn resolve_chord_degree(
    chord: &HarmonyChordSpan,
    degree_token: &str,
    prev_midi: Option<u8>,
    target_octave_midi: u8,
) -> Option<u8> {
    let trimmed = degree_token.trim();
    if trimmed.is_empty() || matches!(trimmed, "_" | "." | "~" | "-" | "rest") {
        return None;
    }

    let base_octave = (i32::from(target_octave_midi) / 12) * 12;
    let root_midi = (base_octave + i32::from(chord.root_pc % 12)).clamp(0, 127) as u8;

    // 1. Signed chord-tone walk (`+1`, `-1`, `+2`, `-2`)
    if (trimmed.starts_with('+') || trimmed.starts_with('-'))
        && let Ok(delta) = trimmed.parse::<i32>()
    {
        let mut chord_pcs: alloc::vec::Vec<u8> = chord.midi_notes.iter().map(|&m| m % 12).collect();
        if chord_pcs.is_empty() {
            chord_pcs.push(chord.root_pc % 12);
        }
        chord_pcs.sort_unstable();
        chord_pcs.dedup();

        let mut pool = alloc::vec::Vec::with_capacity(64);
        for m in 0u8..=127u8 {
            if chord_pcs.contains(&(m % 12)) {
                pool.push(m);
            }
        }
        if pool.is_empty() {
            return Some(root_midi);
        }
        let anchor = prev_midi.unwrap_or(root_midi);
        return match delta.cmp(&0) {
            core::cmp::Ordering::Equal => pool
                .iter()
                .copied()
                .min_by_key(|&m| (i32::from(m) - i32::from(anchor)).abs()),
            core::cmp::Ordering::Greater => {
                let first_up_idx = pool
                    .iter()
                    .position(|&m| m > anchor)
                    .unwrap_or(pool.len() - 1);
                let target_idx = (first_up_idx + (delta as usize - 1)).min(pool.len() - 1);
                Some(pool[target_idx])
            }
            core::cmp::Ordering::Less => {
                const FIRST_CHORD_POOL_IDX: usize = 0;
                let first_down_idx = pool
                    .iter()
                    .rposition(|&m| m < anchor)
                    .unwrap_or(FIRST_CHORD_POOL_IDX);
                let steps_back = (-delta) as usize - 1;
                let target_idx = first_down_idx.saturating_sub(steps_back);
                Some(pool[target_idx])
            }
        };
    }

    // 2. Chord-relative degree (`1`..`15`, accidentals, `maj7`/`maj14`).
    let semitones = chord_degree_semitones(chord, trimmed)?;
    Some((i32::from(root_midi) + semitones).clamp(0, 127) as u8)
}

const OCTAVE_SEMITONES: i32 = 12;
const DOUBLE_OCTAVE_SEMITONES: i32 = 24;
const PITCH_CLASS_COUNT: usize = 12;
const REL_PC_FLAT2: usize = 1;
const REL_PC_SECOND: usize = 2;
const REL_PC_MINOR_THIRD: usize = 3;
const REL_PC_MAJOR_THIRD: usize = 4;
const REL_PC_FOURTH: usize = 5;
const REL_PC_TRITONE: usize = 6;
const REL_PC_FIFTH: usize = 7;
const REL_PC_AUG_FIFTH: usize = 8;
const REL_PC_SIXTH: usize = 9;
const REL_PC_MINOR_SEVENTH: usize = 10;
const REL_PC_MAJOR_SEVENTH: usize = 11;
const SYM_SHARP11: &str = "#11";
const SYM_FLAT13: &str = "b13";
const SYM_FLAT9: &str = "b9";
const SYM_SHARP9: &str = "#9";

#[must_use]
fn chord_degree_semitones(chord: &HarmonyChordSpan, trimmed: &str) -> Option<i32> {
    let mut rel_pcs = [false; PITCH_CLASS_COUNT];
    for &m in &chord.midi_notes {
        let rel = (i32::from(m) - i32::from(chord.root_pc)).rem_euclid(OCTAVE_SEMITONES) as usize;
        rel_pcs[rel] = true;
    }
    let sym_trimmed = chord.symbol.trim();
    let sym_base = split_chord_inversion(sym_trimmed).map_or(sym_trimmed, |(b, _)| b);
    let sym_low = sym_trimmed.to_ascii_lowercase();
    let is_dim_chord = sym_low.contains(CHORD_DIM) || sym_trimmed.contains(CHORD_DIM_SYM);
    let is_minor_roman =
        parse_roman_numeral_spec(sym_base).is_some_and(|(_, _, is_lower, _)| is_lower);
    let has_minor_quality_marker = sym_low.contains(CHORD_MIN_PREFIX)
        || (sym_trimmed.contains('m')
            && !sym_low.contains(CHORD_MAJ)
            && !sym_low.contains(CHORD_DIM)
            && !sym_low.contains(CHORD_DOM_PREFIX));
    let is_minor_chord = !rel_pcs[REL_PC_MAJOR_THIRD]
        && (rel_pcs[REL_PC_MINOR_THIRD] || is_minor_roman || has_minor_quality_marker);

    let third_semitones = if rel_pcs[REL_PC_MAJOR_THIRD] {
        CHORD_DEGREE_MAJOR_THIRD
    } else if rel_pcs[REL_PC_MINOR_THIRD] {
        CHORD_DEGREE_MINOR_THIRD
    } else if rel_pcs[REL_PC_FOURTH] {
        CHORD_DEGREE_FOURTH
    } else if rel_pcs[REL_PC_SECOND] {
        CHORD_DEGREE_SECOND
    } else if is_minor_chord {
        CHORD_DEGREE_MINOR_THIRD
    } else {
        CHORD_DEGREE_MAJOR_THIRD
    };
    let fifth_semitones = if rel_pcs[REL_PC_FIFTH] {
        CHORD_DEGREE_FIFTH
    } else if rel_pcs[REL_PC_TRITONE] {
        CHORD_DEGREE_TRITONE
    } else if rel_pcs[REL_PC_AUG_FIFTH] {
        CHORD_DEGREE_AUG_FIFTH
    } else {
        CHORD_DEGREE_FIFTH
    };
    let seventh_semitones = if rel_pcs[REL_PC_MAJOR_SEVENTH] {
        CHORD_DEGREE_MAJOR_SEVENTH
    } else if rel_pcs[REL_PC_MINOR_SEVENTH] {
        CHORD_DEGREE_MINOR_SEVENTH
    } else if rel_pcs[REL_PC_SIXTH] && (rel_pcs[REL_PC_TRITONE] || is_dim_chord) {
        CHORD_DEGREE_SIXTH
    } else if is_minor_chord || (sym_low.ends_with(CHORD_DOM7) && !sym_low.contains(CHORD_MAJ7)) {
        CHORD_DEGREE_MINOR_SEVENTH
    } else {
        CHORD_DEGREE_MAJOR_SEVENTH
    };
    let ninth_semitones = if rel_pcs[REL_PC_FLAT2] || sym_low.contains(SYM_FLAT9) {
        CHORD_DEGREE_FLAT_NINTH
    } else if (rel_pcs[REL_PC_MINOR_THIRD] && rel_pcs[REL_PC_MAJOR_THIRD])
        || sym_low.contains(SYM_SHARP9)
    {
        CHORD_DEGREE_SHARP_NINTH
    } else {
        CHORD_DEGREE_NINTH
    };
    let eleventh_semitones = if rel_pcs[REL_PC_FOURTH] {
        CHORD_DEGREE_ELEVENTH
    } else if (rel_pcs[REL_PC_TRITONE] && rel_pcs[REL_PC_FIFTH]) || sym_low.contains(SYM_SHARP11) {
        CHORD_DEGREE_SHARP_ELEVENTH
    } else {
        CHORD_DEGREE_ELEVENTH
    };
    let thirteenth_semitones = if rel_pcs[REL_PC_SIXTH] && (rel_pcs[REL_PC_FIFTH] || !is_dim_chord)
    {
        CHORD_DEGREE_THIRTEENTH
    } else if rel_pcs[REL_PC_AUG_FIFTH] || sym_low.contains(SYM_FLAT13) {
        CHORD_DEGREE_FLAT_THIRTEENTH
    } else {
        CHORD_DEGREE_THIRTEENTH
    };

    let semitones = match trimmed {
        "1" => CHORD_DEGREE_ZERO,
        "b2" => CHORD_DEGREE_FLAT2,
        "2" => CHORD_DEGREE_SECOND,
        "#2" | "b3" => CHORD_DEGREE_MINOR_THIRD,
        "3" => third_semitones,
        "#3" => CHORD_DEGREE_MAJOR_THIRD,
        "4" => CHORD_DEGREE_FOURTH,
        "#4" | "b5" => CHORD_DEGREE_TRITONE,
        "5" => fifth_semitones,
        "#5" | "b6" => CHORD_DEGREE_AUG_FIFTH,
        "6" | "bb7" => CHORD_DEGREE_SIXTH,
        "b7" => CHORD_DEGREE_MINOR_SEVENTH,
        "maj7" | "#7" => CHORD_DEGREE_MAJOR_SEVENTH,
        "7" => seventh_semitones,
        "8" => OCTAVE_SEMITONES,
        "b9" => CHORD_DEGREE_FLAT_NINTH,
        "9" => ninth_semitones,
        "#9" | "b10" => CHORD_DEGREE_SHARP_NINTH,
        "10" => third_semitones + OCTAVE_SEMITONES,
        "#10" => CHORD_DEGREE_SHARP_TENTH,
        "11" => eleventh_semitones,
        "#11" | "b12" => CHORD_DEGREE_SHARP_ELEVENTH,
        "12" => fifth_semitones + OCTAVE_SEMITONES,
        "#12" | "b13" => CHORD_DEGREE_FLAT_THIRTEENTH,
        "13" => thirteenth_semitones,
        "b14" => CHORD_DEGREE_FLAT_FOURTEENTH,
        "maj14" | "#14" | "b15" => CHORD_DEGREE_MAJOR_FOURTEENTH,
        "14" => seventh_semitones + OCTAVE_SEMITONES,
        "15" => DOUBLE_OCTAVE_SEMITONES,
        _ => return None,
    };
    Some(semitones)
}
