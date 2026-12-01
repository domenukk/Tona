//! Multi-file workspace composition: section, `song` and `mix` merging and binding validation
//! (`SPEC.md` §13, §17).
//!
//! Lane files (`tracks/<track>.tona` declaring `<track>`) are flattened into the assembled program
//! exactly where `tona_fmt` would place their statements in the joined single file, so a lane
//! workspace plays the same as its single-file equivalent. Other track files keep their legacy
//! module scope (`{track_id}__{node}`).

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    ast::{MixBlock, SongBlock},
    lexer::{
        Lexer,
        constants::{SECTION_KEYWORDS, SECTION_NAME_KEYWORDS},
    },
    parser::Parser,
    types::{
        Diagnostic, DiagnosticCode, Expression, Program, SourceLocation, Statement,
        constants::SEVERITY_ERROR,
    },
    workspace::{derive_track_id_from_path, manifest::DEFAULT_MASTER_SOURCE},
};

/// Named section-header arguments that carry the section length (`#x(dur: 8.bars)`).
const SECTION_LENGTH_KEYS: [&str; 3] = ["dur", "bars", "duration"];
/// Legacy file-import keywords stripped from `main.tona` before parsing.
const FILE_IMPORT_PREFIXES: [&str; 2] = ["import ", "use "];
/// Callees that make a track without being registered generator modules.
const EXTRA_TRACK_CALLEES: [&str; 11] = [
    "audio",
    "instrument",
    "looper",
    "arp",
    "arpeggio",
    "voice",
    "tts",
    "ferris_voice",
    "vocal",
    "videoout",
    "video_out",
];

/// Represents an occurrence of a section block in a workspace file.
#[derive(Debug, Clone)]
pub(crate) struct SectionOccurrence {
    pub section_name: String,
    pub source_file: String,
    pub length_expr: Option<Expression>,
    pub length_beats: Option<f64>,
    pub body: Vec<Statement>,
    pub loc: SourceLocation,
    pub named_args: Option<HashMap<String, Expression>>,
}

/// A declared track binding discovered in a workspace file.
#[derive(Debug, Clone)]
pub(crate) struct TrackBindingDecl {
    pub track_name: String,
    pub source_file: String,
    pub loc: SourceLocation,
}

/// One parsed track file of a workspace.
#[derive(Debug, Clone)]
pub(crate) struct ParsedTrackFile {
    /// Manifest track id (`bass` for `tracks/bass.tona`).
    pub track_id: String,
    /// Workspace-relative path of the file.
    pub source_file: String,
    /// Parsed file AST.
    pub program: Program,
}

/// Role of a top-level track binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackRole {
    /// Instrument, audio or video track: a timeline lane.
    Instrument,
    /// Group bus or return (`Bus(...)`): stays in `main.tona`.
    Bus,
}

/// Name and length presence of a section header statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionHeaderInfo {
    pub name: String,
    pub has_length: bool,
}

/// Canonical file group of a statement (`SPEC.md` §2), used to splice lane statements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum AssemblyGroup {
    Settings,
    Imports,
    Values,
    Tracks,
    Routing,
    Mix,
    Sections,
    Song,
    Live,
}

/// Returns true if `stmt` is an arrangement section block (`#intro`, `section #drop`, etc.).
#[must_use]
pub(crate) fn is_section_statement(stmt: &Statement) -> bool {
    if let Statement::ExpressionStatement {
        expression: Expression::FunctionCall { callee, .. },
        ..
    } = stmt
    {
        callee.eq_ignore_ascii_case("section")
            || SECTION_KEYWORDS.contains(&callee.as_str())
            || SECTION_NAME_KEYWORDS.contains(&callee.as_str())
    } else {
        false
    }
}

/// Normalizes a section name by stripping leading '#' or ':' and converting to a clean string.
#[must_use]
pub(crate) fn clean_section_name(raw: &str) -> String {
    raw.trim_start_matches('#')
        .trim_start_matches(':')
        .to_string()
}

