//! Up-front note-velocity overshoot detection for melodic, chord and step patterns.
//!
//! Every scheduler hands the engine a normalized `NoteOn` velocity and clamps it into
//! `[MIN_NOTE_VELOCITY, MAX_NOTE_VELOCITY]`. An author's intended velocity is the call's `vol:`
//! times the per-step velocity (times the optional `vels:` contour), so a phrase such as
//! `lead.melody([[C4, 1.2], [D4, 0.6]], vol: 2.0)` plays both notes at full scale and its accents
//! vanish without a trace. [`VelocityOvershoot::scan`] walks the already-evaluated pattern once
//! (no re-evaluation, no RNG draws) and the evaluator turns any overshoot into a call-site
//! warning instead of flattening the dynamics silently.

use alloc::{format, string::String};

use super::{
    Evaluator, RuntimeValue,
    constants::{SEVERITY_WARNING, glyph_velocity},
};
use crate::{
    theory::{is_chord_symbol, parse_note},
    types::Diagnostic,
};

/// Loudest note velocity a scheduler can emit (the engine's normalized full scale).
pub const MAX_NOTE_VELOCITY: f64 = 1.0;
/// Quietest note velocity a scheduler emits for an active note.
pub const MIN_NOTE_VELOCITY: f64 = 0.01;
/// Intended velocities within this tolerance of [`MAX_NOTE_VELOCITY`] are not overshoot.
const OVERSHOOT_TOLERANCE: f64 = 1e-6;
/// Pattern numbers at or above this value are MIDI notes; below it they are velocity factors.
const LOWEST_MIDI_NOTE_NUMBER: f64 = 12.0;
/// Element count of a `[note, velocity]` tuple.
const NOTE_VELOCITY_TUPLE_LEN: usize = 2;
/// Index of the velocity inside a `[note, velocity]` tuple.
const NOTE_VELOCITY_INDEX: usize = 1;
/// Minimum element count of a `[note, offset, duration, velocity]` tuple.
const TIMED_NOTE_TUPLE_LEN: usize = 4;
/// Index of the velocity inside a `[note, offset, duration, velocity]` tuple.
const TIMED_NOTE_VELOCITY_INDEX: usize = 3;
/// Parameter-lock keys that carry a per-step velocity, in scheduler lookup order.
const VELOCITY_LOCK_KEYS: [&str; 3] = ["velocity", "vel", "vol"];
/// Step tokens that never trigger a note.
const SILENT_TOKENS: [&str; 7] = ["", ".", "_", "-", "~", "rest", "0"];

/// Clamps a scheduled velocity into the engine's normalized `[MIN, MAX]` note range.
#[must_use]
pub const fn clamp_note_velocity(velocity: f64) -> f64 {
    velocity.clamp(MIN_NOTE_VELOCITY, MAX_NOTE_VELOCITY)
}

/// How a bare number inside a pattern is read by the scheduler that consumes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternNumberRole {
    /// Melody and chord schedulers: every positive number is a MIDI note at the call velocity.
    MidiNote,
    /// Drum steps: every positive number is a velocity factor on the drum voice.
    VelocityFactor,
    /// Melodic steps: numbers `>= 12` are MIDI notes, smaller ones are velocity factors.
    NoteOrVelocityFactor,
    /// Sampler steps: numbers are slice indices played at the call velocity.
    SliceIndex,
}

/// How a per-step `velocity`/`vel`/`vol` parameter lock combines with the call's `vol:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VelocityLockMode {
    /// Melody and chord schedulers: the lock replaces the call velocity.
    ReplacesCallVelocity,
    /// Step schedulers: the lock scales the call velocity.
    ScalesCallVelocity,
}

/// Velocity interpretation rules of the scheduler that will consume a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatternVelocityRules {
    pub numbers: PatternNumberRole,
    pub locks: VelocityLockMode,
}

impl PatternVelocityRules {
    /// Rules of `.melody`, `.notes`, `.degrees` and `.chords`.
    pub const MELODIC: Self = Self {
        numbers: PatternNumberRole::MidiNote,
        locks: VelocityLockMode::ReplacesCallVelocity,
    };

