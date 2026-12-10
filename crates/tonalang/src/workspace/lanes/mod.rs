//! Lane-workspace operations (`SPEC.md` §17, §19; `M13.2`).
//!
//! Every operation is a pure function over a [`LaneWorkspace`] that returns a formatted,
//! formatter-idempotent (`tona_fmt(x) == x`), compiling workspace or a typed
//! [`LaneWorkspaceError`].

extern crate alloc;

use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use crate::{
    lexer::Lexer,
    types::{CompileResult, constants::SEVERITY_ERROR},
    workspace::{
        TonaWorkspace,
        composition::{self, TrackRole},
        manifest::DEFAULT_MASTER_SOURCE,
        ownership::{
            ItemKind, LaneWorkspaceError, OwnershipMap, SourceItem, block_layout,
            build_ownership_map, is_lane_ident_token, referenced_candidates, segment_items,
            split_code_comment,
        },
    },
};

mod cache;
pub(crate) mod delete_cleanup;
pub mod mutations;
pub use mutations::*;

/// Directory prefix for lane files.
const TRACKS_DIR_PREFIX: &str = "tracks/";
/// Standard 4-space indentation inside `{ }` blocks.
const BLOCK_INDENT: &str = "    ";

/// Canonical workspace-relative path for a lane file (`tracks/<track>.tona`).
#[must_use]
pub fn lane_file_path(track: &str) -> String {
    format!("{TRACKS_DIR_PREFIX}{track}.tona")
}

/// One lane file (`tracks/<track>.tona`) in a [`LaneWorkspace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneFile {
    /// Track binding name (`kick`, `bass`, `lead`, ...).
    pub track: String,
    /// Relative path (`tracks/<track>.tona`).
    pub path: String,
    /// Canonical `Tona` source of this lane file.
    pub source: String,
}

/// Multi-file lane workspace: `main.tona` plus ordered `tracks/<track>.tona` lane files.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LaneWorkspace {
    /// Source of `main.tona`.
    pub main_source: String,
    /// Ordered lane files (matching `use` order in `main.tona`).
    pub lanes: Vec<LaneFile>,
}

impl LaneWorkspace {
    /// Finds a lane file by track name.
    #[must_use]
    pub fn lane(&self, track: &str) -> Option<&LaneFile> {
        self.lanes.iter().find(|lane| lane.track == track)
    }

    /// Converts this [`LaneWorkspace`] into a [`TonaWorkspace`].
    #[must_use]
    pub fn to_tona_workspace(&self) -> TonaWorkspace {
        let mut track_files = BTreeMap::new();
        for lane in &self.lanes {
            track_files.insert(lane.path.clone(), lane.source.clone());
        }
        TonaWorkspace::from_bare_sources(self.main_source.clone(), track_files)
    }

    /// Extracts a [`LaneWorkspace`] from a [`TonaWorkspace`].
    #[must_use]
    pub fn from_tona_workspace(ws: &TonaWorkspace) -> Self {
        let lanes = ws
            .manifest
            .tracks
            .iter()
            .filter_map(|entry| {
                let source = ws.track_sources.get(&entry.id)?.clone();
                Some(LaneFile {
                    track: entry.id.clone(),
                    path: entry.source_file.clone(),
                    source,
                })
            })
            .collect();
        Self {
            main_source: ws.master_source.clone(),
            lanes,
        }
    }

    /// Compiles the full multi-file workspace.
    #[must_use]
    pub fn compile(&self) -> CompileResult {
        self.to_tona_workspace().compile_full_workspace()
    }

    /// Builds the ownership map across `main.tona` and all lane files.
    ///
    /// # Errors
    ///
    /// Returns [`LaneWorkspaceError::Lex`] if any file fails to tokenize.
    pub fn ownership_map(&self) -> Result<OwnershipMap, LaneWorkspaceError> {
        let mut files: Vec<(&str, &str)> = vec![(DEFAULT_MASTER_SOURCE, self.main_source.as_str())];
        for lane in &self.lanes {
            files.push((lane.path.as_str(), lane.source.as_str()));
        }
        build_ownership_map(&files)
    }
}

/// Returns the workspace-relative path of the file that owns `track` (`tracks/<track>.tona` or `main.tona`).
#[must_use]
pub fn owning_file_for_track(ws: &LaneWorkspace, track: &str) -> Option<String> {
    if let Some(lane) = ws.lane(track) {
        return Some(lane.path.clone());
    }
    for item in segment_items(&ws.main_source).items {
        match item.kind {
            ItemKind::Track { name, .. } | ItemKind::Binding { name } if name == track => {
                return Some(DEFAULT_MASTER_SOURCE.to_string());
            }
            _ => {}
        }
    }
    None
}

