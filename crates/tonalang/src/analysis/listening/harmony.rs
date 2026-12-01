//! Harmony checks for the listening report: held semitone clashes, voicing roughness and the
//! key each section implies.

use alloc::{string::String, vec::Vec};

use audio_engine::stem_separation::{PITCH_CLASS_COUNT, PITCH_CLASS_NAMES};
use serde::{Deserialize, Serialize};

use super::{
    meter::SongMeterGrid,
    notes::{PartNotes, SongNote},
};
use crate::stem_export::BEATS_PER_BAR;

/// Shortest overlap (beats) for two clashing notes to count: shorter ones read as passing tones.
pub const MIN_CLASH_OVERLAP_BEATS: f64 = 0.5;
/// Quietest velocity of either note for a clash to count (ghost notes do not clash audibly).
pub const MIN_CLASH_VELOCITY: f32 = 0.3;
/// Onset tolerance (beats) within which two notes in the same part count as one chord voicing.
pub const SAME_ONSET_TOLERANCE_BEATS: f64 = 0.125;
/// Minimum share of a bar's pitch-class energy a detected 7th/9th chord must account for.
const MIN_CHORD_COVERAGE_SHARE: f64 = 0.75;
/// Bonus weight fraction awarded when the bar's lowest bass note matches a candidate chord root.
const BASS_ROOT_BONUS_SHARE: f64 = 0.25;
/// Weight multiplier for 7th/9th extensions when scoring candidate chords.
const EXTENSION_SCORE_WEIGHT: f64 = 0.85;
/// Harmonics per note in the roughness model.
const ROUGHNESS_HARMONICS: usize = 6;
/// Amplitude ratio between consecutive harmonics in the roughness model.
const HARMONIC_ROLLOFF: f64 = 0.88;
/// Sethares (1993) dissonance-curve constants.
const SETHARES_B1: f64 = 3.5;
const SETHARES_B2: f64 = 5.75;
const SETHARES_D_STAR: f64 = 0.24;
const SETHARES_S1: f64 = 0.0207;
const SETHARES_S2: f64 = 18.96;
/// Roughness slices per beat (16th notes).
const SLICES_PER_BEAT: f64 = 4.0;
const CONCERT_A4_HZ: f64 = 440.0;
const CONCERT_A4_MIDI: f64 = 69.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
/// Krumhansl-Kessler key profiles (probe-tone ratings, tonic first).
const MAJOR_PROFILE: [f64; PITCH_CLASS_COUNT] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR_PROFILE: [f64; PITCH_CLASS_COUNT] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];
/// Scale degrees (semitones above the tonic) heard as in key. Minor includes the raised
/// leading tone of harmonic minor, which pop and dance music use constantly.
const MAJOR_DEGREES: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
const MINOR_DEGREES: [u8; 8] = [0, 2, 3, 5, 7, 8, 10, 11];

/// Close dissonant intervals that sound like a clash when held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClashInterval {
    MinorSecond,
    MajorSeventh,
    MinorNinth,
}

impl ClashInterval {
    const fn from_semitones(semitones: u32) -> Option<Self> {
        match semitones {
            1 => Some(Self::MinorSecond),
            11 => Some(Self::MajorSeventh),
            13 => Some(Self::MinorNinth),
            _ => None,
        }
    }

    /// How harsh the interval sounds relative to a minor second.
    #[must_use]
    pub const fn harshness(self) -> f64 {
        match self {
            Self::MinorSecond => 1.0,
            Self::MinorNinth => 0.8,
            Self::MajorSeventh => 0.5,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::MinorSecond => "minor 2nd",
            Self::MajorSeventh => "major 7th",
            Self::MinorNinth => "minor 9th",
        }
    }
}

/// Two held notes forming a close dissonance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clash {
    pub start_beat: f64,
    pub part_a: String,
    pub part_b: String,
    pub midi_a: f32,
    pub midi_b: f32,
    pub interval: ClashInterval,
    pub overlap_beats: f64,
    /// Overlap x quieter velocity x interval harshness.
    pub weight: f64,
    /// True when both notes are chord tones (triad + 7th/9th extension) of the bar's chord.
    #[serde(default)]
    pub voicing_rub: bool,
}

impl Clash {
    #[must_use]
    pub fn bar(&self) -> usize {
        (self.start_beat / BEATS_PER_BAR).floor() as usize
    }

    #[must_use]
    pub fn bar_on_grid(&self, grid: &SongMeterGrid) -> usize {
        grid.beat_to_bar_floor(self.start_beat)
    }
}

/// Detected 7th/9th chord in a bar: `(root_pc, triad_pcs, extension_pcs)`.
type BarChord = (u8, [u8; 3], [u8; 3]);

