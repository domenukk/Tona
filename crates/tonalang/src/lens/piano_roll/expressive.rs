//! Atomic multi-note Piano Roll mutations, continuous expression/CC lanes, and Rust-SSOT
//! expressive tools (`Humanize`, `Strum`, `Legato`) (`M40.5`).
//!
//! Every mutator in this module runs a single lex + lens extraction + in-memory mutation +
//! single `apply_sequence_note_edit` so moves, transposes, pastes, deletes, resizes, CC curve
//! sweeps, humanization, chord strumming, and legato extensions commit atomically in **one**
//! undo step without corrupting overlapping sibling polyphonic voices or non-target parameter locks.

use alloc::{format, string::String, vec::Vec};

use fast_rands::{Rand as _, RomuDuoJrRand};
use serde::{Deserialize, Serialize};

use super::{
    Lexer, MelodicSequenceLens, PianoRollPitch, PianoRollStep, SequenceCallSite,
    SurgicalEditResult, extract_melodic_sequences_with_sites, extract_script_root_and_scale,
    grid_and_recording::apply_sequence_note_edit,
    merge_param_locks, midi_to_freq,
    mutations::{extract_post_span_default_vel, transpose_pitch_or_slide},
    polyphony::{
        PianoRollNoteEdit, ensure_step_capacity, parse_nudge_beats_from_locks,
        resolve_note_edit_to_pitches, step_has_independent_pitch_modifiers, upsert_nudge_lock,
    },
};

/// Maximum magnitude for off-grid micro-timing nudge in quarter-note beats.
const MAX_NUDGE_BEATS: f32 = 0.45;
/// Minimum velocity threshold enforced across all atomic note operations.
const MIN_VELOCITY: f32 = 0.01;
/// Minimum allowed note duration in steps.
const MIN_DURATION_STEPS: f32 = 0.125;
/// Maximum allowed note duration in steps.
const MAX_DURATION_STEPS: f32 = 128.0;
/// Semitone range (±12 semitones) represented by normalized pitch-bend lane values `[0.0, 1.0]`.
const PITCH_BEND_SEMITONE_SPAN: f32 = 24.0;
/// Minimum cutoff frequency (Hz) for log-mapped cutoff lane conversions.
const CUTOFF_MIN_HZ: f64 = 20.0;
/// Cutoff ratio `20_000 / 20` used by log-mapped cutoff lane conversions.
const CUTOFF_RATIO_HZ: f64 = 1000.0;
/// High threshold separating `khz` vs `hz` canonical formatting in cutoff parameter locks.
const KHZ_FORMAT_THRESHOLD_HZ: f64 = 1000.0;
/// Baseline divisor normalizing `u64` RNG samples into `[0.0, 1.0)`.
const U32_NORM_SCALE: f64 = 4_294_967_296.0;
/// Non-zero fallback seed constant preventing a zeroed PRNG state.
const DEFAULT_SEED_MIX: u64 = 0x9E37_79B9_7F4A_7C15;
/// Sustain pedal binary threshold (`>= 0.5` = pedal down / 1.0, `< 0.5` = up / 0.0).
const SUSTAIN_ON_THRESHOLD: f32 = 0.5;
/// Minimum audible magnitude below which micro-timing `nudge:` is cleared cleanly.
const NUDGE_EPS_BEATS: f32 = 0.001;

/// Atomic single-note move/transpose specification for [`move_polyphonic_notes`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PolyphonicNoteMove {
    /// Original 0-based step index of the note to move.
    pub from_step: usize,
    /// Original MIDI note number (`0..=127`) inside `from_step`.
    pub from_midi: u8,
    /// Destination 0-based step index (`>= 0`). Auto-expands pattern with rests if needed.
    pub to_step: usize,
    /// Semitone transpose delta applied to the note (and both endpoints of `src->dst` glides).
    pub delta_semitones: i32,
    /// Optional explicit replacement off-grid micro-timing nudge (`±0.45` beats).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nudge_beats: Option<f32>,
}

/// Atomic note deletion target for [`delete_polyphonic_notes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolyphonicNoteDelete {
    /// 0-based step index containing the note.
    pub step_index: usize,
    /// MIDI note number (`0..=127`) to remove from that step.
    pub pitch_midi: u8,
}

/// Atomic note duration resize target for [`resize_polyphonic_notes`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PolyphonicNoteResize {
    /// 0-based step index containing the note.
    pub step_index: usize,
    /// MIDI note number (`0..=127`) inside that step.
    pub pitch_midi: u8,
    /// Replacement independent duration in steps (`0.125..=128.0`).
    pub duration_steps: f32,
}

