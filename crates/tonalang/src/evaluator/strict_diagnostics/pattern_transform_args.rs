//! Argument validation for pattern transforms (`SPEC.md` §6, §20).
//!
//! A transform called on a pattern value (`riff.fast(2)`, `riff.vel([1 0.5])`,
//! `riff.accent(every: 4, boost: 1.25)`) reads a fixed set of positional and named arguments.
//! Anything else used to be dropped without a word: `riff.vel(banana: 3)`, `riff.vel()`,
//! `riff.fast(2, 3, 4)` and `riff.transpose(semitones: 7)` all compiled and left the pattern
//! unchanged. [`Evaluator::validate_pattern_transform_args`] rejects them against
//! [`PATTERN_TRANSFORM_SIGNATURES`], the one table of what each transform reads.

use alloc::{format, string::String};

use hashbrown::HashMap;

use super::{Evaluator, Expression, SourceLocation};
use crate::{evaluator::theory_melody::harmonizer::interval_name_to_steps, types::DiagnosticCode};

/// Named arguments a pattern transform reads.
#[derive(Clone, Copy, Debug)]
enum NamedArgs {
    /// The transform reads positional arguments only.
    None,
    /// The transform reads exactly these keys.
    Keys(&'static [&'static str]),
    /// The transform reads these keys plus every key accepted by the predicate.
    KeysOr(&'static [&'static str], fn(&str) -> bool),
}

impl NamedArgs {
    #[must_use]
    fn accepts(self, key: &str) -> bool {
        let is_listed =
            |keys: &[&str]| keys.iter().any(|allowed| allowed.eq_ignore_ascii_case(key));
        match self {
            Self::None => false,
            Self::Keys(keys) => is_listed(keys),
            Self::KeysOr(keys, predicate) => is_listed(keys) || predicate(key),
        }
    }

    /// Keys to suggest from when an unknown key is passed.
    #[must_use]
    const fn listed_keys(self) -> &'static [&'static str] {
        match self {
            Self::None => &[],
            Self::Keys(keys) | Self::KeysOr(keys, _) => keys,
        }
    }
}

/// Number of positional arguments a pattern transform reads.
#[derive(Clone, Copy, Debug)]
enum PositionalArgs {
    /// At most this many.
    AtMost(usize),
    /// Every positional argument is read.
    Unbounded,
}

/// What one pattern transform (and its aliases) reads from its call.
#[derive(Clone, Copy, Debug)]
struct PatternTransformSignature {
    /// Method name and aliases, lowercase.
    names: &'static [&'static str],
    /// Arguments (positional plus named) below which the call leaves the pattern unchanged.
    min_args: usize,
    /// Positional arguments read.
    positional: PositionalArgs,
    /// Named arguments read.
    named: NamedArgs,
}

const fn positional_only(
    names: &'static [&'static str],
    min_args: usize,
    max_positional: usize,
) -> PatternTransformSignature {
    PatternTransformSignature {
        names,
        min_args,
        positional: PositionalArgs::AtMost(max_positional),
        named: NamedArgs::None,
    }
}

const fn with_keys(
    names: &'static [&'static str],
    min_args: usize,
    max_positional: usize,
    keys: &'static [&'static str],
) -> PatternTransformSignature {
    PatternTransformSignature {
        names,
        min_args,
        positional: PositionalArgs::AtMost(max_positional),
        named: NamedArgs::Keys(keys),
    }
}

#[must_use]
fn is_harmonize_interval_key(key: &str) -> bool {
    interval_name_to_steps(key).is_some()
}

/// Every transform a pattern value accepts, with the arguments its implementation reads
/// (`methods/array_transforms.rs`, `theory_melody.rs`).
const PATTERN_TRANSFORM_SIGNATURES: &[PatternTransformSignature] = &[
    positional_only(&["filter"], 1, 1),
    positional_only(&["map"], 1, 1),
    positional_only(&["map_velocity"], 1, 1),
    with_keys(&["every"], 0, 2, &["n", "every", "with", "then"]),
    positional_only(&["sometimes", "often", "rarely"], 0, 2),
    PatternTransformSignature {
        names: &["harmonize"],
        min_args: 0,
        positional: PositionalArgs::Unbounded,
        named: NamedArgs::KeysOr(
            &[
                "root",
                "scale",
                "steps",
                "step",
                "interval",
                "intervals",
                "above",
                "up",
                "below",
                "down",
            ],
            is_harmonize_interval_key,
        ),
    },
    with_keys(
        &["humanize"],
        0,
        2,
        &[
            "timing", "time", "jitter", "t", "velocity", "vel", "spread", "amt", "amount",
            "humanize", "v",
        ],
    ),
    with_keys(&["drunk"], 0, 1, &["step", "steps"]),
    with_keys(&["mutate"], 0, 1, &["prob", "probability", "chance"]),
    with_keys(&["quantize"], 0, 1, &["scale", "mode"]),
    positional_only(&["detune"], 1, 1),
    positional_only(&["stack"], 1, 1),
    with_keys(&["swing"], 0, 1, &["amount", "swing"]),
    with_keys(
        &["strum", "harp"],
        0,
        1,
        &[
            "spread",
            "strum",
            "octaves",
            "oct",
            "direction",
            "dir",
            "mode",
        ],
    ),
    positional_only(&["voicing"], 1, 1),
    with_keys(&["slop"], 0, 1, &["slop", "amount"]),
    with_keys(&["dynamics"], 0, 2, &["min", "from", "max", "to"]),
    with_keys(&["nudge"], 1, 1, &["offset", "time"]),
    with_keys(&["accent"], 0, 2, &["every", "boost", "amt", "amount"]),
    with_keys(
        &["vel", "vels", "velocity", "velocities", "accents"],
        1,
        1,
        &["from", "to", "curve"],
    ),
    positional_only(&["gate", "gates"], 1, 1),
    positional_only(&["cutoff", "cutoffs", "cut", "lpf"], 1, 1),
    positional_only(&["voice_lead"], 0, 0),
    positional_only(&["reverse", "rev"], 0, 0),
    positional_only(&["invert"], 0, 0),
    positional_only(&["inv"], 0, 1),
    positional_only(&["drop2"], 0, 0),
    positional_only(&["octave", "up", "down"], 0, 1),
    positional_only(&["rotate"], 0, 1),
    positional_only(&["slice"], 0, 2),
    positional_only(&["slice_range"], 0, 2),
    positional_only(&["transpose"], 1, 1),
    positional_only(&["fast"], 0, 1),
    positional_only(&["slow"], 0, 1),
    positional_only(&["repeat", "rep", "times"], 0, 1),
    positional_only(&["shuffle"], 0, 0),
    positional_only(&["take"], 1, 1),
    positional_only(&["drop"], 1, 1),
    positional_only(&["append"], 1, 1),
    positional_only(&["speed"], 1, 1),
    positional_only(&["intervals"], 0, 0),
    positional_only(&["palindrome"], 0, 0),
    positional_only(&["linger"], 0, 1),
    positional_only(&["jux"], 0, 1),
    positional_only(&["ratchet"], 0, 1),
    positional_only(&["degrade_by", "degrade"], 0, 1),
    positional_only(&["interleave"], 1, 1),
    positional_only(&["mask"], 1, 1),
    positional_only(&["alternate"], 1, 1),
    positional_only(&["clamp"], 0, 2),
    positional_only(&["drop_rests"], 0, 0),
    positional_only(&["riff", "phrase"], 0, 0),
];