/// Estimates the prevailing triad + 7th/9th chord of `bar` when at least 3 pitch classes sound.
fn detect_bar_chord(parts: &[PartNotes], bar: usize, grid: &SongMeterGrid) -> Option<BarChord> {
    let (start_beat, end_beat) = grid.bar_beat_span(bar);
    let mut histogram = [0.0_f64; PITCH_CLASS_COUNT];
    let mut lowest_midi = f32::MAX;
    let mut bass_pc: Option<u8> = None;
    for note in parts
        .iter()
        .filter(|part| part.role.is_pitched())
        .flat_map(|part| part.notes.iter())
    {
        let overlap = (note.end_beat.min(end_beat) - note.start_beat.max(start_beat)).max(0.0);
        if overlap <= 0.0 || note.velocity < MIN_CLASH_VELOCITY {
            continue;
        }
        let pc = pitch_class(note.midi);
        histogram[usize::from(pc)] += overlap * f64::from(note.velocity);
        if note.midi < lowest_midi {
            lowest_midi = note.midi;
            bass_pc = Some(pc);
        }
    }
    let total: f64 = histogram.iter().sum();
    let distinct_pcs = histogram.iter().filter(|&&w| w > 0.0).count();
    if total <= 0.0 || distinct_pcs < 3 {
        return None;
    }

    let templates: [([u8; 3], [u8; 2]); 3] = [
        ([0, 4, 7], [11, 2]),
        ([0, 3, 7], [10, 2]),
        ([0, 4, 7], [10, 2]),
    ];
    let mut best: Option<(f64, f64, BarChord)> = None;
    for root in 0..PITCH_CLASS_COUNT as u8 {
        for (triad_rel, ext_rel) in templates {
            let triad = triad_rel.map(|d| (root + d) % PITCH_CLASS_COUNT as u8);
            let ext = [
                (root + ext_rel[0]) % PITCH_CLASS_COUNT as u8,
                (root + ext_rel[1]) % PITCH_CLASS_COUNT as u8,
                root,
            ];
            if let Some(b_pc) = bass_pc {
                let rootless_third_in_bass = lowest_midi >= 54.0 && b_pc == triad[1];
                if b_pc != root && !rootless_third_in_bass {
                    continue;
                }
            }
            let triad_present = triad
                .iter()
                .filter(|&&pc| histogram[usize::from(pc)] > 0.0)
                .count();
            if triad_present < 2 {
                continue;
            }
            let triad_weight: f64 = triad.iter().map(|&pc| histogram[usize::from(pc)]).sum();
            let ext_weight: f64 = ext[..2].iter().map(|&pc| histogram[usize::from(pc)]).sum();
            let covered = triad_weight + ext_weight;
            let outside = (total - covered).max(0.0);
            let bass_bonus = if bass_pc == Some(root) {
                BASS_ROOT_BONUS_SHARE * total
            } else {
                0.0
            };
            let score = triad_weight + EXTENSION_SCORE_WEIGHT * ext_weight + bass_bonus - outside;
            if best.is_none_or(|(best_score, _, _)| score > best_score) {
                best = Some((score, covered, (root, triad, ext)));
            }
        }
    }
    let (_, covered, chord) = best?;
    (covered / total >= MIN_CHORD_COVERAGE_SHARE).then_some(chord)
}

/// True when `midi_a` and `midi_b` are a triad tone and a 7th/9th extension of `bar`'s chord.
fn is_chord_tone_rub(
    parts: &[PartNotes],
    bar: usize,
    grid: &SongMeterGrid,
    midi_a: f32,
    midi_b: f32,
) -> bool {
    let Some((_, triad, ext)) = detect_bar_chord(parts, bar, grid) else {
        return false;
    };
    let pc_a = pitch_class(midi_a);
    let pc_b = pitch_class(midi_b);
    (triad.contains(&pc_a) && ext.contains(&pc_b)) || (triad.contains(&pc_b) && ext.contains(&pc_a))
}

/// Finds held minor 2nds, major 7ths and minor 9ths between pitched parts in 4/4.
#[must_use]
pub fn find_clashes(parts: &[PartNotes]) -> Vec<Clash> {
    find_clashes_with_grid(parts, &SongMeterGrid::four_four())
}

/// Finds held minor 2nds, major 7ths and minor 9ths between pitched parts on `grid`.
#[must_use]
pub fn find_clashes_with_grid(parts: &[PartNotes], grid: &SongMeterGrid) -> Vec<Clash> {
    let mut notes: Vec<(usize, &SongNote)> = parts
        .iter()
        .enumerate()
        .filter(|(_, part)| part.role.is_pitched())
        .flat_map(|(index, part)| part.notes.iter().map(move |note| (index, note)))
        .filter(|(_, note)| note.velocity >= MIN_CLASH_VELOCITY)
        .collect();
    notes.sort_by(|a, b| a.1.start_beat.total_cmp(&b.1.start_beat));

    let mut clashes = Vec::new();
    let mut active: Vec<(usize, &SongNote)> = Vec::new();
    for &(part_index, note) in &notes {
        active.retain(|(_, held)| held.end_beat > note.start_beat);
        for &(held_part, held) in &active {
            if held_part == part_index
                && (note.start_beat - held.start_beat).abs() <= SAME_ONSET_TOLERANCE_BEATS
            {
                continue;
            }
            let semitones = (note.midi - held.midi).abs().round() as u32;
            let Some(interval) = ClashInterval::from_semitones(semitones) else {
                continue;
            };
            let overlap_beats = note.overlap_beats(held);
            if overlap_beats < MIN_CLASH_OVERLAP_BEATS {
                continue;
            }
            let bar = grid.beat_to_bar_floor(note.start_beat.max(held.start_beat));
            let voicing_rub = is_chord_tone_rub(parts, bar, grid, held.midi, note.midi);
            clashes.push(Clash {
                start_beat: note.start_beat,
                part_a: parts[held_part].id.clone(),
                part_b: parts[part_index].id.clone(),
                midi_a: held.midi,
                midi_b: note.midi,
                interval,
                overlap_beats,
                weight: overlap_beats
                    * f64::from(note.velocity.min(held.velocity))
                    * interval.harshness(),
                voicing_rub,
            });
        }
        active.push((part_index, note));
    }
    clashes
}

fn midi_to_hz(midi: f64) -> f64 {
    CONCERT_A4_HZ * 2_f64.powf((midi - CONCERT_A4_MIDI) / SEMITONES_PER_OCTAVE)
}