/// Atomic note insert/paste specification for [`paste_polyphonic_notes`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolyphonicNoteInsert {
    /// Destination 0-based step index.
    pub step_index: usize,
    /// Note descriptor to merge into `step_index`.
    pub note: PianoRollNoteEdit,
}

/// Strongly-typed chord strum ordering for [`strum_melodic_sequence`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrumDirection {
    /// Lowest pitch plays on time; higher pitches enter progressively later (`up` strum).
    #[default]
    Up,
    /// Highest pitch plays on time; lower pitches enter progressively later (`down` strum).
    Down,
    /// Alternates `Up` and `Down` across consecutive chord steps.
    Alternate,
}

/// Parameters for Rust-SSOT deterministic [`humanize_melodic_sequence`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HumanizeOptions {
    /// Maximum bipolar micro-timing jitter in quarter-note beats (`0.0..=0.45`).
    pub timing_beats: f32,
    /// Maximum bipolar velocity jitter in `[0.0, 0.5]`.
    pub velocity_amount: f32,
    /// Deterministic `fast_rands` seed for repeatable humanization.
    pub seed: u64,
    /// Optional `(step_index, midi)` filter; when empty, humanizes all active notes in sequence.
    #[serde(default)]
    pub selected_only: Vec<(usize, u8)>,
}

impl Default for HumanizeOptions {
    fn default() -> Self {
        Self {
            timing_beats: 0.025,
            velocity_amount: 0.08,
            seed: 42,
            selected_only: Vec::new(),
        }
    }
}

/// Parameters for Rust-SSOT chord [`strum_melodic_sequence`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrumOptions {
    /// Total timing spread from first voice to last voice inside a chord step (in beats, `0.0..=0.45`).
    pub spread_beats: f32,
    /// Ordering direction for chord voice stagger.
    pub direction: StrumDirection,
    /// Signed velocity ramp across strummed chord voices (`-0.5..=0.5`).
    pub velocity_ramp: f32,
    /// Optional step indices filter; when empty, strums all chord steps (`pitches.len() >= 2`).
    #[serde(default)]
    pub target_steps: Vec<usize>,
}

impl Default for StrumOptions {
    fn default() -> Self {
        Self {
            spread_beats: 0.06,
            direction: StrumDirection::Up,
            velocity_ramp: -0.08,
            target_steps: Vec::new(),
        }
    }
}

/// Parameters for Rust-SSOT [`legato_melodic_sequence`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegatoOptions {
    /// Tiny articulation release gap subtracted before the next note onset (in steps, `0.0..=0.5`).
    pub gap_steps: f32,
    /// Maximum note length in steps emitted for sustained tail notes.
    pub max_duration_steps: f32,
    /// Optional step indices filter; when empty, applies legato across all active pitched steps.
    #[serde(default)]
    pub target_steps: Vec<usize>,
}

impl Default for LegatoOptions {
    fn default() -> Self {
        Self {
            gap_steps: 0.0,
            max_duration_steps: 16.0,
            target_steps: Vec::new(),
        }
    }
}

/// Strongly-typed continuous note-expression / MIDI CC lane (`M40.5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpressionLaneKind {
    /// Per-step pitch bend (`bend: ±12.0` semitones, bipolar centered at `0.5`).
    PitchBend,
    /// MIDI CC1 Modulation Wheel mapped to canonical `SPEC.md §5.2` lock (`timbre: 0.00..=1.00`).
    ModWheelCc1,
    /// MIDI CC64 Sustain Pedal mapped to canonical `SPEC.md §5.2` lock (`sustain: 0.00` off / `1.00` held).
    SustainCc64,
    /// MIDI CC11 Expression mapped to canonical `SPEC.md §5.2` lock (`pressure: 0.00..=1.00`).
    ExpressionCc11,
    /// Filter cutoff parameter lock (`cutoff: 20hz..20khz`, log mapped).
    Cutoff,
    /// Stereo pan parameter lock (`pan: -1.00..=1.00`, bipolar centered at `0.5`).
    Pan,
    /// Trigger probability / chance (`?prob`, `0.05..=1.0`).
    Chance,
}

