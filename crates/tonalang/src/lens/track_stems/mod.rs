//! AST & Token-Span Track Parameter Mutators and Lane Workspace File Edit Helpers (`M13.2`).

pub mod params;
pub mod params_sample;
pub(crate) mod params_sample_surgical;
pub mod params_synth;
mod scanner;

use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};

use self::scanner::parse_scoped_statements_and_sections;
pub use self::{params::*, params_sample::*};
use super::{ByteSpan, SurgicalEditResult, extract_document_lens};
use crate::types::constants::SEVERITY_ERROR;

/// Uniquely identifies a `.tona` statement within its scope (`top-level` or `section`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum StatementMergeKey {
    /// Global header property (`bpm: 128`, `root: C3`, `scale: #minor`).
    Header { name: String },
    /// Instrument/effect/modulator declaration (`lead = PolySynth { ... }`, `synth lead: ...`).
    Declaration {
        section: Option<String>,
        ident: String,
    },
    /// Signal routing pipe chain (`lead > delay > master`).
    PipeChain {
        section: Option<String>,
        source_ident: String,
        occurrence: usize,
    },
    /// Property assignment (`lead.cutoff = 900.hz`, `lead.gain = 0.8`).
    PropertyAssign {
        section: Option<String>,
        target: String,
        property: String,
        occurrence: usize,
    },
    /// Method call on a target (`lead.adsr(...)`, `lead.lpf(...)`, `lead.play(...)`).
    MethodCall {
        section: Option<String>,
        target: String,
        method: String,
        qualifier: String,
        occurrence: usize,
    },
    /// Step or melodic pattern in brackets (`kick [x _ _ _]`, `lead [C4 _ Eb4 _]`).
    BracketPattern {
        section: Option<String>,
        target: String,
        occurrence: usize,
    },
}

/// A balanced multi-line or single-line statement extracted from `.tona` tokens with its exact byte span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedStatement {
    /// Normalized section name (`Some("intro")`, `Some("drop")`), or `None` for top-level.
    pub section_name: Option<String>,
    /// Original section header text (e.g. `"#intro 4.bars"` or `"section #drop(8.bars)"`), if inside a section.
    pub section_header: Option<String>,
    /// Exact UTF-8 byte span of the statement in the source string.
    pub span: ByteSpan,
    /// Exact source slice `&source[span.start_byte..span.end_byte]`.
    pub raw_text: String,
    /// Primary track/instrument identifier referenced by this statement, if any.
    pub primary_ident: Option<String>,
    /// Structured AST/token merge key.
    pub key: StatementMergeKey,
}

/// Normalizes a track file path (`"tracks/kick.tona"`, `"kick"`) into a canonical lowercase track identifier.
#[must_use]
pub fn normalize_track_stem_key(track_file: &str) -> String {
    let base = track_file
        .trim()
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona");
    let stripped = base
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_')
        .to_ascii_lowercase();
    if stripped.is_empty() {
        base.to_ascii_lowercase()
    } else {
        stripped
    }
}

/// Converts a [`crate::workspace::lanes::LaneWorkspace`] into a canonical path->source map
/// (`"main.tona"` plus `"tracks/<lane>.tona"`).
#[must_use]
pub fn workspace_files_from_lane_workspace(
    ws: &crate::workspace::lanes::LaneWorkspace,
) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(String::from("main.tona"), ws.main_source.clone());
    for lane in &ws.lanes {
        files.insert(lane.path.clone(), lane.source.clone());
    }
    files
}

/// Explodes `source` into a [`crate::workspace::lanes::LaneWorkspace`] and returns the canonical
/// workspace file map (`"main.tona"` + `"tracks/<lane>.tona"`).
#[must_use]
pub fn workspace_files_from_source(source: &str) -> BTreeMap<String, String> {
    if source.trim().is_empty() {
        return BTreeMap::new();
    }
    match crate::workspace::lanes::explode_into_lane_files_for_sync(source) {
        Ok(ws) => workspace_files_from_lane_workspace(&ws),
        Err(err) => {
            tracing::debug!(error = %err, "workspace_files_from_source fell back to single main.tona");
            let mut files = BTreeMap::new();
            files.insert(String::from("main.tona"), String::from(source));
            files
        }
    }
}

/// Computes the sorted list of workspace file paths (`"main.tona"`, `"tracks/<lane>.tona"`) whose
/// contents were added, removed, or modified between `before` and `after`.
#[must_use]
pub fn diff_workspace_files(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut changed = Vec::new();
    for (path, after_src) in after {
        if before.get(path) != Some(after_src) {
            changed.push(path.clone());
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            changed.push(path.clone());
        }
    }
    changed.sort();
    changed.dedup();
    changed
}