/// Sethares dissonance of two partials (`f_low <= f_high`).
fn partial_dissonance(f_low: f64, f_high: f64) -> f64 {
    let scale = SETHARES_D_STAR / (SETHARES_S1 * f_low + SETHARES_S2);
    let distance = scale * (f_high - f_low);
    (-SETHARES_B1 * distance).exp() - (-SETHARES_B2 * distance).exp()
}

/// Level- and doubling-independent voicing roughness of simultaneous notes `(midi, velocity)`.
///
/// Computes Sethares dissonance of harmonic pairs belonging to different notes, divided by the
/// total cross-note pair amplitude weight. Single notes score 0, octave doublings ~0.008, close
/// triads ~0.011, and semitone clusters >= 0.015.
#[must_use]
pub fn chord_roughness(notes: &[(f32, f32)]) -> f64 {
    if notes.len() < 2 {
        return 0.0;
    }
    let partials: Vec<(usize, f64, f64)> = notes
        .iter()
        .enumerate()
        .flat_map(|(note_idx, &(midi, velocity))| {
            let fundamental = midi_to_hz(f64::from(midi));
            (0..ROUGHNESS_HARMONICS).map(move |harmonic| {
                (
                    note_idx,
                    fundamental * (harmonic + 1) as f64,
                    f64::from(velocity) * HARMONIC_ROLLOFF.powi(harmonic as i32),
                )
            })
        })
        .collect();
    let mut dissonance = 0.0;
    let mut pair_weight = 0.0;
    for (i, &(note_i, f_i, a_i)) in partials.iter().enumerate() {
        for &(note_j, f_j, a_j) in &partials[i + 1..] {
            if note_i == note_j {
                continue;
            }
            let weight = a_i * a_j;
            pair_weight += weight;
            let (low, high) = if f_i <= f_j { (f_i, f_j) } else { (f_j, f_i) };
            dissonance += weight * partial_dissonance(low, high);
        }
    }
    if pair_weight > 0.0 {
        dissonance / pair_weight
    } else {
        0.0
    }
}

/// Mean roughness of the pitched notes sounding in 4/4 bar `bar`.
#[must_use]
pub fn bar_roughness(parts: &[PartNotes], bar: usize) -> Option<f64> {
    bar_roughness_with_grid(parts, bar, &SongMeterGrid::four_four())
}

/// Mean roughness of the pitched notes sounding in bar `bar` on `grid`.
#[must_use]
pub fn bar_roughness_with_grid(
    parts: &[PartNotes],
    bar: usize,
    grid: &SongMeterGrid,
) -> Option<f64> {
    let (bar_start, bar_end) = grid.bar_beat_span(bar);
    let slices = ((bar_end - bar_start).max(0.25) * SLICES_PER_BEAT)
        .round()
        .max(1.0) as usize;
    let mut total = 0.0;
    let mut counted = 0usize;
    for slice in 0..slices {
        let time = bar_start + (slice as f64 + 0.5) / SLICES_PER_BEAT;
        let sounding: Vec<(f32, f32)> = parts
            .iter()
            .filter(|part| part.role.is_pitched())
            .flat_map(|part| part.notes.iter())
            .filter(|note| note.start_beat <= time && note.end_beat > time)
            .map(|note| (note.midi, note.velocity))
            .collect();
        if sounding.len() >= 2 {
            total += chord_roughness(&sounding);
            counted += 1;
        }
    }
    if counted > 0 {
        Some(total / counted as f64)
    } else {
        None
    }
}

/// Major or minor mode of a key estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyMode {
    Major,
    Minor,
}

impl KeyMode {
    const fn degrees(self) -> &'static [u8] {
        match self {
            Self::Major => &MAJOR_DEGREES,
            Self::Minor => &MINOR_DEGREES,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Major => "major",
            Self::Minor => "minor",
        }
    }
}

/// Key implied by a span of notes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyEstimate {
    pub tonic_pitch_class: u8,
    pub mode: KeyMode,
    /// Pearson correlation with the winning profile (1 = perfect fit).
    pub correlation: f64,
    /// Share of note time (velocity weighted) outside the key's scale.
    pub out_of_key_share: f64,
    pub name: String,
}

impl KeyEstimate {
    /// True when pitch class `pitch_class` belongs to the key's scale.
    #[must_use]
    pub fn contains(&self, pitch_class: u8) -> bool {
        let degree = (pitch_class + PITCH_CLASS_COUNT as u8 - self.tonic_pitch_class)
            % PITCH_CLASS_COUNT as u8;
        self.mode.degrees().contains(&degree)
    }
}

const fn pitch_class(midi: f32) -> u8 {
    (midi.round() as i32).rem_euclid(PITCH_CLASS_COUNT as i32) as u8
}

fn correlation(a: &[f64; PITCH_CLASS_COUNT], b: &[f64; PITCH_CLASS_COUNT]) -> f64 {
    let mean_a = a.iter().sum::<f64>() / PITCH_CLASS_COUNT as f64;
    let mean_b = b.iter().sum::<f64>() / PITCH_CLASS_COUNT as f64;
    let (mut covariance, mut var_a, mut var_b) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        covariance += (x - mean_a) * (y - mean_b);
        var_a += (x - mean_a).powi(2);
        var_b += (y - mean_b).powi(2);
    }
    let denominator = (var_a * var_b).sqrt();
    if denominator > 0.0 {
        covariance / denominator
    } else {
        0.0
    }
}