impl ExpressionLaneKind {
    /// All continuous parameter-lock expression lanes supported by `SPEC.md §5.2`.
    pub const ALL_LOCK_LANES: [Self; 6] = [
        Self::PitchBend,
        Self::ModWheelCc1,
        Self::SustainCc64,
        Self::ExpressionCc11,
        Self::Cutoff,
        Self::Pan,
    ];

    /// Parses wire lane identifiers (`"pitch_bend"` / `"bend"`, `"mod_wheel_cc1"` / `"timbre"`,
    /// `"sustain_cc64"` / `"sustain"`, `"expression_cc11"` / `"pressure"`, `"cutoff"`, `"pan"`,
    /// `"chance"`) into [`ExpressionLaneKind`] (`M40.5`).
    #[must_use]
    pub fn from_wire_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pitch_bend" | "bend" | "mpe_pitch" | "pitchbend" => Some(Self::PitchBend),
            "mod_wheel_cc1" | "timbre" | "cc1" | "cc1_mod" | "modwheel" => Some(Self::ModWheelCc1),
            "sustain_cc64" | "sustain" | "cc64" | "cc64_sustain" => Some(Self::SustainCc64),
            "expression_cc11" | "pressure" | "cc11" | "expression" | "expr_cc11" => {
                Some(Self::ExpressionCc11)
            }
            "cutoff" | "filter" => Some(Self::Cutoff),
            "pan" => Some(Self::Pan),
            "chance" | "probability" => Some(Self::Chance),
            _ => None,
        }
    }

    /// Returns the canonical `SPEC.md §5.2` step-lock key serialized inside `(...)` for this lane
    /// (wired directly to `step_scheduler::chord_and_leaf` `PARAM_BEND` / `PARAM_TIMBRE` /
    /// `PARAM_SUSTAIN` / `PARAM_PRESSURE`).
    #[must_use]
    pub const fn param_lock_key(self) -> &'static str {
        match self {
            Self::PitchBend => "bend",
            Self::ModWheelCc1 => "timbre",
            Self::SustainCc64 => "sustain",
            Self::ExpressionCc11 => "pressure",
            Self::Cutoff => "cutoff",
            Self::Pan => "pan",
            Self::Chance => "chance",
        }
    }

    /// Formats a normalized `[0.0, 1.0]` lane value into its canonical `Tona` parameter lock.
    #[must_use]
    pub fn format_lock_entry(self, normalized: f32) -> String {
        let clamped = if normalized.is_finite() {
            normalized.clamp(0.0, 1.0)
        } else {
            0.5
        };
        match self {
            Self::PitchBend => {
                let semis = (clamped - 0.5) * PITCH_BEND_SEMITONE_SPAN;
                format!("bend: {semis:.1}")
            }
            Self::ModWheelCc1 => format!("timbre: {clamped:.2}"),
            Self::SustainCc64 => {
                let on = if clamped >= SUSTAIN_ON_THRESHOLD {
                    1.0
                } else {
                    0.0
                };
                format!("sustain: {on:.2}")
            }
            Self::ExpressionCc11 => format!("pressure: {clamped:.2}"),
            Self::Cutoff => {
                let hz = (CUTOFF_MIN_HZ * CUTOFF_RATIO_HZ.powf(f64::from(clamped)))
                    .clamp(CUTOFF_MIN_HZ, 20_000.0);
                if hz >= KHZ_FORMAT_THRESHOLD_HZ {
                    let rounded = ((hz / KHZ_FORMAT_THRESHOLD_HZ) * 100.0).round() / 100.0;
                    format!("cutoff: {}khz", super::format_clean_number(rounded))
                } else {
                    format!("cutoff: {:.0}hz", hz.round())
                }
            }
            Self::Pan => {
                let pan = (clamped * 2.0 - 1.0).clamp(-1.0, 1.0);
                format!("pan: {pan:.2}")
            }
            Self::Chance => format!("chance: {:.2}", clamped.clamp(0.05, 1.0)),
        }
    }
}

/// Single step-indexed curve control point written by [`apply_expression_curve_to_sequence`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ExpressionCurvePoint {
    /// 0-based step index inside the melodic sequence.
    pub step_index: usize,
    /// Normalized value in `[0.0, 1.0]` (`0.5` is center for bipolar `PitchBend` / `Pan`).
    pub normalized_value: f32,
}