/// Parsed representation of a `{ }` block (`mix`, `song`, or section) for splitting and joining.
#[derive(Debug, Clone)]
pub(super) struct BlockText {
    pub(super) header: String,
    pub(super) header_comment: Option<String>,
    pub(super) rows: Vec<String>,
}

impl BlockText {
    pub(super) fn render(&self, empty_inline: bool) -> String {
        if self.rows.is_empty() && empty_inline && self.header_comment.is_none() {
            return format!("{} {{ }}", self.header);
        }
        let mut out = format!("{} {{", self.header);
        if let Some(comment) = &self.header_comment {
            out.push(' ');
            out.push_str(comment);
        }
        out.push('\n');
        for row in &self.rows {
            out.push_str(row);
            if !row.ends_with('\n') {
                out.push('\n');
            }
        }
        out.push('}');
        out
    }
}

fn reindent_row(raw: &str) -> String {
    let lines: Vec<&str> = raw.lines().collect();
    let base_indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
        .map(|l| l.len() - l.trim_start().len())
        .fold(raw.len(), usize::min);
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed_end = line.trim_end();
        let trimmed = trimmed_end.trim();
        if trimmed.is_empty() {
            continue;
        }
        let stripped = if trimmed.starts_with("//") || trimmed_end.len() < base_indent {
            trimmed
        } else {
            &trimmed_end[base_indent..]
        };
        out.push_str(BLOCK_INDENT);
        out.push_str(stripped);
    }
    out
}

pub(super) fn parse_block_text(source: &str, item: &SourceItem) -> BlockText {
    if let Some(layout) = block_layout(source, item) {
        let header_line = &source[layout.header.start..layout.header.text_end];
        let (code, comment) = split_code_comment(header_line);
        let header = code.trim_end_matches('{').trim().to_string();
        let rows = layout
            .rows
            .iter()
            .map(|row| reindent_row(&source[row.comment_start..row.end]))
            .collect();
        return BlockText {
            header,
            header_comment: comment.map(str::to_string),
            rows,
        };
    }
    let raw = source[item.start..item.end].trim();
    if let Some(open) = raw.find('{')
        && let Some(close) = raw.rfind('}')
        && open < close
    {
        let header = raw[..open].trim().to_string();
        let inner = raw[open + 1..close].trim();
        let rows = if inner.is_empty() {
            Vec::new()
        } else {
            vec![format!("{BLOCK_INDENT}{inner}")]
        };
        return BlockText {
            header,
            header_comment: None,
            rows,
        };
    }
    BlockText {
        header: raw.to_string(),
        header_comment: None,
        rows: Vec::new(),
    }
}

pub(super) fn section_header_without_length(section_name: &str) -> String {
    let clean = composition::clean_section_name(section_name);
    format!("#{clean}")
}

fn first_ident_of(text: &str, path: &str) -> Result<Option<String>, LaneWorkspaceError> {
    if let Some(ident) = cache::fast_leading_row_ident(text) {
        return Ok(Some(String::from(ident)));
    }
    let tokens = Lexer::new(text)
        .tokenize()
        .map_err(|message| LaneWorkspaceError::Lex {
            path: path.to_string(),
            message,
        })?;
    Ok(tokens
        .into_iter()
        .find(|t| is_lane_ident_token(&t.token_type))
        .map(|t| t.value.to_string()))
}

fn row_lane_owner(
    row_code: &str,
    lane_names: &[String],
    main_node_names: &[String],
    is_song_or_mix: bool,
    path: &str,
) -> Result<Option<String>, LaneWorkspaceError> {
    let Some(first) = first_ident_of(row_code, path)? else {
        return Ok(None);
    };
    if is_song_or_mix && matches!(first.as_str(), "marker" | "loop" | "bpm" | "meter") {
        return Ok(None);
    }
    if !is_song_or_mix
        && !main_node_names.is_empty()
        && (row_code.contains('>') || row_code.contains("->"))
    {
        let main_refs = referenced_candidates(row_code, main_node_names).map_err(|message| {
            LaneWorkspaceError::Lex {
                path: path.to_string(),
                message,
            }
        })?;
        if !main_refs.is_empty() {
            return Ok(None);
        }
    }
    if lane_names.iter().any(|lane| lane == &first) {
        return Ok(Some(first));
    }
    if !is_song_or_mix && !row_code.contains("->") {
        let refs = referenced_candidates(row_code, lane_names).map_err(|message| {
            LaneWorkspaceError::Lex {
                path: path.to_string(),
                message,
            }
        })?;
        if let [single] = refs.as_slice() {
            return Ok(Some(single.clone()));
        }
    }
    Ok(None)
}

