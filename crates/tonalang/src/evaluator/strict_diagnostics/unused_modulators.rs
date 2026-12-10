//! Warning for a modulator that drives nothing (`SPEC.md` §11, §20).
//!
//! `wub = Lfo(rate: 1/8)` without a cable (`wub * 700hz -> bass.cutoff`) and without an inline
//! use compiles to a node whose output goes nowhere. The declaration reads as if something were
//! moving, so it is reported instead of being accepted silently.

use alloc::format;

use super::{Evaluator, Expression, Statement};
use crate::types::{DiagnosticCode, constants::MODULE_LFO};

/// Leading character that marks a binding as intentionally unused.
const INTENTIONALLY_UNUSED_PREFIX: char = '_';

impl Evaluator {
    /// Warns about every top-level `name = Lfo(...)` whose node has no outgoing connection once
    /// the song has been evaluated.
    pub(crate) fn validate_unconnected_modulators(&mut self, stmts: &[Statement]) {
        if self.events.is_empty() {
            return;
        }
        for stmt in stmts {
            let Statement::Assignment {
                target: Expression::Identifier { name, .. },
                loc,
                ..
            } = stmt
            else {
                continue;
            };
            let name = name.as_str();
            if name.starts_with(INTENTIONALLY_UNUSED_PREFIX) {
                continue;
            }
            let is_modulator = self.nodes.get(name).is_some_and(|node| {
                crate::audio_engine_bridge::resolve_canonical_module(&node.module_type)
                    == MODULE_LFO
            });
            if !is_modulator || self.connections.iter().any(|c| c.source_id == name) {
                continue;
            }
            self.emit_coded_diag(
                DiagnosticCode::UnusedModulator,
                &format!("'{name}' is not connected to any parameter, so it has no effect."),
                loc,
                Some(format!(
                    "add a cable such as '{name} * 300hz -> track.cutoff', or remove '{name}'"
                )),
            );
        }
    }
}