fn load_target_sequence(
    source: &str,
    seq_index: usize,
) -> Result<(String, String, MelodicSequenceLens, SequenceCallSite, f32), String> {
    let tokens = Lexer::new(source).tokenize()?;
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let mut sequences = extract_melodic_sequences_with_sites(source, &tokens, &root, &scale);
    let seq_len = sequences.len();
    if seq_index >= seq_len {
        return Err(format!(
            "Melodic sequence index {seq_index} out of bounds (len {seq_len})"
        ));
    }
    let (seq, site) = sequences.swap_remove(seq_index);
    let baseline_vel = extract_post_span_default_vel(source, site.post_call_byte);
    Ok((root, scale, seq, site, baseline_vel))
}

fn materialize_existing_pitch_modifiers(step: &mut PianoRollStep) {
    let base_vel = step.velocity;
    let base_dur = step.duration_steps;
    let base_rat = step.ratchet;
    let base_nudge = step.nudge_beats;
    let base_locks = step.param_locks.clone();
    step.chord_symbol = None;
    for pitch in &mut step.pitches {
        if pitch.velocity.is_none() {
            pitch.velocity = Some(base_vel);
        }
        if pitch.duration_steps.is_none() {
            pitch.duration_steps = Some(base_dur);
        }
        if pitch.ratchet.is_none() && base_rat > 1 {
            pitch.ratchet = Some(base_rat);
        }
        if pitch.nudge_beats.is_none() && base_nudge.abs() >= NUDGE_EPS_BEATS {
            pitch.nudge_beats = Some(base_nudge);
        }
        if pitch.param_locks.is_none() && base_locks.is_some() {
            pitch.param_locks.clone_from(&base_locks);
        }
    }
}

fn sync_step_summary_fields(step: &mut PianoRollStep, baseline_vel: f32) {
    if step.pitches.is_empty() {
        *step = PianoRollStep::rest(step.step_index, baseline_vel);
        return;
    }
    step.is_rest = false;
    step.is_tie = false;
    step.chord_symbol = None;
    if let Some(first) = step.pitches.first() {
        step.velocity = first.effective_velocity(baseline_vel);
        step.duration_steps = first.effective_duration(1.0);
        step.ratchet = first.effective_ratchet(1);
        step.nudge_beats = first.effective_nudge(0.0);
        if step.pitches.len() == 1 {
            step.param_locks.clone_from(&first.param_locks);
        }
    }
}

fn upsert_pitch_in_step(step: &mut PianoRollStep, pitch: PianoRollPitch, baseline_vel: f32) {
    if step.is_rest || step.is_tie {
        step.is_rest = false;
        step.is_tie = false;
        step.chord_symbol = None;
        step.pitches.clear();
        step.pitches.push(pitch);
    } else {
        materialize_existing_pitch_modifiers(step);
        if let Some(existing) = step.pitches.iter_mut().find(|p| p.midi == pitch.midi) {
            *existing = pitch;
        } else {
            step.pitches.push(pitch);
        }
    }
    sync_step_summary_fields(step, baseline_vel);
}

/// Atomically moves and/or transposes polyphonic notes in a **single** surgical edit (`M40.5`).
///
/// Commits in `1` undo step while preserving sibling overlapping notes, velocities, durations,
/// ratchets, micro-timing `nudge:`, pitch glides (`src->dst`), and parameter locks without
/// step-move collisions.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds or any requested `(from_step, from_midi)`
/// source note does not exist in the sequence.
pub fn move_polyphonic_notes(
    source: &str,
    seq_index: usize,
    moves: &[PolyphonicNoteMove],
) -> Result<SurgicalEditResult, String> {
    let (root, scale, mut seq, site, baseline_vel) = load_target_sequence(source, seq_index)?;
    if moves.is_empty() {
        return apply_sequence_note_edit(source, &seq, site, baseline_vel);
    }

    let mut extracted: Vec<(usize, PianoRollPitch)> = Vec::with_capacity(moves.len());
    for mv in moves {
        let step = seq
            .steps
            .get_mut(mv.from_step)
            .ok_or_else(|| format!("Source step index {} out of bounds", mv.from_step))?;
        if step.is_rest || step.is_tie {
            return Err(format!(
                "Cannot move note from rest/tie at step {}",
                mv.from_step
            ));
        }
        materialize_existing_pitch_modifiers(step);
        let pos = step
            .pitches
            .iter()
            .position(|p| p.midi == mv.from_midi)
            .ok_or_else(|| {
                format!(
                    "MIDI pitch {} not present at step {}",
                    mv.from_midi, mv.from_step
                )
            })?;
        let mut moved = step.pitches.remove(pos);
        if mv.delta_semitones != 0 {
            let (new_name, shifted) = transpose_pitch_or_slide(
                &moved.note_name,
                moved.midi,
                mv.delta_semitones,
                &root,
                &scale,
            );
            moved.note_name = new_name;
            moved.midi = shifted;
            moved.freq_hz = midi_to_freq(f64::from(shifted)) as f32;
        }
        if let Some(raw_nudge) = mv.nudge_beats
            && raw_nudge.is_finite()
        {
            let clamped = raw_nudge.clamp(-MAX_NUDGE_BEATS, MAX_NUDGE_BEATS);
            moved.nudge_beats = (clamped.abs() >= NUDGE_EPS_BEATS).then_some(clamped);
            moved.param_locks = upsert_nudge_lock(moved.param_locks.as_deref(), clamped);
        }
        sync_step_summary_fields(step, baseline_vel);
        extracted.push((mv.to_step, moved));
    }

    for (to_step, pitch) in extracted {
        ensure_step_capacity(&mut seq, to_step, baseline_vel);
        if let Some(dest) = seq.steps.get_mut(to_step) {
            upsert_pitch_in_step(dest, pitch, baseline_vel);
        }
    }

    apply_sequence_note_edit(source, &seq, site, baseline_vel)
}