/// Extracts the single-file source for `path` (`"main.tona"` or `"tracks/<lane>.tona"`) from `main_source`
/// via [`crate::workspace::lanes::explode_into_lane_files`].
#[must_use]
pub fn extract_lane_source_from_main(path: &str, main_source: &str) -> String {
    let trimmed = path.trim();
    let Ok(ws) = crate::workspace::lanes::explode_into_lane_files(main_source) else {
        return String::from(main_source);
    };
    if trimmed == "main.tona" || trimmed == "main" {
        return ws.main_source;
    }
    let key = trimmed
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona");
    if let Some(lane) = ws.lane(key) {
        return lane.source.clone();
    }
    let norm = normalize_track_stem_key(trimmed);
    if let Some(lane) = ws.lane(&norm) {
        return lane.source.clone();
    }
    String::new()
}

/// Applies a full-file edit to `path` (`"main.tona"` or `"tracks/<lane>.tona"`) inside the lane workspace
/// derived from `main_source`, returning `(joined_main_source, updated_lane_workspace, changed_files)`.
///
/// # Errors
///
/// Returns an error string if the workspace cannot be exploded or if the edited workspace fails to compile.
pub fn apply_workspace_file_edit_to_source(
    main_source: &str,
    path: &str,
    new_file_text: &str,
) -> Result<(String, crate::workspace::lanes::LaneWorkspace, Vec<String>), String> {
    let before_ws = if main_source.trim().is_empty() {
        crate::workspace::lanes::LaneWorkspace::default()
    } else {
        crate::workspace::lanes::explode_into_lane_files(main_source).map_err(|e| e.to_string())?
    };
    let before_files = workspace_files_from_lane_workspace(&before_ws);
    let trimmed = path.trim();
    let mut next_ws = before_ws;

    if trimmed == "main.tona" || trimmed == "main" {
        let formatted = crate::formatter::format_script(new_file_text);
        let has_use_lines = formatted
            .lines()
            .any(|l| l.trim_start().starts_with("use "));
        if !has_use_lines && !next_ws.lanes.is_empty() {
            let lens = extract_document_lens(&formatted);
            if lens.instruments.is_empty() {
                let use_lines: Vec<String> = next_ws
                    .lanes
                    .iter()
                    .map(|l| alloc::format!("use \"{}\"", l.path))
                    .collect();
                next_ws.main_source = crate::formatter::format_script(&alloc::format!(
                    "{}\n\n{}",
                    use_lines.join("\n"),
                    formatted
                ));
            } else {
                next_ws = crate::workspace::lanes::explode_into_lane_files(&formatted)
                    .map_err(|e| e.to_string())?;
            }
        } else {
            next_ws.main_source = formatted;
        }
    } else {
        let key = trimmed
            .trim_start_matches("tracks/")
            .trim_end_matches(".tona");
        let norm = normalize_track_stem_key(trimmed);
        let formatted = crate::formatter::format_script(new_file_text);
        if let Some(lane) = next_ws
            .lanes
            .iter_mut()
            .find(|l| l.track == key || l.path == trimmed || l.track == norm)
        {
            lane.source = formatted;
        } else {
            let track_name = if key.is_empty() {
                norm
            } else {
                key.to_string()
            };
            next_ws.lanes.push(crate::workspace::lanes::LaneFile {
                path: crate::workspace::lanes::lane_file_path(&track_name),
                track: track_name,
                source: formatted,
            });
        }
    }

    let joined = crate::workspace::lanes::join_lane_files(&next_ws);
    let compiled = crate::compile(&joined);
    let errors: Vec<String> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.to_string())
        .collect();
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    let after_files = workspace_files_from_lane_workspace(&next_ws);
    let changed_files = diff_workspace_files(&before_files, &after_files);
    Ok((joined, next_ws, changed_files))
}

/// Applies a byte-range surgical edit `[start_byte..end_byte]` to `path` (`"main.tona"` or `"tracks/<lane>.tona"`)
/// inside the lane workspace derived from `main_source`.
///
/// # Errors
///
/// Returns an error string if the byte range is out of bounds or the edited workspace fails to compile.
pub fn apply_workspace_byte_range_edit_to_source(
    main_source: &str,
    path: &str,
    start_byte: usize,
    end_byte: usize,
    replacement_text: &str,
) -> Result<(String, crate::workspace::lanes::LaneWorkspace, Vec<String>), String> {
    let mut file_text = extract_lane_source_from_main(path, main_source);
    if start_byte > end_byte
        || end_byte > file_text.len()
        || !file_text.is_char_boundary(start_byte)
        || !file_text.is_char_boundary(end_byte)
    {
        return Err(alloc::format!(
            "Invalid surgical edit byte range {start_byte}..{end_byte} for {path} (len {})",
            file_text.len()
        ));
    }
    file_text.replace_range(start_byte..end_byte, replacement_text);
    apply_workspace_file_edit_to_source(main_source, path, &file_text)
}

/// Maximum frequency excursion in Hz corresponding to normalized `±1.0` modulation depth.
pub const MOD_FREQ_MAX_DEPTH_HZ: f64 = 2400.0;