#[derive(Clone, Default)]
pub(super) struct LaneAccumulator {
    declarations: Vec<String>,
    statements: Vec<String>,
    mix_rows: Vec<String>,
    sections: Vec<(String, Vec<String>)>,
    song_rows: Vec<String>,
}

impl LaneAccumulator {
    fn push_section_row(&mut self, section_name: &str, row: String) {
        let clean = composition::clean_section_name(section_name);
        if let Some((_, rows)) = self.sections.iter_mut().find(|(name, _)| name == &clean) {
            rows.push(row);
        } else {
            self.sections.push((clean, vec![row]));
        }
    }

    fn push_block_row(&mut self, kind: &ItemKind, section_name: Option<&str>, row: String) {
        match section_name {
            Some(sec) => self.push_section_row(sec, row),
            None if matches!(kind, ItemKind::Mix) => self.mix_rows.push(row),
            None => self.song_rows.push(row),
        }
    }

    pub(super) fn replace_single_mix_row(&mut self, row: String) {
        self.mix_rows.clear();
        self.mix_rows.push(row);
    }

    fn render(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.declarations.is_empty() {
            parts.push(self.declarations.join("\n"));
        }
        if !self.statements.is_empty() {
            parts.push(self.statements.join("\n"));
        }
        if !self.mix_rows.is_empty() {
            parts.push(
                (BlockText {
                    header: String::from("mix"),
                    header_comment: None,
                    rows: self.mix_rows.clone(),
                })
                .render(false),
            );
        }
        for (sec_name, rows) in &self.sections {
            if !rows.is_empty() {
                parts.push(
                    (BlockText {
                        header: section_header_without_length(sec_name),
                        header_comment: None,
                        rows: rows.clone(),
                    })
                    .render(false),
                );
            }
        }
        if !self.song_rows.is_empty() {
            parts.push(
                (BlockText {
                    header: String::from("song"),
                    header_comment: None,
                    rows: self.song_rows.clone(),
                })
                .render(false),
            );
        }
        parts.join("\n\n")
    }
}

#[must_use]
fn is_blocking_headless_lane_error(d: &crate::types::Diagnostic) -> bool {
    d.severity == SEVERITY_ERROR
        && !matches!(
            d.code,
            Some(
                crate::types::DiagnosticCode::ModelNotInstalled
                    | crate::types::DiagnosticCode::MissingSampleFile
                    | crate::types::DiagnosticCode::HostCapabilityUnavailable
            )
        )
        && d.help.as_deref() != Some("ModelNotInstalled")
        && !d.message.starts_with("ModelNotInstalled:")
}

pub(super) fn finalize_workspace(ws: LaneWorkspace) -> Result<LaneWorkspace, LaneWorkspaceError> {
    finalize_workspace_inner(ws, true)
}

fn finalize_workspace_inner(
    mut ws: LaneWorkspace,
    verify_compile: bool,
) -> Result<LaneWorkspace, LaneWorkspaceError> {
    ws.main_source = cache::format_canonical_cached_opts(
        &ws.main_source,
        DEFAULT_MASTER_SOURCE,
        verify_compile,
    )?;
    for lane in &mut ws.lanes {
        lane.source =
            cache::format_canonical_cached_opts(&lane.source, &lane.path, verify_compile)?;
    }
    if verify_compile {
        let joined = crate::workspace::join_lane_files(&ws);
        let compiled = crate::lens::compile_cached_arc(&joined);
        let errors: Vec<String> = compiled
            .diagnostics
            .iter()
            .filter(|d| is_blocking_headless_lane_error(d))
            .map(|d| d.message.to_string())
            .collect();
        if !errors.is_empty() {
            return Err(LaneWorkspaceError::WorkspaceDoesNotCompile { messages: errors });
        }
    }
    Ok(ws)
}