/// Atomically removes one or more polyphonic notes across the sequence in **one** surgical edit.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds.
pub fn delete_polyphonic_notes(
    source: &str,
    seq_index: usize,
    targets: &[PolyphonicNoteDelete],
) -> Result<SurgicalEditResult, String> {
    let (_root, _scale, mut seq, site, baseline_vel) = load_target_sequence(source, seq_index)?;
    for target in targets {
        let Some(step) = seq.steps.get_mut(target.step_index) else {
            continue;
        };
        if step.is_rest || step.is_tie {
            continue;
        }
        materialize_existing_pitch_modifiers(step);
        step.pitches.retain(|p| p.midi != target.pitch_midi);
        sync_step_summary_fields(step, baseline_vel);
    }
    apply_sequence_note_edit(source, &seq, site, baseline_vel)
}

/// Atomically updates durations for one or more polyphonic notes in **one** surgical edit.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds.
pub fn resize_polyphonic_notes(
    source: &str,
    seq_index: usize,
    resizes: &[PolyphonicNoteResize],
) -> Result<SurgicalEditResult, String> {
    let (_root, _scale, mut seq, site, baseline_vel) = load_target_sequence(source, seq_index)?;
    for item in resizes {
        let Some(step) = seq.steps.get_mut(item.step_index) else {
            continue;
        };
        if step.is_rest || step.is_tie || !item.duration_steps.is_finite() {
            continue;
        }
        materialize_existing_pitch_modifiers(step);
        let dur = item
            .duration_steps
            .clamp(MIN_DURATION_STEPS, MAX_DURATION_STEPS);
        for pitch in &mut step.pitches {
            if pitch.midi == item.pitch_midi {
                pitch.duration_steps = Some(dur);
            }
        }
        sync_step_summary_fields(step, baseline_vel);
    }
    apply_sequence_note_edit(source, &seq, site, baseline_vel)
}

/// Atomically inserts/pastes one or more polyphonic notes across the sequence in **one** edit.
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds or any pasted note name is unrecognized.
pub fn paste_polyphonic_notes(
    source: &str,
    seq_index: usize,
    inserts: &[PolyphonicNoteInsert],
) -> Result<SurgicalEditResult, String> {
    let (root, scale, mut seq, site, baseline_vel) = load_target_sequence(source, seq_index)?;
    for item in inserts {
        let pitches = resolve_note_edit_to_pitches(&item.note, &root, &scale, baseline_vel)?;
        if pitches.is_empty() {
            continue;
        }
        ensure_step_capacity(&mut seq, item.step_index, baseline_vel);
        if let Some(step) = seq.steps.get_mut(item.step_index) {
            for pitch in pitches {
                upsert_pitch_in_step(step, pitch, baseline_vel);
            }
        }
    }
    apply_sequence_note_edit(source, &seq, site, baseline_vel)
}

fn next_bipolar_unit(rng: &mut RomuDuoJrRand) -> f32 {
    let raw_u32 = (rng.next() & 0xFFFF_FFFF) as f64;
    ((raw_u32 / U32_NORM_SCALE) * 2.0 - 1.0) as f32
}

