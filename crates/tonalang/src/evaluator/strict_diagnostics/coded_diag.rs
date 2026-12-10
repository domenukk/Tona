//! Emission of diagnostics that carry a [`DiagnosticCode`].

use alloc::{format, string::String};

use super::{Diagnostic, Evaluator, SourceLocation};
use crate::types::DiagnosticCode;

impl Evaluator {
    /// Pushes a diagnostic for `code` at `loc`. The severity and the message prefix both come
    /// from the code's reference metadata, so the compiler output and
    /// `docs/reference/diagnostics.md` cannot disagree.
    pub(super) fn emit_coded_diag(
        &mut self,
        code: DiagnosticCode,
        detail: &str,
        loc: &SourceLocation,
        help: Option<String>,
    ) {
        let meta = code.metadata();
        let mut diag = Diagnostic::new(
            format!("{}: {detail}", meta.name),
            loc.line.max(1),
            loc.column.max(1),
            meta.severity,
        )
        .with_code(code);
        diag.help = help.map(Into::into);
        self.diagnostics.push(diag);
    }
}