fn calc_beats(num: f64, unit: Option<&str>, beats_per_bar: f64, bpm: f64) -> f64 {
    match unit {
        Some("bar" | "bars" | "m" | "measures") => num * beats_per_bar,
        Some("s" | "sec" | "secs") => num * (bpm / 60.0),
        Some("ms") => (num / 1000.0) * (bpm / 60.0),
        _ => num,
    }
}

/// Evaluates a duration expression into beats.
#[must_use]
pub(crate) fn eval_duration_beats(expr: &Expression, beats_per_bar: f64, bpm: f64) -> Option<f64> {
    match expr {
        Expression::NumberLiteral { value, unit, .. } => {
            Some(calc_beats(*value, unit.as_deref(), beats_per_bar, bpm))
        }
        Expression::MemberAccess {
            object, property, ..
        } => {
            if let Expression::NumberLiteral { value, .. } = object.as_ref() {
                Some(calc_beats(
                    *value,
                    Some(property.as_str()),
                    beats_per_bar,
                    bpm,
                ))
            } else {
                None
            }
        }
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => {
            let l = eval_duration_beats(left, beats_per_bar, bpm)?;
            let r = eval_duration_beats(right, beats_per_bar, bpm)?;
            match operator.as_str() {
                "+" => Some(l + r),
                "-" => Some(l - r),
                "*" => Some(l * r),
                "/" if r != 0.0 => Some(l / r),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Extracts the section name from callee and arguments.
fn extract_section_name(callee: &str, args: &[Expression]) -> Option<String> {
    if callee.eq_ignore_ascii_case("section") || SECTION_KEYWORDS.contains(&callee) {
        args.first().and_then(|first| match first {
            Expression::StringLiteral { value, .. } => Some(clean_section_name(value)),
            Expression::SymbolTag { tag, .. } => Some(clean_section_name(tag)),
            Expression::Identifier { name, .. } => Some(clean_section_name(name)),
            _ => None,
        })
    } else if SECTION_NAME_KEYWORDS.contains(&callee) {
        Some(clean_section_name(callee))
    } else {
        None
    }
}

/// Returns the length expression of a section header (`8.bars` or `dur: 8.bars`), if any.
fn section_length_expr<'a>(
    args: &'a [Expression],
    named_args: Option<&'a HashMap<String, Expression>>,
) -> Option<&'a Expression> {
    if let Some(named) = named_args
        && let Some(dur_expr) = SECTION_LENGTH_KEYS.iter().find_map(|key| named.get(*key))
    {
        return Some(dur_expr);
    }
    let second_is_length = args
        .get(1)
        .is_some_and(|arg| !matches!(arg, Expression::Block { .. }));
    if args.len() >= 3 || second_is_length {
        args.get(1)
    } else {
        None
    }
}

/// Returns the name and length presence of a section header statement.
#[must_use]
pub(crate) fn section_header_info(stmt: &Statement) -> Option<SectionHeaderInfo> {
    let Statement::ExpressionStatement {
        expression:
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                ..
            },
        ..
    } = stmt
    else {
        return None;
    };
    let name = extract_section_name(callee, args)?;
    Some(SectionHeaderInfo {
        name,
        has_length: section_length_expr(args, named_args.as_ref()).is_some(),
    })
}

/// Parses a section statement into a `SectionOccurrence`.
pub(crate) fn parse_section_occurrence(
    stmt: &Statement,
    source_file: &str,
    beats_per_bar: f64,
    bpm: f64,
) -> Option<SectionOccurrence> {
    let Statement::ExpressionStatement {
        expression:
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                loc,
            },
        ..
    } = stmt
    else {
        return None;
    };
    let name = extract_section_name(callee, args)?;
    let length_expr = section_length_expr(args, named_args.as_ref()).cloned();
    let length_beats = length_expr
        .as_ref()
        .and_then(|expr| eval_duration_beats(expr, beats_per_bar, bpm));
    let body = if let Some(Expression::Block { statements, .. }) = args.last() {
        statements.clone()
    } else {
        Vec::new()
    };
    Some(SectionOccurrence {
        section_name: name,
        source_file: source_file.to_string(),
        length_expr,
        length_beats,
        body,
        loc: loc.clone(),
        named_args: named_args.clone(),
    })
}