/// Applies deterministic `fast_rands` velocity and off-grid timing (`nudge:`) humanization inside
/// **one** surgical edit (`M40.5`).
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds.
pub fn humanize_melodic_sequence(
    source: &str,
    seq_index: usize,
    options: &HumanizeOptions,
) -> Result<SurgicalEditResult, String> {
    let (_root, _scale, mut seq, site, baseline_vel) = load_target_sequence(source, seq_index)?;
    let max_timing = if options.timing_beats.is_finite() {
        options.timing_beats.abs().clamp(0.0, MAX_NUDGE_BEATS)
    } else {
        0.0
    };
    let max_vel = if options.velocity_amount.is_finite() {
        options.velocity_amount.abs().clamp(0.0, 0.5)
    } else {
        0.0
    };
    let seed = if options.seed == 0 {
        DEFAULT_SEED_MIX
    } else {
        options.seed ^ DEFAULT_SEED_MIX
    };
    let mut rng = RomuDuoJrRand::with_seed(seed);
    let filter_active = !options.selected_only.is_empty();

    for step in &mut seq.steps {
        if step.is_rest || step.is_tie || step.pitches.is_empty() {
            continue;
        }
        let step_idx = step.step_index;
        let step_matches = !filter_active
            || step
                .pitches
                .iter()
                .any(|p| options.selected_only.contains(&(step_idx, p.midi)));
        if !step_matches {
            continue;
        }
        materialize_existing_pitch_modifiers(step);
        for pitch in &mut step.pitches {
            if filter_active && !options.selected_only.contains(&(step_idx, pitch.midi)) {
                continue;
            }
            let vel_delta = next_bipolar_unit(&mut rng) * max_vel;
            let time_delta = next_bipolar_unit(&mut rng) * max_timing;
            if max_vel > 0.0 {
                let base_vel = pitch.effective_velocity(baseline_vel);
                let next_vel = ((base_vel + vel_delta) * 100.0).round() / 100.0;
                pitch.velocity = Some(next_vel.clamp(0.05, 1.0));
            }
            if max_timing > 0.0 {
                let base_nudge = pitch.nudge_beats.unwrap_or(0.0);
                let next_nudge =
                    (((base_nudge + time_delta).clamp(-MAX_NUDGE_BEATS, MAX_NUDGE_BEATS)) * 1000.0)
                        .round()
                        / 1000.0;
                pitch.nudge_beats = (next_nudge.abs() >= NUDGE_EPS_BEATS).then_some(next_nudge);
                pitch.param_locks = upsert_nudge_lock(pitch.param_locks.as_deref(), next_nudge);
            }
        }
        sync_step_summary_fields(step, baseline_vel);
    }

    apply_sequence_note_edit(source, &seq, site, baseline_vel)
}

/// Applies progressive per-voice timing (`nudge:`) and velocity strumming to chord steps
/// (`pitches.len() >= 2`) inside **one** atomic surgical edit (`M40.5`).
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds.
pub fn strum_melodic_sequence(
    source: &str,
    seq_index: usize,
    options: &StrumOptions,
) -> Result<SurgicalEditResult, String> {
    let (_root, _scale, mut seq, site, baseline_vel) = load_target_sequence(source, seq_index)?;
    let spread = if options.spread_beats.is_finite() {
        options.spread_beats.clamp(0.0, MAX_NUDGE_BEATS)
    } else {
        0.0
    };
    let vel_ramp = if options.velocity_ramp.is_finite() {
        options.velocity_ramp.clamp(-0.5, 0.5)
    } else {
        0.0
    };
    let filter_active = !options.target_steps.is_empty();
    let mut chord_counter: usize = 0;

    for step in &mut seq.steps {
        if step.is_rest || step.is_tie || step.pitches.len() < 2 {
            continue;
        }
        if filter_active && !options.target_steps.contains(&step.step_index) {
            continue;
        }
        materialize_existing_pitch_modifiers(step);
        let descending = match options.direction {
            StrumDirection::Up => false,
            StrumDirection::Down => true,
            StrumDirection::Alternate => chord_counter % 2 == 1,
        };
        chord_counter += 1;

        let mut order: Vec<usize> = (0..step.pitches.len()).collect();
        order.sort_by(|&a, &b| {
            let am = step.pitches.get(a).map_or(0, |p| p.midi);
            let bm = step.pitches.get(b).map_or(0, |p| p.midi);
            if descending { bm.cmp(&am) } else { am.cmp(&bm) }
        });
        let denom = (order.len().saturating_sub(1)).max(1) as f32;
        for (rank, pitch_idx) in order.into_iter().enumerate() {
            let frac = (rank as f32) / denom;
            let offset = ((frac * spread).clamp(0.0, MAX_NUDGE_BEATS) * 1000.0).round() / 1000.0;
            if let Some(pitch) = step.pitches.get_mut(pitch_idx) {
                pitch.nudge_beats = (offset.abs() >= NUDGE_EPS_BEATS).then_some(offset);
                pitch.param_locks = upsert_nudge_lock(pitch.param_locks.as_deref(), offset);
                if vel_ramp.abs() >= 0.005 {
                    let base_v = pitch.effective_velocity(baseline_vel);
                    let ramped = ((base_v + frac * vel_ramp).clamp(MIN_VELOCITY, 1.0) * 100.0)
                        .round()
                        / 100.0;
                    pitch.velocity = Some(ramped.clamp(0.05, 1.0));
                }
            }
        }
        sync_step_summary_fields(step, baseline_vel);
    }

    apply_sequence_note_edit(source, &seq, site, baseline_vel)
}

