//! Lane-workspace ownership (`SPEC.md` §17, §19).
//!
//! Every track, device, section part, song row, lane point and mix row has one owning
//! `(file, byte span)`, and `song` / `mix` rows may only appear in the file that owns them.

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

use crate::{
    ast::{MixBlock, SongBlock, SongRow, SongTimePos},
    lexer::Lexer,
    parser::Parser,
    types::{
        Diagnostic, DiagnosticCode, Program, SourceLocation, Statement, constants::SEVERITY_ERROR,
    },
    workspace::{
        composition::{self, TrackRole},
        manifest::DEFAULT_MASTER_SOURCE,
    },
};

/// Line comment marker.
const LINE_COMMENT: &str = "//";
/// `song` lane targets that are song structure (tempo and meter), owned by `main.tona`.
const STRUCTURE_LANE_TARGETS: [&str; 2] = ["bpm", "meter"];

/// Error of a lane-workspace operation (`workspace::lanes`, `SPEC.md` §17, §19).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaneWorkspaceError {
    /// A file could not be tokenized.
    Lex { path: String, message: String },
    /// The source has compile errors, so its ownership cannot be determined losslessly.
    SourceHasErrors { path: String, messages: Vec<String> },
    /// The name is not a valid `lower_snake_case` track name.
    InvalidTrackName(String),
    /// A binding or lane with this name already exists.
    TrackExists(String),
    /// No lane with this name exists.
    UnknownTrack(String),
    /// The constructor is not a registered audio module.
    UnknownModule(String),
    /// The constructor text is not a single `Module(...)` call.
    InvalidConstructor(String),
    /// A lane order is not a permutation of the current lanes.
    InvalidLaneOrder,
    /// A produced file is not stable under `tona_fmt`.
    NotCanonical { path: String },
    /// The edited workspace does not compile without errors.
    WorkspaceDoesNotCompile { messages: Vec<String> },
}

impl fmt::Display for LaneWorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lex { path, message } => write!(f, "{path}: cannot tokenize: {message}"),
            Self::SourceHasErrors { path, messages } => {
                write!(f, "{path} has errors: {}", messages.join("; "))
            }
            Self::InvalidTrackName(name) => write!(f, "invalid track name '{name}'"),
            Self::TrackExists(name) => write!(f, "'{name}' is already declared"),
            Self::UnknownTrack(name) => write!(f, "no lane named '{name}'"),
            Self::UnknownModule(callee) => write!(f, "'{callee}' is not a registered module"),
            Self::InvalidConstructor(text) => write!(f, "'{text}' is not a constructor call"),
            Self::InvalidLaneOrder => f.write_str("lane order is not a permutation of the lanes"),
            Self::NotCanonical { path } => write!(f, "{path} is not stable under tona_fmt"),
            Self::WorkspaceDoesNotCompile { messages } => {
                write!(f, "workspace does not compile: {}", messages.join("; "))
            }
        }
    }
}

impl core::error::Error for LaneWorkspaceError {}

/// One source line: `start..text_end` is its text, `end` is past its newline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LineSpan {
    pub start: usize,
    pub text_end: usize,
    pub end: usize,
}

/// Kind of a top-level item, from parsing the item on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ItemKind {
    Setting,
    Use { path: String },
    Track { name: String, role: TrackRole },
    Binding { name: String },
    Section { name: String, has_length: bool },
    Mix,
    Song,
    Live,
    Statement,
    Comment,
}

/// One top-level statement or block with its leading comments (`SPEC.md` §2, §18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceItem {
    /// Start of the first attached comment line (equals `start` without comments).
    pub comment_start: usize,
    /// Start of the first code line.
    pub start: usize,
    /// Past the newline of the last line.
    pub end: usize,
    pub kind: ItemKind,
}

/// A file split into its header comment and top-level items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SegmentedSource {
    /// End of the leading header comment lines.
    pub header_end: usize,
    pub items: Vec<SourceItem>,
}

/// One row (statement) inside a multi-line `{ }` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RowSpan {
    pub comment_start: usize,
    pub start: usize,
    pub end: usize,
}