/// Emits `DuplicateSectionLength` whenever more than one file in a workspace specifies an explicit
/// length on the same `#section` (`SPEC.md` §12, §17.1).
fn conflicting_length_diagnostics(sec_name: &str, occs: &[&SectionOccurrence]) -> Vec<Diagnostic> {
    let mut explicit = occs
        .iter()
        .filter_map(|o| o.length_beats.map(|beats| (beats, &o.source_file, &o.loc)));
    let Some((first_beats, first_file, _)) = explicit.next() else {
        return Vec::new();
    };
    explicit
        .map(|(beats, file, loc)| {
            Diagnostic::new(
                format!(
                    "Duplicate or conflicting lengths for section '#{sec_name}' declared across files '{first_file}' and '{file}' ({first_beats} beats and {beats} beats)"
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
            )
            .with_code(DiagnosticCode::DuplicateSectionLength)
        })
        .collect()
}

/// Builds one merged `section(name, [length], { bodies... })` statement.
fn merged_section_statement(sec_name: &str, occs: &[&SectionOccurrence]) -> Option<Statement> {
    let first_occ = occs.first()?;
    let mut call_args = Vec::new();
    call_args.push(Expression::StringLiteral {
        value: sec_name.to_string(),
        loc: first_occ.loc.clone(),
    });
    if let Some(l_expr) = occs.iter().find_map(|o| o.length_expr.clone()) {
        call_args.push(l_expr);
    }
    call_args.push(Expression::Block {
        statements: occs.iter().flat_map(|o| o.body.iter().cloned()).collect(),
        loc: first_occ.loc.clone(),
    });
    Some(Statement::ExpressionStatement {
        expression: Expression::FunctionCall {
            callee: "section".to_string(),
            args: call_args,
            named_args: occs.iter().find_map(|o| o.named_args.clone()),
            loc: first_occ.loc.clone(),
        },
        loc: first_occ.loc.clone(),
    })
}

/// Validates section lengths across occurrences and merges bodies into unified statements.
pub(crate) fn validate_and_merge_sections(
    occurrences: &[SectionOccurrence],
) -> (Vec<Statement>, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();
    let mut grouped: HashMap<String, Vec<&SectionOccurrence>> = HashMap::new();
    let mut order = Vec::new();

    for occ in occurrences {
        if !grouped.contains_key(&occ.section_name) {
            order.push(occ.section_name.clone());
        }
        grouped
            .entry(occ.section_name.clone())
            .or_default()
            .push(occ);
    }

    let mut merged_statements = Vec::new();
    for sec_name in order {
        let Some(occs) = grouped.get(&sec_name) else {
            continue;
        };
        diagnostics.extend(conflicting_length_diagnostics(&sec_name, occs));
        merged_statements.extend(merged_section_statement(&sec_name, occs));
    }

    (merged_statements, diagnostics)
}

/// Returns true if `callee` represents an instrument/track generator or bus.
fn is_instrument_callee(callee: &str) -> bool {
    crate::evaluator::routing_graph::is_generator_module(callee)
        || crate::audio_engine_bridge::is_bus_constructor(callee)
        || EXTRA_TRACK_CALLEES.contains(&callee.trim().to_ascii_lowercase().as_str())
}

#[must_use]
fn is_pascal_case_preset_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.any(|c| c.is_ascii_lowercase())
}

fn track_role_of_callee(callee: &str) -> Option<TrackRole> {
    if crate::audio_engine_bridge::is_bus_constructor(callee) {
        Some(TrackRole::Bus)
    } else if is_instrument_callee(callee)
        || (!crate::audio_engine_bridge::is_known_audio_module(callee)
            && is_pascal_case_preset_name(callee))
    {
        Some(TrackRole::Instrument)
    } else {
        None
    }
}

