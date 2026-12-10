//! Out-of-range literal argument diagnostics (`SPEC.md` §20).
//!
//! Every registered engine module enforces its listed `min..=max` range (guaranteed by
//! `crates/tonband-macros` and verified across all registered modules by
//! `crates/tonband/tests/registry_bounds_match_engine_test.rs`). A literal outside its parameter
//! range is therefore either rejected as an error (for ranges the language enforces) or reported
//! as [`DiagnosticCode::ClampedParameter`] with the clamped value the engine applies.

use alloc::{format, string::String};

use super::{Evaluator, SEVERITY_ERROR, SourceLocation, param_bounds::RANGE_EPSILON};
use crate::types::{DiagnosticCode, constants::PARAM_PITCH};

/// Lower bound shared by every parameter that cannot be negative.
const NON_NEGATIVE_FLOOR: f64 = 0.0;

/// How the language treats a literal outside the engine range of its parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutOfRangePolicy {
    /// The language rejects the value with an error.
    Reject,
    /// The engine clamps the value to its listed range; the compiler warns.
    WarnClamped,
}

/// One literal argument checked against the engine range of its parameter.
#[derive(Clone, Copy, Debug)]
pub(super) struct ParamRangeCheck<'a> {
    /// Constructor or device method as written (`SubBass`, `chorus`).
    pub(super) callee: &'a str,
    /// Argument name as written.
    pub(super) param: &'a str,
    /// Argument value converted to the engine unit of the parameter.
    pub(super) engine_val: f64,
    /// Lower engine bound.
    pub(super) min: f64,
    /// Upper engine bound.
    pub(super) max: f64,
    /// Engine unit of the bounds (empty when dimensionless).
    pub(super) unit: &'a str,
    /// Source location of the argument value.
    pub(super) loc: &'a SourceLocation,
}

impl ParamRangeCheck<'_> {
    #[must_use]
    fn is_in_range(&self) -> bool {
        self.engine_val.is_finite()
            && self.engine_val >= self.min - RANGE_EPSILON
            && self.engine_val <= self.max + RANGE_EPSILON
    }

    #[must_use]
    fn range_text(&self) -> String {
        let (min, max) = (shortest_decimal(self.min), shortest_decimal(self.max));
        if self.unit.is_empty() {
            format!("{min}..={max}")
        } else {
            format!("{min}..={max} {}", self.unit)
        }
    }

    /// Value the engine applies after clamping.
    #[must_use]
    const fn clamped_value(&self) -> f64 {
        if self.engine_val.is_finite() {
            self.engine_val.clamp(self.min, self.max)
        } else {
            self.min
        }
    }

    /// Correction to offer with the clamp warning.
    #[must_use]
    fn clamp_help(&self) -> String {
        if self.param.eq_ignore_ascii_case(PARAM_PITCH) && self.min > NON_NEGATIVE_FLOOR {
            return format!(
                "'{}' is a frequency ratio here (0.5 is one octave down); write an interval such as '-12semitones' or a ratio inside {}",
                self.param,
                self.range_text()
            );
        }
        format!("write a value inside {}", self.range_text())
    }
}

/// Formats an engine value (single precision at its source) without binary rounding noise.
#[must_use]
fn shortest_decimal(value: f64) -> String {
    format!("{}", value as f32)
}

impl Evaluator {
    /// Reports `check` when its value lies outside the parameter range, following `policy`.
    pub(super) fn report_out_of_range_param(
        &mut self,
        check: &ParamRangeCheck<'_>,
        policy: OutOfRangePolicy,
    ) {
        if check.is_in_range() {
            return;
        }
        let ParamRangeCheck {
            callee,
            param,
            engine_val,
            min,
            max,
            unit,
            loc,
        } = *check;
        match policy {
            OutOfRangePolicy::Reject => {
                let unit_suffix = if unit.is_empty() {
                    String::new()
                } else {
                    format!(" {unit}")
                };
                let msg = format!(
                    "Parameter '{param}' value {engine_val} on '{callee}' is out of range ({min}..={max}{unit_suffix})."
                );
                self.emit_strict_diag(msg, loc.line, loc.column, SEVERITY_ERROR, None, None);
            }
            OutOfRangePolicy::WarnClamped => {
                let detail = format!(
                    "parameter '{param}' value {} on '{callee}' is outside its range ({}) and is clamped to {}.",
                    shortest_decimal(engine_val),
                    check.range_text(),
                    shortest_decimal(check.clamped_value()),
                );
                self.emit_coded_diag(
                    DiagnosticCode::ClampedParameter,
                    &detail,
                    loc,
                    Some(check.clamp_help()),
                );
            }
        }
    }
}