/// Header line, rows and closing line of a multi-line block item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockLayout {
    pub header: LineSpan,
    pub rows: Vec<RowSpan>,
    pub close: LineSpan,
}

mod scanner;

use self::scanner::is_unescaped_quote;
pub(crate) use self::scanner::{
    NameReference, block_layout, is_lane_ident_token, is_track_ident_token, line_col,
    referenced_candidates, segment_items, split_code_comment,
};

/// A song position as an ownership key: 1-based bar and beat plus an optional offset text
/// (`17 + 2.beats` -> `{ bar: 17, beat: 1, offset: Some("2.beats") }`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SongPosition {
    pub bar: u32,
    pub beat: u32,
    pub offset: Option<String>,
}

impl SongPosition {
    /// Position at beat 1 of `bar`.
    #[must_use]
    pub const fn at_bar(bar: u32) -> Self {
        Self {
            bar,
            beat: 1,
            offset: None,
        }
    }

    /// Key for a parsed `song` position.
    #[must_use]
    pub fn from_time_pos(pos: &SongTimePos) -> Self {
        Self {
            bar: pos.bar,
            beat: pos.beat.unwrap_or(1),
            offset: pos
                .offset
                .as_ref()
                .map(|offset| format!("{}{}", offset.value, offset.unit.trim_start_matches('.'))),
        }
    }
}

/// An element of the workspace with exactly one owning file span (`SPEC.md` §19 identity).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OwnedElement {
    Track { track: String },
    Device { track: String, slot: usize },
    SectionPart { track: String, section: String },
    SectionRow { section: String, pos: SongPosition },
    SongRow { track: String, start: SongPosition },
    LanePoint { target: String, pos: SongPosition },
    MixRow { channel: String },
    Section { section: String },
    Marker { pos: SongPosition },
    Loop,
}

/// Byte span of an element inside one workspace file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSpan {
    pub path: String,
    pub start_byte: usize,
    pub end_byte: usize,
    pub line: usize,
    pub col: usize,
}

/// One element and the span of the file that owns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnershipEntry {
    pub element: OwnedElement,
    pub span: FileSpan,
}

/// Ownership map of a workspace: element -> owning `(file, span)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnershipMap {
    pub entries: Vec<OwnershipEntry>,
}

impl OwnershipMap {
    /// Span of the file that owns `element`.
    #[must_use]
    pub fn span_of(&self, element: &OwnedElement) -> Option<&FileSpan> {
        self.entries
            .iter()
            .find(|entry| entry.element == *element)
            .map(|entry| &entry.span)
    }

    /// Path of the file that declares `track`.
    #[must_use]
    pub fn owning_file_of_track(&self, track: &str) -> Option<&str> {
        self.span_of(&OwnedElement::Track {
            track: track.to_string(),
        })
        .map(|span| span.path.as_str())
    }

    fn push(&mut self, element: OwnedElement, path: &str, source: &str, range: (usize, usize)) {
        let (start_byte, end_byte) = range;
        let (line, col) = line_col(source, start_byte);
        self.entries.push(OwnershipEntry {
            element,
            span: FileSpan {
                path: path.to_string(),
                start_byte,
                end_byte,
                line,
                col,
            },
        });
    }
}

/// End of `start..end` without trailing whitespace and newlines.
fn trimmed_end(source: &str, start: usize, end: usize) -> usize {
    start + source[start..end].trim_end().len()
}

/// Byte ranges of the `.device(...)` calls of a track declaration, relative to `text`.
fn device_ranges(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let Some(assign) = text.find('=') else {
        return Vec::new();
    };
    let mut ranges = Vec::new();
    let mut depth = 0isize;
    let mut in_str = false;
    let mut idx = assign + 1;
    let mut device_start: Option<usize> = None;
    while let Some(&byte) = bytes.get(idx) {
        match byte {
            b'"' if is_unescaped_quote(bytes, idx) => in_str = !in_str,
            _ if in_str => {}
            b'/' if bytes.get(idx + 1) == Some(&b'/') => {
                while bytes.get(idx).is_some_and(|&c| c != b'\n') {
                    idx += 1;
                }
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0
                    && byte == b')'
                    && let Some(start) = device_start.take()
                {
                    ranges.push((start, idx + 1));
                }
            }
            b'.' if depth == 0 => {
                let is_method = bytes
                    .get(idx + 1)
                    .is_some_and(|next| next.is_ascii_alphabetic() || *next == b'_');
                if is_method {
                    device_start = Some(idx);
                }
            }
            _ => {}
        }
        idx += 1;
    }
    ranges
}