/// Returns the track role of a binding's right-hand side (`Saw(...).lpf(...)`, `WarmPad { ... }`, `Bus()`),
/// consulting `known_roles` for presets or earlier tracks declared in the same file.
#[must_use]
pub(crate) fn track_role_of_with_roles(
    expr: &Expression,
    known_roles: &HashMap<String, TrackRole>,
) -> Option<TrackRole> {
    match expr {
        Expression::FunctionCall { callee, .. } => known_roles
            .get(callee)
            .copied()
            .or_else(|| track_role_of_callee(callee)),
        Expression::ParamLock { target, .. } => track_role_of_with_roles(target, known_roles),
        Expression::MethodCall { object, .. } => track_role_of_with_roles(object, known_roles),
        Expression::BinaryExpression { operator, left, .. }
            if matches!(operator.as_str(), ">" | ">>") =>
        {
            track_role_of_with_roles(left, known_roles)
        }
        Expression::Identifier { name, .. } => known_roles
            .get(name.as_str())
            .copied()
            .or_else(|| track_role_of_callee(name)),
        _ => None,
    }
}

/// Returns the track role of a binding's right-hand side (`Saw(...).lpf(...)`, `Bus(a, b)`).
#[must_use]
pub(crate) fn track_role_of(expr: &Expression) -> Option<TrackRole> {
    let empty = HashMap::new();
    track_role_of_with_roles(expr, &empty)
}

/// Returns the bound name of a top-level `name = ...` / `let name ...` statement.
#[must_use]
pub(crate) fn top_level_binding_name(stmt: &Statement) -> Option<&str> {
    match stmt {
        Statement::Declaration { name, .. } => Some(name.as_str()),
        Statement::Assignment {
            target: Expression::Identifier { name, .. },
            ..
        } => Some(name.as_str()),
        _ => None,
    }
}

/// Returns true for a lane file: `tracks/<track>.tona` that declares `<track>` (`SPEC.md` §17).
#[must_use]
pub(crate) fn is_lane_file(source_file: &str, program: &Program) -> bool {
    let lane_name = derive_track_id_from_path(source_file);
    program.body.iter().any(|stmt| {
        top_level_binding_name(stmt).is_some_and(|name| name.eq_ignore_ascii_case(&lane_name))
    })
}

/// Returns true if an assignment or declaration is a track binding.
fn is_track_decl(name: &str, rhs: Option<&Expression>, source_file: &str) -> bool {
    let lower_name = name.to_ascii_lowercase();
    let stem = derive_track_id_from_path(source_file).to_ascii_lowercase();
    if lower_name == stem && !stem.is_empty() {
        return true;
    }
    rhs.is_some_and(|expr| track_role_of(expr).is_some())
}

fn binding_decl(name: &str, source_file: &str, loc: &SourceLocation) -> TrackBindingDecl {
    TrackBindingDecl {
        track_name: name.to_string(),
        source_file: source_file.to_string(),
        loc: loc.clone(),
    }
}

/// Collects declared track bindings from a file's AST.
pub(crate) fn collect_file_track_bindings(
    source_file: &str,
    program: &Program,
) -> Vec<TrackBindingDecl> {
    let mut bindings = Vec::new();
    for stmt in &program.body {
        match stmt {
            Statement::Declaration {
                name, init, loc, ..
            } if is_track_decl(name, init.as_ref(), source_file) => {
                bindings.push(binding_decl(name, source_file, loc));
            }
            Statement::Assignment {
                target: Expression::Identifier { name, .. },
                value,
                loc,
            } if is_track_decl(name, Some(value), source_file) => {
                bindings.push(binding_decl(name, source_file, loc));
            }
            Statement::ExpressionStatement {
                expression:
                    Expression::BinaryExpression {
                        operator,
                        left,
                        right,
                        loc,
                    },
                ..
            } if operator == "=" => {
                if let Expression::Identifier { name, .. } = left.as_ref()
                    && is_track_decl(name, Some(right), source_file)
                {
                    bindings.push(binding_decl(name, source_file, loc));
                }
            }
            _ => {}
        }
    }
    bindings
}

/// Detects duplicate track bindings declared across different files.
pub(crate) fn detect_duplicate_track_bindings(
    all_bindings: &[TrackBindingDecl],
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut seen: HashMap<String, &TrackBindingDecl> = HashMap::new();

    for binding in all_bindings {
        let key = binding.track_name.to_ascii_lowercase();
        if let Some(prev) = seen.get(&key) {
            if prev.source_file != binding.source_file {
                diagnostics.push(
                    Diagnostic::new(
                        format!(
                            "Duplicate track binding '{}' declared across multiple workspace files ('{}' and '{}')",
                            binding.track_name, prev.source_file, binding.source_file
                        ),
                        binding.loc.line,
                        binding.loc.column,
                        SEVERITY_ERROR,
                    )
                    .with_code(DiagnosticCode::DuplicateTrackBinding),
                );
            }
        } else {
            seen.insert(key, binding);
        }
    }

    diagnostics
}