/// Estimates the key of the pitched notes sounding in `[start_beat, end_beat)` (duration x
/// velocity weighted Krumhansl-Kessler). `None` when no pitched note sounds there.
#[must_use]
pub fn estimate_key(parts: &[PartNotes], start_beat: f64, end_beat: f64) -> Option<KeyEstimate> {
    let mut histogram = [0.0_f64; PITCH_CLASS_COUNT];
    for note in parts
        .iter()
        .filter(|part| part.role.is_pitched())
        .flat_map(|part| part.notes.iter())
    {
        let clipped = (note.end_beat.min(end_beat) - note.start_beat.max(start_beat)).max(0.0);
        histogram[usize::from(pitch_class(note.midi))] += clipped * f64::from(note.velocity);
    }
    let total: f64 = histogram.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let mut best: Option<(f64, u8, KeyMode)> = None;
    for tonic in 0..PITCH_CLASS_COUNT {
        for (mode, profile) in [
            (KeyMode::Major, &MAJOR_PROFILE),
            (KeyMode::Minor, &MINOR_PROFILE),
        ] {
            let rotated: [f64; PITCH_CLASS_COUNT] = core::array::from_fn(|pc| {
                profile[(pc + PITCH_CLASS_COUNT - tonic) % PITCH_CLASS_COUNT]
            });
            let score = correlation(&histogram, &rotated);
            if best.is_none_or(|(best_score, _, _)| score > best_score) {
                best = Some((score, tonic as u8, mode));
            }
        }
    }
    let (correlation, tonic_pitch_class, mode) = best?;
    let mut estimate = KeyEstimate {
        tonic_pitch_class,
        mode,
        correlation,
        out_of_key_share: 0.0,
        name: alloc::format!(
            "{} {}",
            PITCH_CLASS_NAMES[usize::from(tonic_pitch_class)],
            mode.label()
        ),
    };
    let outside: f64 = histogram
        .iter()
        .enumerate()
        .filter(|(pc, _)| !estimate.contains(*pc as u8))
        .map(|(_, weight)| weight)
        .sum();
    estimate.out_of_key_share = outside / total;
    Some(estimate)
}

/// Two pitched parts in one section that change chord root on incompatible grids (`SPEC.md` §7, §20, `ML.51`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarmonicRhythmMismatch {
    pub section: String,
    pub start_bar: usize,
    pub end_bar: usize,
    pub part_a: String,
    pub part_b: String,
    pub period_a_beats: f64,
    pub period_b_beats: f64,
    pub first_disagree_beat: f64,
    pub root_a: u8,
    pub root_b: u8,
}

#[derive(Debug, Clone)]
struct SectionRootGrid {
    part_id: String,
    role: super::notes::PartRole,
    reads_harmony: bool,
    /// Root pitch class for each beat of the section (`num_bars * bpb_steps`).
    beat_roots: Vec<Option<u8>>,
    /// Whether each beat had `>= 3` distinct pitch classes forming a triad/chord.
    beat_is_triad: Vec<bool>,
    /// Uniform root pitch class for each bar (`0..num_bars`) when the bar holds a single root.
    bar_roots: Vec<Option<u8>>,
}

fn infer_triad_root_from_pcs(pcs: &[u8], preferred_pc: u8) -> Option<u8> {
    let mut mask = [false; PITCH_CLASS_COUNT];
    for &pc in pcs {
        mask[usize::from(pc % PITCH_CLASS_COUNT as u8)] = true;
    }
    let is_triad_at = |r: u8| -> bool {
        let r_usize = usize::from(r);
        if !mask[r_usize] {
            return false;
        }
        let has_fifth = mask[usize::from((r + 7) % 12)] || mask[usize::from((r + 6) % 12)];
        let has_third = mask[usize::from((r + 3) % 12)]
            || mask[usize::from((r + 4) % 12)]
            || mask[usize::from((r + 2) % 12)]
            || mask[usize::from((r + 5) % 12)];
        has_fifth && has_third
    };
    if is_triad_at(preferred_pc) {
        return Some(preferred_pc);
    }
    pcs.iter().find(|&&pc| is_triad_at(pc)).copied()
}