    /// Rules of `.step` / `.play` for a target whose bare numbers have `numbers` semantics.
    #[must_use]
    pub const fn steps(numbers: PatternNumberRole) -> Self {
        Self {
            numbers,
            locks: VelocityLockMode::ScalesCallVelocity,
        }
    }
}

/// The kind of sequencing call a scanned pattern belongs to (names the warning).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternKind {
    Melody,
    Degrees,
    Chords,
    Steps,
}

impl PatternKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Melody => "melody",
            Self::Degrees => "degree",
            Self::Chords => "chord",
            Self::Steps => "step",
        }
    }
}

/// Velocity multipliers in effect for one top-level step.
#[derive(Debug, Clone, Copy)]
struct StepScale {
    /// The call's `vol:` velocity.
    call: f64,
    /// The cycling `vels:` contour value for this step (`1.0` without a contour).
    contour: f64,
}

impl StepScale {
    fn intended(self, step_velocity: f64) -> f64 {
        self.call * self.contour * step_velocity
    }
}

/// Overshoot statistics of one sequencing call.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct VelocityOvershoot {
    /// Notes the pattern would trigger.
    pub notes: usize,
    /// Notes whose intended velocity exceeds [`MAX_NOTE_VELOCITY`].
    pub clipped: usize,
    /// Largest intended velocity among the clipped notes.
    pub peak: f64,
}

impl VelocityOvershoot {
    /// Scans `items` played at `call_velocity` (the call's `vol:`), applying the cycling `vels:`
    /// `contour` per top-level step when present.
    #[must_use]
    pub fn scan(
        items: &[RuntimeValue],
        call_velocity: f64,
        contour: Option<&[f64]>,
        rules: PatternVelocityRules,
    ) -> Self {
        let mut tally = Self::default();
        let contour = contour.filter(|values| !values.is_empty());
        for (index, item) in items.iter().enumerate() {
            let scale = StepScale {
                call: call_velocity,
                contour: contour.map_or(1.0, |values| values[index % values.len()]),
            };
            tally.visit(item, scale, rules);
        }
        tally
    }

    /// The call-site warning for this scan, or `None` when every note stays within full scale.
    #[must_use]
    pub fn warning_message(&self, kind: PatternKind) -> Option<String> {
        (self.clipped > 0).then(|| {
            format!(
                "{} pattern: {} of {} note velocities exceed {MAX_NOTE_VELOCITY:.1} after \
                 `.vel(...)` scaling (peak {:.2}) and are clamped to the same level, flattening \
                 their accents; keep `.vel(...)` * step velocity <= {MAX_NOTE_VELOCITY:.1}",
                kind.label(),
                self.clipped,
                self.notes,
                self.peak,
            )
        })
    }

    fn record(&mut self, intended: f64) {
        self.notes += 1;
        if intended > MAX_NOTE_VELOCITY + OVERSHOOT_TOLERANCE {
            self.clipped += 1;
            self.peak = self.peak.max(intended);
        }
    }