fn section_key(name: &str) -> String {
    composition::clean_section_name(name)
}

/// Owned elements of one file's items (tracks, devices, sections, section parts).
fn push_item_entries(
    map: &mut OwnershipMap,
    path: &str,
    source: &str,
    tracks: &[String],
) -> Result<(), LaneWorkspaceError> {
    let lex_error = |message: String| LaneWorkspaceError::Lex {
        path: path.to_string(),
        message,
    };
    for item in segment_items(source).items {
        match &item.kind {
            ItemKind::Track { name, .. } => {
                let end = trimmed_end(source, item.start, item.end);
                map.push(
                    OwnedElement::Track {
                        track: name.clone(),
                    },
                    path,
                    source,
                    (item.start, end),
                );
                for (slot, (start, stop)) in device_ranges(&source[item.start..end])
                    .into_iter()
                    .enumerate()
                {
                    let element = OwnedElement::Device {
                        track: name.clone(),
                        slot,
                    };
                    map.push(
                        element,
                        path,
                        source,
                        (item.start + start, item.start + stop),
                    );
                }
            }
            ItemKind::Section { name, has_length } => {
                let section = section_key(name);
                if *has_length {
                    let end = trimmed_end(source, item.start, item.end);
                    map.push(
                        OwnedElement::Section {
                            section: section.clone(),
                        },
                        path,
                        source,
                        (item.start, end),
                    );
                }
                let parts = section_part_ranges(source, &item, tracks).map_err(lex_error)?;
                for (track, range) in parts {
                    let element = OwnedElement::SectionPart {
                        track,
                        section: section.clone(),
                    };
                    map.push(element, path, source, range);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

type TrackSectionRange = (String, (usize, usize));

/// One merged byte range per track that owns rows of a section block.
fn section_part_ranges(
    source: &str,
    item: &SourceItem,
    tracks: &[String],
) -> Result<Vec<TrackSectionRange>, String> {
    let mut parts: Vec<TrackSectionRange> = Vec::new();
    let Some(layout) = block_layout(source, item) else {
        return Ok(parts);
    };
    for row in layout.rows {
        let refs = referenced_candidates(&source[row.start..row.end], tracks)?;
        let [track] = refs.as_slice() else {
            continue;
        };
        let end = trimmed_end(source, row.start, row.end);
        match parts.iter_mut().find(|(owner, _)| owner == track) {
            Some((_, range)) => range.1 = end,
            None => parts.push((track.clone(), (row.start, end))),
        }
    }
    Ok(parts)
}

fn push_song_entries(map: &mut OwnershipMap, path: &str, source: &str, song: &SongBlock) {
    let mut running_bar = 1u32;
    for row in &song.rows {
        let Some(range) = row.span() else {
            continue;
        };
        match row {
            SongRow::Track(r) => {
                let start = SongPosition::from_time_pos(&r.pos);
                map.push(
                    OwnedElement::SongRow {
                        track: r.track.clone(),
                        start,
                    },
                    path,
                    source,
                    range,
                );
            }
            SongRow::Rest(r) => {
                let start = SongPosition::from_time_pos(&r.pos);
                map.push(
                    OwnedElement::SongRow {
                        track: r.track.clone(),
                        start,
                    },
                    path,
                    source,
                    range,
                );
            }
            SongRow::Automation(lane) => {
                for point in &lane.points {
                    let Some(point_range) = point.span else {
                        continue;
                    };
                    let pos = SongPosition::from_time_pos(&point.pos);
                    let element = OwnedElement::LanePoint {
                        target: lane.target.clone(),
                        pos,
                    };
                    map.push(element, path, source, point_range);
                }
            }
            SongRow::Marker(m) => {
                map.push(
                    OwnedElement::Marker {
                        pos: SongPosition::from_time_pos(&m.pos),
                    },
                    path,
                    source,
                    range,
                );
            }
            SongRow::Loop(_) => map.push(OwnedElement::Loop, path, source, range),
            SongRow::Section(s) => {
                let pos = s.pos.as_ref().map_or_else(
                    || SongPosition::at_bar(running_bar),
                    SongPosition::from_time_pos,
                );
                let step_bars = s
                    .dur
                    .as_ref()
                    .map_or(4u32, |d| (d.to_bars(4.0).round().max(1.0)) as u32)
                    .saturating_mul(s.repeats.max(1));
                running_bar = pos.bar.saturating_add(step_bars);
                map.push(
                    OwnedElement::SectionRow {
                        section: section_key(&s.section_name),
                        pos,
                    },
                    path,
                    source,
                    range,
                );
            }
        }
    }
}

fn push_mix_entries(map: &mut OwnershipMap, path: &str, source: &str, mix: &MixBlock) {
    for row in &mix.rows {
        if let Some(range) = row.span {
            map.push(
                OwnedElement::MixRow {
                    channel: row.target.clone(),
                },
                path,
                source,
                range,
            );
        }
    }
}

fn parse_file(path: &str, source: &str) -> Result<Program, LaneWorkspaceError> {
    let tokens = Lexer::new(source)
        .tokenize()
        .map_err(|message| LaneWorkspaceError::Lex {
            path: path.to_string(),
            message,
        })?;
    Ok(Parser::new(tokens).parse())
}

/// Builds the ownership map of a workspace from `(path, source)` pairs.
///
/// # Errors
///
/// Returns [`LaneWorkspaceError::Lex`] when a file does not tokenize.
pub fn build_ownership_map(files: &[(&str, &str)]) -> Result<OwnershipMap, LaneWorkspaceError> {
    let tracks: Vec<String> = files
        .iter()
        .flat_map(|(_, source)| segment_items(source).items)
        .filter_map(|item| match item.kind {
            ItemKind::Track { name, .. } => Some(name),
            _ => None,
        })
        .collect();
    let mut map = OwnershipMap::default();
    for &(path, source) in files {
        push_item_entries(&mut map, path, source, &tracks)?;
        for stmt in parse_file(path, source)?.body {
            match stmt {
                Statement::Song(song) => push_song_entries(&mut map, path, source, &song),
                Statement::Mix(mix) => push_mix_entries(&mut map, path, source, &mix),
                _ => {}
            }
        }
    }
    Ok(map)
}

/// Whether a file is the workspace entry file or a track file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileRole {
    Main,
    Track,
}

/// The `song` / `mix` blocks and top-level names of one parsed workspace file.
#[derive(Debug, Clone)]
pub(crate) struct FileBlocks<'a> {
    pub path: &'a str,
    pub role: FileRole,
    pub declared: Vec<String>,
    pub songs: Vec<&'a SongBlock>,
    pub mixes: Vec<&'a MixBlock>,
}

impl<'a> FileBlocks<'a> {
    /// Collects the blocks and declared names of `program`.
    #[must_use]
    pub(crate) fn from_program(path: &'a str, role: FileRole, program: &'a Program) -> Self {
        let mut blocks = Self {
            path,
            role,
            declared: Vec::new(),
            songs: Vec::new(),
            mixes: Vec::new(),
        };
        for stmt in &program.body {
            match stmt {
                Statement::Song(song) => blocks.songs.push(song),
                Statement::Mix(mix) => blocks.mixes.push(mix),
                other => blocks.declared.extend(declared_name(other)),
            }
        }
        blocks
    }
}

fn declared_name(stmt: &Statement) -> Option<String> {
    if let Some(name) = composition::top_level_binding_name(stmt) {
        return Some(name.to_ascii_lowercase());
    }
    match stmt {
        Statement::FunctionDef { name, .. }
        | Statement::PresetDef { name, .. }
        | Statement::SynthDef { name, .. }
        | Statement::LegacyMacroDef { name, .. } => Some(name.to_ascii_lowercase()),
        Statement::MacroDef(def) => Some(def.name.to_ascii_lowercase()),
        _ => None,
    }
}

/// A diagnostic together with the workspace file it points into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiagnostic {
    pub path: String,
    pub diagnostic: Diagnostic,
}

fn file_diagnostic(
    path: &str,
    loc: &SourceLocation,
    code: DiagnosticCode,
    detail: &str,
) -> FileDiagnostic {
    FileDiagnostic {
        path: path.to_string(),
        diagnostic: Diagnostic::new(
            format!("{path}:{}:{}: {detail}", loc.line, loc.column),
            loc.line,
            loc.column,
            SEVERITY_ERROR,
        )
        .with_code(code),
    }
}

fn is_structure_lane(target: &str) -> bool {
    let root = target.split('.').next().unwrap_or(target);
    STRUCTURE_LANE_TARGETS
        .iter()
        .any(|structure| root.eq_ignore_ascii_case(structure))
}

/// Checks one song row against the ownership rules; returns a diagnostic on violation.
fn check_song_row(
    file: &FileBlocks<'_>,
    row: &SongRow,
    owners: &HashMap<String, &str>,
) -> Option<FileDiagnostic> {
    let target = match row {
        SongRow::Section(_) | SongRow::Marker(_) | SongRow::Loop(_) => None,
        SongRow::Automation(lane) if is_structure_lane(&lane.target) => None,
        SongRow::Automation(lane) => Some(lane.target.as_str()),
        SongRow::Track(r) => Some(r.track.as_str()),
        SongRow::Rest(r) => Some(r.track.as_str()),
    };
    let Some(target) = target else {
        return (file.role != FileRole::Main).then(|| {
            let detail = format!("section rows, markers, `loop` and tempo lanes belong in the `song` block of '{DEFAULT_MASTER_SOURCE}'");
            file_diagnostic(file.path, &row.loc(), DiagnosticCode::SongStructureOutsideMain, &detail)
        });
    };
    let track = target.split('.').next().unwrap_or(target);
    let owner = owners.get(&track.to_ascii_lowercase())?;
    (*owner != file.path).then(|| {
        let detail =
            format!("song row for '{track}' belongs in '{owner}', the file that declares it");
        file_diagnostic(
            file.path,
            &row.loc(),
            DiagnosticCode::SongRowOutsideOwningFile,
            &detail,
        )
    })
}

/// Validates `song` / `mix` ownership across all workspace files (`SPEC.md` §13, §17):
/// track rows and lanes live in the file declaring their track, section rows / markers / `loop` /
/// tempo lanes live in `main.tona`, and every mix channel has one row.
#[must_use]
pub(crate) fn validate_block_ownership(files: &[FileBlocks<'_>]) -> Vec<FileDiagnostic> {
    let mut owners: HashMap<String, &str> = HashMap::new();
    for file in files {
        for name in &file.declared {
            owners.entry(name.clone()).or_insert(file.path);
        }
    }
    let mut diagnostics = Vec::new();
    let mut mix_rows: HashMap<String, &str> = HashMap::new();
    for file in files {
        for song in &file.songs {
            diagnostics.extend(
                song.rows
                    .iter()
                    .filter_map(|row| check_song_row(file, row, &owners)),
            );
        }
        for row in file.mixes.iter().flat_map(|mix| mix.rows.iter()) {
            let channel = row.target.to_ascii_lowercase();
            if let Some(first_path) = mix_rows.get(&channel) {
                let detail = format!(
                    "channel '{}' already has a mix row in '{first_path}'",
                    row.target
                );
                diagnostics.push(file_diagnostic(
                    file.path,
                    &row.loc,
                    DiagnosticCode::DuplicateMixRow,
                    &detail,
                ));
            } else {
                mix_rows.insert(channel, file.path);
            }
        }
    }
    diagnostics
}