/// Extends each active note's gate duration (`duration_steps`) to connect seamlessly to the next
/// pitched step onset (minus `options.gap_steps`) inside **one** atomic surgical edit (`M40.5`).
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds.
pub fn legato_melodic_sequence(
    source: &str,
    seq_index: usize,
    options: &LegatoOptions,
) -> Result<SurgicalEditResult, String> {
    let (_root, _scale, mut seq, site, baseline_vel) = load_target_sequence(source, seq_index)?;
    let total_steps = seq.steps.len();
    let gap = if options.gap_steps.is_finite() {
        options.gap_steps.clamp(0.0, 0.5)
    } else {
        0.0
    };
    let max_dur = if options.max_duration_steps.is_finite() {
        options
            .max_duration_steps
            .clamp(MIN_DURATION_STEPS, MAX_DURATION_STEPS)
    } else {
        16.0
    };
    let active_indices: Vec<usize> = seq
        .steps
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (!s.is_rest && !s.is_tie && !s.pitches.is_empty()).then_some(i))
        .collect();
    let filter_active = !options.target_steps.is_empty();

    for (pos, &idx) in active_indices.iter().enumerate() {
        if filter_active && !options.target_steps.contains(&idx) {
            continue;
        }
        let next_onset = active_indices.get(pos + 1).copied().unwrap_or(total_steps);
        let span_steps = (next_onset.saturating_sub(idx)).max(1) as f32;
        let legato_dur = (span_steps - gap).clamp(MIN_DURATION_STEPS, max_dur);
        let rounded_dur = (legato_dur * 100.0).round() / 100.0;
        if let Some(step) = seq.steps.get_mut(idx) {
            materialize_existing_pitch_modifiers(step);
            for pitch in &mut step.pitches {
                pitch.duration_steps = Some(rounded_dur);
            }
            step.duration_steps = rounded_dur;
            sync_step_summary_fields(step, baseline_vel);
        }
    }

    apply_sequence_note_edit(source, &seq, site, baseline_vel)
}

/// Applies a batch of continuous note-expression / MIDI CC points in **one** atomic edit (`M40.5`).
///
/// Supports `PitchBend`, `CC1`, `CC64`, `Expression`, `Cutoff`, `Pan`, and `Chance` across a
/// melodic sequence while preserving sibling parameter locks (including `nudge:`).
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds.
pub fn apply_expression_curve_to_sequence(
    source: &str,
    seq_index: usize,
    lane: ExpressionLaneKind,
    points: &[ExpressionCurvePoint],
) -> Result<SurgicalEditResult, String> {
    let (_root, _scale, mut seq, site, baseline_vel) = load_target_sequence(source, seq_index)?;
    for pt in points {
        let Some(step) = seq.steps.get_mut(pt.step_index) else {
            continue;
        };
        if step.is_rest || step.is_tie || step.pitches.is_empty() {
            continue;
        }
        let val = if pt.normalized_value.is_finite() {
            pt.normalized_value.clamp(0.0, 1.0)
        } else {
            continue;
        };
        if lane == ExpressionLaneKind::Chance {
            step.probability = val.clamp(0.05, 1.0);
            continue;
        }
        let wrapped = format!("({})", lane.format_lock_entry(val));
        let merged_step = merge_param_locks(step.param_locks.as_deref(), &wrapped);
        step.param_locks = (!merged_step.is_empty()).then_some(merged_step);
        step.nudge_beats = parse_nudge_beats_from_locks(step.param_locks.as_deref(), 120.0);

        let propagate_to_pitches = step.pitches.len() == 1
            || step.pitches.iter().any(|p| p.param_locks.is_some())
            || step_has_independent_pitch_modifiers(step);
        if propagate_to_pitches {
            for pitch in &mut step.pitches {
                let merged = merge_param_locks(pitch.param_locks.as_deref(), &wrapped);
                pitch.param_locks = (!merged.is_empty()).then_some(merged);
            }
        }
    }
    apply_sequence_note_edit(source, &seq, site, baseline_vel)
}