    fn visit(&mut self, item: &RuntimeValue, scale: StepScale, rules: PatternVelocityRules) {
        match item {
            RuntimeValue::Number(value) => self.visit_number(*value, scale, rules.numbers),
            RuntimeValue::Str(token) | RuntimeValue::NodeRef(token) => {
                self.visit_token(token.trim(), scale);
            }
            RuntimeValue::Array(elements) => self.visit_array(elements, scale, rules),
            RuntimeValue::ParamLocked { base, params } => {
                if params
                    .contains_key(super::theory_melody::pattern_transforms::PARAM_POLYRHYTHM_LAYERS)
                    && let RuntimeValue::Array(layers) = base.as_ref()
                {
                    for layer in layers {
                        self.visit(layer, scale, rules);
                    }
                    return;
                }
                let lock = VELOCITY_LOCK_KEYS
                    .iter()
                    .find_map(|key| params.get(*key))
                    .map(RuntimeValue::as_f64);
                let is_explicit_scaled = params.contains_key(
                    super::theory_melody::pattern_transforms::PARAM_VEL_EXPLICIT_SCALED,
                );
                match lock {
                    Some(locked) if Self::triggers(base) => {
                        let intended = if is_explicit_scaled {
                            scale.contour * locked
                        } else {
                            Self::locked_intended(locked, scale, rules.locks)
                        };
                        self.record(intended);
                    }
                    Some(_) => {}
                    None => self.visit(base, scale, rules),
                }
            }
            RuntimeValue::SliceTransform { velocity, .. } => match velocity {
                Some(locked) => self.record(Self::locked_intended(*locked, scale, rules.locks)),
                None => self.record(scale.intended(1.0)),
            },
            RuntimeValue::RelativeStep { .. } => self.record(scale.intended(1.0)),
            RuntimeValue::Stochastic { options, .. } => {
                for option in options {
                    self.visit(option, scale, rules);
                }
            }
            _ => {}
        }
    }

    fn locked_intended(locked: f64, scale: StepScale, mode: VelocityLockMode) -> f64 {
        match mode {
            VelocityLockMode::ReplacesCallVelocity => scale.contour * locked,
            VelocityLockMode::ScalesCallVelocity => scale.intended(locked),
        }
    }

    fn visit_number(&mut self, value: f64, scale: StepScale, role: PatternNumberRole) {
        if value <= 0.0 {
            return;
        }
        // A note number or slice index triggers a full-scale step; a factor is the velocity.
        let step_velocity = match role {
            PatternNumberRole::MidiNote | PatternNumberRole::SliceIndex => MAX_NOTE_VELOCITY,
            PatternNumberRole::NoteOrVelocityFactor if value >= LOWEST_MIDI_NOTE_NUMBER => {
                MAX_NOTE_VELOCITY
            }
            PatternNumberRole::VelocityFactor | PatternNumberRole::NoteOrVelocityFactor => value,
        };
        self.record(scale.intended(step_velocity));
    }

    fn visit_token(&mut self, token: &str, scale: StepScale) {
        if SILENT_TOKENS.contains(&token) {
            return;
        }
        if let Some(factor) = glyph_velocity(token) {
            self.record(scale.intended(factor));
        } else if parse_note(token).is_some() || is_chord_symbol(token) {
            self.record(scale.intended(1.0));
        }
    }

    fn visit_array(
        &mut self,
        elements: &[RuntimeValue],
        scale: StepScale,
        rules: PatternVelocityRules,
    ) {
        if let Some(step_velocity) = Self::tuple_velocity(elements) {
            if step_velocity > 0.0 && Self::triggers(&elements[0]) {
                self.record(scale.intended(step_velocity));
            }
            return;
        }
        for element in elements {
            self.visit(element, scale, rules);
        }
    }

    /// The explicit velocity of a `[note, velocity]` or `[note, offset, duration, velocity]`
    /// tuple, or `None` when `elements` is a subdivision / chord instead.
    fn tuple_velocity(elements: &[RuntimeValue]) -> Option<f64> {
        let velocity_index = match elements.len() {
            NOTE_VELOCITY_TUPLE_LEN => NOTE_VELOCITY_INDEX,
            len if len >= TIMED_NOTE_TUPLE_LEN => TIMED_NOTE_VELOCITY_INDEX,
            _ => return None,
        };
        let is_note_like = matches!(
            elements[0],
            RuntimeValue::Number(_)
                | RuntimeValue::Str(_)
                | RuntimeValue::NodeRef(_)
                | RuntimeValue::Array(_)
        );
        match elements.get(velocity_index) {
            Some(RuntimeValue::Number(velocity))
                if is_note_like && *velocity < LOWEST_MIDI_NOTE_NUMBER =>
            {
                Some(*velocity)
            }
            _ => None,
        }
    }