fn compute_part_section_grid(
    part: &PartNotes,
    reads_harmony: bool,
    num_bars: usize,
    sec_start: f64,
    sec_end: f64,
    bpb: f64,
) -> Option<SectionRootGrid> {
    if num_bars < 2 || !part.role.is_pitched() {
        return None;
    }
    let bpb_steps = bpb.round().max(1.0) as usize;
    let beat_len = bpb / (bpb_steps as f64);
    if !part.sounds_in(sec_start, sec_end) {
        return None;
    }
    if part.role == super::notes::PartRole::Melody
        && !part.can_form_triad_in(sec_start, sec_end, beat_len)
    {
        return None;
    }

    let total_beats = num_bars * bpb_steps;
    let mut beat_roots = Vec::with_capacity(total_beats);
    let mut beat_is_triad = Vec::with_capacity(total_beats);
    let mut next_note_idx = 0usize;
    let mut active_indices: Vec<usize> = Vec::new();
    let mut overlapping: Vec<&SongNote> = Vec::new();

    for beat_idx in 0..total_beats {
        let b_start = sec_start + (beat_idx as f64) * beat_len;
        let b_end = b_start + beat_len;
        while next_note_idx < part.notes.len()
            && part.notes[next_note_idx].start_beat < b_end - 0.02
        {
            let note = &part.notes[next_note_idx];
            if note.velocity >= 0.2 && note.end_beat > b_start + 0.02 {
                active_indices.push(next_note_idx);
            }
            next_note_idx += 1;
        }
        active_indices.retain(|&idx| part.notes[idx].end_beat > b_start + 0.02);
        overlapping.clear();
        for &idx in &active_indices {
            let n = &part.notes[idx];
            let ov = n.end_beat.min(b_end) - n.start_beat.max(b_start);
            if ov > 0.02 {
                overlapping.push(n);
            }
        }
        if overlapping.is_empty() {
            beat_roots.push(None);
            beat_is_triad.push(false);
            continue;
        }
        overlapping.sort_by(|a, b| {
            a.start_beat
                .total_cmp(&b.start_beat)
                .then(a.midi.total_cmp(&b.midi))
        });
        let first_pc = pitch_class(overlapping[0].midi);
        let lowest_pc = overlapping
            .iter()
            .min_by(|a, b| a.midi.total_cmp(&b.midi))
            .map_or(first_pc, |n| pitch_class(n.midi));

        let mut pcs = Vec::new();
        let mut weights = [0.0_f64; PITCH_CLASS_COUNT];
        for n in &overlapping {
            let pc = pitch_class(n.midi);
            let ov = (n.end_beat.min(b_end) - n.start_beat.max(b_start)).max(0.0);
            weights[usize::from(pc)] += ov * f64::from(n.velocity);
            if !pcs.contains(&pc) {
                pcs.push(pc);
            }
        }

        if pcs.len() >= 3 {
            let pref = if part.role == super::notes::PartRole::Harmony {
                lowest_pc
            } else {
                first_pc
            };
            if let Some(triad_root) = infer_triad_root_from_pcs(&pcs, pref)
                .or_else(|| infer_triad_root_from_pcs(&pcs, lowest_pc))
            {
                beat_roots.push(Some(triad_root));
                beat_is_triad.push(true);
                continue;
            }
        }
        if pcs.len() == 1 {
            beat_roots.push(Some(pcs[0]));
        } else if pcs.len() == 2 {
            let (p0, p1) = (pcs[0], pcs[1]);
            let root = if (p0 + 7) % 12 == p1 {
                p0
            } else if (p1 + 7) % 12 == p0 {
                p1
            } else if weights[usize::from(p0)] >= weights[usize::from(p1)] {
                p0
            } else {
                p1
            };
            beat_roots.push(Some(root));
        } else {
            beat_roots.push(Some(lowest_pc));
        }
        beat_is_triad.push(false);
    }

    if part.role == super::notes::PartRole::Melody && !beat_is_triad.iter().any(|&t| t) {
        return None;
    }

    let mut bar_roots = Vec::with_capacity(num_bars);
    for b in 0..num_bars {
        let slice = &beat_roots[b * bpb_steps..(b + 1) * bpb_steps];
        let active: Vec<u8> = slice.iter().copied().flatten().collect();
        if active.is_empty() {
            bar_roots.push(None);
        } else {
            let first = active[0];
            if active.iter().all(|&r| r == first) {
                bar_roots.push(Some(first));
            } else {
                bar_roots.push(None);
            }
        }
    }

    Some(SectionRootGrid {
        part_id: part.id.clone(),
        role: part.role,
        reads_harmony,
        beat_roots,
        beat_is_triad,
        bar_roots,
    })
}

fn build_harmony_ssot_grid(
    graph: &crate::types::CompiledGraph,
    sec_name: &str,
    start_bar: usize,
    end_bar: usize,
    bpb: f64,
) -> Option<SectionRootGrid> {
    let num_bars = end_bar.saturating_sub(start_bar);
    if num_bars < 2 {
        return None;
    }
    let master = graph.nodes.get(crate::types::constants::NODE_MASTER)?;
    let sec_map = master
        .params
        .get("section_harmony_spans")
        .and_then(serde_json::Value::as_object);
    let clean_sec = sec_name.trim_start_matches('#').trim_start_matches(':');
    let spans_val = sec_map
        .and_then(|m| {
            m.get(clean_sec).or_else(|| {
                m.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(clean_sec))
                    .map(|(_, v)| v)
            })
        })
        .or_else(|| master.params.get("song_harmony_spans"))?;
    let Ok(spans) =
        serde_json::from_value::<Vec<crate::theory::HarmonyChordSpan>>(spans_val.clone())
    else {
        return None;
    };
    if spans.is_empty() {
        return None;
    }
    let length_beats = spans.iter().map(|s| s.end_beat).fold(0.0_f64, f64::max);
    let timeline = crate::theory::HarmonyTimeline {
        spans,
        length_beats,
        explicit_repeat: None,
    };

    let bpb_steps = bpb.round().max(1.0) as usize;
    let beat_len = bpb / (bpb_steps as f64);
    let total_beats = num_bars * bpb_steps;
    let mut beat_roots = Vec::with_capacity(total_beats);
    let mut beat_is_triad = Vec::with_capacity(total_beats);
    for beat_idx in 0..total_beats {
        if let Some(ch) = timeline.chord_at_beat((beat_idx as f64) * beat_len + 0.1) {
            beat_roots.push(Some(ch.root_pc % 12));
            beat_is_triad.push(true);
        } else {
            beat_roots.push(None);
            beat_is_triad.push(false);
        }
    }
    let mut bar_roots = Vec::with_capacity(num_bars);
    for b in 0..num_bars {
        let slice = &beat_roots[b * bpb_steps..(b + 1) * bpb_steps];
        let active: Vec<u8> = slice.iter().copied().flatten().collect();
        if !active.is_empty() && active.iter().all(|&r| r == active[0]) {
            bar_roots.push(Some(active[0]));
        } else {
            bar_roots.push(None);
        }
    }
    Some(SectionRootGrid {
        part_id: String::from("harmony"),
        role: super::notes::PartRole::Harmony,
        reads_harmony: true,
        beat_roots,
        beat_is_triad,
        bar_roots,
    })
}

