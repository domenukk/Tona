//! `DrumMachine` physical unit and range diagnostics extracted from `param_bounds.rs`.

use alloc::format;

use super::{
    Evaluator, SEVERITY_ERROR, SourceLocation,
    param_bounds::{
        ExprUnitKind, LiteralQuantity, RANGE_EPSILON, classify_unit_suffix,
        is_physical_seconds_unit,
    },
};

const DRUM_DECAY_MAX_SI_S: f64 = 10.0;
const DRUM_DECAY_MAX_UNITLESS: f64 = 1.0;
const DRUM_PAN_MIN: f64 = -1.0;
const DRUM_PAN_MAX: f64 = 1.0;
const DRUM_CHOKE_MIN: f64 = 0.0;
const DRUM_CHOKE_MAX: f64 = 16.0;

#[must_use]
fn is_valid_drum_param_unit(leaf: &str, raw_unit: &str, expr_kind: ExprUnitKind) -> bool {
    match leaf {
        "decay" | "attack" | "release" => is_physical_seconds_unit(raw_unit),
        "pitch" | "tune" => matches!(
            expr_kind,
            ExprUnitKind::Frequency | ExprUnitKind::PitchInterval | ExprUnitKind::Percentage
        ),
        "tone" | "brightness" | "cutoff" | "lpf" | "hpf" | "freq" | "frequency" => {
            matches!(
                expr_kind,
                ExprUnitKind::Frequency | ExprUnitKind::Percentage
            )
        }
        "gain" | "gain_db" | "volume_db" => {
            matches!(expr_kind, ExprUnitKind::Decibels | ExprUnitKind::Percentage)
        }
        _ => expr_kind == ExprUnitKind::Percentage,
    }
}

#[must_use]
fn expected_drum_param_unit(leaf: &str) -> &'static str {
    match leaf {
        "decay" | "attack" | "release" => "time (ms / s)",
        "pitch" | "tune" => "frequency (hz / khz), semitones (st), or unitless 0..=1.5",
        "tone" | "brightness" | "cutoff" | "lpf" | "hpf" | "freq" | "frequency" => {
            "frequency (hz / khz) or unitless 0..=1"
        }
        "gain" | "gain_db" | "volume_db" => "decibels (db) or linear gain",
        _ => "a unitless number",
    }
}

impl Evaluator {
    pub(super) fn validate_drum_literal_unit_and_range(
        &mut self,
        callee: &str,
        pn: &str,
        loc: &SourceLocation,
        qty: LiteralQuantity<'_>,
    ) {
        let leaf = crate::audio_engine_bridge::drum_params::drum_param_leaf(pn)
            .trim()
            .to_ascii_lowercase();
        if let Some(raw_unit) = qty.unit {
            let expr_kind = classify_unit_suffix(raw_unit).unwrap_or(ExprUnitKind::Other);
            if !is_valid_drum_param_unit(&leaf, raw_unit, expr_kind) {
                let expected = expected_drum_param_unit(&leaf);
                self.emit_strict_diag(
                    format!(
                        "Parameter '{pn}' on '{callee}' expects {expected}, got unit '{raw_unit}'."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
                return;
            }
        }
        if self.has_error_diag_at(loc) {
            return;
        }
        if leaf == "decay" {
            let max_decay = if qty.unit.is_some() {
                DRUM_DECAY_MAX_SI_S
            } else {
                DRUM_DECAY_MAX_UNITLESS
            };
            if !qty.si_value.is_finite()
                || qty.si_value < -RANGE_EPSILON
                || qty.si_value > max_decay + RANGE_EPSILON
            {
                let range_desc = if qty.unit.is_some() {
                    format!("0..={DRUM_DECAY_MAX_SI_S} s")
                } else {
                    format!(
                        "0..={DRUM_DECAY_MAX_UNITLESS} normalized, or specify ms / s up to {DRUM_DECAY_MAX_SI_S} s"
                    )
                };
                self.emit_strict_diag(
                    format!(
                        "Parameter '{pn}' value {} on '{callee}' is out of range ({range_desc}).",
                        qty.si_value
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
            }
        } else if leaf == "pan"
            && (!qty.si_value.is_finite()
                || qty.si_value < DRUM_PAN_MIN - RANGE_EPSILON
                || qty.si_value > DRUM_PAN_MAX + RANGE_EPSILON)
        {
            self.emit_strict_diag(
                format!(
                    "Parameter '{pn}' value {} on '{callee}' is out of range ({DRUM_PAN_MIN}..={DRUM_PAN_MAX}).",
                    qty.si_value
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        } else if matches!(leaf.as_str(), "choke" | "choke_group")
            && (!qty.si_value.is_finite()
                || qty.si_value < DRUM_CHOKE_MIN - RANGE_EPSILON
                || qty.si_value > DRUM_CHOKE_MAX + RANGE_EPSILON)
        {
            self.emit_strict_diag(
                format!(
                    "Parameter '{pn}' value {} on '{callee}' is out of range ({DRUM_CHOKE_MIN}..={DRUM_CHOKE_MAX}).",
                    qty.si_value
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        }
    }
}