/// Structured parameters for inserting or updating an LFO or `EnvelopeFollower` modulation route.
#[derive(Debug, Clone, Copy)]
pub struct ModulatorUpsertSpec<'a> {
    /// Target track/instrument identifier (e.g. `"lead"`).
    pub ident: &'a str,
    /// Target parameter path relative to `ident` (e.g. `"cutoff"`, `"delay.mix"`).
    pub param: &'a str,
    /// Modulator kind (`"Lfo"`, `"EnvFollow"`, or pipe-delimited `"Lfo|rate=1/4|shape=#tri"`).
    pub modulator_type: &'a str,
    /// Optional explicit rate expression (`"1/4"`, `"1/8"`, `"2hz"`). Overrides `rate_hz` when set.
    pub rate_expr: Option<&'a str>,
    /// Numeric LFO rate in Hz used when `rate_expr` is `None`.
    pub rate_hz: f64,
    /// Optional LFO waveform tag (`"#sine"`, `"#tri"`, `"#saw"`, `"#square"`, `"#sh"`).
    pub shape: Option<&'a str>,
    /// Bipolar modulation depth (`-1.0..=1.0`, or direct Hz when `|depth| > 1.0` on frequency params).
    pub depth: f64,
    /// Optional sidechain source track for `EnvelopeFollower` (`<source> -> env_...`).
    pub sidechain_source: Option<&'a str>,
}

fn is_frequency_mod_param(param: &str) -> bool {
    let leaf = param
        .trim()
        .rsplit('.')
        .next()
        .unwrap_or(param)
        .to_ascii_lowercase();
    matches!(
        leaf.as_str(),
        "cutoff" | "freq" | "low_freq" | "mid_freq" | "high_freq"
    )
}

fn format_mod_num(val: f64) -> String {
    let clamped = val.clamp(-10.0, 10.0);
    if ((clamped * 10.0) - (clamped * 10.0).round()).abs() < 1e-4 {
        alloc::format!("{clamped:.1}")
    } else {
        alloc::format!("{clamped:.2}")
    }
}

fn format_mod_depth(param: &str, depth: f64, prefer_hz: bool) -> String {
    if is_frequency_mod_param(param) && (depth.abs() > 1.0 || prefer_hz) {
        let hz = if depth.abs() > 1.0 {
            depth.clamp(-16_000.0, 16_000.0)
        } else {
            (depth.clamp(-1.0, 1.0) * MOD_FREQ_MAX_DEPTH_HZ).round()
        };
        alloc::format!("{}hz", hz.round() as i64)
    } else {
        format_mod_num(depth.clamp(-1.0, 1.0))
    }
}

fn sanitize_env_ident(ident: &str, param: &str) -> String {
    let mut out = String::from("env_");
    for ch in ident
        .chars()
        .chain(core::iter::once('_'))
        .chain(param.chars())
    {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    out
}

fn resolve_default_env_source(source: &str, target_ident: &str, explicit: Option<&str>) -> String {
    if let Some(src) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return String::from(src);
    }
    let lens = extract_document_lens(source);
    if let Some(drum) = lens.instruments.iter().find(|inst| {
        !inst.instrument_id.eq_ignore_ascii_case(target_ident)
            && (inst.module_type.eq_ignore_ascii_case("DrumMachine")
                || inst.module_type.eq_ignore_ascii_case("Drum")
                || inst.instrument_id.eq_ignore_ascii_case("kick"))
    }) {
        return drum.instrument_id.clone();
    }
    if let Some(other) = lens
        .instruments
        .iter()
        .find(|inst| !inst.instrument_id.eq_ignore_ascii_case(target_ident))
    {
        return other.instrument_id.clone();
    }
    String::from(target_ident)
}

fn normalize_lfo_shape_tag(raw: &str) -> Option<&'static str> {
    let clean = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    match clean.as_str() {
        "sine" | "sin" => Some("#sine"),
        "tri" | "triangle" => Some("#tri"),
        "saw" | "sawtooth" => Some("#saw"),
        "square" | "sq" | "pulse" => Some("#square"),
        "sh" | "snh" | "sample_and_hold" | "sample_hold" => Some("#sh"),
        "smooth_random" | "smooth_rand" => Some("#smooth_random"),
        _ => None,
    }
}

fn parse_pipe_encoded_mod_spec(raw_type: &str) -> (&str, Option<&str>, Option<&str>, Option<&str>) {
    let mut parts = raw_type.split('|');
    let base = parts.next().unwrap_or(raw_type).trim();
    let mut rate = None;
    let mut shape = None;
    let mut src = None;
    for part in parts {
        if let Some(v) = part.strip_prefix("rate=") {
            rate = Some(v.trim());
        } else if let Some(v) = part.strip_prefix("shape=") {
            shape = Some(v.trim());
        } else if let Some(v) = part.strip_prefix("src=") {
            src = Some(v.trim());
        }
    }
    (base, rate, shape, src)
}