fn extract_bar_progression(grid: &SectionRootGrid, bpb: f64) -> Option<(Vec<u8>, f64)> {
    if grid.bar_roots.iter().any(Option::is_none) {
        return None;
    }
    let roots: Vec<u8> = grid.bar_roots.iter().copied().flatten().collect();
    if roots.len() < 2 {
        return None;
    }
    let mut runs: Vec<(u8, usize)> = Vec::new();
    for r in roots {
        if let Some(last) = runs.last_mut()
            && last.0 == r
        {
            last.1 += 1;
        } else {
            runs.push((r, 1));
        }
    }
    if runs.len() < 2 {
        return None;
    }
    let mut distinct = Vec::new();
    for &(r, _) in &runs {
        if !distinct.contains(&r) {
            distinct.push(r);
        }
    }
    if distinct.len() < 2 {
        return None;
    }
    let period_bars = runs[0].1 as f64;
    let prog_roots: Vec<u8> = runs.into_iter().map(|(r, _)| r).collect();
    Some((prog_roots, period_bars * bpb))
}

fn extract_subbar_runs(beat_slice: &[Option<u8>], bpb: f64) -> Option<(Vec<u8>, f64)> {
    if beat_slice.len() < 2 || beat_slice.iter().any(Option::is_none) {
        return None;
    }
    let beat_len = bpb / (beat_slice.len() as f64);
    let mut runs: Vec<(u8, usize)> = Vec::new();
    for &opt_r in beat_slice {
        let r = opt_r?;
        if let Some(last) = runs.last_mut()
            && last.0 == r
        {
            last.1 += 1;
        } else {
            runs.push((r, 1));
        }
    }
    if runs.len() < 2 {
        return None;
    }
    let first_len = runs[0].1;
    if !runs.iter().all(|&(_, l)| l == first_len) {
        return None;
    }
    let roots: Vec<u8> = runs.into_iter().map(|(r, _)| r).collect();
    Some((roots, (first_len as f64) * beat_len))
}

/// Detects harmonic rhythm mismatches between pitched parts within each section (`SPEC.md` §7, §20, `ML.51`).
#[must_use]
pub fn find_section_harmonic_rhythm_mismatches(
    graph: Option<&crate::types::CompiledGraph>,
    parts: &[PartNotes],
    spans: &[super::arrangement::SectionSpan],
) -> Vec<HarmonicRhythmMismatch> {
    let mut mismatches = Vec::new();
    let meter_grid = graph.map_or_else(SongMeterGrid::four_four, SongMeterGrid::from_graph);

    for span in spans {
        let num_bars = span.end_bar.saturating_sub(span.start_bar);
        if num_bars < 2 {
            continue;
        }
        let bpb = meter_grid.section_beats_per_bar(&span.name);
        let bpb_steps = bpb.round().max(1.0) as usize;
        let sec_start_beat = meter_grid.bar_to_beat(span.start_bar);
        let sec_end_beat = meter_grid.bar_to_beat(span.end_bar);

        let mut grids = Vec::new();
        if let Some(g) = graph
            && let Some(h_grid) =
                build_harmony_ssot_grid(g, &span.name, span.start_bar, span.end_bar, bpb)
        {
            grids.push(h_grid);
        }
        for part in parts {
            let node_opt = graph.and_then(|g| g.nodes.get(&part.id));
            let is_sliced_sampler = node_opt.is_some_and(|n| {
                n.params
                    .get("slice_count")
                    .and_then(serde_json::Value::as_u64)
                    .is_some_and(|sc| sc > 1)
                    && !n.params.contains_key("voice_preset")
            });
            if is_sliced_sampler {
                continue;
            }
            let reads_harmony = node_opt
                .and_then(|n| n.params.get("reads_harmony"))
                .and_then(serde_json::Value::as_bool)
                .is_some_and(|flag| flag);
            if let Some(grid) = compute_part_section_grid(
                part,
                reads_harmony,
                num_bars,
                sec_start_beat,
                sec_end_beat,
                bpb,
            ) {
                grids.push(grid);
            }
        }

        // Choose reference bar-level progression grids (preferring `harmony` SSOT or polyphonic Harmony parts)
        let mut ref_candidates: Vec<(usize, Vec<u8>, f64)> = grids
            .iter()
            .enumerate()
            .filter_map(|(idx, g)| {
                extract_bar_progression(g, bpb).map(|(roots, period)| (idx, roots, period))
            })
            .collect();
        ref_candidates.sort_by_key(|(idx, _, _)| {
            let g = &grids[*idx];
            if g.part_id == "harmony" {
                0
            } else if g.role == super::notes::PartRole::Harmony {
                1
            } else {
                2
            }
        });

        let Some(&(ref_idx, ref prog_roots, period_ref_beats)) = ref_candidates.first() else {
            continue;
        };
        let ref_grid = &grids[ref_idx];

        for (other_idx, other) in grids.iter().enumerate() {
            if other_idx == ref_idx || other.reads_harmony || other.part_id == "harmony" {
                continue;
            }

            // Case 1: Sub-bar progression loop mismatch (e.g. cycling 4 roots in 1 bar vs 1 root/bar over 4 bars)
            let bar0_beats = &other.beat_roots[0..bpb_steps];
            let bar1_beats = &other.beat_roots[bpb_steps..2 * bpb_steps];
            if let Some((sub_roots, period_other_beats)) = extract_subbar_runs(bar0_beats, bpb)
                && bar0_beats == bar1_beats
                && ref_grid.bar_roots.first() != ref_grid.bar_roots.get(1)
            {
                let matches_prog_prefix = sub_roots.len() >= 2
                    && prog_roots.len() >= 2
                    && sub_roots[0] == prog_roots[0]
                    && sub_roots[1] == prog_roots[1];
                let all_triads_in_bar0 = other.beat_is_triad[0..bpb_steps].iter().all(|&t| t);
                let is_bass_or_triad_arp =
                    other.role == super::notes::PartRole::Bass || all_triads_in_bar0;

                if matches_prog_prefix && is_bass_or_triad_arp {
                    mismatches.push(HarmonicRhythmMismatch {
                        section: span.name.clone(),
                        start_bar: span.start_bar,
                        end_bar: span.end_bar,
                        part_a: other.part_id.clone(),
                        part_b: ref_grid.part_id.clone(),
                        period_a_beats: period_other_beats,
                        period_b_beats: period_ref_beats,
                        first_disagree_beat: sec_start_beat + period_other_beats,
                        root_a: sub_roots[1],
                        root_b: prog_roots[0],
                    });
                    continue;
                }
            }

            // Case 2: Bar-level harmonic rhythm mismatch against `harmony` across all non-exempt pitched parts
            if ref_grid.part_id == "harmony"
                && let Some((_, period_other_beats)) = extract_bar_progression(other, bpb)
                && (period_other_beats - period_ref_beats).abs() > 1e-4
            {
                for b in 0..num_bars {
                    if let (Some(r_other), Some(r_ref)) =
                        (other.bar_roots[b], ref_grid.bar_roots[b])
                        && r_other != r_ref
                    {
                        mismatches.push(HarmonicRhythmMismatch {
                            section: span.name.clone(),
                            start_bar: span.start_bar,
                            end_bar: span.end_bar,
                            part_a: other.part_id.clone(),
                            part_b: ref_grid.part_id.clone(),
                            period_a_beats: period_other_beats,
                            period_b_beats: period_ref_beats,
                            first_disagree_beat: sec_start_beat + (b as f64) * bpb,
                            root_a: r_other,
                            root_b: r_ref,
                        });
                        break;
                    }
                }
            }
        }
    }

    mismatches
}