    /// Whether a tuple head / locked base actually sounds (rests and silent tokens do not).
    fn triggers(item: &RuntimeValue) -> bool {
        match item {
            RuntimeValue::Number(value) => *value > 0.0,
            RuntimeValue::Str(token) | RuntimeValue::NodeRef(token) => {
                !SILENT_TOKENS.contains(&token.trim())
            }
            RuntimeValue::Array(elements) => elements.iter().any(Self::triggers),
            _ => true,
        }
    }
}

impl Evaluator {
    /// Warns at the current call site when `items`, played at `call_velocity` with the optional
    /// `vels:` `contour`, would exceed the normalized note-velocity range and lose its accents.
    pub(crate) fn warn_if_velocity_overshoot(
        &mut self,
        kind: PatternKind,
        items: &[RuntimeValue],
        call_velocity: f64,
        contour: Option<&[f64]>,
        rules: PatternVelocityRules,
    ) {
        let overshoot = VelocityOvershoot::scan(items, call_velocity, contour, rules);
        if let Some(message) = overshoot.warning_message(kind) {
            let loc = self.current_call_loc.clone();
            self.diagnostics.push(Diagnostic::new(
                message,
                loc.line,
                loc.column,
                SEVERITY_WARNING,
            ));
        }
    }

    /// Velocity rules of `.step` / `.play` patterns on `target_id`.
    pub(crate) fn step_velocity_rules(&self, target_id: &str) -> PatternVelocityRules {
        let numbers = if self.is_sampler_target(target_id) {
            PatternNumberRole::SliceIndex
        } else if self.is_drum_target(target_id) {
            PatternNumberRole::VelocityFactor
        } else {
            PatternNumberRole::NoteOrVelocityFactor
        };
        PatternVelocityRules::steps(numbers)
    }

    /// Call-site check for melody, degree and chord patterns (with their `vels:` contour).
    pub(crate) fn check_melodic_velocities(
        &mut self,
        kind: PatternKind,
        items: &[RuntimeValue],
        call_velocity: f64,
        contour: Option<&[f64]>,
    ) {
        let rules = PatternVelocityRules::MELODIC;
        self.warn_if_velocity_overshoot(kind, items, call_velocity, contour, rules);
    }