/// Transforms whose two positional arguments are a lower and an upper bound.
const ASCENDING_PAIR_TRANSFORMS: &[&str] = &["slice", "slice_range", "clamp"];

/// Value of a unitless number literal.
#[must_use]
const fn number_literal(expr: &Expression) -> Option<f64> {
    match expr {
        Expression::NumberLiteral {
            value, unit: None, ..
        } => Some(*value),
        _ => None,
    }
}

#[must_use]
fn signature_of(method_lower: &str) -> Option<&'static PatternTransformSignature> {
    PATTERN_TRANSFORM_SIGNATURES
        .iter()
        .find(|sig| sig.names.contains(&method_lower))
}

impl Evaluator {
    /// Rejects arguments a pattern transform does not read: unknown named arguments, surplus
    /// positional arguments, and calls with too few arguments to change the pattern.
    pub(crate) fn validate_pattern_transform_args(
        &mut self,
        method_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
    ) {
        let Some(sig) = signature_of(method_lower) else {
            return;
        };
        let call_loc = self.current_call_loc.clone();
        if let Some(named) = named_args {
            for (key, value) in named {
                if !sig.named.accepts(key) {
                    self.report_unknown_transform_key(method_lower, sig, key, value.location());
                }
            }
        }
        if let PositionalArgs::AtMost(max) = sig.positional
            && args.len() > max
            && let Some(surplus) = args.get(max)
        {
            let msg = if max == 0 {
                format!(
                    "'.{method_lower}()' takes no arguments, got {}.",
                    args.len()
                )
            } else {
                format!(
                    "'.{method_lower}()' reads at most {max} positional argument(s), got {}; the rest would be ignored.",
                    args.len()
                )
            };
            self.emit_transform_arg_error(msg, surplus.location(), None);
        }
        if ASCENDING_PAIR_TRANSFORMS.contains(&method_lower)
            && let [first, second, ..] = args
            && let (Some(low), Some(high)) = (number_literal(first), number_literal(second))
            && low > high
        {
            let msg = format!(
                "'.{method_lower}({low}, {high})' has its lower bound above its upper bound and selects nothing; swap the two values."
            );
            self.emit_transform_arg_error(msg, first.location(), None);
        }
        let supplied = args.len() + named_args.map_or(0, HashMap::len);
        if supplied < sig.min_args {
            let msg = format!(
                "'.{method_lower}()' without arguments leaves the pattern unchanged; pass the value it should apply."
            );
            self.emit_transform_arg_error(msg, &call_loc, None);
        }
    }

    fn report_unknown_transform_key(
        &mut self,
        method_lower: &str,
        sig: &PatternTransformSignature,
        key: &str,
        loc: &SourceLocation,
    ) {
        let key_lower = key.to_ascii_lowercase();
        let suggestion = sig
            .named
            .listed_keys()
            .iter()
            .min_by_key(|&&candidate| Self::levenshtein_dist(&key_lower, candidate))
            .copied();
        let msg = match suggestion {
            Some(sug) => format!(
                "Unrecognized parameter '{key}' for '.{method_lower}()'; did you mean '{sug}'?"
            ),
            None => {
                format!("'.{method_lower}()' takes no named arguments; pass '{key}' positionally.")
            }
        };
        self.emit_transform_arg_error(msg, loc, suggestion);
    }

    fn emit_transform_arg_error(
        &mut self,
        msg: String,
        loc: &SourceLocation,
        suggestion: Option<&str>,
    ) {
        if self.has_error_diag_at(loc) {
            return;
        }
        let help = suggestion.map(|sug| format!("did you mean '{sug}'?"));
        self.emit_coded_diag(DiagnosticCode::UnreadTransformArgument, &msg, loc, help);
    }
}