/// Detects harmonic rhythm mismatches in `[start_bar, end_bar)`, returning `(harmony_part, other_part, bar_roots)`.
#[must_use]
pub fn find_harmonic_rhythm_mismatches(
    parts: &[PartNotes],
    start_bar: usize,
    end_bar: usize,
) -> Vec<(String, String, Vec<u8>)> {
    let span = super::arrangement::SectionSpan {
        name: alloc::format!("bars {}..{}", start_bar + 1, end_bar),
        start_bar,
        end_bar,
    };
    let detailed = find_section_harmonic_rhythm_mismatches(None, parts, &[span]);
    detailed
        .into_iter()
        .map(|m| {
            let roots = parts
                .iter()
                .find(|p| p.id == m.part_b)
                .and_then(|p| {
                    compute_part_section_grid(
                        p,
                        false,
                        end_bar.saturating_sub(start_bar),
                        start_bar as f64 * BEATS_PER_BAR,
                        end_bar as f64 * BEATS_PER_BAR,
                        BEATS_PER_BAR,
                    )
                })
                .map_or_else(
                    || alloc::vec![m.root_b, m.root_a],
                    |g| g.bar_roots.into_iter().flatten().collect(),
                );
            (m.part_b, m.part_a, roots)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::listening::notes::PartRole;

    const VELOCITY: f32 = 0.8;

    fn part(id: &str, notes: &[(f64, f64, f32)]) -> PartNotes {
        PartNotes {
            id: id.into(),
            module: "PolySynth".into(),
            role: PartRole::Harmony,
            transpose_semitones: 0.0,
            notes: notes
                .iter()
                .map(|&(start_beat, end_beat, midi)| SongNote {
                    start_beat,
                    end_beat,
                    midi,
                    velocity: VELOCITY,
                })
                .collect(),
        }
    }

    #[test]
    fn held_semitone_between_parts_is_a_clash_but_a_passing_tone_is_not() {
        let pad = part("pad", &[(0.0, 4.0, 65.0)]);
        let lead = part("lead", &[(1.0, 3.0, 64.0), (3.0, 3.25, 66.0)]);
        let clashes = find_clashes(&[pad, lead]);
        assert_eq!(clashes.len(), 1, "{clashes:?}");
        assert_eq!(clashes[0].interval, ClashInterval::MinorSecond);
        assert!((clashes[0].overlap_beats - 2.0).abs() < 1e-9);
        assert_eq!(
            (clashes[0].part_a.as_str(), clashes[0].part_b.as_str()),
            ("pad", "lead")
        );
    }

    #[test]
    fn clusters_are_rougher_than_triads_and_single_notes() {
        use crate::analysis::listening::findings::ROUGH_VOICING_THRESHOLD;
        let single = chord_roughness(&[(60.0, VELOCITY)]);
        let triad = chord_roughness(&[(62.0, VELOCITY), (65.0, VELOCITY), (69.0, VELOCITY)]);
        let doubled_triad = chord_roughness(&[
            (50.0, VELOCITY),
            (62.0, VELOCITY),
            (65.0, VELOCITY),
            (69.0, VELOCITY),
            (74.0, VELOCITY),
        ]);
        let cluster = chord_roughness(&[(69.0, VELOCITY), (70.0, VELOCITY), (62.0, VELOCITY)]);
        assert!(single < 1e-12, "single {single:.4}");
        assert!(triad < ROUGH_VOICING_THRESHOLD, "triad {triad:.4}");
        assert!(
            doubled_triad < ROUGH_VOICING_THRESHOLD,
            "doubled_triad {doubled_triad:.4}"
        );
        assert!(cluster > ROUGH_VOICING_THRESHOLD, "cluster {cluster:.4}");
    }

    #[test]
    fn roughness_does_not_depend_on_level() {
        let loud = chord_roughness(&[(60.0, 1.0), (61.0, 1.0)]);
        let soft = chord_roughness(&[(60.0, 0.25), (61.0, 0.25)]);
        assert!((loud - soft).abs() < 1e-12);
    }

    #[test]
    fn key_of_a_d_minor_progression_is_d_minor() {
        let chords = part(
            "keys",
            &[
                (0.0, 4.0, 62.0),
                (0.0, 4.0, 65.0),
                (0.0, 4.0, 69.0),
                (4.0, 8.0, 58.0),
                (4.0, 8.0, 62.0),
                (4.0, 8.0, 65.0),
                (8.0, 12.0, 57.0),
                (8.0, 12.0, 61.0),
                (8.0, 12.0, 64.0),
                (12.0, 16.0, 62.0),
                (12.0, 16.0, 65.0),
                (12.0, 16.0, 69.0),
            ],
        );
        let key = estimate_key(&[chords], 0.0, 16.0).expect("pitched notes present");
        assert_eq!(key.name, "D minor");
        assert!(key.contains(1), "C# is the leading tone of D minor");
        assert!(key.out_of_key_share < 1e-9);
    }

    #[test]
    fn same_part_chord_voicing_is_skipped_and_chord_tone_extensions_are_voicing_rubs() {
        let chords = part(
            "chords",
            &[
                (0.0, 4.0, 56.0),
                (0.0, 4.0, 60.0),
                (0.0, 4.0, 63.0),
                (0.0, 4.0, 67.0),
            ],
        );
        assert!(
            find_clashes(&[chords]).is_empty(),
            "same-part Fm9 voicing must not clash with itself"
        );

        let bass = part("bass", &[(0.0, 4.0, 49.0)]);
        let keys = part(
            "keys",
            &[(0.0, 4.0, 53.0), (0.0, 4.0, 56.0), (0.0, 4.0, 60.0)],
        );
        let rub = find_clashes(&[bass, keys]);
        assert_eq!(rub.len(), 1, "{rub:?}");
        assert!(
            rub[0].voicing_rub,
            "Dbmaj7 C4 over Db3 bass must be classified as a voicing rub"
        );
    }

    #[test]
    fn cross_part_semitone_outside_bar_chord_is_a_real_clash() {
        let bass = part("bass", &[(0.0, 4.0, 41.0)]);
        let chords = part(
            "chords",
            &[(0.0, 4.0, 56.0), (0.0, 4.0, 60.0), (0.0, 4.0, 63.0)],
        );
        let pad = part("pad", &[(0.0, 4.0, 72.0)]);
        let stab = part("stab", &[(0.0, 4.0, 73.0)]);
        let clashes = find_clashes(&[bass, chords, pad, stab]);
        let pad_stab = clashes
            .iter()
            .find(|c| c.part_a == "pad" && c.part_b == "stab")
            .expect("C5 pad vs Db5 stab in Fm7 bar must be reported");
        assert!(!pad_stab.voicing_rub, "Db5 is not a chord tone of Fm7");
        assert_eq!(pad_stab.interval, ClashInterval::MinorSecond);
    }

    #[test]
    fn harmonic_rhythm_mismatch_detected_when_bass_cycles_roots_inside_one_bar() {
        let warm_pad = part(
            "warm_pad",
            &[
                // Bar 0: Fm (F3, Ab3, C4)
                (0.0, 4.0, 53.0),
                (0.0, 4.0, 56.0),
                (0.0, 4.0, 60.0),
                // Bar 1: Db (Db3, F3, Ab3)
                (4.0, 8.0, 49.0),
                (4.0, 8.0, 53.0),
                (4.0, 8.0, 56.0),
                // Bar 2: Ab (Ab3, C4, Eb4)
                (8.0, 12.0, 56.0),
                (8.0, 12.0, 60.0),
                (8.0, 12.0, 63.0),
                // Bar 3: Eb (Eb3, G3, Bb3)
                (12.0, 16.0, 51.0),
                (12.0, 16.0, 55.0),
                (12.0, 16.0, 58.0),
            ],
        );
        let mut bass_notes = Vec::new();
        for bar in 0..4 {
            let base = bar as f64 * 4.0;
            // Cycles F2 (41), Db2 (37), Ab2 (44), Eb2 (39) inside every single bar
            bass_notes.push((base, base + 1.0, 41.0));
            bass_notes.push((base + 1.0, base + 2.0, 37.0));
            bass_notes.push((base + 2.0, base + 3.0, 44.0));
            bass_notes.push((base + 3.0, base + 4.0, 39.0));
        }
        let mut sub_bass = part("sub_bass", &bass_notes);
        sub_bass.role = PartRole::Bass;

        let mismatches = find_harmonic_rhythm_mismatches(&[warm_pad, sub_bass], 0, 4);
        assert_eq!(mismatches.len(), 1, "{mismatches:?}");
        assert_eq!(mismatches[0].0, "warm_pad");
        assert_eq!(mismatches[0].1, "sub_bass");
    }
}