fn line_targets_mod_param(trimmed_line: &str, ident: &str, param: Option<&str>) -> bool {
    if let Some(p) = param {
        let arrow_suffix = alloc::format!("-> {ident}.{p}");
        let legacy_prefix = alloc::format!("{ident}.{p}.lfo(");
        trimmed_line.ends_with(&arrow_suffix) || trimmed_line.starts_with(&legacy_prefix)
    } else {
        let arrow_needle = alloc::format!("-> {ident}.");
        let legacy_prefix = alloc::format!("{ident}.");
        trimmed_line.contains(&arrow_needle)
            || (trimmed_line.starts_with(&legacy_prefix) && trimmed_line.contains(".lfo("))
    }
}

fn find_modulator_insert_index(lines: &[String]) -> usize {
    lines
        .iter()
        .position(|l| {
            let t = l.trim();
            t.starts_with('#')
                || t.starts_with("song ")
                || t.starts_with("song{")
                || t.starts_with("mix ")
                || t.starts_with("mix{")
                || t.starts_with("live ")
                || t.starts_with("live{")
        })
        .unwrap_or(lines.len())
}

/// Inserts or updates a canonical `Lfo(...)` or `EnvelopeFollower(...)` modulation route in `source`.
#[must_use]
pub fn upsert_modulator_in_source(source: &str, spec: &ModulatorUpsertSpec<'_>) -> String {
    let (base_type, enc_rate, enc_shape, enc_src) =
        parse_pipe_encoded_mod_spec(spec.modulator_type);
    let effective_rate = spec
        .rate_expr
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(enc_rate);
    let effective_shape = spec
        .shape
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(enc_shape);
    let effective_src = spec
        .sidechain_source
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(enc_src);
    let prefer_hz = effective_rate.is_some() || effective_shape.is_some() || spec.depth.abs() > 1.0;
    let depth_str = format_mod_depth(spec.param, spec.depth, prefer_hz);
    let is_env = base_type.to_ascii_lowercase().contains("env");

    let mut lines: Vec<String> = source.lines().map(String::from).collect();
    if is_env {
        let env_ident = sanitize_env_ident(spec.ident, spec.param);
        let src_ident = resolve_default_env_source(source, spec.ident, effective_src);
        let decl_stmt =
            alloc::format!("{env_ident} = EnvelopeFollower(attack: 10ms, release: 150ms)");
        let src_route_stmt = alloc::format!("{src_ident} -> {env_ident}");
        let mod_route_stmt =
            alloc::format!("{env_ident} * {depth_str} -> {}.{}", spec.ident, spec.param);

        let decl_prefix = alloc::format!("{env_ident} =");
        let src_route_suffix = alloc::format!("-> {env_ident}");

        if let Some(existing_decl) = lines
            .iter_mut()
            .find(|l| l.trim_start().starts_with(&decl_prefix))
        {
            *existing_decl = decl_stmt;
        } else {
            let idx = find_modulator_insert_index(&lines);
            lines.insert(idx, decl_stmt);
        }

        if let Some(existing_src) = lines
            .iter_mut()
            .find(|l| l.trim().ends_with(&src_route_suffix))
        {
            *existing_src = src_route_stmt;
        } else {
            let idx = find_modulator_insert_index(&lines);
            lines.insert(idx, src_route_stmt);
        }

        if let Some(existing_mod) = lines
            .iter_mut()
            .find(|l| line_targets_mod_param(l.trim(), spec.ident, Some(spec.param)))
        {
            *existing_mod = mod_route_stmt;
        } else {
            let idx = find_modulator_insert_index(&lines);
            lines.insert(idx, mod_route_stmt);
        }
    } else {
        let rate_str = if let Some(expr) = effective_rate {
            String::from(expr)
        } else if (spec.rate_hz - spec.rate_hz.round()).abs() < 1e-4 {
            alloc::format!("{}hz", spec.rate_hz.round() as i64)
        } else {
            alloc::format!("{:.2}hz", spec.rate_hz)
        };
        let lfo_ctor = match effective_shape.and_then(normalize_lfo_shape_tag) {
            Some(shape_tag) => alloc::format!("Lfo(rate: {rate_str}, shape: {shape_tag})"),
            None => alloc::format!("Lfo(rate: {rate_str})"),
        };
        let stmt = alloc::format!("{lfo_ctor} * {depth_str} -> {}.{}", spec.ident, spec.param);
        if let Some(existing) = lines
            .iter_mut()
            .find(|l| line_targets_mod_param(l.trim(), spec.ident, Some(spec.param)))
        {
            *existing = stmt;
        } else {
            let idx = find_modulator_insert_index(&lines);
            lines.insert(idx, stmt);
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    crate::formatter::format_script(&out)
}

/// Inserts or updates a canonical `Lfo(...)` or `EnvelopeFollower(...)` modulation cable in `source`.
#[must_use]
pub fn upsert_modulator_lfo_in_source(
    source: &str,
    ident: &str,
    param: &str,
    modulator_type: &str,
    rate_hz: f64,
    depth: f64,
) -> String {
    upsert_modulator_in_source(
        source,
        &ModulatorUpsertSpec {
            ident,
            param,
            modulator_type,
            rate_expr: None,
            rate_hz,
            shape: None,
            depth,
            sidechain_source: None,
        },
    )
}

/// Updates the modulation depth on an existing modulation cable for `ident` (and optional `param`), or inserts a default LFO cable.
#[must_use]
pub fn update_modulator_depth_in_source(
    source: &str,
    ident: &str,
    param: Option<&str>,
    depth: f64,
) -> String {
    let mut updated_any = false;
    let mut lines: Vec<String> = Vec::new();
    for line in source.lines() {
        let t = line.trim();
        if !updated_any && line_targets_mod_param(t, ident, param) {
            if let Some(arrow_idx) = line.find("->") {
                let lhs = line[..arrow_idx].trim_end();
                let rhs = line[arrow_idx..].trim_start();
                let resolved_param = param.unwrap_or_else(|| {
                    rhs.trim_start_matches("->")
                        .trim()
                        .split_once('.')
                        .map_or("cutoff", |(_, p)| p)
                });
                let existing_uses_hz = lhs.rfind('*').is_some_and(|star_idx| {
                    lhs[star_idx + 1..]
                        .trim()
                        .to_ascii_lowercase()
                        .ends_with("hz")
                });
                let depth_str =
                    format_mod_depth(resolved_param, depth, existing_uses_hz || depth.abs() > 1.0);
                let mod_source = lhs
                    .rfind('*')
                    .map_or(lhs, |star_idx| lhs[..star_idx].trim_end());
                let leading_ws_len = line.len() - line.trim_start().len();
                let leading_ws = &line[..leading_ws_len];
                lines.push(alloc::format!(
                    "{leading_ws}{mod_source} * {depth_str} {rhs}"
                ));
                updated_any = true;
                continue;
            } else if let Some(d_idx) = line.find("depth:") {
                let depth_str = format_mod_num(depth);
                let after_key = d_idx + "depth:".len();
                let rest = &line[after_key..];
                let end_rel = rest.find([',', ')']).unwrap_or(rest.len());
                let mut new_line = String::from(&line[..after_key]);
                new_line.push(' ');
                new_line.push_str(&depth_str);
                new_line.push_str(&rest[end_rel..]);
                lines.push(new_line);
                updated_any = true;
                continue;
            }
        }
        lines.push(String::from(line));
    }
    if !updated_any {
        return upsert_modulator_lfo_in_source(
            source,
            ident,
            param.unwrap_or("cutoff"),
            "Lfo",
            2.0,
            depth,
        );
    }
    let mut out = lines.join("\n");
    out.push('\n');
    crate::formatter::format_script(&out)
}

/// Removes a modulation cable line for `ident` (and optional `param`) from `source`,
/// cleaning up any owned `EnvelopeFollower` declaration and sidechain audio route.
#[must_use]
pub fn remove_modulator_lfo_from_source(source: &str, ident: &str, param: Option<&str>) -> String {
    let mut removed = false;
    let mut orphan_env_ident: Option<String> = None;
    let mut lines: Vec<String> = Vec::new();
    for line in source.lines() {
        let t = line.trim();
        if !removed && line_targets_mod_param(t, ident, param) {
            if let Some(arrow_idx) = t.find("->") {
                let lhs = t[..arrow_idx].trim();
                let mod_var = lhs.split('*').next().map_or("", str::trim);
                if mod_var.starts_with("env_")
                    && mod_var
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    orphan_env_ident = Some(String::from(mod_var));
                }
            }
            removed = true;
            continue;
        }
        lines.push(String::from(line));
    }
    if let Some(env_id) = orphan_env_ident {
        let still_used = lines.iter().any(|l| {
            let t = l.trim();
            t.starts_with(&alloc::format!("{env_id} *"))
                || t.starts_with(&alloc::format!("{env_id} ->"))
        });
        if !still_used {
            let decl_prefix = alloc::format!("{env_id} =");
            let route_suffix = alloc::format!("-> {env_id}");
            lines.retain(|l| {
                let t = l.trim();
                !t.starts_with(&decl_prefix) && !t.ends_with(&route_suffix)
            });
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    crate::formatter::format_script(&out)
}

/// Inserts or updates a scene follow-action row inside `live { ... }` in `source`, preserving
/// all distinct follow actions (`next`, `repeat`, `random`, `first`, `stop`, `back`, `#section`).
#[must_use]
pub fn upsert_live_scene_follow_action_in_source(
    source: &str,
    section_name: &str,
    action: &str,
) -> String {
    crate::runtime::live_control::upsert_distinct_follow_action_in_source(
        source,
        section_name,
        action,
    )
}

/// Deletes an automation breakpoint at `point_index` from a `song { ... }` automation row.
///
/// When `ident` is an explicit canonical parameter path (`"lead.cutoff"`, `"lead.delay.mix"`,
/// `"bpm"`), deletes strictly from that exact lane. Otherwise falls back to matching the first
/// `<ident>.*` row for backwards compatibility.
#[must_use]
pub fn delete_song_automation_point_in_source(
    source: &str,
    ident: &str,
    point_index: usize,
) -> String {
    let trimmed = ident.trim();
    if trimmed.contains('.')
        || trimmed.eq_ignore_ascii_case("bpm")
        || trimmed.eq_ignore_ascii_case("tempo")
    {
        return delete_song_automation_point_by_target(source, trimmed, point_index);
    }
    let target_prefix = alloc::format!("{trimmed}.");
    let mut in_song = false;
    let mut deleted = false;
    let mut lines: Vec<String> = Vec::new();
    for line in source.lines() {
        let t = line.trim();
        if t.starts_with("song") && t.ends_with('{') {
            in_song = true;
            lines.push(String::from(line));
            continue;
        }
        if in_song && t == "}" {
            in_song = false;
            lines.push(String::from(line));
            continue;
        }
        if in_song && !deleted && t.starts_with(&target_prefix) && t.contains(':') {
            let tokens: Vec<&str> = t.split_whitespace().collect();
            if tokens.len() > 1 {
                let lane_target = tokens[0];
                let mut points: Vec<String> = Vec::new();
                let mut cur = Vec::new();
                for &tok in &tokens[1..] {
                    if tok.ends_with(':') && !cur.is_empty() {
                        points.push(cur.join(" "));
                        cur.clear();
                    }
                    cur.push(tok);
                }
                if !cur.is_empty() {
                    points.push(cur.join(" "));
                }
                if point_index < points.len() {
                    points.remove(point_index);
                    deleted = true;
                }
                if !points.is_empty() {
                    lines.push(alloc::format!("    {lane_target} {}", points.join(" ")));
                }
                continue;
            }
        }
        lines.push(String::from(line));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    crate::formatter::format_script(&out)
}

/// Ensures an inserted FX node identifier does not collide with an existing declaration in `prev_source`.
#[must_use]
pub fn sanitize_inserted_fx_source(
    prev_source: &str,
    instrument_id: &str,
    effect_module: &str,
    res: SurgicalEditResult,
) -> String {
    let canonical_fx = crate::audio_engine_bridge::resolve_canonical_module(effect_module);
    let fx_slug = canonical_fx.to_ascii_lowercase();
    let prefix = alloc::format!("{instrument_id}_{fx_slug}_");
    if let Some(first_line) = res.replacement_text.lines().find(|l| !l.trim().is_empty())
        && let Some((lhs, _)) = first_line.trim().split_once('=')
    {
        let generated_id = lhs.trim();
        if generated_id.starts_with(&prefix) && prev_source.contains(generated_id) {
            let mut n = 1usize;
            while prev_source.contains(&alloc::format!("{prefix}{n}")) {
                n += 1;
            }
            let unique_id = alloc::format!("{prefix}{n}");
            let mut updated_rep = res.replacement_text.replacen(
                &alloc::format!("{generated_id} ="),
                &alloc::format!("{unique_id} ="),
                1,
            );
            if let Some(last_hop) = updated_rep.rfind(&alloc::format!("> {generated_id}")) {
                let end = last_hop + alloc::format!("> {generated_id}").len();
                updated_rep.replace_range(last_hop..end, &alloc::format!("> {unique_id}"));
            }
            return alloc::format!(
                "{}{}{}",
                &prev_source[..res.edit_start_byte],
                updated_rep,
                &prev_source[res.edit_end_byte..]
            );
        }
    }
    res.new_source
}

/// Removes an orphaned `<effect_id> = ...` declaration when `<effect_id>` is no longer routed via `>`.
#[must_use]
pub fn cleanup_removed_fx_declaration(source: String, effect_id: &str) -> String {
    let decl_prefix = alloc::format!("{effect_id} =");
    let hop_marker = alloc::format!("> {effect_id}");
    if source.contains(&hop_marker) {
        return source;
    }
    let filtered: Vec<&str> = source
        .lines()
        .filter(|line| !line.trim_start().starts_with(&decl_prefix))
        .collect();
    alloc::format!("{}\n", filtered.join("\n"))
}

pub use crate::lens::devices::{
    UserMacroSpec, extract_user_macros_from_source, remove_user_macro_from_source,
    rename_user_macro_in_source, upsert_user_macro_in_source,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_update_scale_in_source_surgical_spans() {
        let src = "// root: A2 in comment\nbpm: 124\nroot: C3\nscale: #minor\n";
        let updated = update_scale_in_source(src, "F#3", "dorian");
        assert!(updated.contains("// root: A2 in comment"));
        assert!(updated.contains("root: F#3"));
        assert!(updated.contains("scale: #dorian"));
    }

    #[test]
    fn test_m96_structured_track_device_and_step_lock_mutations() {
        let src = "bpm: 128\nroot: C3\nscale: #minor\nlead = PolySynth(waveform: #saw, cutoff: 1200hz)\nlead.play([C4 Eb4 G4 Bb4])\n";
        let s1 = set_track_adsr_in_source(src, "lead", 15, 220, 0.72, 340);
        assert!(
            s1.contains(
                "lead = PolySynth(waveform: #saw, cutoff: 1200hz, attack: 15ms, decay: 220ms, sustain: 0.72, release: 340ms)"
            ) || s1.contains(
                "lead = PolySynth(waveform: #saw, cutoff: 1200.hz, attack: 15ms, decay: 220ms, sustain: 0.72, release: 340ms)"
            ),
            "Unexpected s1:\n{s1}"
        );
        let s2 = set_track_eq_low_shelf_in_source(&s1, "lead", 250.0, 4.5);
        assert!(s2.contains("lead.eq(low_freq: 250hz, low_gain: 4.5db)"));
        let s3 = set_track_filter_cutoff_resonance_in_source(&s2, "lead", 1600.0, 0.55);
        assert!(s3.contains("lead.lpf(cutoff: 1.6khz, res: 0.55)"));
        let s4 = set_track_wavetable_2d_in_source(&s3, "lead", 0.64, 0.42);
        assert!(s4.contains("lead.wavetable(morph: 0.64, drive: 0.42)"));
        let s5 = set_track_reverb_2d_in_source(&s4, "lead", 0.35, 2.40);
        assert!(s5.contains("lead.reverb(mix: 0.35, decay: 2.4s)"));
        let with_drive = set_track_drive_in_source(&s5, "lead", 0.55);
        assert!(with_drive.contains("lead.drive(0.55)"));
        let rescrubbed_drive = set_track_drive_in_source(&with_drive, "lead", 1.7);
        assert!(rescrubbed_drive.contains("lead.drive(1.7)"));
        assert_eq!(rescrubbed_drive.matches("lead.drive(").count(), 1);
        let clamped_drive = set_track_drive_in_source(&rescrubbed_drive, "lead", 12.5);
        assert!(clamped_drive.contains("lead.drive(10)"));
        assert_eq!(clamped_drive.matches("lead.drive(").count(), 1);
        let s6 = set_track_sample_reverse_in_source(&s5, "amen", true);
        assert!(s6.contains("amen.reverse()"));
        let s7 = set_track_macro_rack_mode_in_source(&s6, "lead", "parallel");
        assert!(s7.contains("lead_rack = MacroRack(mode: #parallel)"));
        let s8 = commit_touch_automation_envelope_in_source(
            &s7,
            "lead",
            "cutoff",
            &[(0.0, 420.0), (2.0, 2400.0)],
        );
        assert!(s8.contains("lead.cutoff  1: 420hz  1.3: 2.4khz"));
        let s9 = set_piano_roll_step_lock_in_source(&s8, 0, 0, "cutoff", 6040.0);
        assert!(
            s9.contains("C4(cutoff: 6040hz)") || s9.contains("C4(cutoff: 6.04khz)"),
            "Unexpected s9:\n{s9}"
        );
        let s10 = set_piano_roll_step_lock_in_source(&s9, 0, 1, "pan", 0.50);
        assert!(s10.contains("Eb4(pan: 0.5)"), "Unexpected s10:\n{s10}");
        let s11 = set_piano_roll_step_lock_in_source(&s10, 0, 2, "bend", 6.0);
        assert!(s11.contains("G4(bend: 6)"), "Unexpected s11:\n{s11}");
        let s12 = set_track_waveform_in_source(&s11, "lead", "#square");
        let s13 = slice_sample_to_drum_pattern_in_source(&s12, "amen", 4);
        assert!(s13.contains("amen [0 1 2 3]"));
        let s14 = commit_xy_morph_pad_in_source(&s13, "lead", 0.37, 0.81, 100);
        assert!(s14.contains("lead.morph_xy(x: 0.37, y: 0.81, return: 100ms)"));
        let s15 = update_video_out_stage_in_source(
            &s14,
            &VideoOutStageUpdate {
                var_name: "stage",
                scene: "#cyberpunk_tunnel",
                spectrum_mode: "#circular",
                scope_mode: "#lissajous",
                color_theme: "#neon_cyan",
                mirror_mode: "#kaleidoscope_4x",
                bloom: 0.75,
                strobe: 0.15,
            },
        );
        assert!(
            s15.contains(
                "stage = VideoOut(\n    scene: #cyberpunk_tunnel,\n    spectrum_mode: #circular,\n    scope_mode: #lissajous,\n    color_theme: #neon_cyan,\n    mirror_mode: #kaleidoscope_4x,\n    bloom: 0.75,\n    strobe: 0.15,\n)"
            ),
            "Unexpected s15:\n{s15}"
        );
        let s16 = capture_retroactive_midi_in_source(
            &s15,
            "lead",
            &[
                (String::from("C4"), 0.85),
                (String::from("Eb4"), 0.96),
                (String::from("G4"), 0.62),
            ],
        );
        assert!(s16.contains("lead [C4 Eb4@0.96 G4@0.62]"));
    }

    #[test]
    fn test_sample_chop_spawn_steps_and_params_mutators() {
        let base_with_sec =
            "bpm: 128\nroot: C3\nscale: #minor\n\n#intro 4bars {\n    kick [x _ _ _]\n}\n";
        let spawned = spawn_sample_chop_in_source(
            base_with_sec,
            &SampleChopSpawnParams {
                instrument_id: "amen_chop",
                file_name: "breaks/amen_168.wav",
                slice_count: 16,
                start_ratio: 0.0,
                end_ratio: 1.0,
                pitch_semitones: 0.0,
                cutoff_hz: 5200.0,
                resonance_q: 0.35,
                filter_mode: "lpf",
            },
        );
        assert!(
            spawned.contains(
                "amen_chop = Sample(\"breaks/amen_168.wav\").slice(16).lpf(5.2khz, res: 0.35)"
            ),
            "Unexpected spawned:\n{spawned}"
        );
        assert!(
            spawned.contains("    amen_chop [0 1 2 3  4*2 5 6 7  8 9 10 11  12*2 13 14 15.rev]"),
            "Unexpected spawned pattern:\n{spawned}"
        );
        assert!(!spawned.contains(".play"));

        let steps_replaced = replace_sample_chop_steps_in_source(
            &spawned,
            "amen_chop",
            &[
                String::from("4"),
                String::from("5*2"),
                String::from("6.rev"),
                String::from("7^+3"),
            ],
        );
        assert!(steps_replaced.contains("    amen_chop [4 5*2 6.rev 7^+3]"));
        assert!(!steps_replaced.contains(".play"));

        let params_updated = update_sample_chop_parameters_in_source(
            &steps_replaced,
            &SampleChopParamsUpdate {
                instrument_id: "amen_chop",
                sample_path: "breaks/think_120.wav",
                slice_count: 8,
                start_ratio: 0.12,
                end_ratio: 0.88,
                pitch_semitones: 2.5,
                cutoff_hz: 3400.0,
                resonance_q: 0.55,
                filter_mode: "hpf",
                fade_in_ratio: 0.05,
                fade_out_ratio: 0.10,
                update_bounds_comment: true,
                wrapped_step_tokens: &[
                    String::from("0"),
                    String::from("1*2"),
                    String::from("2.rev"),
                    String::from("3"),
                ],
            },
        );
        // SPEC §18: the rebuilt declaration is formatter-canonical (`khz` at 1000 Hz and up, chained
        // calls continued one per line once the line would exceed 100 characters).
        assert!(
            params_updated.contains(
                "amen_chop = Sample(\"breaks/think_120.wav\")\n    .slice(\n        8,\n        start: 0.12,\n        end: 0.88,\n        pitch: 2.5,\n    )\n    .hpf(3.4khz, res: 0.55)"
            ),
            "{params_updated}"
        );
        assert!(params_updated.contains("    amen_chop [0 1*2 2.rev 3]"));
        assert!(
            params_updated.contains("// sampler_bounds: amen_chop loop=0.12..0.88 fade=0.05..0.10")
        );

        let resliced = slice_sample_to_drum_pattern_in_source(&params_updated, "amen_chop", 4);
        assert!(
            resliced.contains(
                "amen_chop = Sample(\"breaks/think_120.wav\")\n    .slice(\n        4,\n        start: 0.12,\n        end: 0.88,\n        pitch: 2.5,\n    )\n    .hpf(3.4khz, res: 0.55)"
            ),
            "{resliced}"
        );
        assert!(resliced.contains("    amen_chop [0 1 2 3]"), "{resliced}");
        assert!(
            resliced.contains("// sampler_bounds: amen_chop loop=0.12..0.88 fade=0.05..0.10"),
            "{resliced}"
        );

        let comp_src = "lead = PolySynth(cut)";
        let cursor = comp_src.find(')').expect("close paren");
        let (start, end, text, new_cursor) =
            resolve_completion_edit(comp_src, cursor, "cutoff", "parameter");
        assert_eq!(&comp_src[start..end], "cut");
        assert_eq!(text, "cutoff: ");
        assert_eq!(new_cursor, start + 8);

        let anthem = include_str!("../../../../../examples/midnight_signal_vocal_anthem.tona");
        let exploded = crate::workspace::lanes::explode_into_lane_files(anthem);
        assert!(
            exploded.is_ok(),
            "explode_into_lane_files failed: {exploded:?}"
        );
    }
}