const MAX_SECTION_ORDER_CACHE_ENTRIES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SectionRowSlot {
    Main,
    Lane(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MixRowSlot {
    Main,
    Lane(String),
}

struct CachedExplodedRowOrders {
    main_source: String,
    lanes: Vec<LaneFile>,
    decl_slots: Vec<MixRowSlot>,
    stmt_slots: Vec<MixRowSlot>,
    mix_slots: Vec<MixRowSlot>,
    sections: Vec<(String, Vec<SectionRowSlot>)>,
}

static SECTION_ORDER_CACHE: std::sync::Mutex<
    alloc::collections::VecDeque<CachedExplodedRowOrders>,
> = std::sync::Mutex::new(alloc::collections::VecDeque::new());

#[must_use]
fn strip_lane_use_lines(source: &str) -> String {
    source
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            !trimmed.is_empty() && !trimmed.starts_with("use \"tracks/")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn record_exploded_row_orders(
    ws: &LaneWorkspace,
    decl_slots: Vec<MixRowSlot>,
    stmt_slots: Vec<MixRowSlot>,
    mix_slots: Vec<MixRowSlot>,
    sections: Vec<(String, Vec<SectionRowSlot>)>,
) {
    if decl_slots.is_empty() && stmt_slots.is_empty() && mix_slots.is_empty() && sections.is_empty()
    {
        return;
    }
    let new_entry = CachedExplodedRowOrders {
        main_source: ws.main_source.clone(),
        lanes: ws.lanes.clone(),
        decl_slots,
        stmt_slots,
        mix_slots,
        sections,
    };
    let mut cache = match SECTION_ORDER_CACHE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    cache.retain(|entry| !(entry.main_source == ws.main_source && entry.lanes == ws.lanes));
    if cache.len() >= MAX_SECTION_ORDER_CACHE_ENTRIES {
        cache.pop_front();
    }
    cache.push_back(new_entry);
    drop(cache);
}

#[must_use]
fn lookup_cached_row_slots(
    ws: &LaneWorkspace,
    extract: impl Fn(&CachedExplodedRowOrders) -> &[MixRowSlot],
) -> Option<Vec<MixRowSlot>> {
    let cache = match SECTION_ORDER_CACHE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let exact = cache
        .iter()
        .rev()
        .find(|e| e.main_source == ws.main_source && e.lanes == ws.lanes);
    let found = if let Some(entry) = exact {
        let slots = extract(entry);
        (!slots.is_empty()).then(|| slots.to_vec())
    } else {
        let stripped_ws = strip_lane_use_lines(&ws.main_source);
        cache
            .iter()
            .rev()
            .find(|e| {
                !extract(e).is_empty()
                    && ws.lanes.len() >= e.lanes.len()
                    && ws
                        .lanes
                        .iter()
                        .take(e.lanes.len())
                        .map(|l| &l.track)
                        .eq(e.lanes.iter().map(|l| &l.track))
                    && strip_lane_use_lines(&e.main_source) == stripped_ws
            })
            .map(|entry| extract(entry).to_vec())
    };
    drop(cache);
    found
}

#[must_use]
pub(super) fn lookup_exploded_decl_orders(ws: &LaneWorkspace) -> Option<Vec<MixRowSlot>> {
    lookup_cached_row_slots(ws, |entry| &entry.decl_slots)
}

#[must_use]
pub(super) fn lookup_exploded_stmt_orders(ws: &LaneWorkspace) -> Option<Vec<MixRowSlot>> {
    lookup_cached_row_slots(ws, |entry| &entry.stmt_slots)
}

#[must_use]
pub(super) fn lookup_exploded_mix_orders(ws: &LaneWorkspace) -> Option<Vec<MixRowSlot>> {
    lookup_cached_row_slots(ws, |entry| &entry.mix_slots)
}

#[must_use]
pub(super) fn lookup_exploded_section_orders(
    ws: &LaneWorkspace,
    clean_section: &str,
) -> Option<Vec<SectionRowSlot>> {
    let cache = match SECTION_ORDER_CACHE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let found = cache
        .iter()
        .rev()
        .find(|e| e.main_source == ws.main_source && e.lanes == ws.lanes)
        .and_then(|entry| {
            entry
                .sections
                .iter()
                .find(|(name, _)| name == clean_section)
                .map(|(_, slots)| slots.clone())
        });
    drop(cache);
    found
}

fn split_block_rows_to_lanes(
    source: &str,
    item: &SourceItem,
    lane_names: &[String],
    main_node_names: &[String],
    section_name: Option<&str>,
    accumulators: &mut BTreeMap<String, LaneAccumulator>,
    mut section_slots_out: Option<&mut Vec<SectionRowSlot>>,
) -> Result<Option<String>, LaneWorkspaceError> {
    let mut block = parse_block_text(source, item);
    let is_song_or_mix = section_name.is_none();
    let mut kept_rows = Vec::new();
    if let Some(layout) = block_layout(source, item) {
        for r in &layout.rows {
            let code_only = &source[r.start..r.end];
            let row_owner = row_lane_owner(
                code_only,
                lane_names,
                main_node_names,
                is_song_or_mix,
                DEFAULT_MASTER_SOURCE,
            )?;
            let mut kept_comments = Vec::new();
            if r.comment_start < r.start {
                for comment_line in source[r.comment_start..r.start].lines() {
                    let trimmed = comment_line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let comment_owner = trimmed
                        .strip_prefix("//")
                        .and_then(|b| match first_ident_of(b, DEFAULT_MASTER_SOURCE) {
                            Ok(ident) => ident,
                            Err(err) => {
                                tracing::trace!(error = %err, "Comment line does not start with lane identifier");
                                None
                            }
                        })
                        .filter(|id| lane_names.iter().any(|l| l == id));
                    if let Some(c_owner) = comment_owner
                        && Some(&c_owner) != row_owner.as_ref()
                        && let Some(acc) = accumulators.get_mut(&c_owner)
                    {
                        acc.push_block_row(
                            &item.kind,
                            section_name,
                            format!("{BLOCK_INDENT}{trimmed}"),
                        );
                    } else {
                        kept_comments.push(format!("{BLOCK_INDENT}{trimmed}"));
                    }
                }
            }
            let mut formatted_row = reindent_row(code_only);
            if !kept_comments.is_empty() {
                formatted_row = format!("{}\n{formatted_row}", kept_comments.join("\n"));
            }
            if let Some(owner) = row_owner
                && let Some(acc) = accumulators.get_mut(&owner)
            {
                if let Some(slots) = section_slots_out.as_deref_mut() {
                    slots.push(SectionRowSlot::Lane(owner.clone()));
                }
                acc.push_block_row(&item.kind, section_name, formatted_row);
            } else {
                if let Some(slots) = section_slots_out.as_deref_mut() {
                    slots.push(SectionRowSlot::Main);
                }
                kept_rows.push(formatted_row);
            }
        }
    } else {
        for r in &block.rows {
            if let Some(owner) = row_lane_owner(
                r.trim(),
                lane_names,
                main_node_names,
                is_song_or_mix,
                DEFAULT_MASTER_SOURCE,
            )? && let Some(acc) = accumulators.get_mut(&owner)
            {
                if let Some(slots) = section_slots_out.as_deref_mut() {
                    slots.push(SectionRowSlot::Lane(owner.clone()));
                }
                acc.push_block_row(&item.kind, section_name, r.clone());
            } else {
                if let Some(slots) = section_slots_out.as_deref_mut() {
                    slots.push(SectionRowSlot::Main);
                }
                kept_rows.push(r.clone());
            }
        }
    }
    block.rows = kept_rows;
    let comment_prefix = &source[item.comment_start..item.start];
    if section_name.is_none() && block.rows.is_empty() {
        let trimmed_comment = comment_prefix.trim();
        if trimmed_comment.is_empty() {
            return Ok(None);
        }
        return Ok(Some(trimmed_comment.to_string()));
    }
    Ok(Some(format!(
        "{comment_prefix}{}",
        block.render(section_name.is_some())
    )))
}

#[must_use]
fn is_harmony_header_stmt(text: &str) -> bool {
    let code_line = text
        .lines()
        .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
        .map_or("", str::trim);
    (code_line.starts_with("harmony ") || code_line.starts_with("harmony["))
        && !code_line.contains('=')
}

#[must_use]
fn is_audio_processor_binding(text: &str) -> bool {
    let code_line = text
        .lines()
        .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
        .map_or("", str::trim);
    let Some((lhs_raw, rhs_raw)) = code_line.split_once('=') else {
        return false;
    };
    let lhs = lhs_raw.trim();
    if lhs.is_empty()
        || lhs.starts_with("fn ")
        || lhs.starts_with("preset ")
        || lhs.starts_with("macro ")
        || !lhs.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return false;
    }
    let rhs_trimmed = rhs_raw.trim();
    let callee = rhs_trimmed
        .split(|c: char| c.is_whitespace() || c == '(' || c == '.' || c == '{')
        .next()
        .unwrap_or("");
    let is_ctor_call = callee
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase())
        && callee
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && rhs_trimmed[callee.len()..].trim_start().starts_with('(');
    if !is_ctor_call {
        return false;
    }
    let canon = crate::audio_engine_bridge::resolve_canonical_module(callee);
    crate::audio_engine_bridge::is_known_audio_module(&canon)
        && !crate::audio_engine_bridge::is_control_or_utility_module(&canon)
}

#[must_use]
fn is_track_pipe_chain_stmt(text: &str) -> bool {
    let code_line = text
        .lines()
        .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
        .map_or("", str::trim);
    let (code_only, _) = split_code_comment(code_line);
    let trimmed = code_only.trim();
    trimmed.contains(" > ") && !trimmed.contains('=')
}

#[must_use]
pub(super) fn item_inline_group_id(kind: &ItemKind, text: &str) -> Option<u8> {
    match kind {
        ItemKind::Use { .. } => Some(1),
        ItemKind::Setting => Some(2),
        ItemKind::Statement if is_harmony_header_stmt(text) => Some(2),
        ItemKind::Binding { .. } if is_audio_processor_binding(text) => Some(4),
        ItemKind::Binding { .. } => Some(3),
        ItemKind::Track { .. } => Some(4),
        ItemKind::Statement if is_track_pipe_chain_stmt(text) => Some(4),
        ItemKind::Statement => Some(5),
        ItemKind::Section { .. } => Some(6),
        ItemKind::Comment | ItemKind::Mix | ItemKind::Song | ItemKind::Live => None,
    }
}

#[must_use]
pub(super) fn render_grouped_pieces(pieces: &[(ItemKind, bool, String)]) -> String {
    let mut out = String::new();
    for (idx, (kind, had_blank_before, text)) in pieces.iter().enumerate() {
        if idx > 0 {
            let prev_grp = item_inline_group_id(&pieces[idx - 1].0, &pieces[idx - 1].2);
            let cur_grp = item_inline_group_id(kind, text);
            if prev_grp.is_some() && prev_grp == cur_grp && !*had_blank_before {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
        out.push_str(text);
    }
    out
}

fn check_explode_source_errors(main_source: &str) -> Result<(), LaneWorkspaceError> {
    let initial = crate::lens::compile_cached_arc(main_source);
    let init_errors: Vec<String> = initial
        .diagnostics
        .iter()
        .filter(|d| is_blocking_headless_lane_error(d))
        .map(|d| d.message.to_string())
        .collect();
    if init_errors.is_empty() {
        Ok(())
    } else {
        Err(LaneWorkspaceError::SourceHasErrors {
            path: DEFAULT_MASTER_SOURCE.to_string(),
            messages: init_errors,
        })
    }
}

fn insert_lane_use_block(lane_order: &[String], main_pieces: &mut Vec<(ItemKind, bool, String)>) {
    let use_block: String = lane_order
        .iter()
        .map(|track| format!("use \"{}\"", lane_file_path(track)))
        .collect::<Vec<_>>()
        .join("\n");
    let insert_idx = main_pieces
        .iter()
        .rposition(|(kind, _, _)| matches!(kind, ItemKind::Comment | ItemKind::Use { .. }))
        .map_or(0, |idx| idx + 1);
    main_pieces.insert(
        insert_idx,
        (
            ItemKind::Use {
                path: String::new(),
            },
            false,
            use_block,
        ),
    );
}

#[must_use]
fn collect_lane_accumulators(
    items: &[SourceItem],
) -> (Vec<String>, BTreeMap<String, LaneAccumulator>) {
    let mut lane_order = Vec::new();
    let mut accumulators = BTreeMap::new();
    for item in items {
        if let ItemKind::Track {
            name,
            role: TrackRole::Instrument,
        } = &item.kind
            && !lane_order.contains(name)
        {
            lane_order.push(name.clone());
            accumulators.insert(name.clone(), LaneAccumulator::default());
        }
    }
    (lane_order, accumulators)
}

#[must_use]
fn collect_non_lane_main_bindings(items: &[SourceItem], lane_order: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        let cand_opt = match &item.kind {
            ItemKind::Track {
                name,
                role: TrackRole::Bus,
            }
            | ItemKind::Binding { name } => Some(name),
            _ => None,
        };
        if let Some(name) = cand_opt
            && !lane_order.contains(name)
            && !out.contains(name)
        {
            out.push(name.clone());
        }
    }
    out
}

type ExplodedOrders = (
    Vec<MixRowSlot>,
    Vec<MixRowSlot>,
    Vec<MixRowSlot>,
    Vec<(String, Vec<SectionRowSlot>)>,
);

fn partition_exploded_items(
    main_source: &str,
    segmented: &crate::workspace::ownership::SegmentedSource,
    lane_order: &[String],
    main_node_names: &[String],
    accumulators: &mut BTreeMap<String, LaneAccumulator>,
    main_pieces: &mut Vec<(ItemKind, bool, String)>,
) -> Result<ExplodedOrders, LaneWorkspaceError> {
    let mut decl_slots: Vec<MixRowSlot> = Vec::new();
    let mut stmt_slots: Vec<MixRowSlot> = Vec::new();
    let mut mix_slots: Vec<MixRowSlot> = Vec::new();
    let mut section_orders: Vec<(String, Vec<SectionRowSlot>)> = Vec::new();
    let mut prev_end = segmented.header_end;
    let mut pending_blank = false;
    for item in &segmented.items {
        let had_blank = pending_blank || (prev_end > 0 && prev_end < item.comment_start);
        prev_end = item.end;
        let raw_with_comments = main_source[item.comment_start..item.end].trim_end();
        let code_only = &main_source[item.start..item.end];
        match &item.kind {
            ItemKind::Track {
                name,
                role: TrackRole::Instrument,
            } => {
                if let Some(acc) = accumulators.get_mut(name) {
                    acc.declarations.push(raw_with_comments.to_string());
                    decl_slots.push(MixRowSlot::Lane(name.clone()));
                }
                pending_blank = had_blank;
            }
            ItemKind::Mix | ItemKind::Song | ItemKind::Section { .. } => {
                let sec_name = match &item.kind {
                    ItemKind::Section { name, .. } => Some(name.as_str()),
                    _ => None,
                };
                let is_mix = matches!(item.kind, ItemKind::Mix);
                let mut slots = Vec::new();
                if let Some(rendered) = split_block_rows_to_lanes(
                    main_source,
                    item,
                    lane_order,
                    main_node_names,
                    sec_name,
                    accumulators,
                    (sec_name.is_some() || is_mix).then_some(&mut slots),
                )? {
                    main_pieces.push((item.kind.clone(), had_blank, rendered));
                    pending_blank = false;
                } else {
                    pending_blank = had_blank;
                }
                if let Some(sec) = sec_name {
                    section_orders.push((composition::clean_section_name(sec), slots));
                } else if is_mix {
                    mix_slots.extend(slots.into_iter().map(|s| match s {
                        SectionRowSlot::Main => MixRowSlot::Main,
                        SectionRowSlot::Lane(owner) => MixRowSlot::Lane(owner),
                    }));
                }
            }
            ItemKind::Statement => {
                if let Some(owner) = row_lane_owner(
                    code_only,
                    lane_order,
                    main_node_names,
                    false,
                    DEFAULT_MASTER_SOURCE,
                )? && let Some(acc) = accumulators.get_mut(&owner)
                {
                    acc.statements.push(raw_with_comments.to_string());
                    stmt_slots.push(MixRowSlot::Lane(owner));
                    pending_blank = had_blank;
                } else {
                    match item_inline_group_id(&item.kind, raw_with_comments) {
                        Some(4) => decl_slots.push(MixRowSlot::Main),
                        Some(5) => stmt_slots.push(MixRowSlot::Main),
                        _ => {}
                    }
                    main_pieces.push((item.kind.clone(), had_blank, raw_with_comments.to_string()));
                    pending_blank = false;
                }
            }
            _ => {
                match item_inline_group_id(&item.kind, raw_with_comments) {
                    Some(4) => decl_slots.push(MixRowSlot::Main),
                    Some(5) => stmt_slots.push(MixRowSlot::Main),
                    _ => {}
                }
                main_pieces.push((item.kind.clone(), had_blank, raw_with_comments.to_string()));
                pending_blank = false;
            }
        }
    }
    Ok((decl_slots, stmt_slots, mix_slots, section_orders))
}

/// Splits a single-file `main.tona` into `main.tona` + one `tracks/<track>.tona` lane file per
/// instrument track (`SPEC.md` §17, `M13.2`).
///
/// # Errors
///
/// Returns [`LaneWorkspaceError`] if `main_source` has compile errors or cannot be tokenized.
pub fn explode_into_lane_files(main_source: &str) -> Result<LaneWorkspace, LaneWorkspaceError> {
    explode_into_lane_files_inner(main_source, true)
}

/// Fast-path variant of [`explode_into_lane_files`] for live DAW `workspace_files` sync (`M40.8`).
///
/// Validates `main_source` via `compile_cached_arc` and guarantees canonical, idempotently
/// formatted `main.tona` + `tracks/<track>.tona` files via `format_canonical_cached`, skipping only
/// the redundant second full-workspace compile after syntactic lane partitioning.
pub(crate) fn explode_into_lane_files_for_sync(
    main_source: &str,
) -> Result<LaneWorkspace, LaneWorkspaceError> {
    explode_into_lane_files_inner(main_source, false)
}

fn explode_into_lane_files_inner(
    main_source: &str,
    verify_rejoined_compile: bool,
) -> Result<LaneWorkspace, LaneWorkspaceError> {
    if let Some(cached) =
        cache::lookup_exploded_workspace_cache(main_source, verify_rejoined_compile)
    {
        return Ok(cached);
    }
    check_explode_source_errors(main_source)?;
    if !verify_rejoined_compile
        && let Some(incr_ws) = cache::try_incremental_bpm_exploded_workspace(main_source)
            .or_else(|| cache::try_incremental_mix_exploded_workspace(main_source))
            .or_else(|| cache::try_incremental_song_exploded_workspace(main_source))
    {
        cache::store_exploded_workspace_cache(main_source, &incr_ws, false);
        return Ok(incr_ws);
    }
    if !verify_rejoined_compile
        && let Some(tail_start) =
            crate::lens::incremental::find_clean_tail_block_byte_start(main_source)
        && tail_start > 0
    {
        let prefix_slice = &main_source[..tail_start];
        let tail_slice = &main_source[tail_start..];
        if let Some(hit) = cache::lookup_prefix_lane_state(prefix_slice) {
            let mut accumulators = hit.accumulators;
            let mut main_pieces = hit.main_pieces;
            let tail_seg = segment_items(tail_slice);
            partition_exploded_items(
                tail_slice,
                &tail_seg,
                &hit.lane_order,
                &hit.main_node_names,
                &mut accumulators,
                &mut main_pieces,
            )?;
            insert_lane_use_block(&hit.lane_order, &mut main_pieces);
            let new_main = render_grouped_pieces(&main_pieces);
            let lanes = hit
                .lane_order
                .into_iter()
                .filter_map(|track| {
                    let acc = accumulators.remove(&track)?;
                    Some(LaneFile {
                        path: lane_file_path(&track),
                        source: acc.render(),
                        track,
                    })
                })
                .collect();
            let ws = finalize_workspace_inner(
                LaneWorkspace {
                    main_source: new_main,
                    lanes,
                },
                false,
            )?;
            cache::store_exploded_workspace_cache(main_source, &ws, false);
            return Ok(ws);
        }
        let p_seg = segment_items(prefix_slice);
        let (lane_order, mut accumulators) = collect_lane_accumulators(&p_seg.items);
        if !lane_order.is_empty() {
            let main_node_names = collect_non_lane_main_bindings(&p_seg.items, &lane_order);
            let mut main_pieces: Vec<(ItemKind, bool, String)> = Vec::new();
            if p_seg.header_end > 0 {
                let header = prefix_slice[..p_seg.header_end].trim_end().to_string();
                if !header.is_empty() {
                    main_pieces.push((ItemKind::Comment, false, header));
                }
            }
            partition_exploded_items(
                prefix_slice,
                &p_seg,
                &lane_order,
                &main_node_names,
                &mut accumulators,
                &mut main_pieces,
            )?;
            cache::store_prefix_lane_state(cache::CachedPrefixLaneState {
                prefix_source: String::from(prefix_slice),
                lane_order: lane_order.clone(),
                main_node_names: main_node_names.clone(),
                accumulators: accumulators.clone(),
                main_pieces: main_pieces.clone(),
            });
            let tail_seg = segment_items(tail_slice);
            partition_exploded_items(
                tail_slice,
                &tail_seg,
                &lane_order,
                &main_node_names,
                &mut accumulators,
                &mut main_pieces,
            )?;
            insert_lane_use_block(&lane_order, &mut main_pieces);
            let new_main = render_grouped_pieces(&main_pieces);
            let lanes = lane_order
                .into_iter()
                .filter_map(|track| {
                    let acc = accumulators.remove(&track)?;
                    Some(LaneFile {
                        path: lane_file_path(&track),
                        source: acc.render(),
                        track,
                    })
                })
                .collect();
            let ws = finalize_workspace_inner(
                LaneWorkspace {
                    main_source: new_main,
                    lanes,
                },
                false,
            )?;
            cache::store_exploded_workspace_cache(main_source, &ws, false);
            return Ok(ws);
        }
    }
    let segmented = segment_items(main_source);
    let (lane_order, mut accumulators) = collect_lane_accumulators(&segmented.items);
    if lane_order.is_empty() {
        let ws = finalize_workspace_inner(
            LaneWorkspace {
                main_source: main_source.to_string(),
                lanes: Vec::new(),
            },
            verify_rejoined_compile,
        )?;
        cache::store_exploded_workspace_cache(main_source, &ws, verify_rejoined_compile);
        return Ok(ws);
    }
    let main_node_names = collect_non_lane_main_bindings(&segmented.items, &lane_order);
    let mut main_pieces: Vec<(ItemKind, bool, String)> = Vec::new();
    if segmented.header_end > 0 {
        let header = main_source[..segmented.header_end].trim_end().to_string();
        if !header.is_empty() {
            main_pieces.push((ItemKind::Comment, false, header));
        }
    }
    let (decl_slots, stmt_slots, mix_slots, section_orders) = partition_exploded_items(
        main_source,
        &segmented,
        &lane_order,
        &main_node_names,
        &mut accumulators,
        &mut main_pieces,
    )?;

    insert_lane_use_block(&lane_order, &mut main_pieces);
    let new_main = render_grouped_pieces(&main_pieces);
    let lanes = lane_order
        .into_iter()
        .filter_map(|track| {
            let acc = accumulators.remove(&track)?;
            Some(LaneFile {
                path: lane_file_path(&track),
                source: acc.render(),
                track,
            })
        })
        .collect();
    let ws = finalize_workspace_inner(
        LaneWorkspace {
            main_source: new_main,
            lanes,
        },
        verify_rejoined_compile,
    )?;
    record_exploded_row_orders(&ws, decl_slots, stmt_slots, mix_slots, section_orders);
    cache::store_exploded_workspace_cache(main_source, &ws, verify_rejoined_compile);
    Ok(ws)
}