const TRACKS_REL_PREFIX: &str = "tracks/";
const DOT_SLASH_REL_PREFIX: &str = "./";

/// Returns `true` when `path` addresses a workspace lane file under `tracks/*.tona` (`./tracks/*.tona`).
#[must_use]
pub(crate) fn is_lane_track_import_path(path: &str) -> bool {
    let trimmed = path.trim();
    let rel = trimmed
        .strip_prefix(DOT_SLASH_REL_PREFIX)
        .unwrap_or(trimmed);
    rel.starts_with(TRACKS_REL_PREFIX)
        && rel.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
        })
}

#[must_use]
fn extract_quoted_import_path(line: &str) -> Option<&str> {
    let trimmed = line.trim().trim_end_matches(';').trim();
    let after_kw = FILE_IMPORT_PREFIXES
        .iter()
        .find_map(|prefix| trimmed.strip_prefix(prefix))?;
    let after_quote = after_kw.trim().strip_prefix('"')?;
    let (path, _) = after_quote.split_once('"')?;
    Some(path)
}

/// Returns true when `line` is a `use "tracks/x.tona"` (or manifest-registered track) import that
/// the workspace resolves directly, leaving non-lane `use "stdlib/..."` and `use "shared/..."`
/// imports intact in `main.tona`.
#[must_use]
fn is_resolved_track_import_line(
    line: &str,
    manifest_tracks: &[crate::workspace::manifest::TrackManifestEntry],
) -> bool {
    let Some(path) = extract_quoted_import_path(line) else {
        return false;
    };
    is_lane_track_import_path(path)
        || manifest_tracks.iter().any(|track| {
            track.source_file == path
                || track.source_file == path.strip_prefix(DOT_SLASH_REL_PREFIX).unwrap_or(path)
        })
}

