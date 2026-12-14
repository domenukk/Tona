//! The embedded `Tona` standard library (SPEC §0.7).
//!
//! The library lives as plain `.tona` source under `crates/tonalang/stdlib/`, grouped into one
//! directory per library area (`instruments/`, `drums/`, `fx/`, `kits/`, `patterns/`). The build
//! script discovers every unit, so adding a preset file never requires touching Rust code.
//!
//! Every unit only contains ordinary `preset` / `macro` / `alias` definitions. The evaluator
//! loads all units into the base environment before each user script (live and offline render
//! share that path, so `live == render`), and user definitions of the same name shadow them.
//! [`catalog`] turns the same units into a browsable, documented preset list for completion,
//! UIs and agents.

mod catalog;

use alloc::{format, vec::Vec};

pub use catalog::{StdlibEntry, StdlibEntryKind, catalog};

/// Returns `true` when `name` matches any embedded standard-library playable instrument preset
/// (`StdlibEntryKind::Instrument`), case-insensitively, using a one-time cached lookup table.
#[must_use]
pub fn is_stdlib_instrument_preset(name: &str) -> bool {
    static INSTRUMENT_NAMES: spin::Once<hashbrown::HashSet<alloc::string::String>> =
        spin::Once::new();
    let names = INSTRUMENT_NAMES.call_once(|| {
        catalog()
            .into_iter()
            .filter(|e| e.kind == StdlibEntryKind::Instrument)
            .map(|e| e.name.to_ascii_lowercase())
            .collect()
    });
    names.contains(&name.to_ascii_lowercase())
}
use serde::{Deserialize, Serialize};

use crate::{
    lexer::Lexer,
    parser::Parser,
    types::{Diagnostic, Program, constants::SEVERITY_ERROR},
};

/// Separator between library directories and the unit file name.
const PATH_SEPARATOR: char = '/';
/// File extension of library units.
const UNIT_EXTENSION: &str = ".tona";

/// Library area of a unit: its top-level directory under `stdlib/`. Resolved by the build
/// script, which rejects units outside these directories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StdlibGroup {
    /// Drum kits (`stdlib/drums/`).
    Drums,
    /// FX-only tone shapers (`stdlib/fx/`).
    Fx,
    /// Playable instrument presets (`stdlib/instruments/`).
    Instruments,
    /// Genre production kits bundling drums, instruments and buses (`stdlib/kits/`).
    Kits,
    /// Pattern and fill macros (`stdlib/patterns/`).
    Patterns,
}

impl StdlibGroup {
    /// Every library area, in directory order.
    pub const ALL: [Self; 5] = [
        Self::Drums,
        Self::Fx,
        Self::Instruments,
        Self::Kits,
        Self::Patterns,
    ];

    /// Directory name of the area under `stdlib/`.
    #[must_use]
    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Drums => "drums",
            Self::Fx => "fx",
            Self::Instruments => "instruments",
            Self::Kits => "kits",
            Self::Patterns => "patterns",
        }
    }
}

/// One embedded standard-library source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdlibUnit {
    /// `/`-separated path relative to the library root, e.g. `instruments/strings.tona`.
    pub path: &'static str,
    /// Library area (top-level directory).
    pub group: StdlibGroup,
    /// The unit's `Tona` source.
    pub source: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/stdlib_units.rs"));

impl StdlibUnit {
    /// Topic inside the area: the file stem (`strings` for `instruments/strings.tona`).
    #[must_use]
    pub fn topic(&self) -> &'static str {
        let file = self
            .path
            .rsplit_once(PATH_SEPARATOR)
            .map_or(self.path, |(_, file)| file);
        file.strip_suffix(UNIT_EXTENSION).unwrap_or(file)
    }
}

/// Every standard-library unit, sorted by library path (the evaluation order).
#[must_use]
pub const fn units() -> &'static [StdlibUnit] {
    STDLIB_UNITS
}

/// A parsed standard-library unit.
#[derive(Debug, Clone)]
pub struct ParsedUnit {
    /// The source unit.
    pub unit: StdlibUnit,
    /// Its parsed program (empty when lexing failed).
    pub program: Program,
    /// Lex / parse errors, prefixed with the unit path. Empty for a healthy library.
    pub errors: Vec<Diagnostic>,
}

/// Parses every unit once per process and caches the result (`std` and `no_std`): the library is
/// evaluated before every compile, so re-lexing it on each keystroke would be wasted work.
#[must_use]
pub fn parsed_units() -> &'static [ParsedUnit] {
    static PARSED: spin::Once<Vec<ParsedUnit>> = spin::Once::new();
    PARSED.call_once(parse_all_units)
}

fn parse_all_units() -> Vec<ParsedUnit> {
    units().iter().map(|unit| parse_unit(*unit)).collect()
}

fn parse_unit(unit: StdlibUnit) -> ParsedUnit {
    let tokens = match Lexer::new(unit.source).tokenize() {
        Ok(tokens) => tokens,
        Err(err_msg) => {
            return ParsedUnit {
                unit,
                program: Program { body: Vec::new() },
                errors: alloc::vec![Diagnostic::new(
                    format!(
                        "internal error: failed to lex stdlib/{}: {err_msg}",
                        unit.path
                    ),
                    1,
                    1,
                    SEVERITY_ERROR,
                )],
            };
        }
    };
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    let errors = parser
        .diagnostics
        .iter()
        .filter(|diag| diag.severity == SEVERITY_ERROR)
        .map(|diag| {
            Diagnostic::new(
                format!(
                    "internal error in stdlib/{}:{}: {}",
                    unit.path, diag.line, diag.message
                ),
                diag.line,
                diag.column,
                SEVERITY_ERROR,
            )
        })
        .collect();
    ParsedUnit {
        unit,
        program,
        errors,
    }
}

#[cfg(test)]
mod tests;