    /// Call-site check for `.step` / `.play` patterns on `target_id`.
    pub(crate) fn check_step_velocities(
        &mut self,
        target_id: &str,
        items: &[RuntimeValue],
        call_velocity: f64,
    ) {
        let has_slice_transform = items
            .iter()
            .any(|item| matches!(item, RuntimeValue::SliceTransform { .. }));
        let rules = if has_slice_transform {
            PatternVelocityRules::steps(PatternNumberRole::SliceIndex)
        } else {
            self.step_velocity_rules(target_id)
        };
        self.warn_if_velocity_overshoot(PatternKind::Steps, items, call_velocity, None, rules);
    }
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, string::ToString, vec, vec::Vec};

    use hashbrown::HashMap;

    use super::*;

    fn note(name: &str, velocity: f64) -> RuntimeValue {
        RuntimeValue::Array(vec![
            RuntimeValue::Str(name.to_string()),
            RuntimeValue::Number(velocity),
        ])
    }

    fn rest() -> RuntimeValue {
        RuntimeValue::Array(vec![RuntimeValue::Number(0.0), RuntimeValue::Number(0.0)])
    }

    #[test]
    fn clamp_note_velocity_bounds_both_ends() {
        assert!((clamp_note_velocity(1.7) - MAX_NOTE_VELOCITY).abs() < f64::EPSILON);
        assert!((clamp_note_velocity(0.0) - MIN_NOTE_VELOCITY).abs() < f64::EPSILON);
        assert!((clamp_note_velocity(0.42) - 0.42).abs() < f64::EPSILON);
    }

    #[test]
    fn tuples_scaled_by_vol_count_only_overshooting_notes() {
        let items = vec![note("C4", 1.2), note("D4", 0.5), rest(), note("E4", 0.9)];
        let scan = VelocityOvershoot::scan(&items, 1.5, None, PatternVelocityRules::MELODIC);
        assert_eq!(scan.notes, 3, "rests must not count as notes");
        assert_eq!(scan.clipped, 2);
        assert!((scan.peak - 1.8).abs() < 1e-9);
    }

    #[test]
    fn in_range_pattern_reports_no_warning() {
        let items = vec![note("C4", 1.0), note("D4", 0.5)];
        let scan = VelocityOvershoot::scan(&items, 1.0, None, PatternVelocityRules::MELODIC);
        assert_eq!(scan.clipped, 0);
        assert!(scan.warning_message(PatternKind::Melody).is_none());
    }

    #[test]
    fn contour_multiplies_per_top_level_step() {
        let items = vec![note("C4", 0.9), note("D4", 0.9)];
        let contour = [1.0, 1.3];
        let scan =
            VelocityOvershoot::scan(&items, 1.0, Some(&contour), PatternVelocityRules::MELODIC);
        assert_eq!(scan.clipped, 1, "only the second step crosses full scale");
        assert!((scan.peak - 1.17).abs() < 1e-9);
    }

    #[test]
    fn melodic_lock_replaces_but_step_lock_scales_call_velocity() {
        let mut params = HashMap::new();
        params.insert("vel".to_string(), RuntimeValue::Number(0.8));
        let locked = RuntimeValue::ParamLocked {
            base: Box::new(RuntimeValue::Str("C4".to_string())),
            params,
        };
        let items = vec![locked];
        let melodic = VelocityOvershoot::scan(&items, 2.0, None, PatternVelocityRules::MELODIC);
        assert_eq!(melodic.clipped, 0, "a melodic lock replaces vol");
        let steps = PatternVelocityRules::steps(PatternNumberRole::NoteOrVelocityFactor);
        let stepped = VelocityOvershoot::scan(&items, 2.0, None, steps);
        assert_eq!(stepped.clipped, 1, "a step lock is scaled by vol");
    }

    #[test]
    fn drum_numbers_and_glyphs_are_velocity_factors() {
        let items: Vec<RuntimeValue> = vec![
            RuntimeValue::Number(1.0),
            RuntimeValue::Number(0.0),
            RuntimeValue::Number(0.5),
            RuntimeValue::Str("o".to_string()),
            RuntimeValue::Str(".".to_string()),
        ];
        let drums = PatternVelocityRules::steps(PatternNumberRole::VelocityFactor);
        let scan = VelocityOvershoot::scan(&items, 1.6, None, drums);
        assert_eq!(scan.notes, 3);
        assert_eq!(
            scan.clipped, 1,
            "only the 1.0 hit (1.6) overshoots; 0.8 and 0.64 fit"
        );
    }

    #[test]
    fn subdivisions_and_chord_tuples_are_walked() {
        let chord = RuntimeValue::Array(vec![
            RuntimeValue::Array(vec![
                RuntimeValue::Str("C3".to_string()),
                RuntimeValue::Str("E3".to_string()),
            ]),
            RuntimeValue::Number(0.9),
        ]);
        let subdivision = RuntimeValue::Array(vec![
            RuntimeValue::Str("C4".to_string()),
            RuntimeValue::Str("D4".to_string()),
            RuntimeValue::Str("E4".to_string()),
        ]);
        let scan = VelocityOvershoot::scan(
            &[chord, subdivision],
            1.2,
            None,
            PatternVelocityRules::MELODIC,
        );
        assert_eq!(scan.notes, 4, "one chord tuple plus three subdivided notes");
        assert_eq!(scan.clipped, 4);
    }

    #[test]
    fn warning_message_names_kind_counts_and_peak() {
        let scan = VelocityOvershoot {
            notes: 8,
            clipped: 3,
            peak: 1.42,
        };
        let message = scan
            .warning_message(PatternKind::Steps)
            .expect("overshoot must warn");
        assert!(message.starts_with("step pattern: 3 of 8 note velocities exceed 1.0"));
        assert!(message.contains("peak 1.42"));
    }
}