/// Parses the master source file. Workspace track imports (`use "tracks/x.tona"`) are blanked
/// (keeping line numbers) because the workspace resolves them itself, while non-lane `use`
/// imports (`stdlib/...`, `shared/...`) remain intact.
pub(crate) fn parse_master_source(
    ws: &crate::workspace::TonaWorkspace,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Program> {
    let mut master_clean = String::with_capacity(ws.master_source.len());
    for line in ws.master_source.lines() {
        if !is_resolved_track_import_line(line, &ws.manifest.tracks) {
            master_clean.push_str(line);
        }
        master_clean.push('\n');
    }

    let mut master_lexer = Lexer::new(&master_clean);
    match master_lexer.tokenize() {
        Ok(tokens) => {
            diagnostics.extend(master_lexer.diagnostics);
            let mut master_parser = Parser::new(tokens);
            let ast = master_parser.parse();
            diagnostics.extend(master_parser.diagnostics);
            Some(ast)
        }
        Err(err_msg) => {
            diagnostics.push(Diagnostic::new(err_msg, 1, 1, SEVERITY_ERROR));
            None
        }
    }
}

/// Collects section blocks across master and track ASTs, merges them, and validates lengths.
pub(crate) fn collect_and_merge_workspace_sections(
    master_ast: Option<&Program>,
    parsed_tracks: &[ParsedTrackFile],
    bpm: f64,
    beats_per_bar: f64,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Statement> {
    let master_files = master_ast.map(|ast| (DEFAULT_MASTER_SOURCE, ast));
    let track_files = parsed_tracks
        .iter()
        .map(|track| (track.source_file.as_str(), &track.program));
    let section_occurrences: Vec<_> = master_files
        .into_iter()
        .chain(track_files)
        .flat_map(|(source_file, ast)| {
            ast.body.iter().filter_map(move |stmt| {
                parse_section_occurrence(stmt, source_file, beats_per_bar, bpm)
            })
        })
        .collect();
    let (merged, diags) = validate_and_merge_sections(&section_occurrences);
    diagnostics.extend(diags);
    merged
}

fn statement_group(stmt: &Statement) -> AssemblyGroup {
    match stmt {
        Statement::GlobalSetting { .. } => AssemblyGroup::Settings,
        Statement::ExpressionStatement {
            expression: Expression::FunctionCall { callee, .. },
            ..
        } if callee == "harmony" => AssemblyGroup::Settings,
        Statement::AliasDirective { .. }
        | Statement::UseSamplePack { .. }
        | Statement::Use { .. } => AssemblyGroup::Imports,
        Statement::FunctionDef { .. }
        | Statement::PresetDef { .. }
        | Statement::MacroDef(_)
        | Statement::LegacyMacroDef { .. }
        | Statement::SynthDef { .. }
        | Statement::ModuleDef { .. } => AssemblyGroup::Values,
        Statement::Assignment {
            target: Expression::Identifier { .. },
            value,
            ..
        } => binding_group(Some(value)),
        Statement::Declaration { init, .. } => binding_group(init.as_ref()),
        Statement::Mix(_) => AssemblyGroup::Mix,
        Statement::Song(_) => AssemblyGroup::Song,
        Statement::Live(_) => AssemblyGroup::Live,
        other if is_section_statement(other) => AssemblyGroup::Sections,
        _ => AssemblyGroup::Routing,
    }
}

fn binding_group(rhs: Option<&Expression>) -> AssemblyGroup {
    if rhs.and_then(track_role_of).is_some() {
        AssemblyGroup::Tracks
    } else {
        AssemblyGroup::Values
    }
}

/// Normalizes a file-relative `use "./..."` or `use "../..."` path inside `track_source_file`
/// (such as `"tracks/lead.tona"`) into a workspace-root-relative path (`"shared/constants.tona"`).
#[must_use]
pub(crate) fn normalize_track_relative_use_path(
    track_source_file: &str,
    import_path: &str,
) -> String {
    let trimmed = import_path.trim();
    let is_rel = trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || trimmed.starts_with(".\\")
        || trimmed.starts_with("..\\");
    if !is_rel {
        return import_path.to_string();
    }
    let normalized_track = track_source_file.replace('\\', "/");
    let parent_dir = normalized_track
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent);
    let mut segments: Vec<&str> = parent_dir
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    for seg in trimmed.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|&prev| prev != "..") {
                    segments.pop();
                } else {
                    segments.push("..");
                }
            }
            other => segments.push(other),
        }
    }
    segments.join("/")
}

fn rewrite_track_relative_use_stmts(source_file: &str, stmts: &mut [Statement]) {
    for stmt in stmts {
        match stmt {
            Statement::Use {
                source: Expression::StringLiteral { value, .. },
                ..
            } => {
                *value = normalize_track_relative_use_path(source_file, value);
            }
            Statement::ModuleDef { body, .. } => {
                rewrite_track_relative_use_stmts(source_file, body);
            }
            _ => {}
        }
    }
}

/// `song` and `mix` blocks pulled out of one file, plus its remaining non-section statements.
struct SplitFile {
    plain: Vec<Statement>,
    songs: Vec<SongBlock>,
    mixes: Vec<MixBlock>,
}

fn split_file_blocks(body: Vec<Statement>) -> SplitFile {
    let mut split = SplitFile {
        plain: Vec::new(),
        songs: Vec::new(),
        mixes: Vec::new(),
    };
    for stmt in body {
        match stmt {
            Statement::Song(block) => split.songs.push(block),
            Statement::Mix(block) => split.mixes.push(block),
            other if is_section_statement(&other) => {}
            other => split.plain.push(other),
        }
    }
    split
}

/// Merges every `song { }` block of the workspace into one (rows of `main.tona` first, then lane
/// files in `use` order).
#[must_use]
pub(crate) fn merge_song_blocks(blocks: Vec<SongBlock>) -> Option<SongBlock> {
    let mut iter = blocks.into_iter();
    let mut merged = iter.next()?;
    for block in iter {
        merged.rows.extend(block.rows);
    }
    Some(merged)
}

