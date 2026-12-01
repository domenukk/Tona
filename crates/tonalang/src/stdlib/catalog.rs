//! Browsable catalog of the standard library: every documented preset, kit and pattern macro
//! with its library area, topic, one-line summary and symbol aliases.
//!
//! The catalog is derived from the parsed units — nothing is listed by hand. Documentation comes
//! from `///` lines directly above a definition, exactly like Rust doc comments.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::{ParsedUnit, StdlibGroup, parsed_units};
use crate::types::{Expression, MacroBody, PresetBody, Statement};

/// Prefix of a documentation line in a library unit.
const DOC_COMMENT_PREFIX: &str = "///";
/// Symbol-tag sigil used by `alias #canonical = #other` directives.
const SYMBOL_SIGIL: char = '#';

/// What a catalog entry instantiates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StdlibEntryKind {
    /// A playable instrument preset: `strings = Strings(attack: 300ms)`.
    Instrument,
    /// An FX-only chain fragment applied to a voice: `lead.telephone()`.
    FxChain,
    /// A block macro that declares a bundle of voices and buses: `kit #club_drum_kit`.
    Kit,
    /// A pattern or value macro expanded at the use site: `snare [fill_snare]`.
    Pattern,
}

impl StdlibEntryKind {
    /// Completion-item kind shown in editors for this entry.
    #[must_use]
    pub const fn completion_kind(self) -> &'static str {
        match self {
            Self::Instrument => "preset",
            Self::FxChain => "fx_preset",
            Self::Kit => "kit",
            Self::Pattern => "macro",
        }
    }
}

/// One documented standard-library definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StdlibEntry {
    /// Name as written in scripts (`Strings`, `telephone`, `club_drum_kit`).
    pub name: String,
    /// What the entry instantiates.
    pub kind: StdlibEntryKind,
    /// Library area the entry lives in.
    pub group: StdlibGroup,
    /// Topic inside the area (`strings`, `pads`, `tone_shapers`).
    pub topic: String,
    /// The `///` documentation above the definition, joined into one paragraph.
    pub summary: String,
    /// Symbol aliases declared with `alias #name = #other`, without the `#` sigil.
    pub aliases: Vec<String>,
}

/// Every documented definition of the standard library, in library order.
#[must_use]
pub fn catalog() -> Vec<StdlibEntry> {
    parsed_units().iter().flat_map(unit_entries).collect()
}

fn unit_entries(parsed: &ParsedUnit) -> Vec<StdlibEntry> {
    let source_lines: Vec<&str> = parsed.unit.source.lines().collect();
    let mut entries: Vec<StdlibEntry> = parsed
        .program
        .body
        .iter()
        .filter_map(|stmt| {
            let (name, kind, line) = definition_of(stmt, parsed.unit.group)?;
            Some(StdlibEntry {
                name: name.to_string(),
                kind,
                group: parsed.unit.group,
                topic: parsed.unit.topic().to_string(),
                summary: doc_comment_above(&source_lines, line),
                aliases: Vec::new(),
            })
        })
        .collect();
    for stmt in &parsed.program.body {
        if let Statement::AliasDirective {
            canonical, aliases, ..
        } = stmt
        {
            attach_aliases(&mut entries, canonical, aliases);
        }
    }
    entries
}

/// Name, kind and 1-based source line of a catalogued top-level definition.
fn definition_of(stmt: &Statement, group: StdlibGroup) -> Option<(&str, StdlibEntryKind, usize)> {
    match stmt {
        Statement::PresetDef {
            name, body, loc, ..
        } => {
            let kind = match body {
                PresetBody::Instrument(_) => StdlibEntryKind::Instrument,
                PresetBody::Fragment(_) => StdlibEntryKind::FxChain,
            };
            Some((name.as_str(), kind, loc.line))
        }
        Statement::LegacyMacroDef { name, body, loc } => {
            let kind = match body {
                MacroBody::Block(_) => StdlibEntryKind::Kit,
                MacroBody::Transform(_) => StdlibEntryKind::Pattern,
            };
            Some((name.as_str(), kind, loc.line))
        }
        Statement::MacroDef(macro_def) => Some((
            macro_def.name.as_str(),
            StdlibEntryKind::Pattern,
            macro_def.loc.line,
        )),
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            loc,
            ..
        } if group == StdlibGroup::Patterns => {
            Some((name.as_str(), StdlibEntryKind::Pattern, loc.line))
        }
        Statement::Declaration { name, loc, .. } if group == StdlibGroup::Patterns => {
            Some((name.as_str(), StdlibEntryKind::Pattern, loc.line))
        }
        _ => None,
    }
}

/// Joins the contiguous `///` lines immediately above 1-based `line` into one paragraph.
fn doc_comment_above(source_lines: &[&str], line: usize) -> String {
    let definition_index = line.saturating_sub(1).min(source_lines.len());
    let mut doc_lines: Vec<&str> = source_lines[..definition_index]
        .iter()
        .rev()
        .map(|raw| raw.trim())
        .take_while(|trimmed| trimmed.starts_with(DOC_COMMENT_PREFIX))
        .map(|trimmed| trimmed.trim_start_matches(DOC_COMMENT_PREFIX).trim())
        .collect();
    doc_lines.reverse();
    doc_lines.join(" ")
}

fn attach_aliases(entries: &mut [StdlibEntry], canonical: &str, aliases: &[String]) {
    let canonical_name = canonical.trim_start_matches(SYMBOL_SIGIL);
    if let Some(entry) = entries
        .iter_mut()
        .find(|entry| entry.name.eq_ignore_ascii_case(canonical_name))
    {
        entry.aliases.extend(
            aliases
                .iter()
                .map(|alias| alias.trim_start_matches(SYMBOL_SIGIL).to_string()),
        );
    }
}
