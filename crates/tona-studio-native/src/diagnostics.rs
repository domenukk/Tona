//! Real `tonalang` workspace and export parameter diagnostic collection (`MC.4`).

use tona_studio_core::StudioCore;
use tona_studio_protocol::server::{DiagnosticItem, DiagnosticSeverity};

/// Maximum valid tempo in BPM for workspace diagnostic checks.
const MAX_VALID_BPM: f64 = 999.0;

/// Validates workspace `code_text` using the real `tonalang` compiler (`Lexer`, `Parser`,
/// and `Evaluator`) rather than a toy character scanner (`MC.4`).
#[must_use]
pub fn collect_workspace_diagnostics(studio_core: &StudioCore) -> Vec<DiagnosticItem> {
    let code = &studio_core.state().code_text;
    let mut diagnostics = Vec::new();
    if code.trim().is_empty() {
        return diagnostics;
    }

    let line_starts = compute_line_start_offsets(code);
    let compile_res = tonalang::compile(code);

    for diag in compile_res.diagnostics {
        let severity = match diag.severity.as_str() {
            "error" => DiagnosticSeverity::Error,
            "warning" => DiagnosticSeverity::Warning,
            _ => DiagnosticSeverity::Info,
        };
        let line = u32::try_from(diag.line.max(1)).unwrap_or(1);
        let col = u32::try_from(diag.column.max(1)).unwrap_or(1);
        let start_byte = line_col_to_byte_offset(code, &line_starts, diag.line, diag.column);
        let end_byte = match (diag.end_line, diag.end_column) {
            (Some(el), Some(ec)) => {
                line_col_to_byte_offset(code, &line_starts, el, ec).max(start_byte + 1)
            }
            _ => (start_byte + 1).min(code.len() as u32),
        };
        diagnostics.push(DiagnosticItem::new(
            severity,
            diag.message.as_str().to_string(),
            start_byte,
            end_byte,
            line,
            col,
        ));
    }

    // Also validate explicit BPM declarations for out-of-range values (<= 0.0 or > 999.0)
    for (idx, raw_line) in code.split('\n').enumerate() {
        let line_num = (idx + 1) as u32;
        let trimmed = raw_line.trim();
        let bpm_arg = trimmed
            .strip_prefix("bpm:")
            .or_else(|| trimmed.strip_prefix("bpm "));
        if let Some(rest) = bpm_arg {
            let val_str = rest.split("//").next().unwrap_or(rest).trim();
            let line_start = line_starts.get(idx).map_or(0_u32, |&offset| offset as u32);
            let line_end = line_start + (raw_line.len() as u32);
            match val_str.parse::<f64>() {
                Ok(bpm) if bpm <= 0.0 || bpm > MAX_VALID_BPM => {
                    diagnostics.push(DiagnosticItem::new(
                        DiagnosticSeverity::Error,
                        format!("BPM value {bpm} out of valid range (0.0..={MAX_VALID_BPM})"),
                        line_start,
                        line_end,
                        line_num,
                        1,
                    ));
                }
                Err(parse_err) if !diagnostics.iter().any(|d| d.line == line_num) => {
                    diagnostics.push(DiagnosticItem::new(
                        DiagnosticSeverity::Error,
                        format!("Invalid numeric BPM value '{val_str}': {parse_err}"),
                        line_start,
                        line_end,
                        line_num,
                        1,
                    ));
                }
                _ => {}
            }
        }
    }

    diagnostics
}

/// Validates export parameters along with workspace diagnostics.
#[must_use]
pub fn collect_export_diagnostics(
    studio_core: &StudioCore,
    format: &str,
    output_path: &str,
    sample_rate: u32,
) -> Vec<DiagnosticItem> {
    crate::export::validate_export_request(studio_core, format, output_path, sample_rate)
}

fn compute_line_start_offsets(code: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, ch) in code.char_indices() {
        if ch == '\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn line_col_to_byte_offset(code: &str, line_starts: &[usize], line: usize, col: usize) -> u32 {
    let line_idx = line.saturating_sub(1);
    let Some(&line_start) = line_starts.get(line_idx) else {
        return code.len() as u32;
    };
    let line_slice = &code[line_start..];
    let char_offset = col.saturating_sub(1);
    let rel_byte = line_slice.char_indices().nth(char_offset).map_or_else(
        || line_slice.find('\n').unwrap_or(line_slice.len()),
        |(b, _)| b,
    );
    (line_start + rel_byte).min(code.len()) as u32
}