/// Merges every `mix { }` block of the workspace into one (rows of `main.tona` first, then lane
/// files in `use` order).
#[must_use]
pub(crate) fn merge_mix_blocks(blocks: Vec<MixBlock>) -> Option<MixBlock> {
    let mut iter = blocks.into_iter();
    let mut merged = iter.next()?;
    for block in iter {
        merged.rows.extend(block.rows);
    }
    Some(merged)
}

/// Wraps a legacy (non-lane) track file into its own module scope.
fn module_statements(track_id: &str, body: Vec<Statement>) -> Vec<Statement> {
    let default_loc = SourceLocation::default();
    let mod_id = crate::workspace::canonical_track_module_id(track_id);
    let mut statements = Vec::new();
    statements.push(Statement::ModuleDef {
        name: mod_id.clone(),
        body,
        loc: default_loc.clone(),
    });
    statements.push(Statement::Use {
        source: Expression::Identifier {
            name: mod_id.clone().into(),
            loc: default_loc.clone(),
        },
        items: None,
        alias: None,
        loc: default_loc.clone(),
    });
    if track_id != mod_id {
        statements.push(Statement::Use {
            source: Expression::Identifier {
                name: mod_id.into(),
                loc: default_loc.clone(),
            },
            items: None,
            alias: Some(track_id.to_string()),
            loc: default_loc,
        });
    }
    statements
}

/// Interleaves grouped workspace contributions into `main.tona` statement order: a contribution of
/// group `G` lands right before the first main statement of group `G` or later, which is where
/// `tona_fmt` puts lane statements in the joined single file.
fn interleave_by_group(
    main: Vec<Statement>,
    mut contributions: Vec<(AssemblyGroup, Statement)>,
) -> Vec<Statement> {
    contributions.sort_by_key(|(group, _)| *group);
    let mut pending = contributions.into_iter().peekable();
    let mut out = Vec::new();
    for stmt in main {
        let group = statement_group(&stmt);
        let flush_equal = !matches!(group, AssemblyGroup::Imports | AssemblyGroup::Values);
        while let Some((_, contribution)) = pending.next_if(|(pending_group, _)| {
            if flush_equal {
                *pending_group <= group
            } else {
                *pending_group < group
            }
        }) {
            out.push(contribution);
        }
        out.push(stmt);
    }
    out.extend(pending.map(|(_, stmt)| stmt));
    out
}

/// Assembles the unified workspace AST: `main.tona` statements in order, lane statements spliced in
/// by group, legacy track modules, one merged `mix`, the merged sections and one merged `song`.
pub(crate) fn assemble_workspace_ast(
    mut combined_ast: Program,
    master_ast: Option<Program>,
    parsed_tracks: Vec<ParsedTrackFile>,
    merged_sections: Vec<Statement>,
) -> Program {
    let master = split_file_blocks(master_ast.map_or_else(Vec::new, |ast| ast.body));
    let mut songs = master.songs;
    let mut mixes = master.mixes;
    let mut contributions: Vec<(AssemblyGroup, Statement)> = Vec::new();

    for mut track in parsed_tracks {
        rewrite_track_relative_use_stmts(&track.source_file, &mut track.program.body);
        let lane = is_lane_file(&track.source_file, &track.program);
        let split = split_file_blocks(track.program.body);
        songs.extend(split.songs);
        mixes.extend(split.mixes);
        if lane {
            contributions.extend(split.plain.into_iter().map(|s| (statement_group(&s), s)));
        } else {
            contributions.extend(
                module_statements(&track.track_id, split.plain)
                    .into_iter()
                    .map(|s| (AssemblyGroup::Tracks, s)),
            );
        }
    }

    if let Some(mix) = merge_mix_blocks(mixes) {
        contributions.push((AssemblyGroup::Mix, Statement::Mix(mix)));
    }
    contributions.extend(
        merged_sections
            .into_iter()
            .map(|s| (AssemblyGroup::Sections, s)),
    );
    if let Some(song) = merge_song_blocks(songs) {
        contributions.push((AssemblyGroup::Song, Statement::Song(song)));
    }

    combined_ast
        .body
        .extend(interleave_by_group(master.plain, contributions));
    combined_ast
}