fn parse_lock_number(raw: &str) -> Option<f64> {
    match raw.trim().parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(raw, error = %err, "Ignoring non-numeric expression lock entry");
            None
        }
    }
}

fn read_lock_value(locks: &str, key: &str, lane: ExpressionLaneKind) -> Option<f32> {
    let inner = locks.trim().trim_start_matches('(').trim_end_matches(')');
    for part in inner.split(',') {
        let Some((k, v)) = part.split_once(':') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case(key) {
            continue;
        }
        let vt = v.trim();
        if lane == ExpressionLaneKind::Cutoff {
            let lower = vt.to_ascii_lowercase();
            let hz = if let Some(num_s) = lower.strip_suffix("khz") {
                parse_lock_number(num_s.trim().trim_end_matches('.'))? * KHZ_FORMAT_THRESHOLD_HZ
            } else if let Some(num_s) = lower.strip_suffix("hz") {
                parse_lock_number(num_s.trim().trim_end_matches('.'))?
            } else {
                parse_lock_number(vt)?
            };
            let clamped = hz.clamp(CUTOFF_MIN_HZ, 20_000.0);
            return Some(
                ((clamped / CUTOFF_MIN_HZ).ln() / CUTOFF_RATIO_HZ.ln()).clamp(0.0, 1.0) as f32,
            );
        }
        let num = parse_lock_number(vt)? as f32;
        return Some(match lane {
            ExpressionLaneKind::PitchBend => (num / PITCH_BEND_SEMITONE_SPAN + 0.5).clamp(0.0, 1.0),
            ExpressionLaneKind::Pan => f32::midpoint(num, 1.0).clamp(0.0, 1.0),
            ExpressionLaneKind::SustainCc64 => {
                if num >= SUSTAIN_ON_THRESHOLD {
                    1.0
                } else {
                    0.0
                }
            }
            ExpressionLaneKind::ModWheelCc1
            | ExpressionLaneKind::ExpressionCc11
            | ExpressionLaneKind::Chance
            | ExpressionLaneKind::Cutoff => num.clamp(0.0, 1.0),
        });
    }
    None
}

/// Reads persisted continuous expression/CC lane points `(step_index, normalized_value)` directly
/// from an already-extracted [`MelodicSequenceLens`] (`0` re-lex passes).
#[must_use]
pub(super) fn read_expression_curve_from_steps(
    steps: &[PianoRollStep],
    lane: ExpressionLaneKind,
) -> Vec<(usize, f32)> {
    let key = lane.param_lock_key();
    let mut out = Vec::new();
    for step in steps {
        if step.is_rest || step.is_tie || step.pitches.is_empty() {
            continue;
        }
        if lane == ExpressionLaneKind::Chance {
            out.push((step.step_index, step.probability.clamp(0.0, 1.0)));
            continue;
        }
        let lock_val = step
            .param_locks
            .as_deref()
            .and_then(|raw| read_lock_value(raw, key, lane))
            .or_else(|| {
                step.pitches.first().and_then(|p| {
                    p.param_locks
                        .as_deref()
                        .and_then(|raw| read_lock_value(raw, key, lane))
                })
            });
        if let Some(norm) = lock_val {
            out.push((step.step_index, norm));
        }
    }
    out
}

/// Reads persisted continuous expression/CC lane points `(step_index, normalized_value)` directly
/// from the parsed melodic sequence AST (`M40.5`).
///
/// # Errors
/// Returns an error if `seq_index` is out of bounds or tokenization fails.
pub fn read_expression_curve_from_sequence(
    source: &str,
    seq_index: usize,
    lane: ExpressionLaneKind,
) -> Result<Vec<(usize, f32)>, String> {
    let (_root, _scale, seq, _site, _baseline_vel) = load_target_sequence(source, seq_index)?;
    Ok(read_expression_curve_from_steps(&seq.steps, lane))
}
